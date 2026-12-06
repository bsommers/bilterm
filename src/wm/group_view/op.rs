//! GROUPS window operations: [`GroupViewOp`], its colon form and `apply` (AV0).
//!
//! Every surface (keys, mouse, `:groupview`, RPC, MCP) lowers to one of these; they change view
//! state only. The `apply` match is exhaustive with no wildcard arm.

use ratatui::layout::Rect;

use super::model::{GroupViewModel, NodeRef};
use super::{GROUP_MIN_H, GROUP_MIN_W, clamp_box};
use crate::wm::panel_dock::DockPanel;
use crate::wm::{Modal, WindowManager};

/// View modes. AV0 ships the tree only; graph and ontology arrive with AV2 and AV6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GroupViewMode {
    #[default]
    Tree,
}

impl GroupViewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tree => "tree",
        }
    }
}

/// Operations on the GROUPS window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupViewOp {
    Toggle,
    Open,
    Close,
    Blur,
    Dismiss,
    /// Gives the window the keyboard (opening it when closed).
    Focus,
    Pin(Option<bool>),
    Dock(Option<bool>),
    Mode(GroupViewMode),
    Select(NodeRef),
    Step(i32),
    Page(i32),
    First,
    Last,
    Scroll(i32),
    /// `None` = the selected node's session.
    Expand(Option<NodeRef>),
    Collapse(Option<NodeRef>),
    /// Expand if collapsed, else collapse.
    Fold(Option<NodeRef>),
    ExpandAll,
    CollapseAll,
    /// `Enter`: a window row focuses that window and releases the keyboard; a session row folds.
    Activate,
    /// Stores the tree JSON as command data (`depth` 0 = sessions only, default 1).
    Show(Option<usize>),
    Move { dx: i16, dy: i16 },
    Resize { dw: i16, dh: i16 },
    SetRect { x: u16, y: u16, w: u16, h: u16 },
    SizeAuto,
}

fn onoff(v: Option<bool>, on: &str, off: &str, toggle: &str) -> String {
    match v {
        Some(true) => on.into(),
        Some(false) => off.into(),
        None => toggle.into(),
    }
}

fn opt_node(base: &str, n: &Option<NodeRef>) -> String {
    match n {
        Some(n) => format!("{base} {}", n.colon_arg()),
        None => base.to_string(),
    }
}

impl GroupViewOp {
    /// Canonical `:groupview ...` form; the exact inverse of the parser.
    pub fn colon_form(&self) -> String {
        let g = |s: &str| format!(":groupview {s}");
        match self {
            Self::Toggle => g("toggle"),
            Self::Open => g("open"),
            Self::Close => g("close"),
            Self::Blur => g("blur"),
            Self::Dismiss => g("dismiss"),
            Self::Focus => g("focus"),
            Self::Pin(v) => g(&onoff(*v, "pin", "unpin", "pin toggle")),
            Self::Dock(v) => g(&onoff(*v, "dock", "float", "dock toggle")),
            Self::Mode(m) => g(&format!("mode {}", m.as_str())),
            Self::Select(n) => g(&format!("select {}", n.colon_arg())),
            Self::Step(n) => g(&format!("step {n:+}")),
            Self::Page(n) => g(&format!("page {n:+}")),
            Self::First => g("first"),
            Self::Last => g("last"),
            Self::Scroll(n) => g(&format!("scroll {n:+}")),
            Self::Expand(n) => g(&opt_node("expand", n)),
            Self::Collapse(n) => g(&opt_node("collapse", n)),
            Self::Fold(n) => g(&opt_node("fold", n)),
            Self::ExpandAll => g("expand-all"),
            Self::CollapseAll => g("collapse-all"),
            Self::Activate => g("activate"),
            Self::Show(None) => g("show"),
            Self::Show(Some(d)) => g(&format!("show {d}")),
            Self::Move { dx, dy } => g(&format!("move {dx} {dy}")),
            Self::Resize { dw, dh } => g(&format!("resize {dw} {dh}")),
            Self::SetRect { x, y, w, h } => g(&format!("rect {x} {y} {w} {h}")),
            Self::SizeAuto => g("size auto"),
        }
    }
}

impl WindowManager {
    fn group_view_status(&mut self, msg: String) {
        self.group_view.status = Some(msg.clone());
        self.active_pane_mut().set_status_message(Some(msg));
    }

    /// Applies the default expansion (the active session) before the first explicit change.
    fn group_view_seed(&mut self) {
        if !self.group_view.seeded {
            self.group_view.seeded = true;
            self.group_view.expanded.insert(self.config.history_session.clone());
        }
    }

    fn group_view_close(&mut self) {
        let st = &mut self.group_view;
        st.visible = false;
        st.focused = false;
        st.drag = None;
        let _ = self.set_panel_docked(DockPanel::Groups, false);
        self.group_view.docked = false;
    }

    fn group_view_open(&mut self) {
        self.modal = Modal::None;
        self.group_view_seed();
        self.group_view.visible = true;
        self.take_keyboard(crate::wm::keyboard_focus::KeyboardOwner::GroupView);
        self.group_view_normalize();
    }

    /// Keeps the selection on a visible row and the scroll window around it.
    pub(crate) fn group_view_normalize(&mut self) {
        let model = self.group_view_model();
        let vis = self.group_view_visible_rows();
        let st = &mut self.group_view;
        let idx = st
            .selected
            .as_ref()
            .and_then(|n| model.row_index(n).or_else(|| model.row_index(&NodeRef::Session(n.session().to_string()))));
        let idx = match idx {
            Some(i) => i,
            None if model.rows.is_empty() => {
                st.selected = None;
                st.scroll = 0;
                return;
            }
            None => 0,
        };
        st.selected = Some(model.rows[idx].node.clone());
        if st.scroll > idx {
            st.scroll = idx;
        }
        if idx >= st.scroll + vis {
            st.scroll = idx + 1 - vis;
        }
        st.scroll = st.scroll.min(model.rows.len().saturating_sub(1));
    }

    fn group_view_move_to(&mut self, model: &GroupViewModel, idx: usize) {
        if let Some(r) = model.rows.get(idx) {
            self.group_view.selected = Some(r.node.clone());
        }
        self.group_view_normalize();
    }

    fn group_view_selected_index(&self, model: &GroupViewModel) -> usize {
        self.group_view.selected.as_ref().and_then(|n| model.row_index(n)).unwrap_or(0)
    }

    fn group_view_target(&self, n: &Option<NodeRef>) -> Option<String> {
        n.as_ref().or(self.group_view.selected.as_ref()).map(|n| n.session().to_string())
    }

    fn group_view_expand_set(&mut self, session: Option<String>, mode: Option<bool>) -> Result<(), String> {
        let Some(name) = session else { return Ok(()) };
        if !self.group_view_sessions().iter().any(|s| s.name == name) {
            return Err(format!("unknown session '{name}'"));
        }
        self.group_view_seed();
        let open = mode.unwrap_or(!self.group_view.expanded.contains(&name));
        if open {
            self.group_view.expanded.insert(name);
        } else {
            self.group_view.expanded.remove(&name);
        }
        self.group_view_normalize();
        Ok(())
    }

    /// Resolves the `#<id>` shorthand of every node an op carries against the active session.
    fn group_view_resolve(&self, op: GroupViewOp) -> GroupViewOp {
        use GroupViewOp as Op;
        let a = self.config.history_session.as_str();
        match op {
            Op::Select(n) => Op::Select(n.resolved(a)),
            Op::Expand(n) => Op::Expand(n.map(|n| n.resolved(a))),
            Op::Collapse(n) => Op::Collapse(n.map(|n| n.resolved(a))),
            Op::Fold(n) => Op::Fold(n.map(|n| n.resolved(a))),
            other => other,
        }
    }

    /// Applies one [`GroupViewOp`]; `Err` carries a user-facing refusal.
    pub fn group_view_apply(&mut self, op: GroupViewOp) -> Result<(), String> {
        use GroupViewOp as Op;
        let op = self.group_view_resolve(op);
        // View-state verbs on a closed window open it first (as `:traffic` verbs do via keys).
        match op {
            Op::Toggle => {
                if self.group_view.visible {
                    self.group_view_close();
                } else {
                    self.group_view_open();
                }
            }
            Op::Open => self.group_view_open(),
            Op::Close => self.group_view_close(),
            Op::Focus => {
                self.group_view_open();
                self.group_view.focused = true;
            }
            Op::Dismiss => {
                if self.group_view.pinned || self.group_view.docked {
                    self.group_view.focused = false;
                } else {
                    self.group_view_close();
                }
            }
            Op::Blur => self.group_view.blur(),
            Op::Pin(v) => self.group_view.pinned = v.unwrap_or(!self.group_view.pinned),
            Op::Dock(v) => {
                let target = v.unwrap_or(!self.group_view.docked);
                if target {
                    self.group_view.pinned = true;
                    if !self.group_view.visible {
                        self.group_view_open();
                    }
                }
                let _ = self.set_panel_docked(DockPanel::Groups, target);
            }
            Op::Mode(GroupViewMode::Tree) => {}
            Op::Select(n) => {
                if !self.group_view_sessions().iter().any(|s| s.name == n.session() && match &n {
                    NodeRef::Session(_) => true,
                    NodeRef::Pane(_, id) => s.panes.iter().any(|p| p.id == *id),
                }) {
                    return Err(format!("unknown node '{}'", n.colon_arg()));
                }
                if matches!(n, NodeRef::Pane(..)) {
                    self.group_view_expand_set(Some(n.session().to_string()), Some(true))?;
                }
                self.group_view.selected = Some(n);
                self.group_view_normalize();
            }
            Op::Step(d) => {
                let model = self.group_view_model();
                let cur = self.group_view_selected_index(&model) as i64;
                let to = (cur + i64::from(d)).clamp(0, model.rows.len().saturating_sub(1) as i64) as usize;
                self.group_view_move_to(&model, to);
            }
            Op::Page(d) => {
                let page = self.group_view_visible_rows() as i32;
                return self.group_view_apply(Op::Step(d.saturating_mul(page)));
            }
            Op::First => {
                let model = self.group_view_model();
                self.group_view_move_to(&model, 0);
            }
            Op::Last => {
                let model = self.group_view_model();
                self.group_view_move_to(&model, model.rows.len().saturating_sub(1));
            }
            Op::Scroll(d) => {
                let model = self.group_view_model();
                let vis = self.group_view_visible_rows();
                let len = model.rows.len();
                let st = &mut self.group_view;
                st.scroll = (st.scroll as i64 + i64::from(d)).clamp(0, len.saturating_sub(1) as i64) as usize;
                if len > 0 {
                    let cur = st.selected.as_ref().and_then(|n| model.row_index(n)).unwrap_or(0);
                    let to = cur.clamp(st.scroll, (st.scroll + vis - 1).min(len - 1));
                    st.selected = Some(model.rows[to].node.clone());
                }
            }
            Op::Expand(n) => return self.group_view_expand_set(self.group_view_target(&n), Some(true)),
            Op::Collapse(n) => {
                let t = self.group_view_target(&n);
                // A collapsed window row hands the selection to its session.
                if let (Some(NodeRef::Pane(s, _)), Some(_)) = (self.group_view.selected.clone(), &t) {
                    self.group_view.selected = Some(NodeRef::Session(s));
                }
                return self.group_view_expand_set(t, Some(false));
            }
            Op::Fold(n) => return self.group_view_expand_set(self.group_view_target(&n), None),
            Op::ExpandAll => {
                self.group_view.seeded = true;
                self.group_view.expanded = self.group_view_sessions().into_iter().map(|s| s.name).collect();
                self.group_view_normalize();
            }
            Op::CollapseAll => {
                self.group_view.seeded = true;
                self.group_view.expanded.clear();
                self.group_view_normalize();
            }
            Op::Activate => return self.group_view_activate(),
            Op::Show(depth) => {
                let json = self.group_view_json(None, depth.unwrap_or(1));
                self.set_command_data(json);
            }
            Op::Move { dx, dy } => {
                let ws = self.dock_base_area();
                if let Some(cur) = self.group_view_rect(ws) {
                    let nx = (i32::from(cur.x) + i32::from(dx)).max(0) as u16;
                    let ny = (i32::from(cur.y) + i32::from(dy)).max(0) as u16;
                    self.release_group_view_dock();
                    self.group_view.rect = Some(clamp_box(Rect::new(nx, ny, cur.width, cur.height), ws));
                }
            }
            Op::Resize { dw, dh } => {
                let ws = self.dock_base_area();
                if let Some(cur) = self.group_view_rect(ws) {
                    let nw = (i32::from(cur.width) + i32::from(dw)).max(i32::from(GROUP_MIN_W)) as u16;
                    let nh = (i32::from(cur.height) + i32::from(dh)).max(i32::from(GROUP_MIN_H)) as u16;
                    self.release_group_view_dock();
                    self.group_view.rect = Some(clamp_box(Rect::new(cur.x, cur.y, nw, nh), ws));
                }
            }
            Op::SetRect { x, y, w, h } => {
                let ws = self.dock_base_area();
                self.release_group_view_dock();
                self.group_view.rect = Some(clamp_box(Rect::new(x, y, w, h), ws));
            }
            Op::SizeAuto => self.group_view.rect = None,
        }
        Ok(())
    }

    /// A manual move/resize releases the dock.
    fn release_group_view_dock(&mut self) {
        if self.group_view.docked {
            let _ = self.set_panel_docked(DockPanel::Groups, false);
        }
    }

    fn group_view_activate(&mut self) -> Result<(), String> {
        let model = self.group_view_model();
        let Some(row) = model.rows.get(self.group_view_selected_index(&model)).cloned() else {
            return Ok(());
        };
        match row.node {
            NodeRef::Session(s) => self.group_view_expand_set(Some(s), None),
            NodeRef::Pane(s, id) if s == self.config.history_session => {
                if self.focus_and_raise(id) {
                    self.release_keyboard();
                    Ok(())
                } else {
                    Err(format!("window #{id} is gone"))
                }
            }
            NodeRef::Pane(s, id) => {
                let msg = format!("Window #{id} is in session '{s}'; switch to that session first");
                self.group_view_status(msg);
                Ok(())
            }
        }
    }
}
