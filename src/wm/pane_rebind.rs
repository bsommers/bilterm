//! Reloading a layout over the active session without ending its programs (#93).
//!
//! Dropping a [`CompositePane`] drops its PTY and kills the child, so every in-place reload
//! (`:session restore` of the active session, `:window undo`, unclean-run recovery) rebinds live
//! windows into the restored layout by id and parks the rest as a background session.

use std::collections::{BTreeMap, BTreeSet};

use crate::pane::CompositePane;
use crate::wm::layout_profile::sanitize_profile_name;
use crate::wm::window_manage::{BackgroundSessionState, next_park_seq};
use crate::wm::{PaneId, SavedWorkspaceSession, WindowManager, WorkspaceLayoutMode, ZStack};

fn is_live(pane: &CompositePane) -> bool {
    pane.child_pid().is_some() && !pane.has_exited()
}

impl WindowManager {
    /// Applies `saved` to the active session, keeping every running window: a live window whose
    /// id is in `saved` takes that slot (no new program is spawned for it), and live windows the
    /// layout does not name are parked in a background session. Only windows without a running
    /// program are replaced. Returns the active window count.
    pub(crate) fn apply_saved_session_snapshot_keeping_live(
        &mut self,
        saved: &SavedWorkspaceSession,
    ) -> usize {
        let live_ids: Vec<PaneId> =
            self.panes.iter().filter(|(_, p)| is_live(p)).map(|(id, _)| *id).collect();
        let mut live: BTreeMap<PaneId, CompositePane> =
            live_ids.iter().filter_map(|id| self.panes.remove(id).map(|p| (*id, p))).collect();
        let count = self.apply_saved_session_snapshot_with(saved, &mut live);
        self.park_unmatched_live_panes(live);
        count
    }

    /// Parks `panes` (live windows no restored slot took) as a new background session
    /// `<active>-kept[-N]` and says so on the status line.
    fn park_unmatched_live_panes(&mut self, panes: BTreeMap<PaneId, CompositePane>) {
        if panes.is_empty() {
            return;
        }
        let ids: Vec<PaneId> = panes.keys().copied().collect();
        let base = format!("{}-kept", sanitize_profile_name(&self.config.history_session));
        let taken = |n: &str| {
            self.config.history_session == n || self.window_manage.background_sessions.contains_key(n)
        };
        let name = std::iter::once(base.clone())
            .chain((2..).map(|i| format!("{base}-{i}")))
            .find(|n| !taken(n))
            .unwrap_or(base);
        let state = BackgroundSessionState {
            split_tree: Self::build_balanced_split_tree(&ids),
            z_stack: ZStack::from_order_and_geometries(ids.clone(), BTreeMap::new()),
            zoomed_pane: None,
            selected_windows: BTreeSet::new(),
            layout_mode: WorkspaceLayoutMode::Tiled,
            pane_chrome: BTreeMap::new(),
            parked_seq: next_park_seq(),
            window_order: ids.clone(),
            panes,
        };
        self.window_manage.background_sessions.insert(name.clone(), state);
        self.drawer.invalidate_saved_sessions();
        let msg = format!(
            "{} running window(s) not in the restored layout kept in session '{name}'",
            ids.len()
        );
        self.active_pane_mut().set_status_message(Some(msg));
    }
}
