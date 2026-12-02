//! Remotes -> sessions -> windows tree of the remote tmux manager (read model).
//!
//! Built on demand from the link slots and their inventories: the manager window, `:tmux list`,
//! `tmux.list` and MCP all read the same [`TmuxTree`], so every surface shows the same facts.

use crate::pane::PaneId;
use crate::tmux::inventory::{SessionInfo, WindowInfo};
use crate::tmux::link::LinkState;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;

/// Characters of a host or session shown in rows.
const LABEL_CAP: usize = 64;

/// A bilterm link (one ssh transport) to a session of a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeLink {
    pub session: String,
    pub state: &'static str,
    pub primary_pane: Option<PaneId>,
    pub panes: usize,
}

/// A remote session as last listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSession {
    pub info: SessionInfo,
    /// State of bilterm's link to it (`None` = not linked).
    pub linked: Option<&'static str>,
    pub windows: Vec<WindowInfo>,
}

/// One remote host: its links and the sessions its tmux server reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRemote {
    pub remote: String,
    pub links: Vec<TreeLink>,
    pub sessions: Vec<TreeSession>,
    pub refreshed_ms: Option<u64>,
}

/// All linked remotes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TmuxTree {
    pub remotes: Vec<TreeRemote>,
}

/// What a flattened row stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Remote,
    Session { id: usize },
    Window { id: usize },
}

/// One visible row of the manager window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub kind: RowKind,
    pub depth: u8,
    pub remote: String,
    pub session: Option<String>,
    pub window: Option<usize>,
    /// Display text without indentation or markers.
    pub label: String,
    /// Link state for remote/session rows (`connected`, `reconnecting`, ...), `None` = not linked.
    pub state: Option<&'static str>,
    /// Session: the window list of the session this link is attached to / window: active in its session.
    pub marker: bool,
}

impl TmuxTree {
    /// Flattens the tree: remote, its sessions, each session's windows.
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut out = Vec::new();
        for r in &self.remotes {
            let worst = r.links.iter().map(|l| l.state).find(|s| *s != "connected").or(Some("connected"));
            out.push(TreeRow {
                kind: RowKind::Remote,
                depth: 0,
                remote: r.remote.clone(),
                session: None,
                window: None,
                label: format!("{} ({} link{})", r.remote, r.links.len(), if r.links.len() == 1 { "" } else { "s" }),
                state: worst,
                marker: false,
            });
            for s in &r.sessions {
                out.push(TreeRow {
                    kind: RowKind::Session { id: s.info.id },
                    depth: 1,
                    remote: r.remote.clone(),
                    session: Some(s.info.name.clone()),
                    window: None,
                    label: format!("{} ({} win, {} att)", s.info.name, s.info.windows, s.info.attached),
                    state: s.linked,
                    marker: s.linked.is_some(),
                });
                for w in &s.windows {
                    out.push(TreeRow {
                        kind: RowKind::Window { id: w.id },
                        depth: 2,
                        remote: r.remote.clone(),
                        session: Some(s.info.name.clone()),
                        window: Some(w.id),
                        label: format!("{}:{} @{} ({} pane{})", w.index, w.name, w.id, w.panes, if w.panes == 1 { "" } else { "s" }),
                        state: None,
                        marker: w.active,
                    });
                }
            }
        }
        out
    }
}

impl WindowManager {
    /// The remotes -> sessions -> windows tree of every linked remote (same-host links merged).
    pub fn tmux_tree(&self) -> TmuxTree {
        let mut tree = TmuxTree::default();
        for v in self.link_views() {
            let Some(t) = v.link.target.as_ref() else { continue };
            let dest = sanitize_display(t.dest(), LABEL_CAP);
            let link = TreeLink {
                session: sanitize_display(&t.session, LABEL_CAP),
                state: v.link.machine.state().as_str(),
                primary_pane: v.link.primary_pane,
                panes: v.bridge.mapped_panes().len(),
            };
            let connected = matches!(v.link.machine.state(), LinkState::Connected { .. });
            let idx = tree.remotes.iter().position(|r| r.remote == dest).unwrap_or_else(|| {
                tree.remotes.push(TreeRemote { remote: dest.clone(), links: Vec::new(), sessions: Vec::new(), refreshed_ms: None });
                tree.remotes.len() - 1
            });
            let remote = &mut tree.remotes[idx];
            remote.links.push(link.clone());
            let inv = &v.link.inventory;
            // The freshest inventory of a host wins; a connected link beats a stale one.
            let better = remote.refreshed_ms.is_none_or(|old| inv.refreshed_ms.is_some_and(|n| n >= old) && (connected || remote.sessions.is_empty()));
            if inv.refreshed_ms.is_some() && better {
                remote.refreshed_ms = inv.refreshed_ms;
                remote.sessions = inv
                    .sessions
                    .iter()
                    .map(|s| TreeSession {
                        info: s.clone(),
                        linked: None,
                        windows: inv.windows_of(s.id).into_iter().cloned().collect(),
                    })
                    .collect();
            }
        }
        // Link state per session, and links to sessions the inventory has not listed (yet).
        for r in &mut tree.remotes {
            for l in r.links.clone() {
                match r.sessions.iter_mut().find(|s| s.info.name == l.session) {
                    Some(s) => s.linked = Some(l.state),
                    None => r.sessions.push(TreeSession {
                        info: SessionInfo { id: usize::MAX, name: l.session.clone(), windows: 0, attached: 0 },
                        linked: Some(l.state),
                        windows: Vec::new(),
                    }),
                }
            }
        }
        tree
    }

    /// Flattened rows of [`WindowManager::tmux_tree`].
    pub fn tmux_tree_rows(&self) -> Vec<TreeRow> {
        self.tmux_tree().rows()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::inventory::RemoteInventory;

    fn feed(wm: &mut WindowManager, idx: usize, sessions: &[&str], windows: &[&str]) {
        wm.with_slot(idx, |wm| {
            let mut inv = RemoteInventory::default();
            inv.apply_sessions(&sessions.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 1);
            inv.apply_windows(&windows.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 1);
            wm.tmux_link.inventory = inv;
        });
    }

    #[test]
    fn tree_groups_sessions_and_windows_per_remote_without_cross_talk() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
        wm.connect_ssh_tmux("me@beta", "ops", vec![]).unwrap();
        let ia = wm.slot_of_target("me@alpha", "main").unwrap();
        let ib = wm.slot_of_target("me@beta", "ops").unwrap();
        feed(&mut wm, ia, &["$0 1 1 main", "$1 1 0 scratch"], &["$0 @0 0 1 1 sh", "$1 @5 0 1 2 top"]);
        feed(&mut wm, ib, &["$0 2 1 ops"], &["$0 @0 0 1 1 logs", "$0 @1 1 0 1 db"]);
        let tree = wm.tmux_tree();
        assert_eq!(tree.remotes.len(), 2);
        let a = tree.remotes.iter().find(|r| r.remote == "me@alpha").unwrap();
        let b = tree.remotes.iter().find(|r| r.remote == "me@beta").unwrap();
        assert_eq!(a.sessions.iter().map(|s| s.info.name.as_str()).collect::<Vec<_>>(), ["main", "scratch"]);
        assert_eq!(b.sessions.len(), 1);
        assert_eq!(b.sessions[0].windows.len(), 2);
        assert_eq!(a.sessions[1].windows[0].name, "top");
        assert_eq!(a.sessions[0].linked, Some("connecting"));
        assert_eq!(a.sessions[1].linked, None);
        let rows = tree.rows();
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Remote).count(), 2);
        assert!(rows.iter().any(|r| r.window == Some(5) && r.remote == "me@alpha" && r.depth == 2));
    }

    #[test]
    fn linked_session_missing_from_inventory_still_listed() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
        let rows = wm.tmux_tree_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].session.as_deref(), Some("main"));
    }
}
