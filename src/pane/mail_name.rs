//! The agent-mailbox name a pane carries with it (default pane names).
//!
//! `WindowManager`'s `AgentMailRegistry` is the lookup index for the active workspace; this copy
//! travels with the pane itself, so the name survives parking a session, moving a window between
//! sessions and a live session transfer. `crate::wm::pane_names` keeps the two in step.

use serde::{Deserialize, Serialize};

use super::CompositePane;

/// A pane's mailbox name and whether it is the automatic default (`auto`) or set explicitly with
/// `:agent name` (never overwritten by the automatic scheme).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneMailName {
    pub name: String,
    #[serde(default)]
    pub auto: bool,
}

impl CompositePane {
    /// The mailbox name this pane carries, if one was assigned.
    pub fn mail_name(&self) -> Option<&PaneMailName> {
        self.mail_name.as_ref()
    }

    /// Records the mailbox name on the pane (the registry index is updated separately).
    pub fn set_mail_name(&mut self, name: Option<PaneMailName>) {
        self.mail_name = name;
    }
}
