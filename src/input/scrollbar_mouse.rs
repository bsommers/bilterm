//! Mouse on a pane scrollbar (`crate::ui::pane_scrollbar`): a press on the track above or below
//! the thumb pages up or down, a press on the thumb starts a drag (`WmMouseDrag::Scrollbar`) that
//! scrolls proportionally until release. The wheel is unchanged (handled by the pane).
//!
//! A press with Alt, Ctrl or Shift is not claimed, so it still reaches the frame (window resize on
//! the right border) or the canvas. Nothing is claimed while there is no history to scroll.

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::pane::{CompositePane, PaneId};
use crate::ui::pane_scrollbar::{
    ScrollbarTrack, effective_used, is_shown, offset_for_thumb_start, thumb_geometry, track_rect,
};
use crate::ui::pane_scrollbar::ScrollbarMode;
use crate::wm::{Focus, WindowManager, WmMouseDrag};

/// Live track geometry for `pane` drawn in `outer`, `None` when the bar is hidden or idle.
fn live_track(pane: &mut CompositePane, outer: Rect, framed: bool, mode: ScrollbarMode) -> Option<(ScrollbarTrack, usize, usize)> {
    pane.refresh_scrollbar_rows();
    let used = effective_used(pane);
    if used == 0 || !is_shown(mode, used, pane.vt().is_alternate_screen()) {
        return None;
    }
    let track = track_rect(pane, outer, framed)?;
    Some((track, used, usize::from(pane.vt().size().0)))
}

/// Handles a left press on pane `hit`'s scrollbar. `outer` is the pane's outer rect.
pub(super) fn handle_scrollbar_press(wm: &mut WindowManager, hit: Focus, outer: Rect, mouse: MouseEvent) -> Option<AppAction> {
    if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        || mouse.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SHIFT)
    {
        return None;
    }
    let Focus::Pane(id) = hit else { return None };
    let (framed, mode) = (wm.is_framed(), wm.config().scrollbar);
    let pane = wm.pane_mut(id)?;
    let (track, used, visible) = live_track(pane, outer, framed, mode)?;
    if !track.contains(mouse.column, mouse.row) {
        return None;
    }
    let offset = pane.vt().scrollback_offset();
    let thumb = thumb_geometry(track.len, visible, used, offset)?;
    let rel = mouse.row - track.y;
    let page = visible.max(1);
    if rel < thumb.start {
        pane.scroll_to_offset(offset.saturating_add(page));
    } else if rel >= thumb.start + thumb.len {
        pane.scroll_to_offset(offset.saturating_sub(page));
    } else {
        wm.set_wm_mouse_drag(Some(WmMouseDrag::Scrollbar { pane_id: id, grab: rel - thumb.start }));
    }
    Some(AppAction::Handled)
}

/// Continues a thumb drag: the thumb's top follows the pointer row minus the grab offset.
pub(super) fn handle_scrollbar_drag(
    wm: &mut WindowManager,
    pane_id: PaneId,
    grab: u16,
    mouse: MouseEvent,
    workspace_area: Rect,
) -> AppAction {
    let outer = wm.compute_workspace_rects(workspace_area).into_iter().find(|&(id, _)| id == pane_id).map(|(_, r)| r);
    let (framed, mode) = (wm.is_framed(), wm.config().scrollbar);
    if let Some(outer) = outer
        && let Some(pane) = wm.pane_mut(pane_id)
        && let Some((track, used, visible)) = live_track(pane, outer, framed, mode)
    {
        let start = i32::from(mouse.row) - i32::from(track.y) - i32::from(grab);
        pane.scroll_to_offset(offset_for_thumb_start(track.len, visible, used, start));
    }
    AppAction::Handled
}
