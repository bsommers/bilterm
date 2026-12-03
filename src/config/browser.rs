//! `[browser]` section: system-browser hand-off policy and clickable URLs (`URL-01`).

use serde::{Deserialize, Serialize};

/// What a left click on a URL in a pane does (`[browser] url_click`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UrlClick {
    /// Select the whole URL and open it in the browser (default).
    #[default]
    Open,
    /// Only select the whole URL (copy it with the usual copy keys).
    Select,
    /// URLs are not special: a click is a plain click and right click pastes.
    Off,
}

/// Modifier a URL click needs (`[browser] url_click_modifier`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UrlClickModifier {
    /// A plain click acts on the URL (default).
    #[default]
    None,
    /// Only `Shift`+click acts on the URL; a plain click is a plain click.
    Shift,
}

/// `[browser]` settings. `offer_external` controls the non-blocking "Open in system browser?" offer
/// shown when a URL is opened in the in-pane browser canvas (default `true`). `url_click`,
/// `url_click_modifier` and `url_browser` control clickable URLs in panes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserConfig {
    pub offer_external: bool,
    /// Left click on a URL: `open` (select + open), `select`, or `off`.
    pub url_click: UrlClick,
    /// `none` (plain click) or `shift` (only Shift+click acts on URLs).
    pub url_click_modifier: UrlClickModifier,
    /// Browser id a click opens with (`firefox`, `chrome`, ...); empty = the system default.
    pub url_browser: String,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self { offer_external: true, url_click: UrlClick::Open, url_click_modifier: UrlClickModifier::None, url_browser: String::new() }
    }
}

impl BrowserConfig {
    /// The browser id a click opens with (`None` = system default or an invalid id).
    pub fn click_browser(&self) -> Option<String> {
        let id = self.url_browser.trim();
        crate::url_open::is_valid_browser_id(id).then(|| id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_on_and_parses_toml() {
        assert!(BrowserConfig::default().offer_external);
        let c: crate::config::BiltermConfig = toml::from_str("[browser]\noffer_external = false\n").unwrap();
        assert!(!c.browser.offer_external);
        let c: crate::config::BiltermConfig = toml::from_str("").unwrap();
        assert!(c.browser.offer_external);
        assert_eq!(c.browser.url_click, UrlClick::Open);
        assert_eq!(c.browser.url_click_modifier, UrlClickModifier::None);
        assert_eq!(c.browser.click_browser(), None);
    }

    #[test]
    fn parses_url_click_settings() {
        let c: crate::config::BiltermConfig =
            toml::from_str("[browser]\nurl_click = \"select\"\nurl_click_modifier = \"shift\"\nurl_browser = \"firefox\"\n").unwrap();
        assert_eq!(c.browser.url_click, UrlClick::Select);
        assert_eq!(c.browser.url_click_modifier, UrlClickModifier::Shift);
        assert_eq!(c.browser.click_browser().as_deref(), Some("firefox"));
        let c: crate::config::BiltermConfig = toml::from_str("[browser]\nurl_click = \"off\"\nurl_browser = \"/bin/sh\"\n").unwrap();
        assert_eq!(c.browser.url_click, UrlClick::Off);
        assert_eq!(c.browser.click_browser(), None, "a path is never a browser id");
    }
}
