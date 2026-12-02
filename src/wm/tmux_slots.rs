//! Several remote tmux links at once (remote tmux manager).
//!
//! The `WindowManager` keeps ONE active link record (`tmux_link`, `tmux_bridge`,
//! `tmux_control`) that all single-link code in `tmux_link.rs` / `tmux_io.rs` /
//! `tmux_flow.rs` operates on, plus a parked `Vec<LinkSlot>` for every further remote. A
//! parked slot is swapped into the active fields for the duration of one operation
//! ([`WindowManager::with_slot`]) and swapped back, so each remote keeps its own state
//! machine, reconnect backoff, command queue, reply FIFO and hydrate: nothing is shared and
//! nothing can leak between remotes. Slot index 0 is the active record, `i + 1` is
//! `link_slots[i]`.

use crate::pane::PaneId;
use crate::tmux::link::{LinkMachine, LinkState, TmuxLinkState};
use crate::tmux::{TmuxControlBridge, TmuxControlSubprocess};
use crate::wm::WindowManager;

/// A parked link: everything the active fields hold for one remote.
#[derive(Default)]
pub struct LinkSlot {
    pub(crate) link: TmuxLinkState,
    pub(crate) bridge: TmuxControlBridge,
    pub(crate) control: Option<TmuxControlSubprocess>,
}

/// Read-only view of one slot (active or parked).
pub struct LinkView<'a> {
    /// Slot index: 0 is the active record.
    pub index: usize,
    pub link: &'a TmuxLinkState,
    pub bridge: &'a TmuxControlBridge,
    pub control: Option<&'a TmuxControlSubprocess>,
}

impl LinkView<'_> {
    /// `dest/session` of the slot (`None` for an empty record).
    pub fn badge(&self) -> Option<String> {
        self.link.target.as_ref().map(|t| t.badge())
    }

    /// `true` when bilterm pane `id` belongs to this remote (primary, mapped, stale or orphan).
    pub fn owns(&self, id: PaneId) -> bool {
        self.link.primary_pane == Some(id)
            || self.bridge.bilterm_to_tmux.contains_key(&id)
            || self.bridge.stale_panes().contains(&id)
            || self.link.orphans.contains(&id)
    }
}

impl WindowManager {
    /// Views of every slot that has a target, active first.
    pub fn link_views(&self) -> Vec<LinkView<'_>> {
        let mut out = self.link_views_all();
        out.retain(|v| v.link.target.is_some());
        out
    }

    /// Views of every slot including an active record without a target (a bare local
    /// `tmux -CC` attach has a bridge but no link).
    pub fn link_views_all(&self) -> Vec<LinkView<'_>> {
        let mut out = Vec::with_capacity(1 + self.link_slots.len());
        out.push(LinkView {
            index: 0,
            link: &self.tmux_link,
            bridge: &self.tmux_bridge,
            control: self.tmux_control.as_ref(),
        });
        for (i, s) in self.link_slots.iter().enumerate() {
            out.push(LinkView { index: i + 1, link: &s.link, bridge: &s.bridge, control: s.control.as_ref() });
        }
        out
    }

    /// The slot view that owns pane `id`, if any.
    pub fn link_view_of_pane(&self, id: PaneId) -> Option<LinkView<'_>> {
        self.link_views().into_iter().find(|v| v.owns(id))
    }

    /// Slot index of the remote that owns pane `id`.
    pub(crate) fn slot_of_pane(&self, id: PaneId) -> Option<usize> {
        self.link_view_of_pane(id).map(|v| v.index)
    }

    /// Slot index of `dest` + `session` (exact).
    pub(crate) fn slot_of_target(&self, dest: &str, session: &str) -> Option<usize> {
        self.link_views()
            .into_iter()
            .find(|v| v.link.target.as_ref().is_some_and(|t| t.dest() == dest && t.session == session))
            .map(|v| v.index)
    }

    fn swap_parked(&mut self, i: usize) {
        let slot = &mut self.link_slots[i];
        std::mem::swap(&mut self.tmux_link, &mut slot.link);
        std::mem::swap(&mut self.tmux_bridge, &mut slot.bridge);
        std::mem::swap(&mut self.tmux_control, &mut slot.control);
    }

    /// Runs `f` with slot `idx` swapped into the active fields. `f` must not add or remove
    /// slots. An out-of-range index runs on the active record.
    pub(crate) fn with_slot<R>(&mut self, idx: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        if idx == 0 || idx > self.link_slots.len() {
            return f(self);
        }
        self.swap_parked(idx - 1);
        let r = f(self);
        self.swap_parked(idx - 1);
        r
    }

    /// Parks the active record (when it is in use) and installs a fresh one that inherits the
    /// reconnect policy, clock and a clone of the connector.
    pub(crate) fn begin_new_slot(&mut self) {
        if self.tmux_link.target.is_none() {
            return;
        }
        let fresh = TmuxLinkState {
            machine: LinkMachine::new(self.tmux_link.machine.policy().clone()),
            connector: self.tmux_link.connector.as_ref().and_then(|c| c.boxed_clone()),
            epoch: self.tmux_link.epoch,
            ..TmuxLinkState::default()
        };
        let parked = LinkSlot {
            link: std::mem::replace(&mut self.tmux_link, fresh),
            bridge: std::mem::take(&mut self.tmux_bridge),
            control: self.tmux_control.take(),
        };
        self.link_slots.push(parked);
    }

    /// Ticks every slot; parked slots whose link was forgotten are dropped.
    pub(crate) fn tick_all_links(&mut self, now_ms: u64) -> bool {
        let mut changed = self.tick_one_link(now_ms);
        let mut i = 0;
        while i < self.link_slots.len() {
            changed |= self.with_slot(i + 1, |wm| wm.tick_one_link(now_ms));
            if self.link_slots[i].link.target.is_none() {
                self.drop_parked_slot(i);
                changed = true;
            } else {
                i += 1;
            }
        }
        changed
    }

    /// Removes a parked slot; its panes stay as plain panes without a remote.
    fn drop_parked_slot(&mut self, i: usize) {
        let slot = self.link_slots.remove(i);
        let mut ids: Vec<PaneId> = slot.bridge.bilterm_to_tmux.keys().copied().collect();
        ids.extend(slot.link.primary_pane);
        for id in ids {
            if let Some(p) = self.panes.get_mut(&id) {
                p.set_remote_input_tap(false);
                p.set_link_raw_input(false);
                p.set_link_banner(None);
            }
        }
    }

    /// Drops parked slots whose fleet node is gone (called before connecting).
    pub(crate) fn reap_forgotten_slots(&mut self) {
        let mut i = 0;
        while i < self.link_slots.len() {
            let gone = self.link_slots[i]
                .link
                .fleet_node
                .as_ref()
                .is_some_and(|n| !self.fleet.nodes.contains_key(n));
            if gone {
                self.drop_parked_slot(i);
            } else {
                i += 1;
            }
        }
    }

    /// Drops the parked slot (not the active record) whose fleet node is `name`; `true` when one
    /// was found. The active record is handled by `tmux_link_forget`.
    pub(crate) fn forget_slot_of_node(&mut self, name: &str) -> bool {
        if let Some(i) = self.link_slots.iter().position(|s| s.link.fleet_node.as_deref() == Some(name)) {
            self.drop_parked_slot(i);
            return true;
        }
        if self.tmux_link.fleet_node.as_deref() == Some(name) {
            self.tmux_link_forget();
            return true;
        }
        false
    }

    /// Resolves the slot an operation targets.
    ///
    /// * `remote` matches a destination, a profile name or a `dest/session` badge.
    /// * With `session`, the slot attached to that session is preferred; otherwise any live
    ///   slot of the remote can run commands for its other sessions.
    /// * Without `remote`, the slot of the focused pane is used, else the only slot.
    pub fn resolve_link_slot(&self, remote: Option<&str>, session: Option<&str>) -> Result<usize, String> {
        let views = self.link_views();
        if views.is_empty() {
            return Err("no remote tmux link (use :ssh-tmux <dest> [session])".to_string());
        }
        let candidates: Vec<&LinkView<'_>> = match remote {
            Some(r) => views
                .iter()
                .filter(|v| {
                    v.link.target.as_ref().is_some_and(|t| {
                        t.dest() == r || t.profile.name == r || t.badge() == r
                    })
                })
                .collect(),
            None => match self.link_view_of_pane(self.active_pane_id()) {
                Some(focused) => {
                    let dest = focused.link.target.as_ref().map(|t| t.dest().to_string());
                    views.iter().filter(|v| v.link.target.as_ref().map(|t| t.dest().to_string()) == dest).collect()
                }
                None if views.len() == 1 => views.iter().collect(),
                None => {
                    return Err("several remotes are linked: name one with -r <dest> (see :tmux list)".to_string());
                }
            },
        };
        if candidates.is_empty() {
            return Err(format!("no tmux link to '{}' (see :tmux list)", crate::vt::sanitize_display(remote.unwrap_or(""), 60)));
        }
        let live = |v: &&&LinkView<'_>| matches!(v.link.machine.state(), LinkState::Connected { .. });
        if let Some(s) = session {
            if let Some(v) = candidates.iter().find(|v| v.link.target.as_ref().is_some_and(|t| t.session == s)) {
                return Ok(v.index);
            }
        } else if remote.is_none()
            && let Some(focused) = self.link_view_of_pane(self.active_pane_id())
        {
            return Ok(focused.index);
        }
        candidates
            .iter()
            .find(live)
            .or_else(|| candidates.first())
            .map(|v| v.index)
            .ok_or_else(|| "no tmux link".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_remotes_get_two_slots_with_their_own_identity() {
        let mut wm = WindowManager::new_headless(24, 80);
        let a = wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
        let b = wm.connect_ssh_tmux("me@beta", "main", vec![]).unwrap();
        assert_ne!(a, b);
        assert_eq!(wm.link_views().len(), 2);
        let ba = wm.link_view_of_pane(a).unwrap().badge();
        let bb = wm.link_view_of_pane(b).unwrap().badge();
        assert_eq!(ba.as_deref(), Some("me@alpha/main"));
        assert_eq!(bb.as_deref(), Some("me@beta/main"));
        assert!(wm.pane(a).unwrap().title().contains("me@alpha/main"));
        assert!(wm.pane(b).unwrap().title().contains("me@beta/main"));
    }

    #[test]
    fn same_host_two_sessions_are_distinct_and_same_target_is_refused_when_active() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.connect_ssh_tmux("me@alpha", "one", vec![]).unwrap();
        wm.connect_ssh_tmux("me@alpha", "two", vec![]).unwrap();
        assert_eq!(wm.link_views().len(), 2);
        let err = wm.connect_ssh_tmux("me@alpha", "one", vec![]).unwrap_err().to_string();
        assert!(err.contains("already active"), "{err}");
        assert_eq!(wm.link_views().len(), 2);
    }

    #[test]
    fn resolve_prefers_session_then_focused_pane() {
        let mut wm = WindowManager::new_headless(24, 80);
        let a = wm.connect_ssh_tmux("me@alpha", "one", vec![]).unwrap();
        wm.connect_ssh_tmux("me@beta", "two", vec![]).unwrap();
        let i = wm.resolve_link_slot(Some("me@alpha"), Some("one")).unwrap();
        assert_eq!(wm.link_views().iter().find(|v| v.index == i).unwrap().badge().as_deref(), Some("me@alpha/one"));
        assert!(wm.resolve_link_slot(Some("nope"), None).is_err());
        wm.focus_and_raise(a);
        let j = wm.resolve_link_slot(None, None).unwrap();
        assert_eq!(wm.link_views().iter().find(|v| v.index == j).unwrap().badge().as_deref(), Some("me@alpha/one"));
    }
}
