//! `[bridge]` configuration (plan section 7): parse with unknown keys rejected, then validate
//! fail-closed (plan 5.2 item 1). The file lives at `<config dir>/bilterm/bridge/bridge.toml`;
//! runtime state (audit log) under `<state dir>/bilterm/bridge/`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Hard ceiling for `max_prompt_chars`.
pub const MAX_PROMPT_CHARS_CEILING: usize = 16_000;

/// Environment inputs for path resolution (injectable so tests never read the process env).
#[derive(Clone, Debug, Default)]
pub struct BridgePaths {
    pub xdg_config_home: Option<OsString>,
    pub xdg_state_home: Option<OsString>,
    pub home: Option<OsString>,
}

fn abs(v: &Option<OsString>) -> Option<PathBuf> {
    v.as_ref().map(PathBuf::from).filter(|p| p.is_absolute())
}

impl BridgePaths {
    pub fn from_process() -> Self {
        Self {
            xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
            xdg_state_home: std::env::var_os("XDG_STATE_HOME"),
            home: std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")),
        }
    }

    /// `$XDG_CONFIG_HOME/bilterm/bridge`, else `~/.config/bilterm/bridge`.
    pub fn config_dir(&self) -> Option<PathBuf> {
        abs(&self.xdg_config_home)
            .or_else(|| abs(&self.home).map(|h| h.join(".config")))
            .map(|d| d.join("bilterm").join("bridge"))
    }

    /// `$XDG_STATE_HOME/bilterm/bridge`, else `~/.local/state/bilterm/bridge`.
    pub fn state_dir(&self) -> Option<PathBuf> {
        abs(&self.xdg_state_home)
            .or_else(|| abs(&self.home).map(|h| h.join(".local").join("state")))
            .map(|d| d.join("bilterm").join("bridge"))
    }

    pub fn config_file(&self) -> Option<PathBuf> {
        self.config_dir().map(|d| d.join("bridge.toml"))
    }

    /// Expands a leading `~/` against `home`; other paths are returned as given.
    pub fn expand(&self, raw: &str) -> PathBuf {
        match (raw.strip_prefix("~/"), abs(&self.home)) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(raw),
        }
    }
}

/// `bot` (REST + Gateway/Socket Mode; needed for reply routing) or `webhook` (outbound only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Bot,
    Webhook,
}

fn yes() -> bool {
    true
}
fn d_max_prompt() -> usize {
    4000
}
fn d_rate() -> u32 {
    10
}
fn d_burst() -> u32 {
    3
}
fn d_age() -> u64 {
    60
}
fn d_states() -> Vec<String> {
    ["blocked", "errored", "done"].iter().map(|s| s.to_string()).collect()
}
fn d_excerpt() -> usize {
    6
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyConfig {
    #[serde(default = "d_states")]
    pub states: Vec<String>,
    #[serde(default)]
    pub include_excerpt: bool,
    #[serde(default = "d_excerpt")]
    pub excerpt_lines: usize,
    #[serde(default)]
    pub show_full_cwd: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self { states: d_states(), include_excerpt: false, excerpt_lines: d_excerpt(), show_full_cwd: false }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordConfig {
    #[serde(default)]
    pub mode: Mode,
    pub token_file: Option<String>,
    pub webhook_file: Option<String>,
    /// DM-only bot: `allowed_guild_ids` may be empty and guild messages are refused.
    #[serde(default)]
    pub dm_only: bool,
    #[serde(default)]
    pub allowed_guild_ids: Vec<String>,
    #[serde(default)]
    pub allowed_channel_ids: Vec<String>,
    #[serde(default)]
    pub allowed_user_ids: Vec<String>,
    pub notify_channel_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlackConfig {
    #[serde(default)]
    pub mode: Mode,
    pub bot_token_file: Option<String>,
    pub app_token_file: Option<String>,
    pub webhook_file: Option<String>,
    #[serde(default)]
    pub allowed_team_ids: Vec<String>,
    #[serde(default)]
    pub allowed_channel_ids: Vec<String>,
    #[serde(default)]
    pub allowed_user_ids: Vec<String>,
    pub notify_channel_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    /// Log prompt text itself (default: only its SHA-256 and length).
    #[serde(default)]
    pub log_text: bool,
}

/// The `[bridge]` table.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BridgeConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "yes")]
    pub require_host_ptys: bool,
    #[serde(default)]
    pub allow_raw_send: bool,
    #[serde(default)]
    pub allow_shell_targets: bool,
    #[serde(default = "d_max_prompt")]
    pub max_prompt_chars: usize,
    #[serde(default = "d_rate")]
    pub rate_per_minute: u32,
    #[serde(default = "d_burst")]
    pub rate_burst: u32,
    #[serde(default = "d_age")]
    pub max_age_secs: u64,
    /// Optional `*`-glob list narrowing write targets by project (cwd base name).
    #[serde(default)]
    pub allowed_projects: Vec<String>,
    #[serde(default)]
    pub notify: NotifyConfig,
    pub discord: Option<DiscordConfig>,
    pub slack: Option<SlackConfig>,
    #[serde(default)]
    pub audit: AuditConfig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BridgeFile {
    bridge: BridgeConfig,
}

impl BridgeConfig {
    /// Parses a `bridge.toml` document (a `[bridge]` table). Does not validate.
    pub fn from_toml_str(text: &str) -> Result<Self, String> {
        toml::from_str::<BridgeFile>(text).map(|f| f.bridge).map_err(|e| format!("bridge config: {e}"))
    }

    /// Reads and parses `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::from_toml_str(&text)
    }

    /// Every fail-closed check of plan 5.2 item 1 (and limit sanity). Empty = OK.
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        if self.discord.is_none() && self.slack.is_none() {
            errs.push("no platform configured: add [bridge.discord] and/or [bridge.slack]".to_string());
        }
        if self.max_prompt_chars == 0 || self.max_prompt_chars > MAX_PROMPT_CHARS_CEILING {
            errs.push(format!("max_prompt_chars must be 1..={MAX_PROMPT_CHARS_CEILING}"));
        }
        if self.rate_per_minute == 0 || self.rate_per_minute > 600 {
            errs.push("rate_per_minute must be 1..=600".to_string());
        }
        if self.rate_burst == 0 || self.rate_burst > self.rate_per_minute.max(1) {
            errs.push("rate_burst must be 1..=rate_per_minute".to_string());
        }
        if self.max_age_secs == 0 || self.max_age_secs > 600 {
            errs.push("max_age_secs must be 1..=600".to_string());
        }
        for p in &self.allowed_projects {
            if p.is_empty() || p.chars().all(|c| c == '*') {
                errs.push(format!("allowed_projects entry '{p}' matches everything; remove it instead"));
            }
        }
        for s in &self.notify.states {
            if !["working", "blocked", "idle", "done", "errored"].contains(&s.as_str()) {
                errs.push(format!("notify.states: unknown state '{s}'"));
            }
        }
        if let Some(d) = &self.discord {
            validate_discord(d, &mut errs);
        }
        if let Some(s) = &self.slack {
            validate_slack(s, &mut errs);
        }
        errs
    }
}

/// Discord snowflake: 17..=20 ASCII digits.
pub fn is_snowflake(s: &str) -> bool {
    (17..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// Slack id: `prefix` letter then 2..=20 uppercase alphanumerics (`U0123ABCD`, `C0123ABCD`, `T0123ABCD`).
pub fn is_slack_id(s: &str, prefixes: &[char]) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| prefixes.contains(&c))
        && (3..=21).contains(&s.len())
        && it.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn check_list(name: &str, ids: &[String], ok: &dyn Fn(&str) -> bool, required: bool, errs: &mut Vec<String>) {
    if required && ids.is_empty() {
        errs.push(format!("{name} is empty (fail-closed: list at least one id)"));
    }
    for id in ids {
        if !ok(id) {
            errs.push(format!("{name}: '{id}' is not a valid id (no wildcards or placeholders)"));
        }
    }
}

fn need_file(name: &str, v: &Option<String>, errs: &mut Vec<String>) {
    if v.as_deref().is_none_or(|s| s.trim().is_empty()) {
        errs.push(format!("{name} is required for this mode"));
    }
}

fn validate_discord(d: &DiscordConfig, errs: &mut Vec<String>) {
    check_list("discord.allowed_user_ids", &d.allowed_user_ids, &is_snowflake, true, errs);
    check_list("discord.allowed_channel_ids", &d.allowed_channel_ids, &is_snowflake, true, errs);
    check_list("discord.allowed_guild_ids", &d.allowed_guild_ids, &is_snowflake, !d.dm_only, errs);
    if let Some(c) = &d.notify_channel_id
        && !is_snowflake(c)
    {
        errs.push(format!("discord.notify_channel_id: '{c}' is not a valid id"));
    }
    match d.mode {
        Mode::Bot => need_file("discord.token_file", &d.token_file, errs),
        Mode::Webhook => need_file("discord.webhook_file", &d.webhook_file, errs),
    }
}

fn validate_slack(s: &SlackConfig, errs: &mut Vec<String>) {
    check_list("slack.allowed_user_ids", &s.allowed_user_ids, &|v| is_slack_id(v, &['U', 'W']), true, errs);
    check_list("slack.allowed_channel_ids", &s.allowed_channel_ids, &|v| is_slack_id(v, &['C', 'G', 'D']), true, errs);
    check_list("slack.allowed_team_ids", &s.allowed_team_ids, &|v| is_slack_id(v, &['T']), true, errs);
    if let Some(c) = &s.notify_channel_id
        && !is_slack_id(c, &['C', 'G', 'D'])
    {
        errs.push(format!("slack.notify_channel_id: '{c}' is not a valid id"));
    }
    match s.mode {
        Mode::Bot => {
            need_file("slack.bot_token_file", &s.bot_token_file, errs);
            need_file("slack.app_token_file", &s.app_token_file, errs);
        }
        Mode::Webhook => need_file("slack.webhook_file", &s.webhook_file, errs),
    }
}

/// `*`-only glob (no `?`, no classes), case-insensitive.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    let t = text.to_ascii_lowercase();
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == t;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !t.starts_with(first) || t.len() < first.len() + last.len() || !t.ends_with(last) {
        return false;
    }
    let mut rest = &t[first.len()..t.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

/// The section-7 sketch `bilterm bridge init` writes; `{dir}` is the bridge config dir.
pub fn sketch(dir: &Path) -> String {
    let d = dir.display();
    // Not HTML and no secret: TOML whose `<placeholder>` text trips the markup heuristic, and the
    // only interpolation is the config dir naming the 0600 token *files* (contents never read here).
    // nosemgrep: bilterm-html-interpolates-secret
    format!(
        r#"# bilterm chat bridge (docs/plans/chat-bridge-discord-slack.md section 7).
# Replace every <placeholder> with a real id; `bilterm bridge check` refuses until then.
# Tokens live only in the 0600 files named below (never here, never on the command line).
[bridge]
enabled = true
require_host_ptys = true
allow_raw_send = false
allow_shell_targets = false
max_prompt_chars = 4000

[bridge.notify]
states = ["blocked", "errored", "done"]
include_excerpt = false
show_full_cwd = false

[bridge.discord]
mode = "bot"                       # "bot" | "webhook"
token_file = "{d}/discord.token"
allowed_guild_ids = ["<guild id>"]
allowed_channel_ids = ["<channel id>"]
allowed_user_ids = ["<user id>"]
notify_channel_id = "<channel id>"

[bridge.slack]
mode = "bot"
bot_token_file = "{d}/slack-bot.token"
app_token_file = "{d}/slack-app.token"
allowed_team_ids = ["T..."]
allowed_channel_ids = ["C..."]
allowed_user_ids = ["U..."]
notify_channel_id = "C..."

[bridge.audit]
log_text = false
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[bridge]
enabled = true
[bridge.discord]
token_file = "/x/discord.token"
allowed_guild_ids = ["111111111111111111"]
allowed_channel_ids = ["222222222222222222"]
allowed_user_ids = ["333333333333333333"]
[bridge.slack]
bot_token_file = "/x/b"
app_token_file = "/x/a"
allowed_team_ids = ["T0123ABCD"]
allowed_channel_ids = ["C0123ABCD"]
allowed_user_ids = ["U0123ABCD"]
"#;

    #[test]
    fn good_config_validates_with_defaults() {
        let c = BridgeConfig::from_toml_str(GOOD).unwrap();
        assert!(c.validate().is_empty(), "{:?}", c.validate());
        assert!(c.require_host_ptys && !c.allow_raw_send && !c.allow_shell_targets);
        assert_eq!((c.max_prompt_chars, c.rate_per_minute, c.rate_burst, c.max_age_secs), (4000, 10, 3, 60));
    }

    #[test]
    fn empty_or_malformed_allowlists_refuse() {
        for (from, to) in [
            (r#"allowed_user_ids = ["333333333333333333"]"#, "allowed_user_ids = []"),
            (r#"allowed_channel_ids = ["222222222222222222"]"#, r#"allowed_channel_ids = ["*"]"#),
            (r#"allowed_guild_ids = ["111111111111111111"]"#, r#"allowed_guild_ids = ["<guild id>"]"#),
            (r#"allowed_team_ids = ["T0123ABCD"]"#, "allowed_team_ids = []"),
            (r#"allowed_user_ids = ["U0123ABCD"]"#, r#"allowed_user_ids = ["any"]"#),
            (r#"allowed_channel_ids = ["C0123ABCD"]"#, r#"allowed_channel_ids = ["U0123ABCD"]"#),
        ] {
            let c = BridgeConfig::from_toml_str(&GOOD.replacen(from, to, 1)).unwrap();
            assert!(!c.validate().is_empty(), "{to} must refuse");
        }
        let none = BridgeConfig::from_toml_str("[bridge]\nenabled = true\n").unwrap();
        assert!(none.validate()[0].contains("no platform"));
    }

    #[test]
    fn dm_only_discord_needs_no_guilds_and_unknown_keys_refuse() {
        let t = GOOD.replace(r#"allowed_guild_ids = ["111111111111111111"]"#, "dm_only = true");
        assert!(BridgeConfig::from_toml_str(&t).unwrap().validate().is_empty());
        assert!(BridgeConfig::from_toml_str(&GOOD.replace("enabled = true", "enabled = true\ntoken = \"x\"")).is_err());
        let t = GOOD.replace(r#"token_file = "/x/discord.token""#, "");
        assert!(BridgeConfig::from_toml_str(&t).unwrap().validate().iter().any(|e| e.contains("token_file")));
    }

    #[test]
    fn init_sketch_parses_but_refuses_until_edited() {
        let c = BridgeConfig::from_toml_str(&sketch(Path::new("/cfg/bilterm/bridge"))).unwrap();
        let errs = c.validate();
        assert!(errs.iter().any(|e| e.contains("<guild id>")) && errs.iter().any(|e| e.contains("T...")), "{errs:?}");
        assert_eq!(c.discord.unwrap().token_file.as_deref(), Some("/cfg/bilterm/bridge/discord.token"));
    }

    #[test]
    fn ids_and_globs() {
        assert!(is_snowflake("123456789012345678") && !is_snowflake("12345") && !is_snowflake("12345678901234567x"));
        assert!(is_slack_id("W0ABCDEF", &['U', 'W']) && !is_slack_id("u0abc", &['U']) && !is_slack_id("U", &['U']));
        assert!(glob_match("laser-*", "Laser-Cutter") && glob_match("*cut*", "laser-cutter") && glob_match("a", "A"));
        assert!(!glob_match("laser-*", "maser-x") && !glob_match("a*b*c", "acb"));
    }

    #[test]
    fn paths_follow_xdg_then_home() {
        let p = BridgePaths { xdg_config_home: None, xdg_state_home: None, home: Some("/h".into()) };
        assert_eq!(p.config_file().unwrap(), Path::new("/h/.config/bilterm/bridge/bridge.toml"));
        assert_eq!(p.state_dir().unwrap(), Path::new("/h/.local/state/bilterm/bridge"));
        assert_eq!(p.expand("~/t"), Path::new("/h/t"));
        let p = BridgePaths { xdg_config_home: Some("/c".into()), xdg_state_home: Some("rel".into()), home: Some("/h".into()) };
        assert_eq!(p.config_dir().unwrap(), Path::new("/c/bilterm/bridge"));
        assert_eq!(p.state_dir().unwrap(), Path::new("/h/.local/state/bilterm/bridge"));
    }
}
