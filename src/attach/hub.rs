//! Host-side rendezvous between the single-owner control plane and the per-client connection
//! tasks (plan T-A6). The plane publishes one [`Published`] per tick on a `watch` channel (so a
//! slow client only ever sees the latest: that is the coalescing), owns size-owner election and
//! hands resizes back to the plane, and forwards pane-level refusals to the originating client.
//! Locks are short `std::sync::Mutex` sections that never await.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use super::diff::PaneFrame;
use super::limits::MAX_ATTACH_CLIENTS;
use super::msg::{ErrorCode, HostMsg};
use super::session::HostFrames;
use super::gui_layer::GuiPixelSet;
use super::sideband::SurfaceSet;
use super::size_owner::{ClientId, Role as SizeRole, SizeError, SizeOwner};

/// Replies queued per client before extra refusals are dropped (they are advisory).
const REPLY_QUEUE: usize = 8;

/// One tick of host state shared by every client.
#[derive(Debug, Default)]
pub struct Published {
    pub frames: Arc<HostFrames>,
    /// The composed screen for TUI `@screen` clients (`None` until the host publishes one).
    pub screen: Option<Arc<PaneFrame>>,
    /// The composed screen for GUI `@screen` clients (`[GUI]` badge, no PUA sanitize; 11c).
    /// `None` while no GUI client is attached.
    pub gui_screen: Option<Arc<PaneFrame>>,
    /// Clients served `gui_screen` (their `ClientInfo.surface` is `gui`).
    pub gui_clients: Arc<BTreeSet<ClientId>>,
    /// Pixel placements over the composed screen for `surfaces` clients (`None` = none).
    pub surfaces: Option<Arc<SurfaceSet>>,
    /// GUI pixel layer for `gui_pixels` clients (11d): per-cell-px surfaces, overlays, scroll.
    pub gui_pixels: Option<Arc<GuiPixelSet>>,
    pub owner: Option<ClientId>,
    /// Size the host currently runs at (the size owner's), if any client has set one.
    pub size: Option<(u16, u16)>,
}

impl Published {
    /// The composed screen variant for `client`: the GUI one for a GUI client, otherwise the TUI
    /// one. Falls back to the other variant for the one tick before the host composes the right one.
    pub fn screen_for(&self, client: Option<ClientId>) -> Option<&Arc<PaneFrame>> {
        let gui = client.is_some_and(|id| self.gui_clients.contains(&id));
        let (own, other) = if gui { (&self.gui_screen, &self.screen) } else { (&self.screen, &self.gui_screen) };
        own.as_ref().or(other.as_ref())
    }
}

/// Both composed screen variants of one tick, and which clients get the GUI one (11c).
#[derive(Debug, Default, Clone)]
pub struct ScreenSet {
    pub tui: Option<Arc<PaneFrame>>,
    pub gui: Option<Arc<PaneFrame>>,
    pub gui_clients: Arc<BTreeSet<ClientId>>,
}

struct State {
    owner: SizeOwner,
    pending_apply: Option<(u16, u16)>,
    replies: BTreeMap<ClientId, mpsc::Sender<HostMsg>>,
}

pub struct AttachHub {
    epoch: tokio::time::Instant,
    tx: watch::Sender<Arc<Published>>,
    state: Mutex<State>,
}

impl std::fmt::Debug for AttachHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachHub").finish_non_exhaustive()
    }
}

/// Dropping it detaches the client from the size-owner election and the reply routing.
pub struct LeaveGuard {
    hub: Arc<AttachHub>,
    id: ClientId,
}

impl Drop for LeaveGuard {
    fn drop(&mut self) {
        self.hub.leave(self.id);
    }
}

/// A client's membership: the guard plus its two inbound streams.
pub struct Joined {
    pub guard: LeaveGuard,
    pub replies: mpsc::Receiver<HostMsg>,
    pub frames: watch::Receiver<Arc<Published>>,
}

impl Default for AttachHub {
    fn default() -> Self {
        Self::new()
    }
}

fn to_size_role(r: super::msg::Role) -> SizeRole {
    match r {
        super::msg::Role::Rw => SizeRole::Rw,
        super::msg::Role::Ro => SizeRole::Ro,
    }
}

impl AttachHub {
    pub fn new() -> Self {
        let (tx, _) = watch::channel(Arc::new(Published::default()));
        Self {
            epoch: tokio::time::Instant::now(),
            tx,
            state: Mutex::new(State { owner: SizeOwner::default(), pending_apply: None, replies: BTreeMap::new() }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Monotonic time since the hub was created (drives sessions and the resize debounce).
    pub fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    fn note(st: &mut State, apply: Option<(u16, u16)>) {
        if apply.is_some() {
            st.pending_apply = apply;
        }
    }

    /// Registers an attached client (validates its size). The receiver is marked unseen-free so
    /// the client waits for the first publish *after* joining.
    pub fn join(self: &Arc<Self>, id: ClientId, role: super::msg::Role, cols: u16, rows: u16) -> Result<Joined, SizeError> {
        let now = self.now();
        let (rtx, rrx) = mpsc::channel(REPLY_QUEUE);
        let mut st = self.lock();
        let out = st.owner.register(id, to_size_role(role), cols, rows, now)?;
        Self::note(&mut st, out.apply);
        st.replies.insert(id, rtx);
        drop(st);
        Ok(Joined { guard: LeaveGuard { hub: self.clone(), id }, replies: rrx, frames: self.tx.subscribe() })
    }

    fn leave(&self, id: ClientId) {
        let now = self.now();
        let mut st = self.lock();
        st.replies.remove(&id);
        let out = st.owner.detach(id, now);
        Self::note(&mut st, out.apply);
    }

    /// `Resize` from `id`: `ro` and bad dimensions are rejected, the rest is debounced.
    pub fn resize(&self, id: ClientId, cols: u16, rows: u16) -> Result<(), SizeError> {
        let now = self.now();
        let mut st = self.lock();
        let out = st.owner.resize(id, cols, rows, now)?;
        Self::note(&mut st, out.apply);
        Ok(())
    }

    /// v2 `Resize` event (see [`SizeOwner::resize_event`]): only the size owner's resize applies.
    pub fn resize_event(&self, id: ClientId, cols: u16, rows: u16) -> Result<(), SizeError> {
        let now = self.now();
        let mut st = self.lock();
        let out = st.owner.resize_event(id, cols, rows, now)?;
        Self::note(&mut st, out.apply);
        Ok(())
    }

    /// Size the host currently runs at (the size owner's last applied one).
    pub fn applied_size(&self) -> Option<(u16, u16)> {
        self.lock().owner.applied_size()
    }

    /// True while `id` is attached to the hub.
    pub fn is_member(&self, id: ClientId) -> bool {
        self.lock().replies.contains_key(&id)
    }

    /// An `rw` client typed: it becomes the size owner.
    pub fn activity(&self, id: ClientId) {
        let now = self.now();
        let mut st = self.lock();
        if let Ok(out) = st.owner.activity(id, now) {
            Self::note(&mut st, out.apply);
        }
    }

    /// Advisory reply to one client (pane-level refusals). Dropped when its queue is full.
    pub fn reply(&self, id: ClientId, code: ErrorCode, message: impl Into<String>) {
        let tx = self.lock().replies.get(&id).cloned();
        if let Some(tx) = tx {
            let _ = tx.try_send(HostMsg::Error { code, message: message.into() });
        }
    }

    /// Sends `msg` to one client (host-originated notices: clipboard, bell, `Bye{client_quit}`).
    /// Dropped when its queue is full or it left. Returns whether it was queued.
    pub fn send_to(&self, id: ClientId, msg: HostMsg) -> bool {
        let tx = self.lock().replies.get(&id).cloned();
        tx.is_some_and(|tx| tx.try_send(msg).is_ok())
    }

    pub fn has_clients(&self) -> bool {
        !self.lock().replies.is_empty()
    }

    pub fn client_count(&self) -> usize {
        self.lock().replies.len().min(MAX_ATTACH_CLIENTS)
    }

    /// Plane side: runs the debounce trailing edge and returns a resize to apply, if any.
    pub fn take_resize(&self) -> Option<(u16, u16)> {
        let now = self.now();
        let mut st = self.lock();
        let out = st.owner.poll(now);
        Self::note(&mut st, out.apply);
        st.pending_apply.take()
    }

    /// Publishes the current state with `change` applied (owner and size are always refreshed).
    fn emit(&self, change: impl FnOnce(&mut Published)) {
        let (owner, size) = {
            let st = self.lock();
            (st.owner.owner(), st.owner.applied_size())
        };
        let mut next = {
            let cur = self.tx.borrow();
            Published {
                frames: cur.frames.clone(),
                screen: cur.screen.clone(),
                gui_screen: cur.gui_screen.clone(),
                gui_clients: cur.gui_clients.clone(),
                surfaces: cur.surfaces.clone(),
                gui_pixels: cur.gui_pixels.clone(),
                owner,
                size,
            }
        };
        change(&mut next);
        self.tx.send_replace(Arc::new(next));
    }

    /// Plane side: publishes this tick's frames together with the current owner and size. The
    /// last composed screens (if any) are kept.
    pub fn publish(&self, frames: HostFrames) {
        self.emit(|p| p.frames = Arc::new(frames));
    }

    /// Plane side: publishes (or clears) the composed TUI screen served to `@screen` clients and
    /// clears the GUI variant; the per-pane frames of the last `publish` are kept.
    pub fn publish_screen(&self, screen: Option<PaneFrame>) {
        self.publish_screens(ScreenSet { tui: screen.map(Arc::new), ..ScreenSet::default() });
    }

    /// Plane side: publishes both composed screen variants (11c); frames and surfaces are kept.
    pub fn publish_screens(&self, screens: ScreenSet) {
        let ScreenSet { tui, gui, gui_clients } = screens;
        self.emit(|p| {
            p.screen = tui;
            p.gui_screen = gui;
            p.gui_clients = gui_clients;
        });
    }

    /// Plane side: publishes (or clears) the pixel placements served to `surfaces` clients.
    pub fn publish_surfaces(&self, surfaces: Option<SurfaceSet>) {
        self.emit(|p| p.surfaces = surfaces.map(Arc::new));
    }

    /// Plane side: publishes (or clears) the GUI pixel layer served to `gui_pixels` clients (11d).
    pub fn publish_gui_pixels(&self, gui: Option<GuiPixelSet>) {
        self.emit(|p| p.gui_pixels = gui.map(Arc::new));
    }
}
