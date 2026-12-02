//! Key and mouse handling for the Remote tmux manager window (`Modal::TmuxManager`).
//!
//! Both handlers only look gestures up and lower them to `Action::RemoteTmux`, executed through
//! `WindowManager::apply` (`ARCH-R01`); nothing here mutates the modal.

use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use super::keymap::{default_global_action, tmux_manager_key_action};
use crate::action::Action;
use crate::error::Result;
use crate::ui::tmux_manager_ui::{TmuxManagerLayout, tmux_manager_layout, viewport_start};
use crate::wm::tmux_manage_cmd::RemoteTmuxOp;
use crate::wm::{WindowManager, inset_window_frame, rect_contains};

/// Rows a mouse wheel notch moves the selection.
const WHEEL_ROWS: i16 = 3;

/// Handles `key` while the manager is open: the entry chord closes, table rows lower to
/// `Action::RemoteTmux`, everything else is swallowed (never leaks to the pane).
pub fn handle_tmux_manager_key(wm: &mut WindowManager, key: KeyEvent) -> Result<Option<AppAction>> {
    let action = if matches!(default_global_action(key, false), Some(Action::RemoteTmux(RemoteTmuxOp::Toggle))) {
        Some(Action::RemoteTmux(RemoteTmuxOp::Close))
    } else {
        tmux_manager_key_action(key)
    };
    if let Some(action) = action {
        wm.apply(action)?;
    }
    Ok(Some(AppAction::Handled))
}

/// Handles `mouse` inside the manager's outer rect; `None` leaves title-bar drag and border
/// resize to the generic modal handling.
pub fn handle_tmux_manager_mouse(wm: &mut WindowManager, mouse: MouseEvent, outer: Rect) -> Option<AppAction> {
    let (selected, _) = wm.tmux_manager_state()?;
    let layout = tmux_manager_layout(inset_window_frame(outer));
    let row_count = wm.tmux_tree_rows().len();
    for action in lower_tmux_manager_mouse(mouse, &layout, row_count, selected)? {
        if wm.apply(action).is_err() {
            break;
        }
    }
    Some(AppAction::Handled)
}

/// Pure mapping of one mouse event to the actions it stands for. A click on a row selects it and
/// (like a double click) is applied as `Select` + `Activate` only on a second click of the
/// already selected row; a footer chip click runs its op.
pub fn lower_tmux_manager_mouse(
    mouse: MouseEvent,
    layout: &TmuxManagerLayout,
    row_count: usize,
    selected: usize,
) -> Option<Vec<Action>> {
    let (col, row) = (mouse.column, mouse.row);
    let act = |op| Action::RemoteTmux(op);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some(i) = layout.footer_chips.iter().position(|r| rect_contains(*r, col, row)) {
                return Some(vec![act(layout.footer_ops[i].clone())]);
            }
            if !rect_contains(layout.list, col, row) {
                return None;
            }
            let start = viewport_start(selected, usize::from(layout.list.height), row_count);
            let index = start + usize::from(row - layout.list.y);
            if index >= row_count {
                return Some(Vec::new());
            }
            // Second click on the selected row = double click = activate.
            let mut v = vec![act(RemoteTmuxOp::Select(index))];
            if index == selected {
                v.push(act(RemoteTmuxOp::Activate));
            }
            Some(v)
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let n = if mouse.kind == MouseEventKind::ScrollDown { WHEEL_ROWS } else { -WHEEL_ROWS };
            Some(vec![act(RemoteTmuxOp::Move(n))])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers, MouseEvent};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn op(op: RemoteTmuxOp) -> Option<Action> {
        Some(Action::RemoteTmux(op))
    }
    fn click(col: u16, row: u16) -> MouseEvent {
        MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: crossterm::event::KeyModifiers::NONE }
    }

    #[test]
    fn key_table_lowers_to_remote_tmux_ops() {
        use RemoteTmuxOp as O;
        let cases = [
            (KeyCode::Esc, O::Close),
            (KeyCode::Char('q'), O::Close),
            (KeyCode::Up, O::Move(-1)),
            (KeyCode::Char('k'), O::Move(-1)),
            (KeyCode::Down, O::Move(1)),
            (KeyCode::Char('j'), O::Move(1)),
            (KeyCode::PageUp, O::Move(-10)),
            (KeyCode::PageDown, O::Move(10)),
            (KeyCode::Home, O::Move(i16::MIN)),
            (KeyCode::End, O::Move(i16::MAX)),
            (KeyCode::Enter, O::Activate),
            (KeyCode::Char('n'), O::NewWindowSel),
            (KeyCode::Char('s'), O::NewSessionSel),
            (KeyCode::Char('d'), O::DetachSel),
            (KeyCode::Char('x'), O::KillSel),
            (KeyCode::Char('r'), O::RenameSel),
            (KeyCode::Char('R'), O::RefreshSel),
            (KeyCode::F(5), O::RefreshSel),
        ];
        for (code, o) in cases {
            assert_eq!(tmux_manager_key_action(key(code)), op(o), "{code:?}");
        }
        assert_eq!(tmux_manager_key_action(key(KeyCode::Tab)), None);
        // Shift+R (as crossterm reports it) is still refresh.
        assert_eq!(
            tmux_manager_key_action(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT)),
            op(RemoteTmuxOp::RefreshSel)
        );
        assert_eq!(tmux_manager_key_action(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL)), None);
    }

    #[test]
    fn chord_closes_while_open() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply(Action::RemoteTmux(RemoteTmuxOp::Open)).unwrap();
        assert!(wm.is_tmux_manager_visible());
        let chord = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL | KeyModifiers::ALT);
        handle_tmux_manager_key(&mut wm, chord).unwrap();
        assert!(!wm.is_tmux_manager_visible());
    }

    #[test]
    fn mouse_click_wheel_and_chips_lower_to_actions() {
        let layout = tmux_manager_layout(Rect::new(1, 1, 98, 10));
        // Row 2 of the list (selected 0): select only.
        let r = layout.list.y + 2;
        assert_eq!(
            lower_tmux_manager_mouse(click(layout.list.x + 3, r), &layout, 5, 0),
            Some(vec![Action::RemoteTmux(RemoteTmuxOp::Select(2))])
        );
        // Click on the already selected row = double click: activate.
        assert_eq!(
            lower_tmux_manager_mouse(click(layout.list.x + 3, r), &layout, 5, 2).unwrap().len(),
            2
        );
        // Below the last row: consumed, nothing.
        assert_eq!(lower_tmux_manager_mouse(click(layout.list.x, layout.list.y + 8), &layout, 5, 0), Some(vec![]));
        // Footer chip `n window`.
        let chip = layout.footer_chips[1];
        assert_eq!(
            lower_tmux_manager_mouse(click(chip.x, chip.y), &layout, 5, 0),
            Some(vec![Action::RemoteTmux(RemoteTmuxOp::NewWindowSel)])
        );
        let wheel = MouseEvent { kind: MouseEventKind::ScrollDown, column: 5, row: 5, modifiers: KeyModifiers::NONE };
        assert_eq!(lower_tmux_manager_mouse(wheel, &layout, 5, 0), Some(vec![Action::RemoteTmux(RemoteTmuxOp::Move(3))]));
    }
}
