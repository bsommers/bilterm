//! Quit hands live terminals to a background session host instead of hanging them up (unix).
//!
//! The interactive UI process owns its PTY masters. Closing a master makes the kernel (and our
//! pane reaper) SIGHUP the shell and everything it started, so a plain quit used to end every
//! program. Instead, on quit we start a fresh `--host-ptys --takeover` daemon and pass every
//! transferable session's master fds to it over `SCM_RIGHTS` (`daemon::transfer`): same PIDs, no
//! signal, no byte lost. Reattach with `bilterm attach <name>`; stop with `bilterm daemon stop <name>`.

use std::path::Path;

#[cfg(unix)]
use super::transfer::{self, SocketKind, TransferOpts};
use crate::wm::WindowManager;

/// What a quit handoff moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffReport {
    pub daemon: String,
    pub sessions: Vec<String>,
    pub panes: usize,
    pub pids: Vec<u32>,
}

/// Name of the keeper daemon for the quitting process (unique per process, valid per `validate_safe_name`).
pub fn keeper_name(pid: u32) -> String {
    format!("kept-{pid}")
}

/// Moves every session whose windows all have a live local PTY to a new background host.
/// `Ok(None)` when there is nothing to keep. On `Err` every PTY is exactly as before.
#[cfg(unix)]
pub fn hand_off_sessions(wm: &mut WindowManager, runtime_dir: &Path) -> Result<Option<HandoffReport>, String> {
    let names = wm.transferable_session_names();
    if names.is_empty() {
        return Ok(None);
    }
    let name = keeper_name(std::process::id());
    crate::secure_fs::validate_safe_name(&name)?;
    let mut child = super::restart_live::spawn_takeover_opts(runtime_dir, &name, true)?;
    let take_sock = transfer::socket_path_in(runtime_dir, &name, SocketKind::Takeover)?;
    if let Err(e) = super::restart_live::wait_takeover_socket(&mut child, &take_sock) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    // The shells keep our control-socket paths in their environment: leave them for the next UI,
    // before the keeper can be adopted (`api::stable_socket`).
    let _ = crate::api::stable_socket::record_for_keeper(runtime_dir, &name);
    match transfer::transfer_sessions_with(wm, &names, &take_sock, true, TransferOpts::default(), WindowManager::commit_transfer_on_exit) {
        Ok(r) => Ok(Some(HandoffReport { daemon: name, sessions: r.sessions, panes: r.panes, pids: r.pids })),
        Err(e) => {
            crate::api::stable_socket::forget_keeper(runtime_dir, &name);
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

#[cfg(not(unix))]
pub fn hand_off_sessions(_wm: &mut WindowManager, _runtime_dir: &Path) -> Result<Option<HandoffReport>, String> {
    Ok(None)
}
