//! Mouse handling for the GROUPS window (milestone AV, AV0): a pure planner plus a thin applier
//! that only calls `WindowManager::apply`.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use super::mouse_wm::apply_rect_edge_resize;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::agents_list::ListDrag;
use crate::wm::group_view::geometry::{GroupBadge, GroupHit};
use crate::wm::group_view::op::GroupViewOp as Op;

const WHEEL_ROWS: i32 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GroupViewMousePlan {
    pub actions: Vec<Action>,
    pub drag: Option<Option<ListDrag>>,
    pub swallow: bool,
    pub pass_through: bool,
}

fn act(op: Op) -> Action {
    Action::GroupView(op)
}

pub fn plan_group_view_mouse(wm: &WindowManager, mouse: MouseEvent, ws: Rect) -> Option<GroupViewMousePlan> {
    if !wm.group_view().active() || wm.group_view_rect(ws).is_none() {
        return None;
    }
    if let Some(plan) = plan_drag(wm, mouse, ws) {
        return Some(plan);
    }
    let hit = wm.group_view_hit(ws, mouse.column, mouse.row);
    if hit == GroupHit::Outside {
        let blur = wm.group_view().focused && matches!(mouse.kind, MouseEventKind::Down(_));
        return Some(GroupViewMousePlan {
            actions: if blur { vec![act(Op::Blur)] } else { Vec::new() },
            pass_through: blur,
            ..Default::default()
        });
    }
    let mut plan = GroupViewMousePlan { swallow: true, ..Default::default() };
    match mouse.kind {
        MouseEventKind::ScrollUp => plan.actions.push(act(Op::Scroll(-WHEEL_ROWS))),
        MouseEventKind::ScrollDown => plan.actions.push(act(Op::Scroll(WHEEL_ROWS))),
        MouseEventKind::Down(button) => plan_press(wm, button, hit, mouse, ws, &mut plan),
        _ => {}
    }
    Some(plan)
}

fn plan_drag(wm: &WindowManager, mouse: MouseEvent, ws: Rect) -> Option<GroupViewMousePlan> {
    let drag = wm.group_view().drag.clone()?;
    let out = |actions, drag| Some(GroupViewMousePlan { actions, drag, swallow: true, pass_through: false });
    match mouse.kind {
        MouseEventKind::Drag(MouseButton::Left) => {
            let cur = wm.group_view_rect(ws)?;
            let rect = match drag {
                ListDrag::Move { grab_dx, grab_dy } => {
                    Rect::new(mouse.column.saturating_sub(grab_dx), mouse.row.saturating_sub(grab_dy), cur.width, cur.height)
                }
                ListDrag::Resize { edge, initial } => apply_rect_edge_resize(initial, edge, mouse.column, mouse.row, ws),
            };
            out(vec![act(Op::SetRect { x: rect.x, y: rect.y, w: rect.width, h: rect.height })], None)
        }
        MouseEventKind::Up(MouseButton::Left) => out(Vec::new(), Some(None)),
        _ => None,
    }
}

fn plan_press(wm: &WindowManager, button: MouseButton, hit: GroupHit, mouse: MouseEvent, ws: Rect, plan: &mut GroupViewMousePlan) {
    if !wm.group_view().focused && !matches!(hit, GroupHit::Badge(GroupBadge::Close)) {
        plan.actions.push(act(Op::Open));
    }
    let Some(outer) = wm.group_view_rect(ws) else { return };
    let node_at = |idx: usize| wm.group_view_model().rows.get(idx).map(|r| r.node.clone());
    match (button, hit) {
        (MouseButton::Left, GroupHit::Row(idx)) => {
            if let Some(n) = node_at(idx) {
                // A click on the already selected row activates it (the double-click gesture).
                plan.actions.push(act(if wm.group_view().selected.as_ref() == Some(&n) { Op::Activate } else { Op::Select(n) }));
            }
        }
        (MouseButton::Right, GroupHit::Row(idx)) => {
            if let Some(n) = node_at(idx) {
                plan.actions.push(act(Op::Select(n)));
            }
        }
        (MouseButton::Left, GroupHit::Marker(idx)) => {
            if let Some(n) = node_at(idx) {
                plan.actions.push(act(Op::Select(n.clone())));
                plan.actions.push(act(Op::Fold(Some(n))));
            }
        }
        (MouseButton::Left, GroupHit::Badge(b)) => plan.actions.push(act(match b {
            GroupBadge::Pin => Op::Pin(None),
            GroupBadge::Dock => Op::Dock(None),
            GroupBadge::Close => Op::Close,
        })),
        (MouseButton::Left, GroupHit::Title) => {
            plan.drag = Some(Some(ListDrag::Move {
                grab_dx: mouse.column.saturating_sub(outer.x),
                grab_dy: mouse.row.saturating_sub(outer.y),
            }));
        }
        (MouseButton::Left, GroupHit::Edge(edge)) => {
            plan.drag = Some(Some(ListDrag::Resize { edge, initial: outer }));
        }
        _ => {}
    }
}

pub(super) fn handle_group_view_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let plan = plan_group_view_mouse(wm, mouse, ws)?;
    if let Some(drag) = plan.drag {
        wm.group_view_mut().drag = drag;
    }
    let mut last = None;
    for action in plan.actions {
        if let Ok(a) = wm.apply(action) {
            last = Some(a);
        }
    }
    plan.swallow.then(|| last.unwrap_or(AppAction::Handled))
}
