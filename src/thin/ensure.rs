//! `ensure_host`: start (or find) the per-user supervised, detached host `main` that a thin
//! client attaches to. Race-safe: concurrent launches serialize on an advisory lock, the first
//! one spawns, the rest find it running and share it.

use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::daemon::supervisor::{ensure_started_exe_full, MemoryLimits, RestartMode};

/// Name of the per-user host every thin client shares.
pub const HOST_NAME: &str = "main";
const LOCK_WAIT: Duration = Duration::from_secs(20);
const SOCKET_WAIT: Duration = Duration::from_secs(8);
const BACKOFF_WAIT: Duration = Duration::from_secs(10);

/// Held while a launcher decides whether to spawn the host; released on drop.
struct EnsureLock(std::fs::File);

impl EnsureLock {
    fn acquire(runtime_dir: &Path, name: &str) -> io::Result<Self> {
        let dir = runtime_dir.join("daemons");
        crate::secure_fs::ensure_private_dir(&dir)?;
        crate::secure_fs::validate_safe_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut opts = crate::secure_fs::private_open_options();
        opts.read(true).write(true).create(true);
        let file = opts.open(dir.join(format!("ensure-{name}.lock")))?;
        let start = Instant::now();
        loop {
            // SAFETY: plain flock(2) on a descriptor this function owns.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Self(file));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
                return Err(err);
            }
            if start.elapsed() > LOCK_WAIT {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "timed out waiting for another bilterm to start the host"));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for EnsureLock {
    fn drop(&mut self) {
        // SAFETY: unlocking the descriptor we hold (also released when the file closes).
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Starts host `name` if it is not running (supervised, `OnCrash`, own session, serving attach)
/// and returns its attach socket once it is accepting connections. Blocking.
pub fn ensure_host_named(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    let exe = crate::daemon::process::running_exe()?;
    {
        let _lock = EnsureLock::acquire(runtime_dir, name)?;
        let start = Instant::now();
        loop {
            match ensure_started_exe_full(&exe, runtime_dir, name, RestartMode::OnCrash, MemoryLimits::default(), true, true) {
                Ok(_) => break,
                // A supervisor between crash and respawn already owns the name: wait it out.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < BACKOFF_WAIT => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
    }
    wait_for_attach_socket(runtime_dir, name)
}

/// [`ensure_host_named`] for the per-user host `main`.
pub fn ensure_host(runtime_dir: &Path) -> io::Result<PathBuf> {
    ensure_host_named(runtime_dir, HOST_NAME)
}

/// Waits for `host-<name>.attach.sock` to exist with safe ownership and mode.
pub fn wait_for_attach_socket(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = crate::attach::listener::attach_socket_path_in(runtime_dir, name).map_err(io::Error::other)?;
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < SOCKET_WAIT {
        match crate::attach::client::check_socket_file(&path) {
            Ok(()) => return Ok(path),
            Err(m) => last = m,
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("host '{name}' is running but not serving attach ({last}); it was probably started without --attach: end it with `bilterm daemon stop {name}` and relaunch"),
    ))
}

/// True while a supervisor (or host) for `name` could still bring the host back: used by the
/// reconnect loop to tell "restarting" from "deliberately stopped".
pub fn host_may_return(runtime_dir: &Path, name: &str) -> bool {
    use crate::daemon::supervise::{read_supervisor_record, SupState};
    if let crate::daemon::supervisor::DaemonLiveness::Running(_) = crate::daemon::supervisor::daemon_liveness(runtime_dir, name) {
        return true;
    }
    match read_supervisor_record(runtime_dir, name) {
        Some(rec) => {
            matches!(rec.state, SupState::Running | SupState::Backoff) && crate::daemon::supervisor::check_pid_alive(rec.supervisor_pid)
        }
        None => false,
    }
}

/// True when the supervisor gave up on the host after a crash loop (state `failed`).
pub fn host_crash_looped(runtime_dir: &Path, name: &str) -> bool {
    use crate::daemon::supervise::{read_supervisor_record, SupState};
    read_supervisor_record(runtime_dir, name).is_some_and(|r| r.state == SupState::Failed)
}
