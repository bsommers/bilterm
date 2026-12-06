//! `[tray]` config section (`TR1`): the minimize tray inside the session window.
//!
//! `enabled` is unset by default: the tray is on in the modern appearance profiles and off in the
//! Legacy/classic look, where the `[_]` badge keeps its collapse ("shade") behaviour and the
//! classic goldens stay byte-identical. `edge` is `bottom` (default) or `top`; `always` keeps the
//! (empty) strip visible.

use serde::{Deserialize, Serialize};

/// Which edge of the session workspace area carries the strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayEdge {
    #[default]
    Bottom,
    Top,
}

impl TrayEdge {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
        }
    }
}

/// `[tray]` settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrayConfig {
    /// `None` = automatic (on unless the Legacy look is active).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub edge: TrayEdge,
    /// Show the strip even when it holds no items.
    pub always: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BiltermConfig;

    #[test]
    fn defaults_round_trip_and_invalid() {
        let d = BiltermConfig::default();
        assert_eq!(d.tray, TrayConfig::default());
        assert!(!d.tray_enabled(), "Legacy look: tray off by default");
        let cfg: BiltermConfig = toml::from_str("[tray]\nenabled = true\nedge = \"top\"\nalways = true\n").unwrap();
        assert!(cfg.tray_enabled());
        assert_eq!(cfg.tray.edge, TrayEdge::Top);
        let back: BiltermConfig = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back.tray, cfg.tray);
        assert!(toml::from_str::<BiltermConfig>("[tray]\nedge = \"left\"\n").is_err());
        let modern: BiltermConfig = toml::from_str("[appearance]\nprofile = \"obsidian\"\n").unwrap();
        assert!(modern.tray_enabled(), "modern profile: tray on");
        let off: BiltermConfig = toml::from_str("[appearance]\nprofile = \"obsidian\"\n[tray]\nenabled = false\n").unwrap();
        assert!(!off.tray_enabled());
    }
}
