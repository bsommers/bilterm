//! Auto-reattach (unix): starting the interactive UI pulls the live terminals of a kept host back
//! into the new UI, so quitting only ever stops the UI (`daemon::quit_handoff` is the other half).
//!
//! Discovery lists live `kept-*` session hosts through the daemon registry (dead entries are
//! pruned there). The newest one is asked, over its private control socket, to transfer every
//! session to a `--takeover`-style listener bound by the UI (`session.transfer {takeover, retire}`);
//! the PTY master fds travel over `SCM_RIGHTS`, so every shell keeps its PID and nothing is
//! signalled. The kept host retires afterwards, so at most one keeper exists at any time: a later
//! quit starts a fresh `kept-<pid>` and the consumed one is already gone.

use std::path::PathBuf;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::mpsc;
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use super::transfer::{serve_connection, SocketKind, TransferListener};
use crate::wm::WindowManager;

/// Name prefix of the hosts quit starts (`quit_handoff::keeper_name`).
pub const KEPT_PREFIX: &str = "kept-";
/// How long the UI waits for a kept host to deliver its sessions.
#[cfg(unix)]
const ADOPT_DEADLINE: Duration = Duration::from_secs(30);

/// A live kept host that could be reattached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptHost {
    pub name: String,
    pub pid: u32,
    pub started_at_ms: u64,
    /// Control (JSON-RPC) socket.
    pub socket: PathBuf,
}

/// What a reattach brought back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReattachReport {
    pub host: String,
    pub sessions: Vec<String>,
    pub panes: usize,
    pub pids: Vec<u32>,
    /// Other live kept hosts that were left alone (`bilterm attach <name>` reaches them).
    pub others: Vec<String>,
}

impl ReattachReport {
    /// One-line status text for the status bar.
    pub fn message(&self) -> String {
        let mut m = format!(
            "Reattached {} terminal(s) in {} session(s) from background host '{}' (same shells, nothing restarted)",
            self.panes,
            self.sessions.len(),
            self.host
        );
        if !self.others.is_empty() {
            m.push_str(&format!("; other kept host(s) still running: {} (bilterm attach <name>)", self.others.join(", ")));
        }
        m
    }
}

/// True for a socket that only we can reach: a socket file owned by us with no group/other bits.
#[cfg(unix)]
fn socket_is_private(path: &Path) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    meta.file_type().is_socket() && meta.uid() == crate::secure_fs::current_euid() && meta.mode() & 0o077 == 0
}

/// Live kept hosts, newest first. Liveness comes from the daemon registry, which verifies the pid
/// and prunes entries of dead hosts (and their stale sockets); a host whose control socket is not
/// a private same-uid socket, or that is not a PTY host, is ignored.
#[cfg(unix)]
pub fn discover_kept_hosts(runtime_dir: &Path) -> Vec<KeptHost> {
    let me = std::process::id();
    let mut out: Vec<KeptHost> = super::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .filter(|e| e.name.starts_with(KEPT_PREFIX) && e.pid != me && e.host_ptys == Some(true))
        .filter(|e| crate::secure_fs::validate_safe_name(&e.name).is_ok())
        .filter_map(|e| {
            let socket = super::process::running_daemon_socket_in(runtime_dir, &e.name)?;
            socket_is_private(&socket).then_some(KeptHost { name: e.name, pid: e.pid, started_at_ms: e.started_at_ms, socket })
        })
        .collect();
    out.sort_by(|a, b| b.started_at_ms.cmp(&a.started_at_ms).then(b.pid.cmp(&a.pid)));
    out
}

/// Pulls every session of `host` into `wm` (replacing its pristine startup session).
#[cfg(unix)]
pub fn adopt_from(wm: &mut WindowManager, runtime_dir: &Path, host: &KeptHost) -> Result<ReattachReport, String> {
    let me = format!("ui-{}", std::process::id());
    let listener = TransferListener::bind(runtime_dir, &me, SocketKind::Takeover).map_err(|e| format!("cannot listen for the transfer: {e}"))?;
    wm.set_transfer_receiver(true);
    let (tx, rx) = mpsc::channel();
    let (sock, params) = (host.socket.clone(), format!("{{\"all\":true,\"to\":\"{me}\",\"takeover\":true,\"retire\":true}}"));
    std::thread::Builder::new()
        .name("reattach-rpc".into())
        .spawn(move || {
            let _ = tx.send(super::restart_live::rpc_call(&sock, "session.transfer", &params, ADOPT_DEADLINE));
        })
        .map_err(|e| e.to_string())?;
    let end = Instant::now() + ADOPT_DEADLINE;
    let mut result = Err("the kept host did not deliver its sessions in time".to_string());
    while Instant::now() < end {
        if let Some(stream) = listener.accept_blocking(Duration::from_millis(100)) {
            match serve_connection(wm, stream, SocketKind::Takeover) {
                Ok(Some((names, _))) => {
                    result = Ok(names);
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        if let Ok(Err(e)) = rx.try_recv() {
            result = Err(e);
            break;
        }
    }
    wm.set_transfer_receiver(false);
    let sessions = result?;
    let reply = rx.recv_timeout(Duration::from_secs(5)).ok().and_then(Result::ok);
    let list = |k: &str| reply.as_ref().and_then(|v| v.get(k)).and_then(|a| a.as_array().map(<[_]>::to_vec)).unwrap_or_default();
    let pids: Vec<u32> = list("pids").iter().filter_map(|x| x.as_i64().map(|n| n as u32)).collect();
    let panes = reply.as_ref().and_then(|v| v.get("panes")).and_then(crate::api::json::JsonValue::as_i64).map_or(pids.len(), |n| n as usize);
    Ok(ReattachReport { host: host.name.clone(), sessions, panes, pids, others: Vec::new() })
}

/// Startup entry: reattach to the newest live kept host, if any. `Ok(None)` when none exists.
#[cfg(unix)]
pub fn reattach_to_kept_host(wm: &mut WindowManager, runtime_dir: &Path) -> Result<Option<ReattachReport>, String> {
    let hosts = discover_kept_hosts(runtime_dir);
    let Some((newest, rest)) = hosts.split_first() else { return Ok(None) };
    let mut report = adopt_from(wm, runtime_dir, newest)?;
    report.others = rest.iter().map(|h| h.name.clone()).collect();
    Ok(Some(report))
}

/// Outcome of the startup attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupReattach {
    /// The workspace now shows the kept host's sessions.
    pub reattached: bool,
    /// Status-bar text (success summary or why the attempt failed).
    pub message: Option<String>,
}

/// Interactive startup: reattach to a kept host when one is live, never failing the start.
#[cfg(unix)]
pub fn reattach_at_startup(wm: &mut WindowManager) -> StartupReattach {
    let none = StartupReattach { reattached: false, message: None };
    let Ok(dir) = super::supervisor::resolve_runtime_dir() else { return none };
    match reattach_to_kept_host(wm, &dir) {
        Ok(Some(r)) => StartupReattach { reattached: true, message: Some(r.message()) },
        Ok(None) => none,
        Err(e) => StartupReattach { reattached: false, message: Some(format!("Could not reattach to a kept host ({e}); started a fresh workspace")) },
    }
}

/// Windows has no PTY handoff (ConPTY handles cannot be passed between processes).
#[cfg(not(unix))]
pub fn reattach_at_startup(_wm: &mut WindowManager) -> StartupReattach {
    StartupReattach { reattached: false, message: None }
}
