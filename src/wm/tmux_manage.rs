//! Remote tmux manager core: runs `RemoteTmuxOp` against the link slots and keeps each
//! remote's session/window inventory fresh (see `docs/plans/remote-tmux-manager.md`).
//!
//! Every mutation is one tmux command written to the control channel of exactly one slot, so a
//! command for remote A can never reach remote B. Names are validated before they are placed on
//! a tmux command line; tmux ids are numbers parsed from `@N`.

use crate::tmux::hydrate::{Reply, ReplyKind};
use crate::tmux::inventory::{self as inv, validate_session_name, validate_window_name};
use crate::tmux::link::{LINK_SESSION_DEFAULT, LinkState};
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp};

/// Minimum spacing between inventory refreshes of one remote.
const REFRESH_DEBOUNCE_MS: u64 = 300;

impl WindowManager {
    /// Executes a direct operation (everything except `List`, which the colon executor renders as
    /// data, and the manager window ops); `Ok` is a one-line status.
    pub fn remote_tmux_exec(&mut self, op: &RemoteTmuxOp) -> Result<String, String> {
        match op {
            RemoteTmuxOp::Refresh { remote } => {
                let slots = match remote {
                    Some(r) => vec![self.resolve_link_slot(Some(r), None)?],
                    None => self.link_views().iter().map(|v| v.index).collect(),
                };
                if slots.is_empty() {
                    return Err("no remote tmux link (use :ssh-tmux <dest> [session])".to_string());
                }
                for i in &slots {
                    self.with_slot(*i, |wm| {
                        wm.tmux_link.inventory.wanted = true;
                        wm.tmux_link.inventory.dirty = true;
                    });
                }
                Ok(format!("Refreshing {} remote tmux link(s)", slots.len()))
            }
            RemoteTmuxOp::NewWindow { at, name } => {
                if let Some(n) = name {
                    validate_window_name(n)?;
                }
                let idx = self.live_slot(at)?;
                let own = self.with_slot(idx, |wm| wm.tmux_link.target.as_ref().map(|t| t.session.clone()));
                let session = at.session.as_deref().filter(|s| Some(*s) != own.as_deref());
                if let Some(s) = session {
                    validate_session_name(s)?;
                }
                let cmd = inv::new_window_cmd(session, name.as_deref());
                self.with_slot(idx, |wm| {
                    if session.is_none() {
                        // The new window appears as a pane of this remote: focus it when it maps.
                        wm.tmux_link.aux.notes.insert("focus_new".to_string(), "1".to_string());
                    }
                    wm.send_remote_cmd(cmd);
                });
                Ok(format!("New tmux window requested on {}", self.slot_label(idx)))
            }
            RemoteTmuxOp::Split { horizontal } => {
                let pane = self.active_pane_id();
                let idx = self.slot_of_pane(pane).ok_or("focused pane is not a remote tmux pane")?;
                self.ensure_live(idx)?;
                let sent = self.with_slot(idx, |wm| {
                    wm.tmux_link.aux.notes.insert("focus_new".to_string(), "1".to_string());
                    wm.tmux_bridge.queue_split(pane, *horizontal).is_some()
                });
                if sent {
                    Ok(format!("Split requested on {}", self.slot_label(idx)))
                } else {
                    Err("focused pane is not mapped to a remote tmux pane yet".to_string())
                }
            }
            RemoteTmuxOp::NewSession { remote, name, detach } => {
                validate_session_name(name)?;
                let idx = self.resolve_link_slot(remote.as_deref(), None)?;
                if *detach {
                    self.ensure_live(idx)?;
                    let cmd = inv::new_session_cmd(name);
                    self.with_slot(idx, |wm| wm.send_remote_cmd(cmd));
                    return Ok(format!("Session '{name}' requested on {}", self.slot_label(idx)));
                }
                let target = self.with_slot(idx, |wm| wm.tmux_link.target.clone()).ok_or("no tmux link")?;
                if self.slot_of_target(target.dest(), name).is_some() {
                    return Err(format!("already linked to {}/{name}", sanitize_display(target.dest(), 60)));
                }
                let id = self.connect_ssh_tmux(&target.profile.name, name, Vec::new()).map_err(|e| e.to_string())?;
                Ok(format!("Attaching new session '{name}' on {} (pane #{id})", sanitize_display(target.dest(), 60)))
            }
            RemoteTmuxOp::Attach { remote, session } => {
                let s = session.as_deref().unwrap_or(LINK_SESSION_DEFAULT);
                validate_session_name(s)?;
                let id = self.connect_ssh_tmux(remote, s, Vec::new()).map_err(|e| e.to_string())?;
                Ok(format!("Attaching {}/{s} (pane #{id})", sanitize_display(remote, 60)))
            }
            RemoteTmuxOp::Detach { at } => {
                let idx = self.resolve_link_slot(at.remote.as_deref(), at.session.as_deref())?;
                Ok(self.with_slot(idx, |wm| wm.link_disconnect_one()))
            }
            RemoteTmuxOp::KillSession { at } => {
                let s = at.session.as_deref().ok_or("kill-session needs -s <session>")?;
                validate_session_name(s)?;
                let idx = self.live_slot(at)?;
                self.with_slot(idx, |wm| wm.send_remote_cmd(inv::kill_session_cmd(s)));
                Ok(format!("Kill requested for session '{s}' on {}", self.slot_label(idx)))
            }
            RemoteTmuxOp::KillWindow { at, window } => {
                let idx = self.live_slot(at)?;
                self.with_slot(idx, |wm| wm.send_remote_cmd(inv::kill_window_cmd(*window)));
                Ok(format!("Kill requested for window @{window} on {}", self.slot_label(idx)))
            }
            RemoteTmuxOp::RenameSession { at, new } => {
                let s = at.session.as_deref().ok_or("rename-session needs -s <session>")?;
                validate_session_name(s)?;
                validate_session_name(new)?;
                let idx = self.live_slot(at)?;
                self.with_slot(idx, |wm| wm.send_remote_cmd(inv::rename_session_cmd(s, new)));
                Ok(format!("Rename requested: '{s}' -> '{new}'"))
            }
            RemoteTmuxOp::RenameWindow { at, window, new } => {
                validate_window_name(new)?;
                let idx = self.live_slot(at)?;
                self.with_slot(idx, |wm| wm.send_remote_cmd(inv::rename_window_cmd(*window, new)));
                Ok(format!("Rename requested for window @{window}"))
            }
            RemoteTmuxOp::SelectWindow { at, window } => {
                let idx = self.live_slot(at)?;
                self.with_slot(idx, |wm| wm.send_remote_cmd(inv::select_window_cmd(*window)));
                self.focus_window_pane(idx, *window);
                Ok(format!("Selected window @{window} on {}", self.slot_label(idx)))
            }
            other => Err(format!("not a direct tmux operation: {}", other.colon_form())),
        }
    }

    /// `dest/session` of slot `idx` for status lines.
    fn slot_label(&self, idx: usize) -> String {
        self.link_views()
            .iter()
            .find(|v| v.index == idx)
            .and_then(|v| v.badge())
            .map(|b| sanitize_display(&b, 120))
            .unwrap_or_default()
    }

    fn ensure_live(&self, idx: usize) -> Result<(), String> {
        let v = self.link_views();
        let v = v.iter().find(|v| v.index == idx).ok_or("no tmux link")?;
        if matches!(v.link.machine.state(), LinkState::Connected { .. }) {
            Ok(())
        } else {
            Err(format!(
                "link to {} is {}, not connected (:tmux attach / :ssh-tmux reconnect)",
                v.badge().map(|b| sanitize_display(&b, 120)).unwrap_or_default(),
                v.link.machine.state().as_str()
            ))
        }
    }

    /// The connected slot an operation addresses.
    fn live_slot(&self, at: &RemoteRef) -> Result<usize, String> {
        let idx = self.resolve_link_slot(at.remote.as_deref(), at.session.as_deref())?;
        self.ensure_live(idx)?;
        Ok(idx)
    }

    /// Queues one control command on the active record and schedules an inventory refresh.
    pub(crate) fn send_remote_cmd(&mut self, cmd: String) {
        self.queue_tmux_command(cmd, ReplyKind::Ignore);
        self.tmux_link.inventory.wanted = true;
        self.tmux_link.inventory.dirty = true;
    }

    /// Asks every linked remote (or the one named) for its sessions and windows; returns how
    /// many links were asked. The first reply arrives on a later tick.
    pub fn request_tmux_inventory(&mut self, remote: Option<&str>) -> usize {
        let slots: Vec<usize> = match remote {
            Some(r) => self.resolve_link_slot(Some(r), None).into_iter().collect(),
            None => self.link_views().iter().map(|v| v.index).collect(),
        };
        for i in &slots {
            self.with_slot(*i, |wm| wm.tmux_link.inventory.wanted = true);
        }
        slots.len()
    }

    /// Focuses the bilterm pane showing tmux window `window` of slot `idx`, if it is mapped.
    pub(crate) fn focus_window_pane(&mut self, idx: usize, window: usize) {
        let pane = self.link_views().iter().find(|v| v.index == idx).and_then(|v| {
            v.bridge.window_panes(window).into_iter().find_map(|t| v.bridge.tmux_to_bilterm.get(&t).copied())
        });
        if let Some(p) = pane {
            self.focus_and_raise(p);
        }
    }

    /// Queues `list-sessions` + `list-windows -a` when needed (first connect, session/window
    /// events, after a mutation); applies a session rename of the attached session.
    pub(crate) fn pump_inventory(&mut self, now_ms: u64) {
        let generation = self.tmux_link.generation;
        if self.tmux_link.inventory.generation != generation {
            self.tmux_link.inventory.generation = generation;
            self.tmux_link.inventory.pending = 0;
            self.tmux_link.inventory.refreshed_ms = None;
            self.tmux_link.inventory.queued_ms = None;
        }
        if let Some(new) = self.tmux_bridge.renamed_session.take()
            && let Some(t) = self.tmux_link.target.as_mut()
        {
            t.session = new;
            let badge = t.badge();
            self.tmux_bridge.set_badge(Some(badge));
        }
        if !matches!(self.tmux_link.machine.state(), LinkState::Connected { .. }) || self.tmux_control.is_none() {
            self.tmux_link.inventory.pending = 0;
            return;
        }
        let event = std::mem::take(&mut self.tmux_bridge.inventory_dirty);
        if !self.tmux_link.inventory.wanted {
            return;
        }
        let dirty = event | self.tmux_link.inventory.dirty;
        let stale = self.tmux_link.inventory.refreshed_ms.is_none() && self.tmux_link.inventory.queued_ms.is_none();
        if !(dirty || stale) || self.tmux_link.inventory.pending > 0 {
            if dirty {
                self.tmux_link.inventory.dirty = true;
            }
            return;
        }
        if self.tmux_link.inventory.queued_ms.is_some_and(|q| now_ms.saturating_sub(q) < REFRESH_DEBOUNCE_MS) {
            self.tmux_link.inventory.dirty = true;
            return;
        }
        self.tmux_link.inventory.dirty = false;
        self.tmux_link.inventory.queued_ms = Some(now_ms);
        self.tmux_link.inventory.pending = 2;
        self.queue_tmux_command(inv::LIST_SESSIONS_CMD, ReplyKind::ListSessions);
        self.queue_tmux_command(inv::LIST_WINDOWS_CMD, ReplyKind::ListWindows);
    }

    /// Applies a `list-sessions` / `list-windows -a` reply to the active record's inventory.
    pub(crate) fn apply_inventory_reply(&mut self, reply: &Reply, now_ms: u64) {
        let i = &mut self.tmux_link.inventory;
        match (reply.kind, reply.ok) {
            (ReplyKind::ListSessions, true) => i.apply_sessions(&reply.lines, now_ms),
            (ReplyKind::ListWindows, true) => i.apply_windows(&reply.lines, now_ms),
            _ => i.pending = i.pending.saturating_sub(1),
        }
    }
}
