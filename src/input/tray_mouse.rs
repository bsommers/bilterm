//! Mouse handling for the minimize tray strip (`TR1`): a pure planner plus a thin applier that
//! only calls `WindowManager::apply`.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::tray::TrayOp as Op;
use crate::wm::tray::geometry::TrayHit;

/// What a pointer event on the strip does.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TrayMousePlan {
    pub actions: Vec<Action>,
}

/// `None` when the strip is not shown or the event is outside it.
pub fn plan_tray_mouse(wm: &WindowManager, mouse: MouseEvent, ws: Rect) -> Option<TrayMousePlan> {
    let hit = wm.tray_hit(ws, mouse.column, mouse.row);
    if hit == TrayHit::Outside {
        return None;
    }
    let act = |op| vec![Action::Tray(op)];
    let actions = match (mouse.kind, hit) {
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Chip(i)) => act(Op::Restore { item: Some(i), target: None }),
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Label) => act(Op::Focus),
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Left) | (MouseEventKind::ScrollUp, _) => act(Op::Prev),
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Right) | (MouseEventKind::ScrollDown, _) => act(Op::Next),
        _ => Vec::new(),
    };
    Some(TrayMousePlan { actions })
}

pub(super) fn handle_tray_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let plan = plan_tray_mouse(wm, mouse, ws)?;
    let mut last = None;
    for action in plan.actions {
        if let Ok(a) = wm.apply(action) {
            last = Some(a);
        }
    }
    Some(last.unwrap_or(AppAction::Handled))
}
