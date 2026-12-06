//! Key handling for the GROUPS window (milestone AV, AV0). Table driven; every row lowers to a
//! [`GroupViewOp`] run through `WindowManager::apply`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::AppAction;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::group_view::op::GroupViewOp as Op;

const N: KeyModifiers = KeyModifiers::NONE;
const A: KeyModifiers = KeyModifiers::ALT;
const S: KeyModifiers = KeyModifiers::SHIFT;

/// In-window keys.
pub const GROUP_VIEW_BINDINGS: &[(KeyModifiers, KeyCode, Op)] = &[
    (N, KeyCode::Up, Op::Step(-1)),
    (N, KeyCode::Char('k'), Op::Step(-1)),
    (N, KeyCode::Down, Op::Step(1)),
    (N, KeyCode::Char('j'), Op::Step(1)),
    (N, KeyCode::PageUp, Op::Page(-1)),
    (N, KeyCode::PageDown, Op::Page(1)),
    (N, KeyCode::Home, Op::First),
    (N, KeyCode::End, Op::Last),
    (N, KeyCode::Enter, Op::Activate),
    (N, KeyCode::Char(' '), Op::Fold(None)),
    (N, KeyCode::Right, Op::Expand(None)),
    (N, KeyCode::Char('l'), Op::Expand(None)),
    (N, KeyCode::Left, Op::Collapse(None)),
    (N, KeyCode::Char('h'), Op::Collapse(None)),
    (N, KeyCode::Char('*'), Op::ExpandAll),
    (N, KeyCode::Char('-'), Op::CollapseAll),
    (N, KeyCode::Char('P'), Op::Pin(None)),
    (N, KeyCode::Char('D'), Op::Dock(None)),
    (N, KeyCode::Esc, Op::Blur),
    (N, KeyCode::Char('q'), Op::Dismiss),
    (A, KeyCode::Left, Op::Resize { dw: -2, dh: 0 }),
    (A, KeyCode::Right, Op::Resize { dw: 2, dh: 0 }),
    (A, KeyCode::Up, Op::Resize { dw: 0, dh: -1 }),
    (A, KeyCode::Down, Op::Resize { dw: 0, dh: 1 }),
    (S, KeyCode::Left, Op::Move { dx: -2, dy: 0 }),
    (S, KeyCode::Right, Op::Move { dx: 2, dy: 0 }),
    (S, KeyCode::Up, Op::Move { dx: 0, dy: -1 }),
    (S, KeyCode::Down, Op::Move { dx: 0, dy: 1 }),
];

/// Pure key-to-Action translation for the window when it captures input.
pub fn group_view_action(key: KeyEvent) -> Option<Action> {
    let mods = match key.code {
        KeyCode::Char(_) => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    GROUP_VIEW_BINDINGS
        .iter()
        .find(|(m, c, _)| *m == mods && *c == key.code)
        .map(|(_, _, op)| Action::GroupView(op.clone()))
}

/// Applies `key` to `wm` when the window captures input.
pub(super) fn handle_group_view_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    let action = group_view_action(key)?;
    Some(wm.apply(action).unwrap_or(AppAction::Handled))
}
