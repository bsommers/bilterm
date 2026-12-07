//! `pane.send_keys {bytes|hex}`: literal bytes to a pane's PTY through the one automation
//! dispatcher (RPC, HTTP and MCP share it), with the `pane.send` guards, and parity with the
//! keyboard / `:send` path.
#![cfg(unix)]

use bilterm::api::{AutomationControlPlane, JsonValue};

fn obj(e: &[(&str, JsonValue)]) -> JsonValue {
    JsonValue::obj(e.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>())
}
fn js(s: &str) -> JsonValue {
    JsonValue::String(s.to_string())
}

fn plane() -> AutomationControlPlane {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.dispatch_method("pane.split", &obj(&[("direction", js("v"))])).unwrap();
    cp
}

fn last_write(cp: &AutomationControlPlane, id: usize) -> Vec<u8> {
    cp.wm.pane(id).unwrap().last_pty_write().to_vec()
}

fn send(cp: &mut AutomationControlPlane, params: &[(&str, JsonValue)]) -> Result<JsonValue, String> {
    cp.dispatch_method("pane.send_keys", &obj(params))
}

#[test]
fn bytes_and_hex_reach_the_selected_pane() {
    let mut cp = plane();
    let r = send(&mut cp, &[("bytes", js("\\em")), ("selector", js("p1"))]).unwrap();
    assert_eq!(r.get("status").and_then(JsonValue::as_str), Some("sent"));
    assert_eq!(r.get("pane_id").and_then(JsonValue::as_usize), Some(1));
    assert_eq!(r.get("bytes").and_then(JsonValue::as_usize), Some(2));
    assert_eq!(r.get("escaped").and_then(JsonValue::as_str), Some("\\em"));
    assert_eq!(last_write(&cp, 1), b"\x1bm");

    send(&mut cp, &[("hex", js("1b 6d")), ("pane_id", JsonValue::Number(2))]).unwrap();
    assert_eq!(last_write(&cp, 2), b"\x1bm");
}

#[test]
fn invalid_raw_requests_are_rejected_with_a_reason() {
    let mut cp = plane();
    let cases: &[(&[(&str, JsonValue)], &str)] = &[
        (&[("bytes", js("\\q"))], "unknown escape"),
        (&[("bytes", js(""))], "empty"),
        (&[("hex", js("1b6"))], "even"),
        (&[("bytes", js("a")), ("hex", js("61"))], "not both"),
        (&[("bytes", js("a")), ("keys", js("Enter"))], "cannot be combined"),
        (&[("bytes", JsonValue::Number(1))], "must be a string"),
    ];
    for (params, want) in cases {
        let err = send(&mut cp, params).unwrap_err();
        assert!(err.contains(want), "{err} should mention {want}");
    }
    let huge = "a".repeat(4097);
    assert!(send(&mut cp, &[("bytes", js(&huge))]).unwrap_err().contains("exceeds"));
}

#[test]
fn raw_bytes_keep_the_pane_send_guards() {
    let mut cp = plane();
    cp.wm.pane_mut(2).unwrap().set_read_only(true);
    assert!(send(&mut cp, &[("bytes", js("x")), ("pane_id", JsonValue::Number(2))]).unwrap_err().contains("PROT"));

    let mut cp = plane();
    cp.wm.pane_mut(2).unwrap().line_discipline_mut().echo_enabled = false;
    let p2 = ("pane_id", JsonValue::Number(2));
    assert!(send(&mut cp, &[("bytes", js("x")), p2.clone()]).unwrap_err().contains("ECHO LOCK"));
    assert!(last_write(&cp, 2).is_empty());
    let r = send(&mut cp, &[("bytes", js("x")), p2, ("allow_echo_lock", JsonValue::Bool(true))]).unwrap();
    assert_eq!(r.get("escaped").and_then(JsonValue::as_str), Some("[redacted]"));
    assert_eq!(last_write(&cp, 2), b"x");
}

#[test]
fn raw_bytes_cannot_reach_the_colon_parser() {
    let mut cp = plane();
    let before = cp.wm.pane_count();
    // Typed through chords this would split the window; as bytes it only reaches the PTY.
    send(&mut cp, &[("bytes", js(":split v\\r"))]).unwrap();
    assert_eq!(cp.wm.pane_count(), before);
}

#[test]
fn wm_command_send_matches_the_raw_form() {
    let mut cp = plane();
    cp.dispatch_method("wm.command", &obj(&[("command", js(":send --alt m"))])).unwrap();
    let focused = cp.wm.active_pane_id();
    assert_eq!(last_write(&cp, focused), b"\x1bm");
    cp.dispatch_method("wm.command", &obj(&[("command", js(":send --hex 1b6d0d"))])).unwrap();
    assert_eq!(last_write(&cp, focused), b"\x1bm\r");
    assert!(cp.dispatch_method("wm.command", &obj(&[("command", js(":send \\q"))])).is_err());
}

#[test]
fn mcp_send_keys_tool_advertises_the_raw_form() {
    let mut cp = plane();
    let req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_send_keys","arguments":{"hex":"1b6d","pane_id":1}}}"#;
    let out = cp.handle_mcp_line(req).expect("response");
    assert!(!out.contains("\"isError\":true"), "{out}");
    assert_eq!(last_write(&cp, 1), b"\x1bm");
}
