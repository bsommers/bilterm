//! Fail-closed inbound gate (plan 5.2) and per-pane write policy (plan 5.4).
//!
//! [`Gate::screen`] runs before parsing: loop guard (bot / webhook / self / edit / subtype),
//! allowlists (user, channel, and guild or team), age limit, duplicate delivery, raw size. Every
//! failure there is a silent drop (no reply: no oracle for unauthorized senders). The rate limit
//! applies only to parsed commands ([`Gate::take_token`]), so ordinary chatter in an allowlisted
//! channel never consumes a user's budget.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::bridge::config::{BridgeConfig, glob_match};
use crate::bridge::parse::Verb;
use crate::bridge::resolve::PaneInfo;
use crate::bridge::transport::{InboundMessage, Platform};

/// Message ids remembered for duplicate suppression.
pub const DEDUPE_CAPACITY: usize = 1024;

/// Result of [`Gate::screen`]: `Err(reason)` = drop silently, audited as `dropped:<reason>`.
pub type Screen = Result<(), &'static str>;

/// Token bucket per user, in exact integer units (one token = [`TOKEN`]).
#[derive(Clone, Copy, Debug)]
struct Bucket {
    units: u64,
    last_ms: u64,
}

/// Units per token: one minute in ms, so refill is `rate_per_minute` units per ms.
const TOKEN: u64 = 60_000;

/// Inbound gate state: allowlist copy, rate buckets, dedupe LRU.
#[derive(Debug)]
pub struct Gate {
    cfg: BridgeConfig,
    buckets: HashMap<String, Bucket>,
    seen: HashSet<String>,
    order: VecDeque<String>,
}

fn listed(list: &[String], v: &str) -> bool {
    list.iter().any(|x| x == v)
}

impl Gate {
    pub fn new(cfg: &BridgeConfig) -> Self {
        Self { cfg: cfg.clone(), buckets: HashMap::new(), seen: HashSet::new(), order: VecDeque::new() }
    }

    /// Loop guard, allowlists, age, dedupe and raw size. `self_id` = the bridge's own user id.
    pub fn screen(&mut self, msg: &InboundMessage, self_id: Option<&str>, now_ms: u64) -> Screen {
        if msg.webhook_id.is_some() {
            return Err("webhook");
        }
        if msg.author_is_bot {
            return Err("bot");
        }
        if self_id.is_some_and(|s| s == msg.user_id) {
            return Err("self");
        }
        if msg.is_edit {
            return Err("edit");
        }
        if msg.subtype.is_some() {
            return Err("subtype");
        }
        self.allowlisted(msg)?;
        let max_age = self.cfg.max_age_secs * 1000;
        if msg.sent_at_ms == 0 || now_ms.saturating_sub(msg.sent_at_ms) > max_age || msg.sent_at_ms.saturating_sub(now_ms) > max_age {
            return Err("stale");
        }
        if msg.id.is_empty() || !self.remember(&msg.id) {
            return Err("duplicate");
        }
        // Hard cap before parsing (prefix + verb + target overhead on top of the prompt limit).
        if msg.text.chars().count() > self.cfg.max_prompt_chars + 256 {
            return Err("too_long");
        }
        Ok(())
    }

    fn allowlisted(&self, msg: &InboundMessage) -> Screen {
        match msg.platform {
            Platform::Discord => {
                let d = self.cfg.discord.as_ref().ok_or("platform")?;
                // Belt and braces: config validation already refused empty lists.
                if d.allowed_user_ids.is_empty() || d.allowed_channel_ids.is_empty() {
                    return Err("empty_allowlist");
                }
                if !listed(&d.allowed_user_ids, &msg.user_id) {
                    return Err("user");
                }
                if !listed(&d.allowed_channel_ids, &msg.channel_id) {
                    return Err("channel");
                }
                match msg.guild_or_team.as_deref() {
                    None if msg.is_dm => Ok(()),
                    None => Err("guild"),
                    Some(_) if d.dm_only => Err("guild"),
                    Some(g) if listed(&d.allowed_guild_ids, g) => Ok(()),
                    Some(_) => Err("guild"),
                }
            }
            Platform::Slack => {
                let s = self.cfg.slack.as_ref().ok_or("platform")?;
                if s.allowed_user_ids.is_empty() || s.allowed_channel_ids.is_empty() || s.allowed_team_ids.is_empty() {
                    return Err("empty_allowlist");
                }
                if !listed(&s.allowed_user_ids, &msg.user_id) {
                    return Err("user");
                }
                if !listed(&s.allowed_channel_ids, &msg.channel_id) {
                    return Err("channel");
                }
                match msg.guild_or_team.as_deref() {
                    Some(t) if listed(&s.allowed_team_ids, t) => Ok(()),
                    _ => Err("team"),
                }
            }
        }
    }

    /// Records `id`; false when it was already seen. Bounded LRU of [`DEDUPE_CAPACITY`].
    fn remember(&mut self, id: &str) -> bool {
        if self.seen.contains(id) {
            return false;
        }
        if self.order.len() >= DEDUPE_CAPACITY
            && let Some(old) = self.order.pop_front()
        {
            self.seen.remove(&old);
        }
        self.seen.insert(id.to_string());
        self.order.push_back(id.to_string());
        true
    }

    /// Per-user token bucket (`rate_per_minute`, burst `rate_burst`). False = rate limited.
    pub fn take_token(&mut self, platform: Platform, user: &str, now_ms: u64) -> bool {
        let cap = u64::from(self.cfg.rate_burst) * TOKEN;
        let rate = u64::from(self.cfg.rate_per_minute);
        let b = self.buckets.entry(format!("{}:{user}", platform.as_str())).or_insert(Bucket { units: cap, last_ms: now_ms });
        b.units = b.units.saturating_add(now_ms.saturating_sub(b.last_ms).saturating_mul(rate)).min(cap);
        b.last_ms = b.last_ms.max(now_ms);
        if b.units >= TOKEN {
            b.units -= TOKEN;
            true
        } else {
            false
        }
    }
}

/// Write policy for `verb` on `pane` (5.4). `Err` = refusal reply text; the host re-checks PROT
/// and `!ECHO LOCK` authoritatively. Read verbs always pass.
pub fn write_policy(cfg: &BridgeConfig, verb: Verb, pane: &PaneInfo) -> Result<(), String> {
    if !verb.is_write() {
        return Ok(());
    }
    let who = pane.label();
    if verb == Verb::Send && !cfg.allow_raw_send {
        return Err("Refused: raw `!send` is disabled (`allow_raw_send = false`).".to_string());
    }
    if pane.echo_lock {
        return Err(format!("Refused: `{who}` is at a `!ECHO LOCK` password prompt."));
    }
    if pane.read_only {
        return Err(format!("Refused: `{who}` is locked read-only (PROT)."));
    }
    if cfg.require_host_ptys && !pane.host_ptys {
        return Err(format!(
            "Refused: `{who}` is not on a `--host-ptys` session host (`require_host_ptys = true`)."
        ));
    }
    if !pane.agent && !cfg.allow_shell_targets {
        return Err(format!("Refused: `{who}` has no detected agent (`allow_shell_targets = false`)."));
    }
    if !cfg.allowed_projects.is_empty() {
        let project = pane.project.as_deref().unwrap_or("");
        if !cfg.allowed_projects.iter().any(|g| glob_match(g, project)) {
            return Err(format!("Refused: project `{project}` of `{who}` is not in `allowed_projects`."));
        }
    }
    if verb == Verb::Approve && pane.state != "blocked" {
        return Err(format!("Refused: `{who}` is `{}`, not `blocked`; nothing to approve.", pane.state));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: &str = r#"
[bridge]
[bridge.discord]
token_file = "/x"
allowed_guild_ids = ["111111111111111111"]
allowed_channel_ids = ["222222222222222222"]
allowed_user_ids = ["333333333333333333"]
[bridge.slack]
bot_token_file = "/x"
app_token_file = "/y"
allowed_team_ids = ["T0123ABCD"]
allowed_channel_ids = ["C0123ABCD"]
allowed_user_ids = ["U0123ABCD"]
"#;

    fn cfg() -> BridgeConfig {
        BridgeConfig::from_toml_str(CFG).unwrap()
    }

    fn discord(id: &str) -> InboundMessage {
        InboundMessage {
            platform: Platform::Discord,
            id: id.into(),
            user_id: "333333333333333333".into(),
            channel_id: "222222222222222222".into(),
            guild_or_team: Some("111111111111111111".into()),
            is_dm: false,
            author_is_bot: false,
            webhook_id: None,
            subtype: None,
            is_edit: false,
            sent_at_ms: 1_000_000,
            text: "!help".into(),
            reply_to: None,
        }
    }

    #[test]
    fn decision_table() {
        let now = 1_000_000;
        type Edit = fn(&mut InboundMessage);
        let rows: &[(&str, Edit, Screen)] = &[
            ("allowed", |_| {}, Ok(())),
            ("webhook", |m| m.webhook_id = Some("9".into()), Err("webhook")),
            ("bot", |m| m.author_is_bot = true, Err("bot")),
            ("self", |m| m.user_id = "999999999999999999".into(), Err("self")),
            ("edit", |m| m.is_edit = true, Err("edit")),
            ("subtype", |m| m.subtype = Some("message_changed".into()), Err("subtype")),
            ("user", |m| m.user_id = "444444444444444444".into(), Err("user")),
            ("channel", |m| m.channel_id = "444444444444444444".into(), Err("channel")),
            ("guild", |m| m.guild_or_team = Some("444444444444444444".into()), Err("guild")),
            ("no guild, not dm", |m| m.guild_or_team = None, Err("guild")),
            ("dm", |m| {
                m.guild_or_team = None;
                m.is_dm = true;
            }, Ok(())),
            ("old", |m| m.sent_at_ms = 1_000_000 - 61_000, Err("stale")),
            ("future", |m| m.sent_at_ms = 1_000_000 + 61_000, Err("stale")),
            ("no timestamp", |m| m.sent_at_ms = 0, Err("stale")),
            ("huge", |m| m.text = "x".repeat(4000 + 257), Err("too_long")),
        ];
        for (i, (name, edit, want)) in rows.iter().enumerate() {
            let mut g = Gate::new(&cfg());
            let mut m = discord(&format!("m{i}"));
            // Self check needs the bot id to equal the author for the "self" row only.
            edit(&mut m);
            assert_eq!(g.screen(&m, Some("999999999999999999"), now), *want, "{name}");
        }
    }

    #[test]
    fn slack_requires_team() {
        let mut g = Gate::new(&cfg());
        let mut m = discord("s1");
        m.platform = Platform::Slack;
        m.user_id = "U0123ABCD".into();
        m.channel_id = "C0123ABCD".into();
        m.guild_or_team = Some("T0123ABCD".into());
        assert_eq!(g.screen(&m, None, 1_000_000), Ok(()));
        m.id = "s2".into();
        m.guild_or_team = Some("T9999".into());
        assert_eq!(g.screen(&m, None, 1_000_000), Err("team"));
        m.guild_or_team = None;
        assert_eq!(g.screen(&m, None, 1_000_000), Err("team"));
        let only_discord = BridgeConfig::from_toml_str(&CFG[..CFG.find("[bridge.slack]").unwrap()]).unwrap();
        assert_eq!(Gate::new(&only_discord).screen(&m, None, 1_000_000), Err("platform"));
    }

    #[test]
    fn dedupe_is_bounded_lru() {
        let mut g = Gate::new(&cfg());
        assert_eq!(g.screen(&discord("a"), None, 1_000_000), Ok(()));
        assert_eq!(g.screen(&discord("a"), None, 1_000_000), Err("duplicate"));
        for i in 0..DEDUPE_CAPACITY {
            g.remember(&format!("x{i}"));
        }
        assert_eq!(g.seen.len(), DEDUPE_CAPACITY);
        assert_eq!(g.screen(&discord("a"), None, 1_000_000), Ok(()), "evicted after capacity");
    }

    #[test]
    fn rate_limit_burst_then_refill() {
        let mut g = Gate::new(&cfg());
        let t0 = 10_000_000;
        assert!((0..3).all(|_| g.take_token(Platform::Discord, "u", t0)));
        assert!(!g.take_token(Platform::Discord, "u", t0));
        assert!(g.take_token(Platform::Discord, "other", t0), "per user");
        assert!(!g.take_token(Platform::Discord, "u", t0 + 5_000));
        assert!(g.take_token(Platform::Discord, "u", t0 + 6_000), "10/min = one token per 6 s");
    }

    fn agent_pane() -> PaneInfo {
        PaneInfo { id: 2, pane_ref: "w1:p2".into(), state: "blocked".into(), agent: true, host_ptys: true, project: Some("laser-cutter".into()), ..PaneInfo::default() }
    }

    #[test]
    fn write_policy_table() {
        let c = cfg();
        let ok = agent_pane();
        assert_eq!(write_policy(&c, Verb::Prompt, &ok), Ok(()));
        assert_eq!(write_policy(&c, Verb::Approve, &ok), Ok(()));
        let refuse = |p: &PaneInfo, v: Verb, needle: &str| {
            let e = write_policy(&c, v, p).unwrap_err();
            assert!(e.contains(needle), "{e}");
        };
        refuse(&PaneInfo { echo_lock: true, ..ok.clone() }, Verb::Interrupt, "ECHO LOCK");
        refuse(&PaneInfo { read_only: true, ..ok.clone() }, Verb::Prompt, "PROT");
        refuse(&PaneInfo { host_ptys: false, ..ok.clone() }, Verb::Prompt, "host-ptys");
        refuse(&PaneInfo { agent: false, ..ok.clone() }, Verb::Prompt, "no detected agent");
        refuse(&PaneInfo { state: "idle".into(), ..ok.clone() }, Verb::Approve, "not `blocked`");
        refuse(&ok, Verb::Send, "allow_raw_send");
        // Reads are never policed.
        assert_eq!(write_policy(&c, Verb::Last, &PaneInfo { read_only: true, echo_lock: true, ..PaneInfo::default() }), Ok(()));
        let mut open = c.clone();
        open.require_host_ptys = false;
        open.allow_shell_targets = true;
        open.allow_raw_send = true;
        assert_eq!(write_policy(&open, Verb::Send, &PaneInfo { host_ptys: false, agent: false, ..ok.clone() }), Ok(()));
        open.allowed_projects = vec!["laser-*".into()];
        assert_eq!(write_policy(&open, Verb::Prompt, &ok), Ok(()));
        open.allowed_projects = vec!["other".into()];
        assert!(write_policy(&open, Verb::Prompt, &ok).unwrap_err().contains("allowed_projects"));
    }
}
