//! Input containment (`INPUT-C1`): the one rule that stops a pointer event aimed at a visible overlay
//! from falling through to a pane drawn below it.
//!
//! Each overlay still has its own handler for the actions it owns (chips, rows, scroll). This gate
//! runs after all of them: an event that landed on an overlay and was not claimed is swallowed, and
//! so are the drag/release that follow a swallowed press.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::wm::{WindowManager, rect_contains};

/// Rects of every visible overlay that is drawn above the panes.
fn overlay_rects(wm: &WindowManager, ws: Rect) -> Vec<Rect> {
    [
        wm.active_modal_rect(ws),
        wm.menubar_open_category().map(|c| crate::ui::modals::menubar_dropdown_rect(c, ws)),
        wm.drawer_rect(ws),
        wm.mcp_console().panel_rect(ws),
        wm.agents_window_rect(ws),
        wm.agents_list_rect(ws),
        wm.session_map_rect(ws),
        wm.clipboard_window_rect(ws),
        wm.traffic_monitor_rect(ws),
        wm.command_window_rect(ws),
        wm.script_studio_rect(ws),
        wm.fonts_window_rect(ws),
        wm.daemon_window_rect(ws),
        wm.agents_hud_rect(ws),
        wm.group_view_rect(ws),
        wm.tray_strip_rect(ws),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// `Some(Handled)` when the event belongs to an overlay no handler claimed, or is the tail of a press
/// that was swallowed here.
pub(super) fn swallow_unclaimed(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let tail = !matches!(mouse.kind, MouseEventKind::Down(_)) && wm.active_pane().focus_click_pending();
    let over = overlay_rects(wm, ws).into_iter().any(|r| rect_contains(r, mouse.column, mouse.row));
    if tail || over {
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            super::mouse_focus::mark_focus_click(wm);
        } else if matches!(mouse.kind, MouseEventKind::Up(_)) {
            wm.active_pane_mut().set_focus_click_pending(false);
        }
        return Some(AppAction::Handled);
    }
    None
}

/// `true` for a press that lands on an overlay. Measured before routing, because the press may close
/// the overlay (Help, Palette, Menubar); its drag and release still belong to it and must not reach a
/// pane (the caller marks them swallowed).
pub(super) fn press_on_overlay(wm: &WindowManager, mouse: MouseEvent, screen_area: Rect) -> bool {
    if !matches!(mouse.kind, MouseEventKind::Down(_)) {
        return false;
    }
    let ws = wm.shell_layout(screen_area).workspace;
    overlay_rects(wm, ws).into_iter().any(|r| rect_contains(r, mouse.column, mouse.row))
}

/// Paste follows the keyboard: while a modal, the menubar or a side window holds it, text never lands
/// in a pane below (`Handled`). The quick terminal pastes into itself, never into the editor or
/// browser underneath it. `None` leaves the ordinary pane paste path.
pub(super) fn capture_paste(wm: &mut WindowManager, text: &str) -> Option<crate::error::Result<AppAction>> {
    use crate::wm::keyboard_focus::KeyboardOwner;
    let held = !matches!(wm.modal(), crate::wm::Modal::None)
        || wm.menubar_state().is_some()
        || wm.keyboard_owner() != KeyboardOwner::Pane;
    if held {
        return Some(Ok(AppAction::Handled));
    }
    if wm.is_quick_terminal_visible() {
        if !text.is_empty() {
            wm.active_pane_mut().record_clipboard_event(
                crate::wm::clipboard_registry::ClipboardSource::SystemPaste,
                text.to_string(),
            );
        }
        let res = super::handle_paste_event(wm.active_pane_mut(), text);
        wm.sync_clipboard_records();
        return Some(res);
    }
    None
}

/// A side window or the MCP console that holds the keyboard keeps every plain typing and navigation
/// key it does not act on: such a key never falls through to the pane below. Chords (Ctrl/Alt), F-keys,
/// Esc and a pending leader still pass, so global shortcuts and leader sequences keep working.
pub(super) fn swallow_held_plain_key(wm: &WindowManager, key: KeyEvent) -> Option<AppAction> {
    let plain = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        && matches!(
            key.code,
            KeyCode::Char(_)
                | KeyCode::Enter
                | KeyCode::Backspace
                | KeyCode::Delete
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
        );
    (plain && !wm.is_leader_pending() && !wm.keyboard_owner().is_pane()).then_some(AppAction::Handled)
}
