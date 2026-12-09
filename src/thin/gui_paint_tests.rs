//! Headless frame tests for the GUI thin-client spike: host frames (encoded and decoded exactly as
//! on the wire) -> [`Screen`] -> [`GuiFrameSurface`], no window. The `#[ignore]` test at the end
//! prints the spike's measurements (`cargo test --release --lib gui_thin_spike_measure -- --ignored --nocapture`).

use std::time::{Duration, Instant};

use super::*;
use crate::attach::compose::SCREEN_PANE;
use crate::attach::gui_layer::{CellRect, ScrollHint};
use crate::attach::diff::{ClientPaneView, DiffOutcome, PaneFrame};
use crate::attach::frame::decode_one;
use crate::attach::limits::MAX_ATTACH_FRAME_BYTES;
use crate::attach::msg::HostMsg;
use crate::attach::screen_grid::cells_to_snapshot;
use crate::attach::wire_grid::WireGrid;
use crate::ui::renderer::GuiWorkspaceRenderer;
use crate::wm::WindowManager;

const CW: u16 = 9;
const CH: u16 = 18;

/// Round-trips `m` through the wire encoding; returns the decoded message and its size in bytes.
fn wire(m: &HostMsg) -> (HostMsg, usize) {
    let bytes = m.encode().unwrap();
    let (f, used) = decode_one(&bytes, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
    assert_eq!(used, bytes.len());
    (HostMsg::decode(&f).unwrap(), bytes.len())
}

fn grid(rows: &[&str]) -> GridSnapshot {
    let mut g = GridSnapshot::empty(rows.len() as u16, 12);
    for (y, text) in rows.iter().enumerate() {
        for (x, ch) in text.chars().enumerate() {
            g.grid_rows[y].cells[x].grapheme = ch.to_string();
        }
    }
    g
}

fn snap_msg(g: &GridSnapshot, seq: u64, generation: u64) -> HostMsg {
    HostMsg::Snapshot { pane: SCREEN_PANE, seq, generation, body: WireGrid::from(g).to_body() }
}

fn glyph_at(s: &GuiFrameSurface, col: u16, row: u16) -> Option<&GuiGlyphRun> {
    s.glyphs.iter().find(|g| (g.col, g.row) == (col, row))
}

fn bg_at(s: &GuiFrameSurface, col: u16, row: u16) -> [u8; 4] {
    let (x, y) = (f32::from(col * CW), f32::from(row * CH));
    s.quads.iter().find(|q| q.x_px == x && q.y_px == y && q.height_px > 1.0).map(|q| q.rgba).unwrap()
}

#[test]
fn snapshot_and_delta_become_glyph_runs_at_pixel_positions() {
    let mut screen = Screen::default();
    let surfaces = GuiSurfaces::default();
    let mut out = GuiFrameSurface::default();
    assert!(!prepare_frame(&mut screen, &surfaces, CW, CH, 12, GuiDefaults::default(), &mut out), "nothing before the first frame");
    screen.apply(wire(&snap_msg(&grid(&["hello", "world"]), 1, 1)).0).unwrap();
    assert!(prepare_frame(&mut screen, &surfaces, CW, CH, 12, GuiDefaults::default(), &mut out));
    assert_eq!(out.viewport_cells, Rect::new(0, 0, 12, 2));
    assert_eq!(out.pixel_dimensions(), (12 * u32::from(CW), 2 * u32::from(CH)));
    let g = glyph_at(&out, 1, 1).unwrap();
    assert_eq!((g.text.as_str(), g.x_px, g.y_px), ("o", f32::from(CW), f32::from(CH)));
    assert_eq!(out.quads.len(), 24, "one background quad per cell");
    assert_eq!(out.glyphs.len(), 10, "blanks carry no glyph");

    let mut v = ClientPaneView::of(&PaneFrame::new(grid(&["hello", "world"])));
    let mut next = grid(&["hello", "there"]);
    next.generation = 2;
    let DiffOutcome::Delta(d) = v.advance(&PaneFrame::new(next)) else { panic!("expected a delta") };
    assert_eq!(d.rows.len(), 1, "only the changed row travels");
    screen.apply(wire(&HostMsg::Delta { pane: SCREEN_PANE, base_gen: 1, generation: 2, seq: 2, body: d.to_body() }).0).unwrap();
    prepare_frame(&mut screen, &surfaces, CW, CH, 12, GuiDefaults::default(), &mut out);
    assert_eq!(glyph_at(&out, 0, 1).unwrap().text, "t");
    assert_eq!(glyph_at(&out, 0, 0).unwrap().text, "h");
}

#[test]
fn styles_map_like_the_in_process_gui() {
    use crate::vt::snapshot::CellColor;
    let mut g = grid(&["ab", "cd"]);
    let red = CellColor::Rgb(200, 10, 10);
    let green = CellColor::Rgb(10, 200, 10);
    g.grid_rows[0].cells[0].fg = red;
    g.grid_rows[0].cells[0].bg = green;
    g.grid_rows[0].cells[0].bold = true;
    g.grid_rows[0].cells[1].inverse = true;
    g.grid_rows[0].cells[1].fg = red;
    g.grid_rows[1].cells[0].underline = crate::vt::snapshot::UnderlineKind::Single;
    let mut screen = Screen::default();
    screen.apply(wire(&snap_msg(&g, 1, 1)).0).unwrap();
    let mut out = GuiFrameSurface::default();
    let defaults = GuiDefaults { fg: [1, 2, 3, 255], bg: [4, 5, 6, 255] };
    prepare_frame(&mut screen, &GuiSurfaces::default(), CW, CH, 12, defaults, &mut out);
    let a = glyph_at(&out, 0, 0).unwrap();
    assert_eq!((a.fg_rgba, a.bold), ([200, 10, 10, 255], true));
    assert_eq!(bg_at(&out, 0, 0), [10, 200, 10, 255]);
    let b = glyph_at(&out, 1, 0).unwrap();
    assert_eq!(b.fg_rgba, [4, 5, 6, 255], "reverse: default bg becomes the fg");
    assert_eq!(bg_at(&out, 1, 0), [200, 10, 10, 255], "reverse: fg becomes the bg");
    assert_eq!(bg_at(&out, 5, 1), [4, 5, 6, 255], "Reset uses the client palette");
    assert!(glyph_at(&out, 0, 1).unwrap().underlined);
    assert!(out.quads.iter().any(|q| q.height_px == 1.0 && q.y_px == f32::from(2 * CH) - 2.0), "underline quad");
}

#[test]
fn a_wide_glyph_tail_keeps_its_background() {
    let mut g = grid(&["a"]);
    let row = &mut g.grid_rows[0];
    row.cells[1].grapheme = "字".into();
    row.cells[1].width = 2;
    row.cells[1].bg = crate::vt::snapshot::CellColor::Rgb(9, 9, 90);
    row.cells[2].grapheme = String::new();
    row.cells[2].width = 0;
    let mut screen = Screen::default();
    screen.apply(wire(&snap_msg(&g, 1, 1)).0).unwrap();
    let mut out = GuiFrameSurface::default();
    prepare_frame(&mut screen, &GuiSurfaces::default(), CW, CH, 12, GuiDefaults::default(), &mut out);
    assert_eq!(glyph_at(&out, 1, 0).unwrap().text, "字");
    assert!(glyph_at(&out, 2, 0).is_none());
    assert_eq!(bg_at(&out, 2, 0), [9, 9, 90, 255]);
}

fn item(id: u32, rev: u64, at: (u16, u16, u16, u16), px: (u16, u16), with_pixels: bool) -> SurfaceItem {
    let rgba: Vec<u8> = (0..u32::from(px.0) * u32::from(px.1)).flat_map(|_| [250, 0, 250, 255]).collect();
    SurfaceItem {
        id,
        rev,
        col: at.0,
        row: at.1,
        cols: at.2,
        rows: at.3,
        px_w: px.0,
        px_h: px.1,
        data_b64: with_pixels.then(|| crate::ui::pixel_canvas::base64_encode(&rgba)),
    }
}

#[test]
fn surfaces_become_textures_over_the_cells() {
    let mut screen = Screen::default();
    screen.apply(snap_msg(&grid(&["x", "", "", ""]), 1, 1)).unwrap();
    let mut s = GuiSurfaces::default();
    let msg = HostMsg::Surfaces { screen_cols: 12, screen_rows: 4, items: vec![item(7, 1, (2, 1, 4, 2), (8, 8), true)] };
    let (HostMsg::Surfaces { screen_cols, screen_rows, items }, _) = wire(&msg) else { panic!() };
    s.apply(screen_cols, screen_rows, &items).unwrap();
    let mut out = GuiFrameSurface::default();
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut out);
    assert_eq!(out.images.len(), 1);
    let t = &out.images[0];
    assert_eq!((t.x_px, t.y_px, t.width_px, t.height_px), (2 * u32::from(CW), u32::from(CH), 4 * u32::from(CW), 2 * u32::from(CH)));
    let (w, _, fb) = out.rasterize_rgba();
    let at = |x: u32, y: u32| fb[((y * w + x) * 4) as usize..][..3].to_vec();
    assert_eq!(at(3 * u32::from(CW), u32::from(CH) + 3), [250, 0, 250], "texture pixels drawn");
    assert_ne!(at(0, 3 * u32::from(CH) + 1), [250, 0, 250], "outside the rect stays cells");

    // A move is metadata only: the cached pixels follow.
    s.apply(12, 4, &[item(7, 1, (0, 0, 2, 2), (8, 8), false)]).unwrap();
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut out);
    assert_eq!((out.images[0].x_px, out.images[0].y_px), (0, 0));
    // A new rev whose pixels never arrived is not drawn (the cells show the half-block picture).
    s.apply(12, 4, &[item(7, 2, (0, 0, 2, 2), (8, 8), false)]).unwrap();
    assert!(s.is_empty());
    // Malformed (off-screen) frames are refused whole; the previous placements stay.
    s.apply(12, 4, &[item(8, 1, (0, 0, 2, 2), (4, 4), true)]).unwrap();
    assert!(s.apply(12, 4, &[item(9, 1, (11, 3, 4, 4), (4, 4), true)]).is_err());
    assert_eq!(s.len(), 1);
    // Removal: an empty list clears everything (and the cache).
    s.apply(12, 4, &[]).unwrap();
    assert!(s.is_empty() && s.cache.is_empty());
}

fn rect(col: u16, row: u16, cols: u16, rows: u16) -> CellRect {
    CellRect { col, row, cols, rows }
}

/// Applies a `GuiLayer` the way the window will: through the wire, then `apply_layer`.
fn apply_layer(s: &mut GuiSurfaces, overlays: Vec<CellRect>, scroll: Vec<ScrollHint>) -> Result<(), String> {
    let (HostMsg::GuiLayer { screen_cols, screen_rows, overlays, scroll }, _) = wire(&HostMsg::GuiLayer { screen_cols: 12, screen_rows: 4, overlays, scroll }) else { panic!() };
    s.apply_layer(screen_cols, screen_rows, &overlays, &scroll)
}

#[test]
fn overlay_rects_hide_pane_pixels_per_cell_but_never_top_layer_textures() {
    use crate::attach::gui_layer::GUI_TOP_ID_BASE;
    let mut screen = Screen::default();
    screen.apply(snap_msg(&grid(&["", "", "", ""]), 1, 1)).unwrap();
    let mut s = GuiSurfaces::default();
    let top = GUI_TOP_ID_BASE + 1;
    s.apply(12, 4, &[item(7, 1, (0, 0, 4, 2), (8, 4), true), item(top, 1, (6, 0, 2, 2), (4, 4), true), item(9, 1, (8, 2, 2, 2), (4, 4), true)]).unwrap();
    // An overlay over the right half of surface 7, all of the top texture and all of surface 9.
    apply_layer(&mut s, vec![rect(2, 0, 10, 4)], vec![]).unwrap();
    let mut out = GuiFrameSurface::default();
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut out);
    let ids: Vec<u32> = out.images.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![7, top], "a surface wholly under overlays is not drawn at all");
    let t7 = &out.images[0];
    let alpha = |x: usize, y: usize| t7.rgba_bytes[(y * 8 + x) * 4 + 3];
    assert_eq!((alpha(0, 0), alpha(3, 3)), (255, 255), "left half (cols 0-1) stays");
    assert_eq!((alpha(4, 0), alpha(7, 3)), (0, 0), "right half (cols 2-3) is under the overlay");
    assert!(out.images[1].rgba_bytes.as_chunks::<4>().0.iter().all(|c| c[3] == 255), "agents textures sit inside overlays");
    let (w, _, fb) = out.rasterize_rgba();
    let at = |x: u32, y: u32| fb[((y * w + x) * 4) as usize..][..3].to_vec();
    assert_eq!(at(1, 1), [250, 0, 250], "visible part painted");
    assert_ne!(at(3 * u32::from(CW), 1), [250, 0, 250], "clipped part shows the cells");
    // Removing the overlay shows everything again; a malformed layer is refused whole.
    apply_layer(&mut s, vec![], vec![]).unwrap();
    assert!(apply_layer(&mut s, vec![rect(11, 0, 2, 1)], vec![]).is_err());
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut out);
    assert_eq!(out.images.len(), 3);
    assert!(out.images[0].rgba_bytes.as_chunks::<4>().0.iter().all(|c| c[3] == 255));
}

#[test]
fn smooth_scroll_hints_offset_pane_rows_by_a_fraction_of_the_cell() {
    let mut screen = Screen::default();
    screen.apply(snap_msg(&grid(&["abc", "def", "ghi", "jkl"]), 1, 1)).unwrap();
    let mut s = GuiSurfaces::default();
    apply_layer(&mut s, vec![rect(1, 2, 1, 1)], vec![ScrollHint { rect: rect(0, 1, 12, 2), phase_milli: 500 }]).unwrap();
    let mut out = GuiFrameSurface::default();
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut out);
    let y = |col, row| glyph_at(&out, col, row).unwrap().y_px;
    let half = f32::from(CH) / 2.0;
    assert_eq!(y(0, 0), 0.0, "row 0 is outside the hint");
    assert_eq!(y(0, 1), f32::from(CH) + half, "half a cell lower");
    assert_eq!(y(0, 2), 2.0 * f32::from(CH) + half);
    assert_eq!(y(1, 2), 2.0 * f32::from(CH), "a cell under an overlay stays put");
    assert_eq!(y(0, 3), 3.0 * f32::from(CH), "row 3 is outside the hint");
    let shifted = out.quads.iter().filter(|q| q.y_px == f32::from(CH) + half && q.height_px > 1.0).count();
    assert_eq!(shifted, 12, "every background quad of row 1 moves with its glyphs");
    // Phases beyond one cell are refused (the window keeps the old layer).
    assert!(apply_layer(&mut s, vec![], vec![ScrollHint { rect: rect(0, 0, 1, 1), phase_milli: 1001 }]).is_err());
}

/// 11d end to end without a window: a canvas scene on the host is rendered at the client's cell
/// px by the host GUI pixel pass, carried as `Surfaces` through the real sync and wire, and painted
/// by the thin client exactly as the in-process GUI renderer paints it.
#[test]
fn host_rendered_canvas_scene_paints_like_the_in_process_gui() {
    use crate::attach::gui_layer::GUI_SCENE_ID_BASE;
    use crate::attach::sideband::{SurfaceSync, SurfaceTracker};
    let (cols, rows) = (60, 20);
    let mut wm = WindowManager::new_headless(rows, cols);
    wm.active_pane_mut().execute_canvas_command("circle 12 12 6 fill").unwrap();
    let (_, snap) = host_snapshot(&mut wm, cols, rows, 1);
    let area = Rect::new(0, 0, cols, rows);
    let cands = wm.host_view().gui_scene_candidates(area, CW, CH);
    assert_eq!(cands.len(), 1, "one pane with a scene");
    assert_eq!(cands[0].id, GUI_SCENE_ID_BASE | wm.active_pane_id() as u32);
    let (ccol, crow) = (cands[0].col, cands[0].row);
    let set = SurfaceTracker::default().build(cols, rows, cands, Instant::now());
    let msg = SurfaceSync::new().next(Some(&set), Instant::now()).unwrap();
    let (HostMsg::Surfaces { screen_cols, screen_rows, items }, _) = wire(&msg) else { panic!() };
    assert_eq!((items[0].px_w, items[0].px_h), (items[0].cols * CW, items[0].rows * CH), "rendered at the client's cell px");
    let mut s = GuiSurfaces::default();
    s.apply(screen_cols, screen_rows, &items).unwrap();
    let mut screen = Screen::default();
    screen.apply(wire(&snap).0).unwrap();
    let mut thin = GuiFrameSurface::default();
    prepare_frame(&mut screen, &s, CW, CH, 12, GuiDefaults::default(), &mut thin);
    // Placed over the pane canvas; the circle's centre (sub-cell 12,12 = cell 6,3 of the canvas)
    // is the scene's yellow.
    let t = &thin.images[0];
    assert_eq!((t.x_px, t.y_px), (u32::from(ccol) * u32::from(CW), u32::from(crow) * u32::from(CH)));
    let (cx, cy) = (6 * u32::from(CW), 3 * u32::from(CH));
    let o = ((cy * u32::from(t.pixel_width) + cx) * 4) as usize;
    assert_eq!(t.rgba_bytes[o..o + 3].to_vec(), [255, 255, 85]);
    // Parity: the same pixels as the in-process GUI's scene texture.
    wm.set_gui_surface(true);
    let mut inproc = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(CW, CH).render_workspace_with_cell_size(&wm, area, CW, CH, &mut inproc);
    let theirs = inproc.images.iter().find(|t| t.id == 900_000 + wm.active_pane_id() as u32).expect("in-process scene texture");
    let ours = &thin.images[0];
    assert_eq!((ours.x_px, ours.y_px, ours.width_px, ours.height_px), (theirs.x_px, theirs.y_px, theirs.width_px, theirs.height_px));
    assert_eq!(ours.rgba_bytes, theirs.rgba_bytes, "identical scene pixels");
}

/// 11d: the agents graph texture is rendered on the host at the client's cell px, its cells are
/// cleared in the GUI composed frame (labels kept), and it paints like the in-process texture.
#[test]
fn host_rendered_agents_graph_matches_the_in_process_texture() {
    use crate::attach::gui_layer::{is_top_layer, GUI_TOP_ID_BASE};
    use crate::attach::sideband::{SurfaceSync, SurfaceTracker};
    use crate::wm::host_compose::ComposeSurface;
    let (cols, rows) = (120, 40);
    let area = Rect::new(0, 0, cols, rows);
    let mut wm = WindowManager::new_headless(rows, cols);
    wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
    wm.set_tui_cell_grid_mode(true);
    wm.resize_all(area).unwrap();
    wm.broadcast_command("echo hi").unwrap();
    wm.open_agents_window(None);
    let graph = wm.agents_pane_rects(wm.shell_layout(area).workspace).expect("window open").graph;
    let mut f = wm.host_view().compose_for(cols, rows, ComposeSurface::Gui);
    let braille = |cells: &[ratatui::buffer::Cell]| (graph.y..graph.bottom()).flat_map(|y| (graph.x..graph.right()).map(move |x| (x, y))).filter(|&(x, y)| cells[usize::from(y) * usize::from(cols) + usize::from(x)].symbol().chars().next().is_some_and(|c| ('\u{2800}'..='\u{28FF}').contains(&c))).count();
    assert!(braille(&f.cells) > 0, "the composed cells carry the braille fallback");
    let cands = wm.host_view().gui_agents_candidates(area, 8, 16, &mut f.cells);
    assert_eq!(braille(&f.cells), 0, "cells under the texture are cleared for the GUI variant");
    let g = cands.iter().find(|c| c.id == GUI_TOP_ID_BASE).expect("graph candidate");
    assert!(is_top_layer(g.id));
    assert_eq!((g.col, g.row, g.cols, g.rows), (graph.x, graph.y, graph.width, graph.height));
    let set = SurfaceTracker::default().build(cols, rows, cands, Instant::now());
    let (HostMsg::Surfaces { screen_cols, screen_rows, items }, _) = wire(&SurfaceSync::new().next(Some(&set), Instant::now()).unwrap()) else { panic!() };
    let mut s = GuiSurfaces::default();
    s.apply(screen_cols, screen_rows, &items).unwrap();
    // Even under an overlay rect covering it (it is drawn inside one), it stays whole.
    s.apply_layer(cols, rows, &[CellRect::from(graph)], &[]).unwrap();
    let mut ours = Vec::new();
    s.push_textures(8, 16, &mut ours);
    let ours = ours.iter().find(|t| t.id == GUI_TOP_ID_BASE).unwrap();
    wm.set_gui_surface(true);
    let mut inproc = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(8, 16).render_workspace_with_cell_size(&wm, area, 8, 16, &mut inproc);
    let theirs = inproc.images.iter().find(|t| t.id == crate::ui::agents_gui::GRAPH_TEXTURE_ID).expect("in-process graph texture");
    assert_eq!((ours.x_px, ours.y_px, ours.width_px, ours.height_px), (theirs.x_px, theirs.y_px, theirs.width_px, theirs.height_px));
    assert_eq!(ours.rgba_bytes, theirs.rgba_bytes, "identical graph pixels");
}

/// TR1 / AV0: the tray strip and GROUPS textures reach the thin client through the same top-layer
/// path as the agents graph and are pixel-identical to the in-process ones.
#[test]
fn host_rendered_tray_and_groups_textures_match_the_in_process_ones() {
    use crate::attach::gui_layer::GUI_TOP_ID_BASE;
    use crate::attach::sideband::{SurfaceSync, SurfaceTracker};
    use crate::wm::host_compose::ComposeSurface;
    use crate::ui::group_view_gui::GROUP_VIEW_TEXTURE_ID;
    use crate::ui::tray_gui::TRAY_TEXTURE_ID;
    use crate::ui::agents_gui::GRAPH_TEXTURE_ID;
    let (cols, rows) = (120, 40);
    let area = Rect::new(0, 0, cols, rows);
    let mut wm = WindowManager::new_headless(rows, cols);
    wm.config_mut().tray.enabled = Some(true);
    wm.config_mut().layout_autosave = false;
    wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
    wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
    wm.set_tui_cell_grid_mode(true);
    wm.resize_all(area).unwrap();
    wm.report_agent_state(1, Some(crate::wm::agent_state::AgentState::Working));
    wm.report_agent_state(2, Some(crate::wm::agent_state::AgentState::Blocked));
    wm.update_agent_states(Instant::now());
    wm.apply(crate::action::Action::Tray(crate::wm::tray::TrayOp::Minimize { target: Some(crate::wm::tray::TrayTarget::Window(3)) })).unwrap();
    wm.apply(crate::action::Action::GroupView(crate::wm::group_view::op::GroupViewOp::Open)).unwrap();
    let mut f = wm.host_view().compose_for(cols, rows, ComposeSurface::Gui);
    let cands = wm.host_view().gui_agents_candidates(area, 8, 16, &mut f.cells);
    let set = SurfaceTracker::default().build(cols, rows, cands, Instant::now());
    let (HostMsg::Surfaces { screen_cols, screen_rows, items }, _) = wire(&SurfaceSync::new().next(Some(&set), Instant::now()).unwrap()) else { panic!() };
    let mut s = GuiSurfaces::default();
    s.apply(screen_cols, screen_rows, &items).unwrap();
    let mut ours = Vec::new();
    s.push_textures(8, 16, &mut ours);
    wm.set_gui_surface(true);
    let mut inproc = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(8, 16).render_workspace_with_cell_size(&wm, area, 8, 16, &mut inproc);
    for id in [TRAY_TEXTURE_ID, GROUP_VIEW_TEXTURE_ID] {
        let theirs = inproc.images.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("in-process texture {id}"));
        let mine = ours.iter().find(|t| t.id == GUI_TOP_ID_BASE + (id - GRAPH_TEXTURE_ID)).unwrap_or_else(|| panic!("thin texture {id}"));
        assert_eq!((mine.x_px, mine.y_px, mine.width_px, mine.height_px), (theirs.x_px, theirs.y_px, theirs.width_px, theirs.height_px), "id {id}");
        assert_eq!(mine.rgba_bytes, theirs.rgba_bytes, "identical pixels for id {id}");
    }
}

/// A headless workspace with coloured output in two panes (what a `ls --color` + prompt looks like).
fn busy_wm(rows: u16, cols: u16) -> WindowManager {
    let mut wm = WindowManager::new_headless(rows, cols);
    let first = wm.active_pane_id();
    wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
    for pane in 0..2 {
        let mut text = String::new();
        for i in 0..usize::from(rows) {
            text.push_str(&format!("\x1b[1;3{}mdir{i:03}\x1b[0m  file-{pane}-{i}.rs  \x1b[38;2;200;120;40mREADME.md\x1b[0m  \x1b[7m rev \x1b[0m 字符\r\n", i % 7 + 1));
        }
        text.push_str("$ ");
        wm.active_pane_mut().ingest_pty_events(vec![crate::pty::PtyEvent::Output(text.into_bytes())]);
        if pane == 0 {
            wm.focus_and_raise(first);
        }
    }
    wm
}

fn host_snapshot(wm: &mut WindowManager, cols: u16, rows: u16, generation: u64) -> (PaneFrame, HostMsg) {
    let f = wm.compose_frame(cols, rows).unwrap();
    let frame = PaneFrame::with_title(cells_to_snapshot(f.cols, f.rows, &f.cells, generation), &f.title);
    let mut body = frame.to_wire_grid().to_body();
    body.insert("title".into(), f.title.clone().into());
    (frame, HostMsg::Snapshot { pane: SCREEN_PANE, seq: generation, generation, body })
}

#[test]
fn composed_cells_match_the_in_process_gui_cell_layer() {
    let (cols, rows) = (100, 30);
    let mut wm = busy_wm(rows, cols);
    let (_, msg) = host_snapshot(&mut wm, cols, rows, 1);
    let mut screen = Screen::default();
    screen.apply(wire(&msg).0).unwrap();
    let mut thin = GuiFrameSurface::default();
    prepare_frame(&mut screen, &GuiSurfaces::default(), CW, CH, 12, GuiDefaults::from_config(wm.config()), &mut thin);
    // In-process GUI on the same (already sized) workspace.
    wm.set_gui_surface(true);
    let mut inproc = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(CW, CH).render_workspace_with_cell_size(&wm, Rect::new(0, 0, cols, rows), CW, CH, &mut inproc);
    let key = |g: &GuiGlyphRun| (g.row, g.col, g.text.clone());
    let a: std::collections::BTreeSet<_> = thin.glyphs.iter().map(key).collect();
    let b: std::collections::BTreeSet<_> = inproc.glyphs.iter().map(key).collect();
    let same = a.intersection(&b).count();
    let total = a.union(&b).count();
    eprintln!("thin vs in-process glyphs: {same}/{total} identical ({} thin, {} in-process)", a.len(), b.len());
    // The surface badge and cell-grid-mode chrome differ by a handful of cells; the pane text and
    // chrome are the same renderer's output.
    assert!(same * 100 >= total * 95, "thin vs in-process glyphs: {same}/{total} identical");
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn time<T>(n: usize, mut f: impl FnMut() -> T) -> Duration {
    median((0..n).map(|_| { let t = Instant::now(); std::hint::black_box(f()); t.elapsed() }).collect())
}

/// Spike measurements (printed, not asserted). Run in release for meaningful numbers.
#[test]
#[ignore = "spike measurement; run explicitly with --ignored --nocapture"]
fn gui_thin_spike_measure() {
    eprintln!("| size | snapshot B | 1-row delta B | full-change delta B | host compose+encode | client decode+apply | paint prep | sw raster | in-process GUI render | quads/glyphs |");
    eprintln!("|---|---|---|---|---|---|---|---|---|---|");
    for (cols, rows) in [(80u16, 24u16), (200, 60), (500, 200)] {
        let mut wm = busy_wm(rows, cols);
        let (f1, snap) = host_snapshot(&mut wm, cols, rows, 1);
        let snap_bytes = snap.encode().unwrap().len();
        // One typed character at the prompt.
        wm.active_pane_mut().ingest_pty_events(vec![crate::pty::PtyEvent::Output(b"l".to_vec())]);
        let (f2, _) = host_snapshot(&mut wm, cols, rows, 2);
        let mut v = ClientPaneView::of(&f1);
        let d1 = match v.advance(&f2) { DiffOutcome::Delta(d) => d, _ => Default::default() };
        let d1_msg = HostMsg::Delta { pane: SCREEN_PANE, base_gen: 1, generation: 2, seq: 2, body: d1.to_body() };
        let d1_bytes = d1_msg.encode().unwrap().len();
        // A full repaint (clear + new page, as a pager or editor does).
        let mut page = String::from("\x1b[2J\x1b[H");
        for i in 0..usize::from(rows) {
            page.push_str(&format!("\x1b[3{}mline {i} of a new page with different words {}\x1b[0m\r\n", i % 7 + 1, i * 31));
        }
        wm.active_pane_mut().ingest_pty_events(vec![crate::pty::PtyEvent::Output(page.into_bytes())]);
        let (f3, _) = host_snapshot(&mut wm, cols, rows, 3);
        let d3 = match v.advance(&f3) { DiffOutcome::Delta(d) => d, _ => Default::default() };
        let d3_msg = HostMsg::Delta { pane: SCREEN_PANE, base_gen: 2, generation: 3, seq: 3, body: d3.to_body() };
        let d3_bytes = d3_msg.encode().unwrap().len();

        let n = if cols >= 500 { 7 } else { 21 };
        let host = time(n, || {
            let (_, m) = host_snapshot(&mut wm, cols, rows, 4);
            m.encode().unwrap()
        });
        let snap_wire = snap.encode().unwrap();
        let decode = time(n, || {
            let (f, _) = decode_one(&snap_wire, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
            let mut s = Screen::default();
            s.apply(HostMsg::decode(&f).unwrap()).unwrap();
            s
        });
        let mut screen = Screen::default();
        screen.apply(snap.clone()).unwrap();
        let defaults = GuiDefaults::from_config(wm.config());
        let surfaces = GuiSurfaces::default();
        let mut out = GuiFrameSurface::default();
        let prep = time(n, || prepare_frame(&mut screen, &surfaces, CW, CH, 12, defaults, &mut out));
        let raster = time(n.min(7), || out.rasterize_rgba());
        wm.set_gui_surface(true);
        let mut inproc = GuiFrameSurface::default();
        let mut r = GuiWorkspaceRenderer::new(CW, CH);
        let vp = Rect::new(0, 0, cols, rows);
        let inproc_t = time(n, || r.render_workspace_with_cell_size(&wm, vp, CW, CH, &mut inproc));
        wm.set_gui_surface(false);
        eprintln!(
            "| {cols}x{rows} | {snap_bytes} | {d1_bytes} | {d3_bytes} | {host:.2?} | {decode:.2?} | {prep:.2?} | {raster:.2?} | {inproc_t:.2?} | {}/{} |",
            out.quads.len(),
            out.glyphs.len()
        );
    }
    // A 512x512 image surface (the VT decoder cap) as RGBA on the wire.
    let big = item(1, 1, (0, 0, 40, 20), (512, 512), true);
    let m = HostMsg::Surfaces { screen_cols: 80, screen_rows: 24, items: vec![big] };
    let bytes = m.encode().unwrap();
    let mut s = GuiSurfaces::default();
    let apply = time(7, || {
        let (f, _) = decode_one(&bytes, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
        let HostMsg::Surfaces { screen_cols, screen_rows, items } = HostMsg::decode(&f).unwrap() else { panic!() };
        s.apply(screen_cols, screen_rows, &items).unwrap();
    });
    eprintln!("512x512 surface: {} bytes on the wire, decode+apply {apply:.2?}", bytes.len());
}
