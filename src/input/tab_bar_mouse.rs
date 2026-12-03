//! Mouse on the tabbed layout's tab bar (`ui/tab_bar.rs`): left click selects a tab (`<` / `>`
//! step one tab), the wheel steps tabs, middle click closes that tab's window the way a middle
//! click on a window frame does (`WindowManager::remove_pane`). Kept to its own hit-test path so
//! the shared pane mouse dispatch only gains one call.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::ui::tab_bar::{TabHit, tab_at};
use crate::wm::WindowManager;

/// Handles `mouse` when it is on the tab bar of `workspace_area`; `None` when it is elsewhere.
pub fn handle_tab_bar_mouse(wm: &mut WindowManager, mouse: MouseEvent, workspace_area: Rect) -> Option<AppAction> {
    let bar = wm.tab_bar_rect(workspace_area)?;
    if mouse.row != bar.y || mouse.column < bar.x || mouse.column >= bar.x + bar.width {
        return None;
    }
    let hit = tab_at(wm, bar, mouse.column);
    let action = match (mouse.kind, hit) {
        (MouseEventKind::Down(MouseButton::Left), Some(TabHit::Tab(id))) => Some(Action::FocusPane(id)),
        (MouseEventKind::Down(MouseButton::Left), Some(TabHit::Prev)) | (MouseEventKind::ScrollUp, _) => Some(Action::DeckPrev),
        (MouseEventKind::Down(MouseButton::Left), Some(TabHit::Next)) | (MouseEventKind::ScrollDown, _) => Some(Action::DeckNext),
        (MouseEventKind::Down(MouseButton::Middle), Some(TabHit::Tab(id))) => {
            let _ = wm.remove_pane(id);
            None
        }
        _ => None,
    };
    if let Some(action) = action {
        let _ = wm.apply(action);
    }
    Some(AppAction::Handled)
}
