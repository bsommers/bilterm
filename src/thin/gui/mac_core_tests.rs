//! Headless tests for the macOS thin window's platform-neutral half (run on every OS).

use super::*;
use crate::config::BiltermConfig;
use crate::ui::gui_macos_keys::{translate_macos_key_event, OptionPolicy};

fn key(code: KeyCode, mods: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, mods))
}

fn route(key_code: u16, flags: u64, chars: &str) -> Option<KeyRoute> {
    translate_macos_key_event(key_code, flags, chars, chars, &OptionPolicy::always_meta()).map(route_key)
}

fn geo(view: (f64, f64), scale: f64) -> MacGeometry {
    let cfg = BiltermConfig::default();
    MacGeometry::new(GuiFontPrefs::from_config(&cfg), 100, scale, view)
}

#[test]
fn cmd_zoom_chords_stay_local_and_ctrl_chords_go_to_the_host() {
    assert_eq!(route(0x18, NS_EVENT_MODIFIER_COMMAND, "="), Some(KeyRoute::Zoom(ZoomStep::In)));
    assert_eq!(route(0x18, NS_EVENT_MODIFIER_COMMAND | NS_EVENT_MODIFIER_SHIFT, "+"), Some(KeyRoute::Zoom(ZoomStep::In)));
    assert_eq!(route(0x1B, NS_EVENT_MODIFIER_COMMAND, "-"), Some(KeyRoute::Zoom(ZoomStep::Out)));
    assert_eq!(route(0x1D, NS_EVENT_MODIFIER_COMMAND, "0"), Some(KeyRoute::Zoom(ZoomStep::Reset)));
    // Ctrl+= is the host's on macOS (the X11 window's zoom chord is not a macOS one).
    assert_eq!(route(0x18, NS_EVENT_MODIFIER_CONTROL, "="), Some(KeyRoute::Send(key(KeyCode::Char('='), KeyModifiers::CONTROL))));
}

#[test]
fn cmd_shortcuts_route_to_close_paste_or_the_host() {
    assert_eq!(route(0x0C, NS_EVENT_MODIFIER_COMMAND, "q"), Some(KeyRoute::Close));
    assert_eq!(route(0x09, NS_EVENT_MODIFIER_COMMAND, "v"), Some(KeyRoute::Paste));
    for (code, c) in [(0x08, 'c'), (0x07, 'x'), (0x00, 'a'), (0x25, 'l')] {
        assert_eq!(route(code, NS_EVENT_MODIFIER_COMMAND, &c.to_string()), Some(KeyRoute::Send(key(KeyCode::Char(c), KeyModifiers::SUPER))), "Cmd+{c}");
    }
    assert_eq!(route(0x00, 0, "a"), Some(KeyRoute::Send(key(KeyCode::Char('a'), KeyModifiers::NONE))));
}

#[test]
fn paste_sends_pasteboard_text_or_the_chord() {
    assert_eq!(paste_event(Some("hi".into())), Event::Paste("hi".into()));
    assert_eq!(paste_event(Some(String::new())), key(KeyCode::Char('v'), KeyModifiers::SUPER));
    assert_eq!(paste_event(None), key(KeyCode::Char('v'), KeyModifiers::SUPER));
}

#[test]
fn wheel_zooms_with_cmd_or_ctrl_and_scrolls_otherwise() {
    assert_eq!(wheel_zoom(NS_EVENT_MODIFIER_COMMAND, 1.5), Some(ZoomStep::In));
    assert_eq!(wheel_zoom(NS_EVENT_MODIFIER_CONTROL, -0.5), Some(ZoomStep::Out));
    assert_eq!(wheel_zoom(NS_EVENT_MODIFIER_COMMAND, 0.0), None);
    assert_eq!(wheel_zoom(0, 3.0), None);
    assert_eq!(wheel_kind(3.0), Some(MouseEventKind::ScrollUp));
    assert_eq!(wheel_kind(-3.0), Some(MouseEventKind::ScrollDown));
    assert_eq!(wheel_kind(0.001), None);
}

#[test]
fn mouse_types_and_modifiers_map_like_the_in_process_window() {
    assert_eq!(mouse_kind(ns_mouse::LEFT_DOWN), Some(MouseEventKind::Down(MouseButton::Left)));
    assert_eq!(mouse_kind(ns_mouse::LEFT_DRAGGED), Some(MouseEventKind::Drag(MouseButton::Left)));
    assert_eq!(mouse_kind(ns_mouse::OTHER_UP), Some(MouseEventKind::Up(MouseButton::Middle)));
    assert_eq!(mouse_kind(22), None, "scroll wheel is handled separately");
    assert_eq!(mouse_mods(NS_EVENT_MODIFIER_SHIFT | NS_EVENT_MODIFIER_OPTION), KeyModifiers::SHIFT | KeyModifiers::ALT);
    assert_eq!(mouse_mods(NS_EVENT_MODIFIER_COMMAND), KeyModifiers::empty(), "Cmd is not a mouse modifier on the wire");
}

#[test]
fn retina_scale_is_the_dpi_and_sizes_are_backing_pixels() {
    assert_eq!(scale_dpi(1.0), 72);
    assert_eq!(scale_dpi(2.0), 144);
    assert_eq!(scale_dpi(f64::NAN), 72);
    assert_eq!(scale_dpi(9.0), 288, "clamped to 4x");
    assert_eq!(backing_px(800.0, 600.0, 2.0), (1600, 1200));
    assert_eq!(backing_px(10.0, f64::NAN, 1.0), (160, 100), "floors and garbage");
}

#[test]
fn start_reports_cell_px_then_grid() {
    let mut g = geo((900.0, 360.0), 2.0);
    let ev = g.start(18, 36);
    assert!(matches!(ev[0], FromWindow::CellPx(18, 36)));
    assert!(matches!(ev[1], FromWindow::Resize { cols: 100, rows: 20, px_w: 1800, px_h: 720 }), "{ev:?}");
    assert!(g.set_cell(18, 36).is_empty(), "unchanged cell sends nothing");
}

#[test]
fn zoom_changes_the_rasterized_size_within_bounds() {
    let mut g = geo((900.0, 360.0), 1.0);
    let base = g.font_pt();
    assert!(g.apply_zoom(ZoomStep::In));
    assert!(g.font_pt() > base);
    assert!(g.apply_zoom(ZoomStep::Reset));
    assert_eq!(g.font_pt(), base);
    assert!(!g.apply_zoom(ZoomStep::Reset), "already at 100 %");
    for _ in 0..30 {
        g.apply_zoom(ZoomStep::Out);
    }
    assert_eq!(g.zoom.pct, ClientZoom::MIN);
}

#[test]
fn a_new_cell_size_resends_the_grid_only_when_it_moved() {
    let mut g = geo((900.0, 120.0), 1.0);
    g.start(9, 18);
    let ev = g.set_cell(10, 18);
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert!(matches!(ev[1], FromWindow::Resize { cols: 90, rows: 6, .. }));
    let ev = g.set_cell(10, 19);
    assert_eq!(ev.len(), 1, "rows stay 6 (120/19): only the cell px, {ev:?}");
}

#[test]
fn view_changes_resize_or_ask_for_a_font_remeasure() {
    let mut g = geo((900.0, 360.0), 1.0);
    g.start(9, 18);
    assert!(matches!(g.set_view(900.0, 360.0, 1.0), ViewChange::None));
    assert!(matches!(g.set_view(904.0, 360.0, 1.0), ViewChange::Resized(ref v) if v.is_empty()), "sub-cell growth");
    assert!(matches!(g.set_view(450.0, 360.0, 1.0), ViewChange::Resized(ref v) if v.len() == 1));
    assert_eq!(g.grid, (50, 20));
    assert!(matches!(g.set_view(450.0, 360.0, 2.0), ViewChange::Rescaled));
    assert_eq!(g.win_px(), (900, 720));
    assert_eq!(g.dpi(), 144);
}

#[test]
fn points_map_to_cells_with_the_y_axis_flipped() {
    let mut g = geo((90.0, 36.0), 2.0);
    g.start(18, 36); // cells of 9 x 18 points
    assert_eq!(g.point_to_cell(0.5, 35.5), Some((0, 0)), "top-left");
    assert_eq!(g.point_to_cell(89.0, 0.5), Some((9, 1)), "bottom-right");
    assert_eq!(g.point_to_cell(-1.0, 10.0), None);
    assert_eq!(g.point_to_cell(10.0, 36.0), None);
}

#[test]
fn composed_frame_paints_cells_at_the_window_cell_size_with_the_notice_on_top() {
    let mut snap = GridSnapshot::empty(3, 20);
    for (x, c) in "hello".chars().enumerate() {
        snap.grid_rows[0].cells[x].grapheme = c.to_string();
    }
    let mut g = geo((900.0, 360.0), 2.0);
    g.start(16, 32);
    let mut out = GuiFrameSurface::default();
    compose_frame(&snap, &g, GuiDefaults::default(), &GuiSurfaces::default(), None, &mut out);
    assert_eq!((out.cell_width_px, out.cell_height_px), (16, 32));
    assert_eq!(out.font_size_pt, g.font_pt());
    assert_eq!(out.viewport_cells, Rect::new(0, 0, 20, 3));
    let h = out.glyphs.iter().find(|r| (r.col, r.row) == (0, 0)).expect("glyph at 0,0");
    assert_eq!(h.text, "h");
    compose_frame(&snap, &g, GuiDefaults::default(), &GuiSurfaces::default(), Some("host restarting"), &mut out);
    assert!(out.glyphs.iter().any(|r| r.row == 2), "notice glyphs on the bottom row");
    assert!(out.glyphs.iter().any(|r| (r.col, r.row) == (0, 0)), "cells above the notice stay");
}

fn grid_of(ev: &[FromWindow]) -> Option<(u16, u16)> {
    match ev {
        [FromWindow::Resize { cols, rows, .. }] => Some((*cols, *rows)),
        _ => None,
    }
}

#[test]
fn resize_gate_sends_at_once_outside_a_drag_and_throttles_during_one() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut gate = ResizeGate::default();
    // Not live: every change goes out, nothing held.
    assert!(gate.admit(t0, false) && gate.admit(ms(1), false));
    assert!(!gate.is_holding() && !gate.poll(ms(2), false));
    // Live: the first change after a quiet gap goes out, the next within the gap is held.
    let mut gate = ResizeGate::default();
    assert!(gate.admit(t0, true));
    assert!(!gate.admit(ms(10), true) && gate.is_holding());
    assert!(!gate.admit(ms(30), true), "still inside the gap");
    assert!(!gate.poll(ms(49), true), "held until the gap passes");
    assert!(gate.poll(ms(50), true), "the held grid goes out once the gap has passed");
    assert!(!gate.is_holding() && !gate.poll(ms(200), true), "nothing left to send");
    // A held change goes out as soon as the drag ends, gap or not.
    assert!(!gate.admit(ms(60), true));
    assert!(gate.poll(ms(61), false));
    assert!(!gate.poll(ms(62), false));
    // A change admitted after the gap replaces the held one.
    assert!(!gate.admit(ms(70), true));
    assert!(gate.admit(ms(111), true) && !gate.is_holding());
}

#[test]
fn a_live_resize_drag_repaints_every_size_but_sends_the_last_grid_at_the_end() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut g = geo((800.0, 600.0), 2.0);
    g.start(16, 32);
    let mut gate = ResizeGate::default();
    let mut step = |g: &mut MacGeometry, w: f64, at: u64, live: bool| {
        let sized = match g.set_view(w, 600.0, 2.0) {
            ViewChange::Resized(ev) => ev,
            ViewChange::None => Vec::new(),
            ViewChange::Rescaled => panic!("same scale"),
        };
        gate_resize(g, &mut gate, sized, ms(at), live)
    };
    let first = step(&mut g, 700.0, 0, true);
    assert_eq!(grid_of(&first), Some(g.grid), "the first drag step goes out");
    for (i, w) in [690.0, 650.0, 620.0].into_iter().enumerate() {
        assert!(step(&mut g, w, 10 + i as u64 * 10, true).is_empty(), "held inside the gap");
        assert_eq!(g.win_px().0, (w * 2.0) as u32, "the view still follows the drag");
    }
    let held = g.grid;
    assert_ne!(grid_of(&first), Some(held));
    // Same size again (a session wake mid-drag) after the gap: the held grid goes out.
    assert_eq!(grid_of(&step(&mut g, 620.0, 60, true)), Some(held));
    assert!(step(&mut g, 600.0, 70, true).is_empty());
    // The drag ends: the last grid goes out once.
    assert_eq!(grid_of(&step(&mut g, 600.0, 71, false)), Some(g.grid));
    assert!(step(&mut g, 600.0, 72, false).is_empty());
}

#[test]
fn host_font_notice_sets_family_size_and_zoom_like_the_x11_window() {
    use crate::attach::gui_layer::FontNotice;
    let mut g = geo((900.0, 360.0), 2.0);
    let n = FontNotice { family: " Fira Code ".into(), size_pt: 16, scale_pct: 150 };
    assert!(g.apply_font_notice(&n));
    assert_eq!(g.font_prefs().family, "Fira Code");
    assert_eq!(g.zoom.pct, 150);
    assert_eq!(g.font_pt(), ClientZoom::from_pct(150).size_pt(16));
    assert!(!g.apply_font_notice(&n), "the same notice changes nothing");
    assert!(g.apply_font_notice(&FontNotice { family: String::new(), size_pt: 500, scale_pct: 100 }));
    assert_eq!(g.font_pt(), 72, "size clamps to the window_core range");
    assert!(g.font_prefs().family.is_empty());
}
