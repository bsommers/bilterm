//! Control-plane side of the v2 composed screen (thin-client plan PR 3): applies accepted client
//! `Event`/`ClientInfo`/`Env` through the real input paths of the host `WindowManager`, and
//! publishes the host compositor's frame as the `@screen` virtual pane. Runs inside `host_tick`
//! only; in-process UI mode never builds this state.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ratatui::buffer::Cell;
use ratatui::layout::Rect;

use super::rpc::AutomationControlPlane;
use crate::attach::compose::{validate_env, ClientEvent, ClientInfo, ComposeRequest};
use crate::attach::diff::PaneFrame;
use crate::attach::limits::{IN_QUEUE_FRAMES, MAX_ATTACH_CLIENTS, MAX_PASTE_TOTAL_BYTES};
use crate::attach::msg::{ErrorCode, Role};
use crate::attach::screen_grid::cells_to_snapshot;
use crate::input::keyenv::KeyEnv;

/// Requests applied per tick (the sink holds `IN_QUEUE_FRAMES`; this just bounds a refill race).
const MAX_PER_TICK: usize = IN_QUEUE_FRAMES * 4;
/// A partially received paste is dropped when its next chunk does not arrive within this time.
const PASTE_STALE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct PasteBuf {
    text: String,
    last: Option<Instant>,
    /// Discarding the rest of an over-limit paste up to its final chunk.
    dropping: bool,
}

#[derive(Default)]
struct ClientCtx {
    key_env: Option<KeyEnv>,
    env: Vec<(String, String)>,
    paste: PasteBuf,
}

/// Last published screen, to bump the grid generation only when a cell changes.
struct Shown {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    title: String,
}

pub(super) struct ComposeState {
    rx: tokio::sync::mpsc::Receiver<ComposeRequest>,
    clients: BTreeMap<u64, ClientCtx>,
    shown: Option<Shown>,
    generation: u64,
}

impl ComposeState {
    fn ctx(&mut self, client: u64) -> Option<&mut ClientCtx> {
        if !self.clients.contains_key(&client) && self.clients.len() >= MAX_ATTACH_CLIENTS * 2 {
            return None;
        }
        Some(self.clients.entry(client).or_default())
    }
}

impl AutomationControlPlane {
    /// Installs the receiving end of the compose request queue (`attach::host::start_attach`).
    pub fn set_compose_requests(&mut self, rx: tokio::sync::mpsc::Receiver<ComposeRequest>) {
        self.compose = Some(ComposeState { rx, clients: BTreeMap::new(), shown: None, generation: 0 });
    }

    fn client_is_rw(&self, client: u64) -> bool {
        self.wm.attach_registry().is_some_and(|r| r.lock().role_of(client) == Some(Role::Rw))
    }

    /// Applies queued composed-mode requests. Returns true if any input reached the workspace.
    pub fn drain_compose_requests(&mut self) -> bool {
        let Some(mut st) = self.compose.take() else { return false };
        if let Some(reg) = self.wm.attach_registry() {
            let reg = reg.lock();
            st.clients.retain(|id, _| reg.contains(*id));
        }
        let now = Instant::now();
        for c in st.clients.values_mut() {
            if c.paste.last.is_some_and(|t| now.duration_since(t) > PASTE_STALE) {
                c.paste = PasteBuf::default();
            }
        }
        let mut any = false;
        for _ in 0..MAX_PER_TICK {
            let Ok(req) = st.rx.try_recv() else { break };
            any |= self.apply_compose_request(&mut st, req, now);
        }
        self.compose = Some(st);
        any
    }

    fn apply_compose_request(&mut self, st: &mut ComposeState, req: ComposeRequest, now: Instant) -> bool {
        match req {
            ComposeRequest::Info { client, info } => {
                if let (Some(c), true) = (st.ctx(client), info.validate().is_ok()) {
                    apply_info(c, &info);
                }
                false
            }
            ComposeRequest::Env { client, vars } => {
                if validate_env(&vars).is_ok()
                    && let Some(c) = st.ctx(client)
                {
                    c.env = vars;
                }
                false
            }
            ComposeRequest::PasteAbort { client, more } => {
                if let Some(c) = st.ctx(client) {
                    c.paste = PasteBuf { dropping: more, ..PasteBuf::default() };
                }
                false
            }
            ComposeRequest::Event { client, ev } => {
                if !self.client_is_rw(client) && self.wm.attach_registry().is_some() {
                    self.attach_reply_pub(client, ErrorCode::ReadOnly, "read-only client".into());
                    return false;
                }
                let Some(c) = st.ctx(client) else { return false };
                self.apply_client_event(c, ev, now)
            }
        }
    }

    fn apply_client_event(&mut self, c: &mut ClientCtx, ev: ClientEvent, now: Instant) -> bool {
        let screen = self.hub_size().map_or(self.viewport, |(w, h)| Rect::new(0, 0, w, h));
        let paste = match &ev {
            ClientEvent::Paste { text, more } => match reassemble(&mut c.paste, text, *more, now) {
                Some(done) => Some(done),
                None => return false,
            },
            ClientEvent::Resize { .. } | ClientEvent::Focus { .. } => return false,
            _ => None,
        };
        let _env = crate::pty::client_env::ClientEnvScope::enter(&c.env);
        if let Some(k) = c.key_env {
            self.wm.set_key_env(k);
        }
        // Like `Act`: a client-originated key stream can never `attach.kick` another client.
        self.wm.set_attach_origin(true);
        match paste {
            Some(text) => crate::input::client_event::dispatch_client_paste(&mut self.wm, &text),
            None => crate::input::client_event::dispatch_client_event(&mut self.wm, &ev, screen),
        }
        self.wm.set_attach_origin(false);
        true
    }

    fn hub_size(&self) -> Option<(u16, u16)> {
        self.attach_hub.as_ref().and_then(|h| h.applied_size())
    }

    fn screen_clients(&self) -> usize {
        self.wm.attach_registry().map_or(0, |r| r.lock().screen_clients())
    }

    /// Composes and publishes the `@screen` frame when `@screen` clients are attached; free
    /// otherwise. The grid generation is bumped exactly when a cell, size or title changed.
    /// Returns true when a new frame was published.
    pub(super) fn compose_publish(&mut self) -> bool {
        let (Some(hub), Some(mut st)) = (self.attach_hub.clone(), self.compose.take()) else { return false };
        let published = self.compose_publish_inner(&hub, &mut st);
        self.compose = Some(st);
        published
    }

    fn compose_publish_inner(&mut self, hub: &crate::attach::hub::AttachHub, st: &mut ComposeState) -> bool {
        if self.screen_clients() == 0 {
            if st.shown.take().is_some() {
                hub.publish_screen(None);
            }
            return false;
        }
        // No rw client owns a size yet (only `ro` attached): show the host's own viewport.
        let (cols, rows) = match hub.applied_size() {
            Some(sz) => sz,
            None => {
                let (c, r) = (self.viewport.width.max(1), self.viewport.height.max(1));
                if st.shown.as_ref().is_none_or(|s| (s.cols, s.rows) != (c, r)) {
                    let _ = self.wm.resize_all(Rect::new(0, 0, c, r));
                }
                (c, r)
            }
        };
        self.wm.set_tui_cell_grid_mode(true);
        let f = self.wm.host_view().compose(cols, rows);
        let same = st.shown.as_ref().is_some_and(|s| s.cols == f.cols && s.rows == f.rows && s.title == f.title && s.cells == f.cells);
        if same {
            return false;
        }
        st.generation = st.generation.wrapping_add(1);
        let snap = cells_to_snapshot(f.cols, f.rows, &f.cells, st.generation);
        hub.publish_screen(Some(PaneFrame::with_title(snap, &f.title)));
        st.shown = Some(Shown { cols: f.cols, rows: f.rows, cells: f.cells, title: f.title });
        true
    }
}

fn apply_info(c: &mut ClientCtx, info: &ClientInfo) {
    if let Some(k) = info.key_env() {
        c.key_env = Some(k);
    }
}

/// Adds one chunk; returns the whole paste when its last chunk arrived (`None` while pending,
/// dropped or over the total limit).
fn reassemble(p: &mut PasteBuf, text: &str, more: bool, now: Instant) -> Option<String> {
    if p.dropping {
        p.dropping = more;
        return None;
    }
    if p.last.is_some_and(|t| now.duration_since(t) > PASTE_STALE) {
        *p = PasteBuf::default();
    }
    if p.text.len().saturating_add(text.len()) > MAX_PASTE_TOTAL_BYTES {
        *p = PasteBuf { dropping: more, ..PasteBuf::default() };
        return None;
    }
    p.text.push_str(text);
    p.last = Some(now);
    if more {
        return None;
    }
    p.last = None;
    Some(std::mem::take(&mut p.text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_chunks_reassemble_in_order_and_over_limit_is_dropped_whole() {
        let t = Instant::now();
        let mut p = PasteBuf::default();
        assert_eq!(reassemble(&mut p, "ab", true, t), None);
        assert_eq!(reassemble(&mut p, "cd", true, t), None);
        assert_eq!(reassemble(&mut p, "ef", false, t).as_deref(), Some("abcdef"));
        assert_eq!(reassemble(&mut p, "x", false, t).as_deref(), Some("x"));
        // Over the total: nothing is delivered, the remainder up to the final chunk is dropped.
        let big = "y".repeat(MAX_PASTE_TOTAL_BYTES / 2 + 1);
        assert_eq!(reassemble(&mut p, &big, true, t), None);
        assert_eq!(reassemble(&mut p, &big, true, t), None);
        assert_eq!(reassemble(&mut p, "tail", true, t), None);
        assert_eq!(reassemble(&mut p, "end", false, t), None);
        assert_eq!(reassemble(&mut p, "next", false, t).as_deref(), Some("next"), "next paste is clean");
    }

    #[test]
    fn stale_partial_paste_is_discarded() {
        let t = Instant::now();
        let mut p = PasteBuf::default();
        assert_eq!(reassemble(&mut p, "old", true, t), None);
        let later = t + PASTE_STALE + Duration::from_secs(1);
        assert_eq!(reassemble(&mut p, "new", false, later).as_deref(), Some("new"));
    }
}
