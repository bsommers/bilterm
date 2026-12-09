//! Pane scrollbar: pure geometry, config key, headless render and mouse click/drag.

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use super::*;
use crate::input::handle_wm_mouse_event;
use crate::pane::CompositePane;
use crate::ui::glyphs::GlyphPack;
use crate::wm::WindowManager;

const W: u16 = 80;
const H: u16 = 24;

#[test]
fn thumb_sits_at_bottom_when_live_and_top_when_fully_scrolled_back() {
    // 20 track cells, 20 visible rows, 180 history rows: thumb = 20 * 20 / 200 = 2 cells.
    let live = thumb_geometry(20, 20, 180, 0).unwrap();
    assert_eq!(live, ScrollbarThumb { start: 18, len: 2 });
    let top = thumb_geometry(20, 20, 180, 180).unwrap();
    assert_eq!(top, ScrollbarThumb { start: 0, len: 2 });
    let mid = thumb_geometry(20, 20, 180, 90).unwrap();
    assert_eq!(mid.start, 9);
    // An offset beyond the history clamps to the top.
    assert_eq!(thumb_geometry(20, 20, 180, 10_000).unwrap().start, 0);
}

#[test]
fn thumb_size_is_visible_over_total_and_never_below_one_cell() {
    // Equal history and screen: half the track.
    assert_eq!(thumb_geometry(10, 10, 10, 0).unwrap(), ScrollbarThumb { start: 5, len: 5 });
    // Huge history: one cell, still inside the track.
    let t = thumb_geometry(10, 24, 1_000_000, 0).unwrap();
    assert_eq!(t, ScrollbarThumb { start: 9, len: 1 });
    // Nothing to scroll or no room.
    assert_eq!(thumb_geometry(10, 24, 0, 0), None);
    assert_eq!(thumb_geometry(0, 24, 100, 0), None);
}

#[test]
fn offset_for_thumb_start_inverts_thumb_geometry() {
    let (track, visible, used) = (20u16, 20usize, 180usize);
    for start in 0..=18 {
        let off = offset_for_thumb_start(track, visible, used, start);
        assert_eq!(thumb_geometry(track, visible, used, off).unwrap().start, start as u16, "start {start}");
    }
    assert_eq!(offset_for_thumb_start(track, visible, used, -5), used);
    assert_eq!(offset_for_thumb_start(track, visible, used, 99), 0);
    assert_eq!(offset_for_thumb_start(track, visible, 0, 3), 0);
}

#[test]
fn visibility_follows_mode_history_and_alternate_screen() {
    assert!(is_shown(ScrollbarMode::Auto, 5, false));
    assert!(!is_shown(ScrollbarMode::Auto, 0, false));
    assert!(!is_shown(ScrollbarMode::Auto, 5, true));
    assert!(is_shown(ScrollbarMode::On, 0, true));
    assert!(!is_shown(ScrollbarMode::Off, 500, false));
}

#[test]
fn set_scrollbar_accepts_auto_on_off_and_booleans() {
    let mut cfg = BiltermConfig::default();
    assert_eq!(cfg.scrollbar, ScrollbarMode::Auto);
    for (raw, want) in [("on", ScrollbarMode::On), ("off", ScrollbarMode::Off), ("auto", ScrollbarMode::Auto), ("true", ScrollbarMode::On), ("false", ScrollbarMode::Off)] {
        crate::config::dotted::set_key(&mut cfg, "scrollbar", raw).unwrap();
        assert_eq!(cfg.scrollbar, want, "{raw}");
    }
    assert!(crate::config::dotted::set_key(&mut cfg, "scrollbar", "sideways").is_err());
}

#[test]
fn set_scrollbar_lowers_to_an_action_through_apply() {
    let mut wm = WindowManager::new_headless(H, W);
    let _ = wm.apply(crate::action::Action::ConfigSet("scrollbar".into(), "off".into()));
    assert_eq!(wm.config().scrollbar, ScrollbarMode::Off);
}

#[test]
fn framed_track_avoids_resize_corners_and_unframed_uses_last_canvas_column() {
    let pane = CompositePane::new_headless(1, 22, 78);
    let outer = Rect::new(0, 1, 80, 24);
    let t = track_rect(&pane, outer, true).unwrap();
    assert_eq!(t.x, 79);
    assert_eq!(t.y, outer.y + 2, "top corner row belongs to resize");
    assert!(t.y + t.len <= outer.bottom() - 2, "bottom corner rows belong to resize");
    let canvas = pane.canvas_rect(outer);
    let u = track_rect(&pane, outer, false).unwrap();
    assert_eq!((u.x, u.y, u.len), (canvas.right() - 1, canvas.y, canvas.height));
}

/// Headless WM whose only pane has `lines` lines of history beyond the screen.
fn wm_with_history(lines: usize) -> WindowManager {
    let mut wm = WindowManager::new_headless(H, W);
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let mut out = Vec::new();
    for i in 0..lines {
        out.extend_from_slice(format!("line {i}\r\n").as_bytes());
    }
    wm.active_pane_mut().process_pty_output(&out);
    wm.sync_scrollbar_rows();
    wm
}

fn track_of(wm: &WindowManager) -> ScrollbarTrack {
    let ws = wm.shell_layout(Rect::new(0, 0, W, H)).workspace;
    let (id, outer) = wm.compute_workspace_rects(ws)[0];
    track_rect(wm.pane(id).unwrap(), outer, wm.is_framed()).expect("track")
}

fn column(wm: &WindowManager, track: ScrollbarTrack) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(W, H)).unwrap();
    term.draw(|f| f.render_widget(crate::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    let buf = term.backend().buffer();
    (track.y..track.y + track.len).map(|y| buf[(track.x, y)].symbol().to_string()).collect()
}

fn offset(wm: &WindowManager) -> usize {
    wm.active_pane().vt().scrollback_offset()
}

fn press(wm: &mut WindowManager, kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) {
    handle_wm_mouse_event(wm, MouseEvent { kind, column, row, modifiers }, Rect::new(0, 0, W, H)).unwrap();
}

#[test]
fn render_draws_thumb_at_bottom_and_respects_off_and_glyph_pack() {
    let mut wm = wm_with_history(300);
    let track = track_of(&wm);
    let col = column(&wm, track);
    let g = wm.config().glyph_set();
    assert_eq!(col.last().unwrap(), g.scroll_thumb, "live view: thumb at the bottom: {col:?}");
    assert_eq!(col[0], g.scroll_track);

    wm.config_mut().glyphs = GlyphPack::Ascii;
    let col = column(&wm, track);
    assert_eq!((col[0].as_str(), col.last().unwrap().as_str()), ("|", "#"));

    wm.config_mut().scrollbar = ScrollbarMode::Off;
    assert!(column(&wm, track).iter().all(|s| s != "#" && s != "|"));
}

#[test]
fn auto_hides_without_history_and_on_the_alternate_screen() {
    let wm = wm_with_history(0);
    let track = track_of(&wm);
    let g = wm.config().glyph_set();
    assert!(column(&wm, track).iter().all(|s| s != g.scroll_thumb && s != g.scroll_track));

    let mut wm = wm_with_history(300);
    wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
    wm.sync_scrollbar_rows();
    assert!(column(&wm, track).iter().all(|s| s != g.scroll_thumb && s != g.scroll_track));
}

#[test]
fn click_on_track_pages_and_drag_on_thumb_scrolls_proportionally() {
    let mut wm = wm_with_history(300);
    let track = track_of(&wm);
    let visible = usize::from(wm.active_pane().vt().size().0);
    let used = wm.active_pane().scroll_state().scrollbar_rows;
    assert!(used > 0);

    // Above the thumb: page up by one screen.
    press(&mut wm, MouseEventKind::Down(MouseButton::Left), track.x, track.y, KeyModifiers::NONE);
    press(&mut wm, MouseEventKind::Up(MouseButton::Left), track.x, track.y, KeyModifiers::NONE);
    assert_eq!(offset(&wm), visible);
    // Below the thumb: page back down.
    press(&mut wm, MouseEventKind::Down(MouseButton::Left), track.x, track.y + track.len - 1, KeyModifiers::NONE);
    assert_eq!(offset(&wm), 0);

    // Grab the thumb (bottom cell, live view) and drag it to the top of the track.
    let thumb = thumb_geometry(track.len, visible, used, 0).unwrap();
    let grab_row = track.y + thumb.start;
    press(&mut wm, MouseEventKind::Down(MouseButton::Left), track.x, grab_row, KeyModifiers::NONE);
    assert_eq!(offset(&wm), 0, "pressing the thumb does not scroll");
    press(&mut wm, MouseEventKind::Drag(MouseButton::Left), track.x, track.y, KeyModifiers::NONE);
    assert_eq!(offset(&wm), used, "thumb at the top shows the oldest history");
    // Halfway, even with the pointer off the column.
    let mid = track.y + (track.len - thumb.len) / 2;
    press(&mut wm, MouseEventKind::Drag(MouseButton::Left), 10, mid, KeyModifiers::NONE);
    let want = offset_for_thumb_start(track.len, visible, used, i32::from(mid - track.y));
    assert_eq!(offset(&wm), want);
    press(&mut wm, MouseEventKind::Up(MouseButton::Left), 10, mid, KeyModifiers::NONE);
    assert!(wm.wm_mouse_drag().is_none());
    // After release, motion no longer scrolls.
    press(&mut wm, MouseEventKind::Drag(MouseButton::Left), track.x, track.y + track.len - 1, KeyModifiers::NONE);
    assert_eq!(offset(&wm), want);
}

#[test]
fn modified_press_is_not_claimed_by_the_scrollbar() {
    let mut wm = wm_with_history(300);
    let track = track_of(&wm);
    press(&mut wm, MouseEventKind::Down(MouseButton::Left), track.x, track.y, KeyModifiers::ALT);
    assert_eq!(offset(&wm), 0);
    assert!(!matches!(wm.wm_mouse_drag(), Some(crate::wm::WmMouseDrag::Scrollbar { .. })));
}
