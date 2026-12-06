//! Chat bridge CB1 (docs/plans/chat-bridge-discord-slack.md sections 5.1-5.4): mock transport +
//! the real bridge engine driving real RPCs against a headless host plane. Every RPC the bridge
//! sends is checked for `allow_echo_lock` / `force`. No network. Needs `--features chat-bridge`.
#![cfg(all(unix, feature = "chat-bridge"))]

use std::time::Instant;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::bridge::audit::AuditLog;
use bilterm::bridge::config::BridgeConfig;
use bilterm::bridge::transport::{InboundMessage, MockTransport, OutboundAlert, Platform, ReplyRef};
use bilterm::bridge::{Bridge, HostRpc, Outcome};
use bilterm::wm::agent_state::AgentState;

const NOW: u64 = 1_800_000_000_000;
const GUILD: &str = "111111111111111111";
const CHANNEL: &str = "222222222222222222";
const USER: &str = "333333333333333333";
const BOT: &str = "999999999999999999";

/// `HostRpc` over a headless plane; records every call and refuses override flags outright.
struct Plane {
    cp: AutomationControlPlane,
    calls: Vec<(String, String)>,
}

impl HostRpc for Plane {
    fn call(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String> {
        let wire = params.to_json_string();
        assert!(!wire.contains("\"allow_echo_lock\"") && !wire.contains("\"force\""), "{method} sent an override: {wire}");
        self.calls.push((method.to_string(), wire));
        self.cp.dispatch_method(method, &params)
    }
}

impl Plane {
    fn sent(&self, method: &str) -> Vec<&str> {
        self.calls.iter().filter(|(m, _)| m == method).map(|(_, p)| p.as_str()).collect()
    }
}

fn config(extra: &str) -> BridgeConfig {
    let text = format!(
        "[bridge]\nenabled = true\n{extra}\n[bridge.discord]\ntoken_file = \"/unused\"\nallowed_guild_ids = [\"{GUILD}\"]\n\
         allowed_channel_ids = [\"{CHANNEL}\"]\nallowed_user_ids = [\"{USER}\"]\n\
         [bridge.slack]\nbot_token_file = \"/b\"\napp_token_file = \"/a\"\nallowed_team_ids = [\"T0123ABCD\"]\n\
         allowed_channel_ids = [\"C0123ABCD\"]\nallowed_user_ids = [\"U0123ABCD\"]\n"
    );
    BridgeConfig::from_toml_str(&text).unwrap()
}

/// Panes on headless planes are never `host_ptys`, so write tests opt out of that guard; the
/// guard itself is covered by `host_ptys_required_by_default`.
const OPEN: &str = "require_host_ptys = false";

/// Two panes; pane 2 is an idle agent with project `laser-cutter`.
fn plane() -> Plane {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.dispatch_method("pane.split", &JsonValue::obj([("direction", JsonValue::String("v".into()))])).unwrap();
    cp.wm.pane_mut(2).unwrap().set_tracked_cwd(Some("/work/src/maker/laser-cutter".into()));
    cp.wm.report_agent_state(2, Some(AgentState::Idle));
    cp.wm.update_agent_states(Instant::now());
    Plane { cp, calls: Vec::new() }
}

fn bridge(extra: &str) -> Bridge<Plane> {
    Bridge::new(config(extra), plane(), None).unwrap()
}

fn msg(id: &str, text: &str) -> InboundMessage {
    InboundMessage {
        platform: Platform::Discord,
        id: id.into(),
        user_id: USER.into(),
        channel_id: CHANNEL.into(),
        guild_or_team: Some(GUILD.into()),
        is_dm: false,
        author_is_bot: false,
        webhook_id: None,
        subtype: None,
        is_edit: false,
        sent_at_ms: NOW,
        text: text.into(),
        reply_to: None,
    }
}

fn reply_to(id: &str, text: &str, alert_id: &str, content: &str) -> InboundMessage {
    InboundMessage { reply_to: Some(ReplyRef { message_id: alert_id.into(), from_bridge: true, content: content.into() }), ..msg(id, text) }
}

/// Runs messages through the mock transport; returns outcomes and the transport.
fn drive(b: &mut Bridge<Plane>, msgs: Vec<InboundMessage>) -> (Vec<Outcome>, MockTransport) {
    let mut t = MockTransport::new(Platform::Discord, BOT);
    for m in msgs {
        t.push(m);
    }
    let out = b.run(&mut t, &|| NOW).unwrap();
    (out, t)
}

/// One message with a fresh id (dedupe never interferes).
fn one(b: &mut Bridge<Plane>, text: &str) -> Outcome {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = format!("one-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    drive(b, vec![msg(&id, text)]).0.remove(0)
}

fn reply_text(o: &Outcome) -> &str {
    o.reply.as_deref().unwrap_or("")
}

fn pty(b: &mut Bridge<Plane>, id: usize) -> Vec<u8> {
    b.rpc_mut().cp.wm.pane(id).unwrap().last_pty_write().to_vec()
}

fn coord_of(b: &mut Bridge<Plane>, id: usize) -> String {
    let r = b.rpc_mut().cp.dispatch_method("coords.format", &JsonValue::obj([("pane_id", JsonValue::Number(id as i64))])).unwrap();
    r.get("path").and_then(JsonValue::as_str).unwrap().to_string()
}

fn set_state(b: &mut Bridge<Plane>, id: usize, st: AgentState) {
    let wm = &mut b.rpc_mut().cp.wm;
    wm.report_agent_state(id, Some(st));
    wm.update_agent_states(Instant::now());
}

// ---------------------------------------------------------------- 5.1 verb list

#[test]
fn v51_help_list_coords() {
    let mut b = bridge(&format!("{OPEN}\nrate_burst = 5"));
    let (out, t) = drive(&mut b, vec![msg("a", "!help"), msg("b", "!list"), msg("c", "!list all")]);
    assert!(out.iter().all(|o| o.verdict == "executed"), "{out:?}");
    assert!(t.replies_to("a")[0].contains("!prompt <target> <text>"));
    let list = t.replies_to("b")[0];
    assert!(list.contains("w1:p2") && !list.contains("w1:p1") && list.contains("laser-cutter"), "{list}");
    let all = t.replies_to("c")[0];
    assert!(all.contains("w1:p1") && all.contains("w1:p2"), "{all}");
    let c2 = coord_of(&mut b, 2);
    assert!(list.contains(&c2), "list shows coordinates: {list}");
    let o = one(&mut b, &format!("!coords {c2}"));
    assert_eq!(o.verdict, "executed");
    assert!(reply_text(&o).contains(&c2));
    assert_eq!(b.rpc_mut().sent("coords.resolve").len(), 1);
}

#[test]
fn v51_last_is_redacted_and_capped() {
    let mut b = bridge(OPEN);
    b.rpc_mut().cp.wm.pane_mut(2).unwrap().process_pty_output(b"build ok\r\nexport GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789\r\ndone\r\n");
    let o = one(&mut b, "!last w1:p2");
    assert_eq!(o.verdict, "executed");
    let r = reply_text(&o);
    assert!(r.contains("[redacted]") && r.contains("build ok") && !r.contains("ghp_"), "{r}");
    let sent = b.rpc_mut().sent("agent.last_turn")[0].to_string();
    assert!(sent.contains("\"redact\":true") && sent.contains("\"max_bytes\":1500"), "{sent}");
}

#[test]
fn v51_prompt_explicit_and_as_reply_to_alert() {
    let mut b = bridge(OPEN);
    let o = one(&mut b, "!prompt w1:p2 run the tests");
    assert_eq!(o.verdict, "executed", "{o:?}");
    assert!(String::from_utf8_lossy(&pty(&mut b, 2)).contains("run the tests"));
    let sent = b.rpc_mut().sent("agent.prompt")[0].to_string();
    assert!(sent.contains(&format!("\"source\":\"bridge:discord:{USER}\"")), "{sent}");
    let key = b.rpc_mut().cp.wm.pane_key(2).unwrap();
    assert!(sent.contains(&key), "writes target by pane_key: {sent}");

    // Reply to an alert the bridge posted: unprefixed text prompts that pane.
    let mut t = MockTransport::new(Platform::Discord, BOT);
    let alert = OutboundAlert { platform: Platform::Discord, channel_id: CHANNEL.into(), text: "**claude done**".into(), pane_key: Some(key) };
    let aid = b.post_alert(&mut t, &alert).unwrap();
    t.push(reply_to("r1", "now the docs", &aid, "**claude done**"));
    t.push(msg("r2", "now the docs")); // not a reply: plain chat
    let out = b.run(&mut t, &|| NOW).unwrap();
    assert_eq!(out[0].verdict, "executed", "{out:?}");
    assert_eq!(out[1].verdict, "dropped:not_command");
    assert!(String::from_utf8_lossy(&pty(&mut b, 2)).contains("now the docs"));
    assert!(t.replies_to("r2").is_empty());
}

#[test]
fn v51_approve_only_when_blocked() {
    let mut b = bridge(OPEN);
    let o = one(&mut b, "!approve w1:p2 yes");
    assert_eq!(o.verdict, "refused:policy");
    assert!(reply_text(&o).contains("not `blocked`"));
    assert!(b.rpc_mut().sent("agent.approve").is_empty());
    set_state(&mut b, 2, AgentState::Blocked);
    let (out, _) = drive(&mut b, vec![msg("m2", "!approve w1:p2 yes")]);
    assert_eq!(out[0].verdict, "executed", "{out:?}");
    let sent = b.rpc_mut().sent("agent.approve")[0].to_string();
    assert!(sent.contains("\"answer\":\"yes\""), "{sent}");
}

#[test]
fn v51_interrupt() {
    let mut b = bridge(OPEN);
    set_state(&mut b, 2, AgentState::Working);
    let o = one(&mut b, "!interrupt w1:p2");
    assert_eq!(o.verdict, "executed", "{o:?}");
    assert_eq!(pty(&mut b, 2), b"\x03");
    assert!(b.rpc_mut().sent("agent.interrupt")[0].contains(&format!("bridge:discord:{USER}")));
}

#[test]
fn v51_send_off_by_default() {
    let mut b = bridge(OPEN);
    let o = one(&mut b, "!send w1:p2 ls");
    assert_eq!(o.verdict, "refused:send_disabled");
    assert!(b.rpc_mut().sent("pane.send").is_empty() && pty(&mut b, 2).is_empty());
    let mut b = bridge(&format!("{OPEN}\nallow_raw_send = true"));
    assert_eq!(one(&mut b, "!send w1:p2 ls").verdict, "executed");
    assert_eq!(pty(&mut b, 2), b"ls\r");
}

#[test]
fn v51_unknown_verbs_and_chatter_ignored() {
    let mut b = bridge(OPEN);
    let (out, t) = drive(&mut b, vec![msg("a", "!shutdown now"), msg("b", "hello team"), msg("c", "!prompt")]);
    assert_eq!(out[0].verdict, "dropped:not_command");
    assert_eq!(out[1].verdict, "dropped:not_command");
    assert_eq!(out[2].verdict, "refused:usage");
    assert!(t.replies_to("a").is_empty() && t.replies_to("b").is_empty());
    assert!(b.rpc_mut().calls.is_empty());
}

// ---------------------------------------------------------------- 5.2 gate

#[test]
fn v52_config_fail_closed() {
    let mut c = config(OPEN);
    c.discord.as_mut().unwrap().allowed_user_ids.clear();
    assert!(Bridge::new(c, plane(), None).is_err());
    let mut c = config(OPEN);
    c.slack.as_mut().unwrap().allowed_channel_ids = vec!["*".into()];
    assert!(Bridge::new(c, plane(), None).is_err());
    let mut c = config(OPEN);
    c.slack.as_mut().unwrap().allowed_team_ids.clear();
    assert!(Bridge::new(c, plane(), None).is_err());
}

#[test]
fn v52_drops_are_silent_and_touch_nothing() {
    let mut b = bridge(OPEN);
    let text = "!prompt w1:p2 pwned";
    let mut slack_wrong_team = msg("s1", text);
    slack_wrong_team.platform = Platform::Slack;
    slack_wrong_team.user_id = "U0123ABCD".into();
    slack_wrong_team.channel_id = "C0123ABCD".into();
    slack_wrong_team.guild_or_team = Some("T9999ZZZ".into());
    let cases = vec![
        ("bot", InboundMessage { author_is_bot: true, ..msg("1", text) }),
        ("webhook", InboundMessage { webhook_id: Some("5".into()), ..msg("2", text) }),
        ("self", InboundMessage { user_id: BOT.into(), ..msg("3", text) }),
        ("edit", InboundMessage { is_edit: true, ..msg("4", text) }),
        ("subtype", InboundMessage { subtype: Some("bot_message".into()), ..msg("5", text) }),
        ("user", InboundMessage { user_id: "444444444444444444".into(), ..msg("6", text) }),
        ("channel", InboundMessage { channel_id: "444444444444444444".into(), ..msg("7", text) }),
        ("guild", InboundMessage { guild_or_team: Some("444444444444444444".into()), ..msg("8", text) }),
        ("stale", InboundMessage { sent_at_ms: NOW - 61_000, ..msg("9", text) }),
        ("team", slack_wrong_team),
    ];
    let (out, t) = drive(&mut b, cases.iter().map(|(_, m)| m.clone()).collect());
    for ((why, _), o) in cases.iter().zip(&out) {
        assert_eq!(o.verdict, format!("dropped:{why}"));
        assert!(o.reply.is_none());
    }
    assert!(t.replies.is_empty(), "no oracle: {:?}", t.replies);
    assert!(b.rpc_mut().calls.is_empty() && pty(&mut b, 2).is_empty());
}

#[test]
fn v52_dedupe_by_message_id() {
    let mut b = bridge(OPEN);
    let (out, _) = drive(&mut b, vec![msg("same", "!interrupt w1:p2"), msg("same", "!interrupt w1:p2")]);
    assert_eq!(out[0].verdict, "executed");
    assert_eq!(out[1].verdict, "dropped:duplicate");
    assert_eq!(b.rpc_mut().sent("agent.interrupt").len(), 1);
}

#[test]
fn v52_rate_limit_burst_three() {
    let mut b = bridge(OPEN);
    let msgs = (0..5).map(|i| msg(&format!("h{i}"), "!help")).collect();
    let (out, t) = drive(&mut b, msgs);
    let v: Vec<&str> = out.iter().map(|o| o.verdict.as_str()).collect();
    assert_eq!(v, ["executed", "executed", "executed", "refused:rate", "refused:rate"]);
    assert!(t.replies_to("h3")[0].contains("Rate limited"));
    // Plain chatter does not consume the budget.
    let mut b = bridge(OPEN);
    let mut msgs: Vec<InboundMessage> = (0..5).map(|i| msg(&format!("c{i}"), "just talking")).collect();
    msgs.push(msg("h", "!help"));
    assert_eq!(drive(&mut b, msgs).0[5].verdict, "executed");
}

#[test]
fn v52_max_prompt_chars() {
    let mut b = bridge(&format!("{OPEN}\nmax_prompt_chars = 200"));
    let o = one(&mut b, &format!("!prompt w1:p2 {}", "x".repeat(250)));
    assert_eq!(o.verdict, "refused:too_long");
    assert!(reply_text(&o).contains("exceeds max_prompt_chars"));
    assert!(pty(&mut b, 2).is_empty());
    let mut b = bridge(OPEN);
    assert_eq!(one(&mut b, &format!("!prompt w1:p2 {}", "x".repeat(4001))).verdict, "refused:too_long");
    assert!(pty(&mut b, 2).is_empty());
    assert_eq!(one(&mut b, &format!("!prompt w1:p2 {}", "x".repeat(9000))).verdict, "dropped:too_long");
}

#[test]
fn v52_audit_log_lines() {
    let dir = tempfile::tempdir().unwrap();
    let log = AuditLog::open_in(&dir.path().join("bridge")).unwrap();
    let path = log.path().to_path_buf();
    let mut b = Bridge::new(config(OPEN), plane(), Some(log)).unwrap();
    drive(&mut b, vec![msg("a", "!prompt w1:p2 secret plan"), InboundMessage { author_is_bot: true, ..msg("b", "x") }]);
    let text = std::fs::read_to_string(path).unwrap();
    let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["verdict"], "executed");
    assert_eq!(lines[0]["rpc"], "agent.prompt");
    assert_eq!(lines[0]["rpc_result"], "ok");
    assert_eq!(lines[0]["resolved"]["pane_key"].as_str(), b.rpc_mut().cp.wm.pane_key(2).as_deref());
    assert_eq!(lines[1]["verdict"], "dropped:bot");
    assert!(!text.contains("secret plan"), "prompt text is not logged by default");
    assert_eq!(lines[0]["text_len"], 25);
}

// ---------------------------------------------------------------- 5.3 resolution

#[test]
fn v53_reply_map_pane_key_wins_and_stale_refuses() {
    let mut b = bridge(OPEN);
    let key = b.rpc_mut().cp.wm.pane_key(2).unwrap();
    let mut t = MockTransport::new(Platform::Discord, BOT);
    let alert = OutboundAlert { platform: Platform::Discord, channel_id: CHANNEL.into(), text: "x".into(), pane_key: Some(key) };
    let aid = b.post_alert(&mut t, &alert).unwrap();
    // The alert text names pane 1, but the reply map (pane_key) is authoritative.
    t.push(reply_to("r1", "!interrupt", &aid, "**shell** [w1:p1]"));
    assert_eq!(b.run(&mut t, &|| NOW).unwrap()[0].verdict, "executed");
    assert_eq!(pty(&mut b, 2), b"\x03");
    assert!(pty(&mut b, 1).is_empty());
    // Pane 2 replaced under the same id: the old key no longer routes.
    let fresh = bilterm::pane::CompositePane::new_headless(2, 24, 80);
    b.rpc_mut().cp.wm.panes_mut().insert(2, fresh);
    t.push(reply_to("r2", "!interrupt", &aid, "**shell** [w1:p1]"));
    let o = b.run(&mut t, &|| NOW).unwrap().remove(0);
    assert_eq!(o.verdict, "refused:stale_target", "{o:?}");
    assert!(pty(&mut b, 2).is_empty());
    // Without a reply-map entry the alert text is the fallback target.
    t.push(reply_to("r3", "!last", "unknown-alert", "**claude done** [w1:p2]"));
    let o = b.run(&mut t, &|| NOW).unwrap().remove(0);
    assert_eq!(o.record.resolved.map(|r| r.coord), Some(coord_of(&mut b, 2)));
}

#[test]
fn v53_coordinate_ref_name_project_and_fold() {
    let mut b = bridge(&format!("{OPEN}\nrate_per_minute = 60\nrate_burst = 20"));
    b.rpc_mut().cp.wm.agent_mail_mut().register_name(2, "bob").unwrap();
    let c2 = coord_of(&mut b, 2);
    for target in [c2.as_str(), "w1:p2", "p2", "@bob", "bob", "laser-cutter", "LASER_CUTTER"] {
        let o = one(&mut b, &format!("!interrupt {target}"));
        assert_eq!(o.verdict, "executed", "{target}: {o:?}");
        assert_eq!(o.record.resolved.as_ref().map(|r| r.coord.as_str()), Some(c2.as_str()), "{target}");
    }
    assert_eq!(one(&mut b, "!interrupt w1:p9").verdict, "refused:not_found");
}

#[test]
fn v53_selector_ambiguity_and_candidate_cap() {
    let mut cp = AutomationControlPlane::new_headless(200, 400);
    // Balanced splits (each round splits up to four existing panes) up to 12 panes.
    for (dir, n) in [("v", 1), ("h", 2), ("v", 4), ("h", 4)] {
        let now: Vec<usize> = cp.wm.window_panes().map(|(&id, _)| id).take(n).collect();
        for id in now {
            let p = JsonValue::obj([("direction", JsonValue::String(dir.into())), ("pane_id", JsonValue::Number(id as i64))]);
            cp.dispatch_method("pane.split", &p).unwrap();
        }
    }
    let ids: Vec<usize> = cp.wm.window_panes().map(|(&id, _)| id).collect();
    assert!(ids.len() >= 12, "{ids:?}");
    for &id in &ids {
        cp.wm.report_agent_state(id, Some(AgentState::Blocked));
    }
    cp.wm.update_agent_states(Instant::now());
    let mut b = Bridge::new(config(OPEN), Plane { cp, calls: Vec::new() }, None).unwrap();
    let o = one(&mut b, "!approve @blocked yes");
    assert_eq!(o.verdict, "refused:ambiguous");
    let r = reply_text(&o);
    assert!(r.contains(&format!("matched {} panes", ids.len())), "{r}");
    assert_eq!(r.lines().filter(|l| l.contains("` `w1:p")).count(), 10, "{r}");
    assert!(r.contains("!prompt d"), "copyable line: {r}");
    assert!(b.rpc_mut().sent("agent.approve").is_empty());
    // Narrow to one blocked pane: the same selector now executes.
    for &id in &ids[1..] {
        b.rpc_mut().cp.wm.report_agent_state(id, Some(AgentState::Idle));
    }
    b.rpc_mut().cp.wm.update_agent_states(Instant::now());
    let (out, _) = drive(&mut b, vec![msg("m2", "!approve @blocked yes")]);
    assert_eq!(out[0].verdict, "executed", "{out:?}");
}

#[test]
fn v53_substring_is_read_only() {
    let mut b = bridge(OPEN);
    b.rpc_mut().cp.wm.pane_mut(2).unwrap().set_title("nightly firmware build");
    let o = one(&mut b, "!prompt firmware go");
    assert_eq!(o.verdict, "refused:substring_write", "{o:?}");
    assert!(reply_text(&o).contains("read-only"));
    let (out, _) = drive(&mut b, vec![msg("m2", "!last firmware")]);
    assert_eq!(out[0].verdict, "executed", "{out:?}");
}

// ---------------------------------------------------------------- 5.4 write policy

#[test]
fn v54_echo_lock_and_prot_refused() {
    let mut b = bridge(OPEN);
    b.rpc_mut().cp.wm.pane_mut(2).unwrap().line_discipline_mut().echo_enabled = false;
    let o = one(&mut b, "!prompt w1:p2 hunter2");
    assert_eq!(o.verdict, "refused:policy");
    assert!(reply_text(&o).contains("ECHO LOCK"));
    b.rpc_mut().cp.wm.pane_mut(2).unwrap().line_discipline_mut().echo_enabled = true;
    b.rpc_mut().cp.wm.pane_mut(2).unwrap().set_read_only(true);
    let (out, _) = drive(&mut b, vec![msg("m2", "!interrupt w1:p2")]);
    assert_eq!(out[0].verdict, "refused:policy");
    assert!(reply_text(&out[0]).contains("PROT"));
    assert!(pty(&mut b, 2).is_empty());
    assert!(b.rpc_mut().sent("agent.prompt").is_empty() && b.rpc_mut().sent("agent.interrupt").is_empty());
}

#[test]
fn v54_host_ptys_required_by_default() {
    let mut b = bridge("");
    let o = one(&mut b, "!prompt w1:p2 hi");
    assert_eq!(o.verdict, "refused:policy");
    assert!(reply_text(&o).contains("--host-ptys"));
    // Reads still work on non-host panes.
    let (out, _) = drive(&mut b, vec![msg("m2", "!last w1:p2")]);
    assert_eq!(out[0].verdict, "executed");
}

#[test]
fn v54_agent_panes_only_unless_allowed() {
    let mut b = bridge(OPEN);
    let o = one(&mut b, "!interrupt w1:p1");
    assert_eq!(o.verdict, "refused:policy");
    assert!(reply_text(&o).contains("no detected agent"));
    let mut b = bridge(&format!("{OPEN}\nallow_shell_targets = true"));
    assert_eq!(one(&mut b, "!interrupt w1:p1").verdict, "executed");
}

#[test]
fn v54_allowed_projects() {
    let mut b = bridge(&format!("{OPEN}\nallowed_projects = [\"other-*\"]"));
    let o = one(&mut b, "!interrupt w1:p2");
    assert_eq!(o.verdict, "refused:policy");
    assert!(reply_text(&o).contains("allowed_projects"));
    let mut b = bridge(&format!("{OPEN}\nallowed_projects = [\"laser-*\"]"));
    assert_eq!(one(&mut b, "!interrupt w1:p2").verdict, "executed");
}
