//! Read-only PTY facts for the session host's serializable state.

use super::CompositePane;

impl CompositePane {
    /// OS pid of the local PTY child, if this pane owns one.
    pub fn child_pid(&self) -> Option<u32> {
        match &self.transport {
            super::transport::PaneTransport::Local(p) => p.child_pid(),
            _ => None,
        }
    }
}

impl CompositePane {
    /// Raw PTY master descriptor of a local pane (Unix); `None` for remote/none transports.
    /// Read-only use: `tcgetpgrp` / `ptsname` for `:find --pty` / `--pid` (session find).
    #[cfg(unix)]
    pub fn pty_master_fd(&self) -> Option<std::os::fd::RawFd> {
        match &self.transport {
            super::transport::PaneTransport::Local(p) => p.master_raw_fd(),
            _ => None,
        }
    }
}

/// Process-wide spawn serial; every constructed pane takes the next value.
static SPAWN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) fn next_spawn_generation() -> u64 {
    SPAWN_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

impl CompositePane {
    /// Spawn generation of this pane object (`pane_key`, chat bridge CB0): unique per process,
    /// so a pane id reused after a close carries a different generation.
    pub fn spawn_generation(&self) -> u64 {
        self.spawn_gen
    }
}
