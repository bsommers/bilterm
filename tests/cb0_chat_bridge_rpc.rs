//! Chat bridge CB0 (docs/plans/chat-bridge-discord-slack.md section 4): `agent.interrupt`,
//! `agent.events`, `pane_key` / `host_ptys` in listings, `coords.resolve {pane_key}` and
//! `agent.last_turn {redact}`. Headless planes only; no network.
#![cfg(unix)]

use std::time::Instant;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::wm::agent_state::AgentState;

fn obj(e: &[(&str, JsonValue)]) -> JsonValue {
    JsonValue::obj(e.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>())
}
fn js(s: &str) -> JsonValue {
    JsonValue::String(s.to_string())
}
fn s<'a>(v: &'a JsonValue, k: &str) -> Option<&'a str> {
    v.get(k).and_then(JsonValue::as_str)
}

fn two_panes() -> AutomationControlPlane {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.dispatch_method("pane.split", &obj(&[("direction", js("v"))])).unwrap();
    cp.wm.update_agent_states(Instant::now());
    cp
}

fn interrupt(cp: &mut AutomationControlPlane, sel: &str) -> Result<JsonValue, String> {
    cp.dispatch_method("agent.interrupt", &obj(&[("selector", js(sel)), ("source", js("discord"))]))
}

#[test]
fn methods_are_registered() {
    for m in ["agent.interrupt", "agent.events"] {
        assert_eq!(RPC_METHODS.iter().filter(|x| **x == m).count(), 1, "{m}");
    }
}

#[test]
fn interrupt_sends_etx_and_reports_prev_state() {
    let mut cp = two_panes();
    cp.wm.report_agent_state(2, Some(AgentState::Working));
    cp.wm.update_agent_states(Instant::now());
    let r = interrupt(&mut cp, "p2").unwrap();
    assert_eq!(r.get("pane_id").and_then(JsonValue::as_usize), Some(2));
    assert_eq!(s(&r, "prev_state"), Some("working"));
    assert_eq!(s(&r, "source"), Some("discord"));
    assert!(s(&r, "coord").is_some_and(|c| c.starts_with('d')), "{r:?}");
    assert_eq!(s(&r, "pane_key"), cp.wm.pane_key(2).as_deref());
    assert_eq!(cp.wm.pane(2).unwrap().last_pty_write(), b"\x03");
    // Idle pane: still allowed (Ctrl-C at a prompt is harmless), prev_state says so.
    cp.wm.report_agent_state(1, Some(AgentState::Idle));
    cp.wm.update_agent_states(Instant::now());
    assert_eq!(s(&interrupt(&mut cp, "p1").unwrap(), "prev_state"), Some("idle"));
}

#[test]
fn interrupt_refuses_prot_and_echo_lock() {
    let mut cp = two_panes();
    cp.wm.pane_mut(2).unwrap().set_read_only(true);
    assert!(interrupt(&mut cp, "p2").unwrap_err().contains("PROT"));
    assert!(cp.wm.pane(2).unwrap().last_pty_write().is_empty());
    cp.wm.pane_mut(2).unwrap().set_read_only(false);
    cp.wm.pane_mut(2).unwrap().line_discipline_mut().echo_enabled = false;
    assert!(interrupt(&mut cp, "p2").unwrap_err().contains("ECHO LOCK"));
    // No override exists: allow_echo_lock is ignored.
    let p = obj(&[("selector", js("p2")), ("allow_echo_lock", JsonValue::Bool(true))]);
    assert!(cp.dispatch_method("agent.interrupt", &p).unwrap_err().contains("ECHO LOCK"));
    assert!(cp.wm.pane(2).unwrap().last_pty_write().is_empty());
}

#[test]
fn interrupt_rejects_bad_source() {
    let mut cp = two_panes();
    let p = obj(&[("selector", js("p2")), ("source", js("bad source\n"))]);
    assert!(cp.dispatch_method("agent.interrupt", &p).unwrap_err().contains("source"));
}

#[test]
fn interrupt_is_one_action_on_every_surface() {
    // Colon surface.
    let mut cp = two_panes();
    cp.dispatch_method("wm.command", &obj(&[("command", js(":agent interrupt 2"))])).unwrap();
    assert_eq!(cp.wm.pane(2).unwrap().last_pty_write(), b"\x03");
    // Direct Action through WindowManager::apply.
    let mut cp = two_panes();
    cp.wm.apply(Action::AgentInterrupt { pane: Some(2), source: None }).unwrap();
    assert_eq!(cp.wm.pane(2).unwrap().last_pty_write(), b"\x03");
    // MCP tool.
    let mut cp = two_panes();
    let out = cp.handle_mcp_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_agent_control","arguments":{"action":"interrupt","selector":"p2"}}}"#,
    );
    assert!(out.unwrap_or_default().contains("interrupted"));
    assert_eq!(cp.wm.pane(2).unwrap().last_pty_write(), b"\x03");
}

#[test]
fn events_report_transitions_in_order_and_cursor_advances() {
    let mut cp = two_panes();
    let r = cp.dispatch_method("agent.events", &obj(&[])).unwrap();
    let start = r.get("seq").and_then(JsonValue::as_i64).unwrap();
    cp.wm.report_agent_state(2, Some(AgentState::Blocked));
    cp.wm.update_agent_states(Instant::now());
    cp.wm.report_agent_state(2, Some(AgentState::Done));
    cp.wm.update_agent_states(Instant::now());
    let r = cp.dispatch_method("agent.events", &obj(&[("since", JsonValue::Number(start))])).unwrap();
    let ev = r.get("events").and_then(JsonValue::as_array).unwrap().to_vec();
    let to: Vec<&str> = ev.iter().filter_map(|e| s(e, "to")).collect();
    assert_eq!(to, ["blocked", "done"]);
    assert_eq!(s(&ev[1], "from"), Some("blocked"));
    for k in ["pane_key", "pane_ref", "name"] {
        assert!(s(&ev[0], k).is_some(), "{k}");
    }
    assert!(ev[0].get("at_ms").and_then(JsonValue::as_i64).unwrap() > 0);
    let head = r.get("seq").and_then(JsonValue::as_i64).unwrap();
    assert_eq!(head, start + 2);
    assert!(r.get("gap").is_none());
    // Filter by target state.
    let r = cp
        .dispatch_method("agent.events", &obj(&[("since", JsonValue::Number(start)), ("states", js("done"))]))
        .unwrap();
    assert_eq!(r.get("events").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));
    // A cursor from another host process reports a gap.
    let r = cp.dispatch_method("agent.events", &obj(&[("since", JsonValue::Number(head + 100))])).unwrap();
    assert_eq!(r.get("gap").and_then(JsonValue::as_bool), Some(true));
}

#[test]
fn listings_carry_pane_key_and_host_ptys() {
    let mut cp = two_panes();
    let r = cp.dispatch_method("pane.list", &obj(&[])).unwrap();
    let panes = r.get("panes").and_then(JsonValue::as_array).unwrap();
    for p in panes {
        let id = p.get("id").and_then(JsonValue::as_usize).unwrap();
        assert_eq!(s(p, "pane_key"), cp.wm.pane_key(id).as_deref());
        assert_eq!(p.get("host_ptys").and_then(JsonValue::as_bool), Some(false), "headless panes are not host PTYs");
    }
    cp.wm.agent_mail_mut().register_name(2, "bob").unwrap();
    let r = cp.dispatch_method("agent.list", &obj(&[])).unwrap();
    let a = &r.get("agents").and_then(JsonValue::as_array).unwrap()[0];
    assert_eq!(s(a, "pane_key"), cp.wm.pane_key(2).as_deref());
    assert_eq!(a.get("host_ptys").and_then(JsonValue::as_bool), Some(false));
}

#[test]
fn coords_resolve_by_pane_key_refuses_reused_id() {
    let mut cp = two_panes();
    let key = cp.wm.pane_key(2).unwrap();
    let r = cp.dispatch_method("coords.resolve", &obj(&[("pane_key", js(&key))])).unwrap();
    assert_eq!(r.get("panes").and_then(JsonValue::as_array).unwrap()[0].as_usize(), Some(2));
    assert_eq!(r.get("coords").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));
    // pane_key also targets agent RPCs directly.
    assert_eq!(
        cp.dispatch_method("agent.interrupt", &obj(&[("pane_key", js(&key))])).unwrap().get("pane_id").and_then(JsonValue::as_usize),
        Some(2)
    );
    // Close pane 2 and put a new pane object under the same id.
    let fresh = bilterm::pane::CompositePane::new_headless(2, 24, 80);
    cp.wm.panes_mut().insert(2, fresh);
    let err = cp.dispatch_method("coords.resolve", &obj(&[("pane_key", js(&key))])).unwrap_err();
    assert!(err.contains("generation mismatch"), "{err}");
    let err = cp.dispatch_method("agent.interrupt", &obj(&[("pane_key", js(&key))])).unwrap_err();
    assert!(err.contains("generation mismatch"), "{err}");
}

#[test]
fn last_turn_redacts_secret_lines_then_caps() {
    let mut cp = two_panes();
    cp.wm
        .pane_mut(2)
        .unwrap()
        .process_pty_output(b"build ok\r\nexport GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789\r\nall done\r\n");
    let plain = cp.dispatch_method("agent.last_turn", &obj(&[("selector", js("p2"))])).unwrap();
    assert!(s(&plain, "response").unwrap().contains("ghp_"));
    let red = cp
        .dispatch_method("agent.last_turn", &obj(&[("selector", js("p2")), ("redact", JsonValue::Bool(true))]))
        .unwrap();
    let text = s(&red, "response").unwrap();
    assert!(!text.contains("ghp_"), "{text}");
    assert!(text.contains("[redacted]") && text.contains("build ok") && text.contains("all done"), "{text}");
    assert_eq!(red.get("redacted").and_then(JsonValue::as_bool), Some(true));
    let capped = cp
        .dispatch_method(
            "agent.last_turn",
            &obj(&[("selector", js("p2")), ("redact", JsonValue::Bool(true)), ("max_bytes", JsonValue::Number(8))]),
        )
        .unwrap();
    assert!(s(&capped, "response").unwrap().len() <= 8);
}
