//! What a pane is running right now: the agent CLI (if any) and the foreground program.
//! Refreshed by the throttled probe in `crate::wm::pane_activity`; the pane only stores it.

use super::CompositePane;

/// Agent and foreground program of one pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneActivity {
    /// Agent id (`claude`, `codex`, or a `[agents.<name>]` profile name), if one is running.
    pub agent: Option<String>,
    /// Foreground program (the shell's own name when the shell itself is in the foreground);
    /// empty when unknown.
    pub process: String,
}

impl CompositePane {
    /// Last probed activity.
    pub fn activity(&self) -> &PaneActivity {
        &self.activity
    }

    /// Stores the probed activity; `true` when it changed.
    pub fn set_activity(&mut self, activity: PaneActivity) -> bool {
        let changed = self.activity != activity;
        self.activity = activity;
        changed
    }
}
