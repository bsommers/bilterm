//! View model of the GROUPS window: the visible rows of the tree and their status rollups.
//!
//! AV0 builder: implicit tree "session -> window" from live sessions and `AgentState`. Rebuilt on
//! demand; nothing here is stored (`GroupViewState` holds selection and expansion only).

use crate::pane::PaneId;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::agent_state::AgentState;

/// Rows beyond this are dropped and the model is marked `truncated`.
pub const MAX_ROWS: usize = 2000;
const NAME_CAP: usize = 48;

/// Reference to one node of the tree (`session:<name>` or `pane:<session>#<id>` on the colon line).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NodeRef {
    Session(String),
    /// A window of session `.0` (ids are only unique within one session).
    Pane(String, PaneId),
}

impl NodeRef {
    /// Canonical colon argument; the exact inverse of [`NodeRef::parse`].
    pub fn colon_arg(&self) -> String {
        match self {
            Self::Session(s) => format!("session:{s}"),
            Self::Pane(s, id) if s.is_empty() => format!("#{id}"),
            Self::Pane(s, id) => format!("pane:{s}#{id}"),
        }
    }

    /// Fills an empty session (the `#<id>` shorthand) with `active`.
    pub fn resolved(self, active: &str) -> Self {
        match self {
            Self::Pane(s, id) if s.is_empty() => Self::Pane(active.to_string(), id),
            n => n,
        }
    }

    /// Parses `session:<name>`, `pane:<session>#<id>`, `#<id>` (a window of the active session,
    /// stored with an empty session until [`Self::resolved`]) or a bare session name.
    pub fn parse(arg: &str) -> Option<Self> {
        let arg = arg.trim();
        if arg.is_empty() {
            return None;
        }
        if let Some(rest) = arg.strip_prefix("pane:") {
            let (s, id) = rest.rsplit_once('#')?;
            return (!s.is_empty()).then_some(Self::Pane(s.to_string(), id.parse().ok()?));
        }
        if let Some(id) = arg.strip_prefix('#') {
            return Some(Self::Pane(String::new(), id.parse().ok()?));
        }
        Some(Self::Session(arg.strip_prefix("session:").unwrap_or(arg).to_string()))
    }

    pub fn session(&self) -> &str {
        match self {
            Self::Session(s) | Self::Pane(s, _) => s,
        }
    }
}

/// Counts of agent states below a node. Badge order is
/// `errored > blocked > done > working > idle > none`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rollup {
    pub errored: usize,
    pub blocked: usize,
    pub done: usize,
    pub working: usize,
    pub idle: usize,
    /// Windows with no tracked agent state (yet).
    pub untracked: usize,
}

impl Rollup {
    pub fn add_state(&mut self, s: Option<AgentState>) {
        match s {
            Some(AgentState::Errored) => self.errored += 1,
            Some(AgentState::Blocked) => self.blocked += 1,
            Some(AgentState::Done) => self.done += 1,
            Some(AgentState::Working) => self.working += 1,
            Some(AgentState::Idle) => self.idle += 1,
            None => self.untracked += 1,
        }
    }
    pub fn total(&self) -> usize {
        self.errored + self.blocked + self.done + self.working + self.idle + self.untracked
    }
    /// States that want the user's eyes (`blocked`, `errored`, `done`).
    pub fn attention(&self) -> usize {
        self.errored + self.blocked + self.done
    }
    /// Worst state present, `None` when no window has a tracked state.
    pub fn worst(&self) -> Option<AgentState> {
        [
            (self.errored, AgentState::Errored),
            (self.blocked, AgentState::Blocked),
            (self.done, AgentState::Done),
            (self.working, AgentState::Working),
            (self.idle, AgentState::Idle),
        ]
        .into_iter()
        .find(|(n, _)| *n > 0)
        .map(|(_, s)| s)
    }
    /// ASCII badge `[!3 B1 W4 E1 D1]` (zero counts omitted, empty when nothing is counted).
    pub fn badge(&self) -> String {
        let mut parts = Vec::new();
        if self.attention() > 0 {
            parts.push(format!("!{}", self.attention()));
        }
        for (c, n) in [('B', self.blocked), ('W', self.working), ('E', self.errored), ('D', self.done)] {
            if n > 0 {
                parts.push(format!("{c}{n}"));
            }
        }
        if parts.is_empty() { String::new() } else { format!("[{}]", parts.join(" ")) }
    }
}

/// Where a session lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    /// The session whose windows are on screen.
    Active,
    /// Live in the background (its windows keep running).
    Parked,
    /// Saved on disk only: no windows, no counts.
    Saved,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Parked => "parked",
            Self::Saved => "saved",
        }
    }
}

/// One window under a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneRow {
    pub id: PaneId,
    pub title: String,
    pub state: Option<AgentState>,
    pub focused: bool,
}

/// One session node with its windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionNode {
    pub name: String,
    pub status: SessionStatus,
    pub rollup: Rollup,
    pub panes: Vec<PaneRow>,
}

/// What a visible row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Session { status: SessionStatus, expanded: bool, windows: usize },
    Pane { state: Option<AgentState>, focused: bool },
}

/// One visible row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewRow {
    pub depth: u8,
    pub node: NodeRef,
    pub label: String,
    pub kind: RowKind,
    pub rollup: Rollup,
}

/// Every session plus the rows visible under the current expansion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupViewModel {
    pub sessions: Vec<SessionNode>,
    pub rows: Vec<ViewRow>,
    pub truncated: bool,
}

impl GroupViewModel {
    pub fn row_index(&self, node: &NodeRef) -> Option<usize> {
        self.rows.iter().position(|r| &r.node == node)
    }
    pub fn session(&self, name: &str) -> Option<&SessionNode> {
        self.sessions.iter().find(|s| s.name == name)
    }
    /// Rollup over every session.
    pub fn total_rollup(&self) -> Rollup {
        let mut t = Rollup::default();
        for s in &self.sessions {
            t.errored += s.rollup.errored;
            t.blocked += s.rollup.blocked;
            t.done += s.rollup.done;
            t.working += s.rollup.working;
            t.idle += s.rollup.idle;
            t.untracked += s.rollup.untracked;
        }
        t
    }
}

fn pane_label(title: &str, id: PaneId) -> String {
    let t = sanitize_display(title.trim(), NAME_CAP);
    if t.is_empty() { format!("window {id}") } else { t }
}

impl WindowManager {
    /// Sessions with their windows and rollups (no expansion applied).
    pub fn group_view_sessions(&self) -> Vec<SessionNode> {
        let active = self.config.history_session.clone();
        let mut out = Vec::new();
        for name in self.ordered_sessions_with_active() {
            let mut panes = Vec::new();
            let status = if name == active {
                let focused = self.active_pane_id();
                for id in self.ordered_pane_ids() {
                    if let Some(p) = self.panes.get(&id) {
                        panes.push(PaneRow { id, title: pane_label(p.title(), id), state: self.agent_state(id), focused: id == focused });
                    }
                }
                SessionStatus::Active
            } else if let Some(bg) = self.window_manage.background_sessions.get(&name) {
                let mut ids: Vec<PaneId> = bg.window_order.iter().copied().filter(|i| bg.panes.contains_key(i)).collect();
                let rest: Vec<PaneId> = bg.panes.keys().copied().filter(|i| !ids.contains(i)).collect();
                ids.extend(rest);
                for id in ids {
                    if let Some(p) = bg.panes.get(&id) {
                        panes.push(PaneRow { id, title: pane_label(p.title(), id), state: self.agent_state(id), focused: false });
                    }
                }
                SessionStatus::Parked
            } else {
                SessionStatus::Saved
            };
            let mut rollup = Rollup::default();
            for p in &panes {
                rollup.add_state(p.state);
            }
            out.push(SessionNode { name, status, rollup, panes });
        }
        out
    }

    /// The model for the current expansion state.
    pub fn group_view_model(&self) -> GroupViewModel {
        let st = &self.group_view;
        let sessions = self.group_view_sessions();
        let active = self.config.history_session.as_str();
        let mut rows = Vec::new();
        let mut truncated = false;
        'build: for s in &sessions {
            let expanded = if st.seeded { st.expanded.contains(&s.name) } else { s.name == active };
            if rows.len() >= MAX_ROWS {
                truncated = true;
                break;
            }
            rows.push(ViewRow {
                depth: 0,
                node: NodeRef::Session(s.name.clone()),
                label: sanitize_display(&s.name, 96),
                kind: RowKind::Session { status: s.status, expanded, windows: s.panes.len() },
                rollup: s.rollup,
            });
            if !expanded {
                continue;
            }
            for p in &s.panes {
                if rows.len() >= MAX_ROWS {
                    truncated = true;
                    break 'build;
                }
                let mut r = Rollup::default();
                r.add_state(p.state);
                rows.push(ViewRow {
                    depth: 1,
                    node: NodeRef::Pane(s.name.clone(), p.id),
                    label: p.title.clone(),
                    kind: RowKind::Pane { state: p.state, focused: p.focused },
                    rollup: r,
                });
            }
        }
        GroupViewModel { sessions, rows, truncated }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_ref_round_trips() {
        for n in [NodeRef::Session("default".into()), NodeRef::Session("a b/c".into()), NodeRef::Pane("s 1".into(), 7), NodeRef::Pane(String::new(), 2)] {
            assert_eq!(NodeRef::parse(&n.colon_arg()), Some(n.clone()), "{n:?}");
        }
        assert_eq!(NodeRef::parse("#3"), Some(NodeRef::Pane(String::new(), 3)));
        assert_eq!(NodeRef::parse("#3").map(|n| n.resolved("main")), Some(NodeRef::Pane("main".into(), 3)));
        assert_eq!(NodeRef::parse("work"), Some(NodeRef::Session("work".into())));
        assert_eq!(NodeRef::parse(""), None);
        assert_eq!(NodeRef::parse("pane:x#zz"), None);
    }

    type Case<'a> = (&'a [Option<AgentState>], &'a str, Option<AgentState>);

    #[test]
    fn rollup_table() {
        let cases: &[Case] = &[
            (&[], "", None),
            (&[None, None], "", None),
            (&[Some(AgentState::Idle)], "", Some(AgentState::Idle)),
            (&[Some(AgentState::Working), Some(AgentState::Working)], "[W2]", Some(AgentState::Working)),
            (&[Some(AgentState::Working), Some(AgentState::Blocked)], "[!1 B1 W1]", Some(AgentState::Blocked)),
            (
                &[Some(AgentState::Errored), Some(AgentState::Blocked), Some(AgentState::Done), Some(AgentState::Working)],
                "[!3 B1 W1 E1 D1]",
                Some(AgentState::Errored),
            ),
            (&[Some(AgentState::Done), Some(AgentState::Idle)], "[!1 D1]", Some(AgentState::Done)),
        ];
        for (states, badge, worst) in cases {
            let mut r = Rollup::default();
            for s in *states {
                r.add_state(*s);
            }
            assert_eq!(r.badge(), *badge, "{states:?}");
            assert_eq!(r.worst(), *worst, "{states:?}");
            assert_eq!(r.total(), states.len());
        }
    }
}
