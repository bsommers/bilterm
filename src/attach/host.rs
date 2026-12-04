//! Wiring for `bilterm --headless --host-ptys --attach`: binds the sibling attach socket, shares
//! the client registry with the control plane (`attach.clients`) and runs the accept loop.

use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;

use tokio::sync::watch;
use tokio::task::JoinHandle;

#[cfg(unix)]
use super::conn::{ConnConfig, HostInfo};
#[cfg(unix)]
use super::limits::IN_QUEUE_FRAMES;
#[cfg(unix)]
use super::listener::{attach_socket_path_in, bind_attach_socket, serve_attach};
#[cfg(unix)]
use super::registry::SharedRegistry;
use crate::api::AutomationControlPlane;
use crate::error::{BiltermError, Result};

/// Running attach listener. Dropping it (or calling [`Self::stop`]) tells clients `Bye{host_shutdown}`.
pub struct AttachRuntime {
    shutdown: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    pub socket_path: std::path::PathBuf,
}

impl AttachRuntime {
    /// Signals shutdown and waits (bounded) for the accept loop to finish.
    pub async fn stop(mut self) {
        let _ = self.shutdown.send(true);
        if let Some(t) = self.task.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), t).await;
        }
    }
}

impl Drop for AttachRuntime {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

/// Starts the attach listener for host `name`. The plane must be a session host.
#[cfg(unix)]
pub fn start_attach(runtime_dir: &Path, name: &str, plane: &mut AutomationControlPlane) -> Result<AttachRuntime> {
    if !plane.is_host() {
        return Err(BiltermError::Config("--attach requires --host-ptys".into()));
    }
    let socket_path = attach_socket_path_in(runtime_dir, name).map_err(BiltermError::Config)?;
    let (listener, guard) = bind_attach_socket(&socket_path)?;
    let registry = SharedRegistry::default();
    plane.wm.set_attach_registry(registry.clone());
    let hub = Arc::new(super::hub::AttachHub::new());
    plane.set_attach_hub(hub.clone());
    let (req_tx, req_rx) = tokio::sync::mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_attach_requests(req_rx);
    let (compose_tx, compose_rx) = tokio::sync::mpsc::channel(super::limits::COMPOSE_QUEUE_FRAMES);
    plane.set_compose_requests(compose_rx);
    let host = Arc::new(HostInfo {
        name: name.to_string(),
        pid: std::process::id(),
        version: advertised_version().to_string(),
        caps: Vec::new(),
        requests: Some(req_tx),
        hub: Some(hub.clone()),
        compose: Some(compose_tx), // `compose` cap on: the plane composes `@screen` and applies `Event`s
    });
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move {
        let _guard = guard;
        serve_attach(listener, registry, host, rx, ConnConfig::default()).await;
    });
    Ok(AttachRuntime { shutdown: tx, task: Some(task), socket_path })
}

/// The build identity this host advertises in `HelloOk.host_version`. It MUST be the same string
/// the thin client compares against (`version_info::VERSION`, the `git describe` form): advertising
/// `CARGO_PKG_VERSION` instead made every dev build (`3.5.0-4-gabc-dirty`) read as "a different
/// build" against itself.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn advertised_version() -> &'static str {
    // Debug builds only: tests stand in an older host with `BILTERM_FAKE_HOST_VERSION` (the live
    // upgrade e2e). Release builds always advertise their real version.
    #[cfg(all(debug_assertions, unix))]
    {
        static FAKE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        if let Some(v) = FAKE.get_or_init(|| std::env::var(crate::daemon::restart_live::FAKE_HOST_VERSION_ENV).ok().filter(|v| !v.trim().is_empty())) {
            return v.as_str();
        }
    }
    crate::version_info::VERSION
}

#[cfg(not(unix))]
pub fn start_attach(_: &Path, _: &str, _: &mut AutomationControlPlane) -> Result<AttachRuntime> {
    Err(BiltermError::Config("--attach is Unix-only for now (plan Q6)".into()))
}
