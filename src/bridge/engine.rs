//! One inbound message through the whole pipeline: gate (5.2) -> parse (5.1) -> rate limit ->
//! resolve (5.3) -> write policy (5.4) -> host RPC -> reply, with one audit line (5.6) per
//! message. Every write RPC targets the resolved pane by `pane_key` and carries
//! `source = bridge:<platform>:<user id>`; no code path sets `allow_echo_lock` or `force`.

use std::collections::HashMap;

use crate::api::JsonValue;
use crate::bridge::audit::{AuditLog, AuditRecord, Resolved, sha256_hex};
use crate::bridge::config::BridgeConfig;
use crate::bridge::gate::{Gate, write_policy};
use crate::bridge::parse::{Command, Parsed, TargetRef, Verb, parse};
use crate::bridge::resolve::{PaneInfo, ResolveError, resolve, snapshot};
use crate::bridge::rpc::HostRpc;
use crate::bridge::transport::{ChatTransport, InboundMessage, OutboundAlert};
use crate::wm::agent_interrupt::MAX_SOURCE_LEN;

/// Byte cap for `!last` output.
pub const LAST_MAX_BYTES: usize = 1500;
/// Most panes listed by `!list`.
pub const LIST_MAX: usize = 30;

/// What happened to one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// `executed` | `refused:<reason>` | `dropped:<reason>`.
    pub verdict: String,
    /// Chat reply (never for drops).
    pub reply: Option<String>,
    pub record: AuditRecord,
}

struct Exec {
    verdict: String,
    reply: String,
    resolved: Option<PaneInfo>,
    rpc: Option<String>,
    rpc_result: Option<String>,
}

impl Exec {
    fn refused(reason: &str, reply: impl Into<String>) -> Self {
        Self { verdict: format!("refused:{reason}"), reply: reply.into(), resolved: None, rpc: None, rpc_result: None }
    }
}

/// The audit `source` label for a sender (`bridge:<platform>:<user id>`), capped to the host limit.
pub fn source_label(msg: &InboundMessage) -> String {
    let mut s: String = format!("bridge:{}:{}", msg.platform.as_str(), msg.user_id)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._:@#-".contains(*c))
        .collect();
    s.truncate(MAX_SOURCE_LEN);
    s
}

/// The host RPC for a write or read verb on a resolved pane. The only place params are built:
/// it never emits `allow_echo_lock` or `force`.
pub fn rpc_params(verb: Verb, pane: &PaneInfo, text: &str, source: &str) -> Option<(&'static str, JsonValue)> {
    let key = ("pane_key", JsonValue::String(pane.pane_key.clone()));
    let src = ("source", JsonValue::String(source.to_string()));
    let text_v = ("text", JsonValue::String(text.to_string()));
    Some(match verb {
        Verb::Prompt => ("agent.prompt", JsonValue::obj([key, text_v, src])),
        Verb::Approve => ("agent.approve", JsonValue::obj([key, ("answer", JsonValue::String(text.to_string())), src])),
        Verb::Interrupt => ("agent.interrupt", JsonValue::obj([key, src])),
        Verb::Send => ("pane.send", JsonValue::obj([key, text_v, ("enter", JsonValue::Bool(true)), src])),
        Verb::Last => (
            "agent.last_turn",
            JsonValue::obj([key, ("redact", JsonValue::Bool(true)), ("max_bytes", JsonValue::Number(LAST_MAX_BYTES as i64))]),
        ),
        Verb::Help | Verb::List | Verb::Coords => return None,
    })
}

fn help_text() -> String {
    [
        "**bilterm bridge commands**",
        "- `!list` / `!list all` - agent panes (all panes) with coordinates",
        "- `!coords <coord>` - resolve a coordinate",
        "- `!last <target>` - last turn of a pane (redacted)",
        "- `!prompt <target> <text>` (`!p`) - prompt an agent",
        "- `!approve <target> [yes|no|esc]` - answer a blocked agent",
        "- `!interrupt <target>` (`!stop`) - send Ctrl-C",
        "- `!send <target> <text>` - raw line to a pane (off unless `allow_raw_send`)",
        "- Reply to a bridge alert to prompt that agent; `!last`, `!approve yes`, `!interrupt` work as replies too.",
        "Targets: coordinate `d0:w1:main:y2`, pane `w1:p2`, `@name` / `@blocked`, agent name or project.",
    ]
    .join("\n")
}

fn fence(s: &str) -> String {
    s.replace("```", "'''")
}

/// The bridge engine over a host RPC client.
#[derive(Debug)]
pub struct Bridge<R: HostRpc> {
    cfg: BridgeConfig,
    gate: Gate,
    rpc: R,
    audit: Option<AuditLog>,
    /// Alert message id -> `pane_key` (in memory in CB1; the persistent `0600` map is CB2).
    reply_map: HashMap<String, String>,
}

impl<R: HostRpc> Bridge<R> {
    /// Refuses a config that fails validation (fail-closed start).
    pub fn new(cfg: BridgeConfig, rpc: R, audit: Option<AuditLog>) -> Result<Self, Vec<String>> {
        let errs = cfg.validate();
        if !errs.is_empty() {
            return Err(errs);
        }
        Ok(Self { gate: Gate::new(&cfg), cfg, rpc, audit, reply_map: HashMap::new() })
    }

    pub fn rpc_mut(&mut self) -> &mut R {
        &mut self.rpc
    }

    /// Records that alert `message_id` is about `pane_key` (replies route by it).
    pub fn remember_alert(&mut self, message_id: &str, pane_key: &str) {
        self.reply_map.insert(message_id.to_string(), pane_key.to_string());
    }

    /// Posts `alert` and remembers its pane for reply routing.
    pub fn post_alert(&mut self, t: &mut dyn ChatTransport, alert: &OutboundAlert) -> Result<String, String> {
        let id = t.post(alert)?;
        if let Some(k) = &alert.pane_key {
            self.remember_alert(&id, k);
        }
        Ok(id)
    }

    /// Drains `t`: every inbound message is handled, replied to when there is a reply, audited.
    pub fn run(&mut self, t: &mut dyn ChatTransport, now_ms: &dyn Fn() -> u64) -> Result<Vec<Outcome>, String> {
        t.connect()?;
        let mut out = Vec::new();
        while let Some(msg) = t.next_event() {
            let self_id = t.self_user_id().map(str::to_string);
            let o = self.handle(&msg, self_id.as_deref(), now_ms());
            if let Some(r) = &o.reply
                && let Err(e) = t.reply(&msg, r)
            {
                tracing::warn!("bridge: reply failed: {e}");
            }
            out.push(o);
        }
        Ok(out)
    }

    /// Handles one message.
    pub fn handle(&mut self, msg: &InboundMessage, self_id: Option<&str>, now_ms: u64) -> Outcome {
        let mut rec = AuditRecord {
            at: now_ms,
            platform: msg.platform.as_str().to_string(),
            team: msg.guild_or_team.clone(),
            channel: msg.channel_id.clone(),
            user: msg.user_id.clone(),
            message_id: msg.id.clone(),
            text_sha256: sha256_hex(msg.text.as_bytes()),
            text_len: msg.text.len(),
            text: self.cfg.audit.log_text.then(|| msg.text.clone()),
            ..AuditRecord::default()
        };
        let (verdict, reply) = match self.gate.screen(msg, self_id, now_ms) {
            Err(reason) => (format!("dropped:{reason}"), None),
            Ok(()) => match parse(&msg.text, msg.reply_to.as_ref()) {
                Parsed::Ignore => ("dropped:not_command".to_string(), None),
                _ if !self.gate.take_token(msg.platform, &msg.user_id, now_ms) => (
                    "refused:rate".to_string(),
                    Some(format!("Rate limited: at most {} commands per minute.", self.cfg.rate_per_minute)),
                ),
                Parsed::Usage(u) => ("refused:usage".to_string(), Some(u.to_string())),
                Parsed::Command(c) => {
                    rec.verb = Some(c.verb.as_str().to_string());
                    let e = self.execute(&c, msg);
                    rec.resolved = e.resolved.as_ref().map(|p| Resolved { pane_key: p.pane_key.clone(), coord: p.label().to_string() });
                    rec.rpc = e.rpc;
                    rec.rpc_result = e.rpc_result;
                    (e.verdict, Some(e.reply))
                }
            },
        };
        rec.verdict = verdict.clone();
        if let Some(log) = &self.audit
            && let Err(e) = log.append(&rec)
        {
            tracing::warn!("bridge: audit append failed: {e}");
        }
        Outcome { verdict, reply, record: rec }
    }

    fn execute(&mut self, c: &Command, msg: &InboundMessage) -> Exec {
        match c.verb {
            Verb::Help => return Exec { verdict: "executed".into(), reply: help_text(), resolved: None, rpc: None, rpc_result: None },
            Verb::List => return self.list(c.text == "all"),
            Verb::Coords => return self.coords(&c.text),
            _ => {}
        }
        if matches!(c.verb, Verb::Prompt | Verb::Send) && c.text.chars().count() > self.cfg.max_prompt_chars {
            let n = c.text.chars().count();
            return Exec::refused("too_long", format!("Rejected: message length {n} exceeds max_prompt_chars={}.", self.cfg.max_prompt_chars));
        }
        if c.verb == Verb::Send && !self.cfg.allow_raw_send {
            return Exec::refused("send_disabled", "Refused: raw `!send` is disabled (`allow_raw_send = false`).");
        }
        let panes = match snapshot(&mut self.rpc) {
            Ok(p) => p,
            Err(e) => return Exec::refused("host", format!("Host error: {e}")),
        };
        let reply_key = match &c.target {
            TargetRef::Reply { message_id, .. } => self.reply_map.get(message_id).cloned(),
            _ => None,
        };
        let pane = match resolve(&mut self.rpc, &panes, &c.target, c.verb.is_write(), reply_key.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                let reason = match e {
                    ResolveError::Missing => "no_target",
                    ResolveError::NotFound(_) => "not_found",
                    ResolveError::Stale(_) => "stale_target",
                    ResolveError::Ambiguous { .. } => "ambiguous",
                    ResolveError::SubstringWrite { .. } => "substring_write",
                };
                return Exec::refused(reason, e.to_string());
            }
        };
        if let Err(why) = write_policy(&self.cfg, c.verb, &pane) {
            return Exec { resolved: Some(pane), ..Exec::refused("policy", why) };
        }
        let Some((method, params)) = rpc_params(c.verb, &pane, &c.text, &source_label(msg)) else {
            return Exec::refused("internal", "Unsupported verb.");
        };
        let label = pane.label().to_string();
        match self.rpc.call(method, params) {
            Ok(v) => {
                let reply = match c.verb {
                    Verb::Last => {
                        let text = v.get("response").and_then(JsonValue::as_str).unwrap_or("");
                        format!("**Last output** (`{label}` `{}`)\n```\n{}\n```", pane.project.as_deref().unwrap_or("-"), fence(text))
                    }
                    Verb::Prompt => format!("Prompted `{label}` ({} chars).", c.text.chars().count()),
                    Verb::Approve => format!("Answered `{}` on `{label}`.", c.text),
                    Verb::Interrupt => format!("Interrupted `{label}`."),
                    _ => format!("Sent to `{label}`."),
                };
                Exec { verdict: "executed".into(), reply, resolved: Some(pane), rpc: Some(method.into()), rpc_result: Some("ok".into()) }
            }
            Err(e) => Exec {
                verdict: "refused:host".into(),
                reply: format!("Error (`{label}`): {e}"),
                resolved: Some(pane),
                rpc: Some(method.into()),
                rpc_result: Some(e),
            },
        }
    }

    fn list(&mut self, all: bool) -> Exec {
        let panes = match snapshot(&mut self.rpc) {
            Ok(p) => p,
            Err(e) => return Exec::refused("host", format!("Host error: {e}")),
        };
        let shown: Vec<&PaneInfo> = panes.iter().filter(|p| all || p.agent).collect();
        let mut lines: Vec<String> = shown.iter().take(LIST_MAX).map(|p| p.line()).collect();
        if shown.len() > LIST_MAX {
            lines.push(format!("... and {} more.", shown.len() - LIST_MAX));
        }
        if lines.is_empty() {
            lines.push(if all { "No live panes." } else { "No agent panes (try `!list all`)." }.to_string());
        }
        Exec { verdict: "executed".into(), reply: lines.join("\n"), resolved: None, rpc: Some("pane.list".into()), rpc_result: Some("ok".into()) }
    }

    fn coords(&mut self, coord: &str) -> Exec {
        let r = self.rpc.call("coords.resolve", JsonValue::obj([("coord", JsonValue::String(coord.to_string()))]));
        match r {
            Ok(v) => {
                let coords: Vec<String> =
                    v.get("coords").and_then(JsonValue::as_array).unwrap_or(&[]).iter().filter_map(JsonValue::as_str).map(|c| format!("`{c}`")).collect();
                let reply = if coords.is_empty() { format!("`{coord}` matches no pane.") } else { coords.join("\n") };
                Exec { verdict: "executed".into(), reply, resolved: None, rpc: Some("coords.resolve".into()), rpc_result: Some("ok".into()) }
            }
            Err(e) => Exec {
                verdict: "refused:host".into(),
                reply: format!("Error: {e}"),
                resolved: None,
                rpc: Some("coords.resolve".into()),
                rpc_result: Some(e),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::transport::Platform;

    #[test]
    fn params_never_carry_overrides() {
        let pane = PaneInfo { pane_key: "abc.2.7".into(), ..PaneInfo::default() };
        for verb in [Verb::Prompt, Verb::Approve, Verb::Interrupt, Verb::Send, Verb::Last, Verb::List, Verb::Coords, Verb::Help] {
            let Some((method, params)) = rpc_params(verb, &pane, "allow_echo_lock force", "bridge:discord:1") else { continue };
            let wire = params.to_json_string();
            let keys: Vec<&String> = match &params {
                JsonValue::Object(m) => m.keys().collect(),
                _ => panic!("params must be an object"),
            };
            assert!(!keys.iter().any(|k| *k == "allow_echo_lock" || *k == "force"), "{method}: {wire}");
            assert!(!wire.contains("\"allow_echo_lock\":") && !wire.contains("\"force\":"), "{method}: {wire}");
            assert!(wire.contains("\"pane_key\":\"abc.2.7\""), "{method} targets by pane_key: {wire}");
        }
    }

    #[test]
    fn source_label_shape() {
        let msg: InboundMessage = serde_json::from_str(
            r#"{"platform":"discord","id":"m","user_id":"12345678901234567890","channel_id":"c","text":""}"#,
        )
        .unwrap();
        let s = source_label(&msg);
        assert_eq!(s, "bridge:discord:12345678901234567890");
        assert!(crate::wm::agent_interrupt::validate_source(&s).is_ok());
        let mut evil = msg.clone();
        evil.platform = Platform::Slack;
        evil.user_id = "U1\n; rm".into();
        assert_eq!(source_label(&evil), "bridge:slack:U1rm");
    }
}
