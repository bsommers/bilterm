//! Browser windows (BW1, `docs/plans/milestone-browser-window.md`): a web browser as its own
//! window, not an overlay on a terminal pane.
//!
//! A browser window is a PTY-less content pane ([`CompositePane::new_content`]) whose content is
//! the browser canvas. It joins the split tree, tabs and z-stack like any window, is saved in
//! sessions as its URL ([`SavedBrowser`]; no shell is spawned on restore) and closes through
//! `remove_pane`, which drops the browser engine (and its Chrome process).

use serde::{Deserialize, Serialize};

use super::WindowManager;
use crate::api::JsonValue;
use crate::pane::{BrowserCanvasState, CompositePane, PaneId, WindowKind};
use crate::pane::browser_canvas::browser_error_text;
use crate::wm::split_tree::SplitDirection;

/// URL opened by `:browser window` without an argument (same default as `:browser open`).
pub const DEFAULT_BROWSER_URL: &str = "https://example.com";

/// Browser window description inside a saved session (`SavedPaneState.browser`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBrowser {
    pub url: String,
}

impl WindowManager {
    /// Browser windows of the active session in id order.
    pub fn browser_window_ids(&self) -> Vec<PaneId> {
        self.panes.iter().filter(|(_, p)| p.is_browser_window()).map(|(id, _)| *id).collect()
    }

    /// Opens a browser window on `url` next to the focused window and focuses it. A URL refused by
    /// the policy opens nothing and returns why.
    pub fn spawn_browser_window(&mut self, url: &str) -> std::result::Result<PaneId, String> {
        let url = BrowserCanvasState::check_url(url).map_err(|e| browser_error_text(&e))?;
        let id = self.split_focused_with(SplitDirection::Vertical, None, true).map_err(|e| e.to_string())?;
        let pane = self.panes.get_mut(&id).ok_or_else(|| "browser window vanished".to_string())?;
        pane.make_browser_window(&url);
        self.sync_pane_names();
        Ok(id)
    }

    /// Executes `BrowserOp::Window`: status line plus structured command data
    /// (`{status, pane_id, url, kind, backend}`) for RPC / MCP callers.
    pub fn apply_browser_window_op(&mut self, url: Option<String>) {
        let url = url.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| DEFAULT_BROWSER_URL.to_string());
        match self.spawn_browser_window(&url) {
            Ok(id) => {
                let backend = self.panes.get(&id).and_then(|p| p.browser_canvas()).map(|b| b.backend_name());
                let opened = self.panes.get(&id).and_then(|p| p.browser_canvas()).map(|b| b.current_url().to_string());
                let msg = format!("Browser window #{id}: {url} ({})", backend.as_deref().unwrap_or("none"));
                self.set_command_data(
                    JsonValue::obj([
                        ("status", JsonValue::String("ok".into())),
                        ("pane_id", JsonValue::Number(id as i64)),
                        ("url", JsonValue::String(opened.unwrap_or(url))),
                        ("kind", JsonValue::String(WindowKind::Browser.as_str().into())),
                        ("backend", backend.map_or(JsonValue::Null, JsonValue::String)),
                    ])
                    .to_json_string(),
                );
                self.active_pane_mut().set_status_message(Some(msg));
            }
            Err(why) => {
                self.set_command_data(
                    JsonValue::obj([
                        ("status", JsonValue::String("error".into())),
                        ("error", JsonValue::String(why.clone())),
                        ("url", JsonValue::String(url)),
                    ])
                    .to_json_string(),
                );
                self.active_pane_mut().set_status_message(Some(format!("Browser window: {why}")));
            }
        }
    }

    /// Closes browser window `id` the same way as closing any window (the last window of a
    /// session follows the session's on-empty rule). `false` when it stayed open.
    pub fn close_browser_window(&mut self, id: PaneId) -> bool {
        self.focus_and_raise(id);
        self.close_focused_pane()
    }

    /// Session description of a browser window (`None` for every other window).
    pub(super) fn saved_browser(p: &CompositePane) -> Option<SavedBrowser> {
        if !p.is_browser_window() {
            return None;
        }
        let url = p.browser_canvas().map_or(DEFAULT_BROWSER_URL, |b| b.current_url());
        Some(SavedBrowser { url: if url.trim().is_empty() { DEFAULT_BROWSER_URL.to_string() } else { url.to_string() } })
    }

    /// Rebuilds a restored browser window. A URL the policy now refuses leaves the window
    /// on `about:blank` with the reason in its status line (it can still be navigated or closed).
    pub(super) fn restore_browser_window(pane: &mut CompositePane, saved: &SavedBrowser) {
        match BrowserCanvasState::check_url(&saved.url) {
            Ok(url) => pane.make_browser_window(&url),
            Err(e) => {
                pane.make_browser_window("about:blank");
                pane.set_status_message(Some(format!("Browser window: saved URL refused ({})", browser_error_text(&e))));
            }
        }
    }

    /// Closes browser windows whose browser was closed by a path that only sees the pane (the nav
    /// bar close button): the window has nothing underneath. A window that cannot close (the last
    /// window of the last session) gets a blank page instead, so this never loops.
    pub(super) fn reap_closed_browser_windows(&mut self) -> bool {
        let dead: Vec<PaneId> =
            self.panes.iter().filter(|(_, p)| p.is_browser_window() && p.browser_canvas().is_none()).map(|(id, _)| *id).collect();
        for &id in &dead {
            let closed = if self.panes.len() > 1 { self.remove_pane(id) } else { self.close_browser_window(id) };
            if !closed && let Some(p) = self.panes.get_mut(&id).filter(|p| p.is_browser_window() && p.browser_canvas().is_none()) {
                p.make_browser_window("about:blank");
            }
        }
        !dead.is_empty()
    }

    /// Keeps browser-window titles in step with their pages (called from the media tick).
    pub(super) fn sync_browser_window_titles(&mut self) -> bool {
        let mut changed = false;
        for pane in self.panes.values_mut() {
            changed |= pane.sync_browser_window_title();
        }
        changed
    }
}
