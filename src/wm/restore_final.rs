//! The final snapshot of a clean end, and resuming it (R5). Child module of `resilience`.
//!
//! The snapshot is taken while the children are still alive, written synchronously (after the
//! background writer has drained, so no older checkpoint lands on top) and tagged
//! `quit_reason = "clean-quit"`. Only a snapshot with that tag is resumed by a normal start.

use super::*;
use crate::config::restore::RestoreMode;

/// A window whose program has already ended keeps the command and conversation `previous` knew.
pub(super) fn keep_ended(
    panes: &std::collections::BTreeMap<crate::pane::PaneId, crate::pane::CompositePane>,
    snap: &mut SavedWorkspaceSession,
    previous: Option<&SavedWorkspaceSession>,
) {
    for sp in &mut snap.panes {
        let ended = panes.get(&sp.id).is_some_and(|p| p.has_exited() || p.held_exited_shell().is_some());
        if let Some(old) = previous.filter(|_| ended).and_then(|s| s.panes.iter().find(|o| o.id == sp.id)) {
            sp.running_command = sp.running_command.take().or_else(|| old.running_command.clone());
            sp.agent = sp.agent.take().or_else(|| old.agent.clone());
        }
    }
}

/// Value of `quit_reason` on a final snapshot.
pub(in crate::wm) const CLEAN_QUIT: &str = "clean-quit";

impl WindowManager {
    /// Turns `snap` into a final snapshot: tagged, not mid-wave, and a window whose program has
    /// already ended keeps the command and conversation `previous` knew for it.
    pub(in crate::wm) fn mark_clean_quit(&self, snap: &mut SavedWorkspaceSession, previous: Option<&SavedWorkspaceSession>) {
        snap.quit_reason = Some(CLEAN_QUIT.to_string());
        snap.mid_wave = false;
        keep_ended(&self.panes, snap, previous);
    }

    /// Writes the final snapshot once, for the workspace that owns its session. Skipped when
    /// every terminal has ended by itself: that is an intentional end, not something to resume.
    pub fn write_final_snapshot(&mut self) -> bool {
        if !self.resilience.owns_session || self.resilience.final_snapshot.is_some() {
            return false;
        }
        // Every live session, before the active-session rules below.
        self.resilience.worker = None;
        if let Some(t) = self.resilience.worker_thread.take() {
            let _ = t.join();
        }
        self.write_final_restore_set();
        if self.resilience.last_session_ended || (self.all_panes_exited() && !self.is_session_empty()) {
            return false;
        }
        let Some(path) = self.checkpoint_path() else { return false };
        let previous = read_with_backup(&path, &|t| parse_session(t).is_some()).ok().and_then(|(t, _)| parse_session(&t));
        let mut snap = Box::new(self.snapshot_session(&sanitize(&self.config.history_session)));
        self.mark_clean_quit(&mut snap, previous.as_ref());
        let ok = write_snapshot(&path, &snap);
        self.resilience.final_snapshot = Some((path, snap));
        ok
    }

    /// Records the processes a quit hand-off kept running, so they are not started a second time.
    pub(in crate::wm) fn final_snapshot_held(&mut self, pids: &[u32]) {
        if let Some((path, snap)) = self.resilience.final_snapshot.as_mut() {
            snap.held_pids = pids.to_vec();
            write_snapshot(path, snap);
        }
        self.restore_set_held(pids);
    }

    /// Restores the final snapshot of the previous run, if it left one and its terminals ended.
    pub(super) fn resume_clean_quit(&mut self, sess: &str) -> Option<String> {
        if self.config.restore.mode == RestoreMode::Off {
            return None;
        }
        let path = self.checkpoint_path()?;
        let (text, _) = read_with_backup(&path, &|t| parse_session(t).is_some()).ok()?;
        let snap = parse_session(&text).filter(|s| s.quit_reason.as_deref() == Some(CLEAN_QUIT))?;
        let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        // After a reboot the saved pids mean nothing.
        if still_held(&snap, age) {
            return None;
        }
        // Nothing was reattached or restored, so the windows here are untouched startup shells.
        let panes = self.apply_saved_session_snapshot(&snap);
        Some(format!("Resumed session '{sess}' from the last quit: {panes} pane(s) (:restore status)"))
    }
}

/// Whether the programs of `snap` (saved `age` ago) still run in a background host.
pub(super) fn still_held(snap: &SavedWorkspaceSession, age: Option<std::time::Duration>) -> bool {
    // After a reboot the saved pids mean nothing.
    let rebooted = matches!((age, crate::wm::restore_sys::uptime_secs()), (Some(a), Some(u)) if a.as_secs() > u);
    !rebooted && snap.held_pids.iter().any(|p| crate::daemon::supervisor::check_pid_alive(*p))
}

fn write_snapshot(path: &Path, snap: &SavedWorkspaceSession) -> bool {
    if let Some(dir) = path.parent() {
        let _ = crate::secure_fs::create_private_dir_all(dir);
    }
    let done = toml::to_string_pretty(snap)
        .map_err(|e| e.to_string())
        .and_then(|t| write_private_file_durable(path, t.as_bytes()).map_err(|e| e.to_string()));
    if let Err(e) = &done {
        tracing::warn!(error = %e, "final snapshot write failed");
    }
    done.is_ok()
}
