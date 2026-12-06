//! GROUPS window: a floating, dockable view over the agent grouping tree (milestone AV, phase AV0).
//!
//! AV0 shows the implicit tree "session -> window" with a per-session `AgentState` rollup. The window
//! never owns group data: [`model::GroupViewModel`] is rebuilt from live state on demand, and every
//! operation is a [`op::GroupViewOp`] executed through `WindowManager::apply(Action::GroupView)`.

pub mod geometry;
pub mod json;
pub mod model;
pub mod op;

use std::collections::BTreeSet;

use ratatui::layout::Rect;

use crate::wm::WindowManager;
use crate::wm::agents_list::ListDrag;
use crate::wm::panel_dock::DockPanel;
pub use model::NodeRef;

pub const GROUP_MIN_W: u16 = 40;
pub const GROUP_MIN_H: u16 = 10;
pub const GROUP_DEF_W: u16 = 76;
pub const GROUP_DEF_H: u16 = 20;

/// Persistent view state of the GROUPS window (no group data lives here).
#[derive(Debug, Default)]
pub struct GroupViewState {
    pub(crate) visible: bool,
    pub focused: bool,
    pub pinned: bool,
    pub docked: bool,
    pub rect: Option<Rect>,
    pub drag: Option<ListDrag>,
    pub selected: Option<NodeRef>,
    pub scroll: usize,
    /// Sessions whose windows are listed.
    pub expanded: BTreeSet<String>,
    /// `true` once the default expansion (the active session) has been applied.
    pub seeded: bool,
    pub status: Option<String>,
}

impl GroupViewState {
    pub fn active(&self) -> bool {
        self.visible
    }
    pub fn captures_input(&self) -> bool {
        self.visible && self.focused
    }
    /// Drops focus when another window is raised.
    pub fn blur(&mut self) {
        self.focused = false;
        self.drag = None;
    }
}

pub(crate) fn clamp_box(r: Rect, ws: Rect) -> Rect {
    if ws.width == 0 || ws.height == 0 {
        return Rect::default();
    }
    let w = r.width.max(GROUP_MIN_W.min(ws.width)).min(ws.width);
    let h = r.height.max(GROUP_MIN_H.min(ws.height)).min(ws.height);
    let x = r.x.clamp(ws.x, ws.x + ws.width.saturating_sub(w));
    let y = r.y.clamp(ws.y, ws.y + ws.height.saturating_sub(h));
    Rect::new(x, y, w, h)
}

impl WindowManager {
    pub fn group_view(&self) -> &GroupViewState {
        &self.group_view
    }
    pub fn group_view_mut(&mut self) -> &mut GroupViewState {
        &mut self.group_view
    }

    /// Outer rect of the window when open (`ws` in the workspace's own space).
    pub fn group_view_rect(&self, ws: Rect) -> Option<Rect> {
        let st = &self.group_view;
        if !st.visible || ws.width == 0 || ws.height == 0 {
            return None;
        }
        if st.docked
            && let Some(slot) = self.panel_dock_slot(ws, DockPanel::Groups)
        {
            return Some(slot);
        }
        if let Some(custom) = st.rect {
            return Some(clamp_box(custom, ws));
        }
        let w = GROUP_DEF_W.min(ws.width.saturating_sub(2)).max(GROUP_MIN_W.min(ws.width));
        let h = GROUP_DEF_H.min(ws.height.saturating_sub(2)).max(GROUP_MIN_H.min(ws.height));
        let x = ws.x + ws.width.saturating_sub(w) / 2;
        let y = ws.y + ws.height.saturating_sub(h) / 2;
        Some(clamp_box(Rect::new(x, y, w, h), ws))
    }
}
