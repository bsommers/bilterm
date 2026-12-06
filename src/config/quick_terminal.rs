//! `[quick_terminal]` section: ownership scope of the quake terminal (`QT1`).

use serde::{Deserialize, Serialize};

/// Whether each session owns its quick terminal or all share one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuickScope {
    /// One quick terminal per session, created on first toggle (default).
    #[default]
    Session,
    /// One quick terminal shared by every session (the pre-QT1 behaviour).
    Global,
}

/// `[quick_terminal]` settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickTerminalConfig {
    pub scope: QuickScope,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_session_and_parses_global() {
        let c: crate::config::BiltermConfig = toml::from_str("").unwrap();
        assert_eq!(c.quick_terminal.scope, QuickScope::Session);
        let c: crate::config::BiltermConfig = toml::from_str("[quick_terminal]\nscope = \"global\"\n").unwrap();
        assert_eq!(c.quick_terminal.scope, QuickScope::Global);
    }
}
