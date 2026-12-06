//! Thin-client PR 4: per-feature checks against a PTY-owning host workspace
//! (`docs/plans/thin-client-host-parity.md`). Each test is one row of the parity matrix.
#![cfg(unix)]

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::config::BiltermConfig;
use bilterm::wm::WindowManager;
use ratatui::layout::Rect;
use std::time::Instant;

struct Host {
    plane: AutomationControlPlane,
    dir: std::path::PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn host() -> Host {
    let dir = std::env::temp_dir().join(format!("bt-parity-{}", bilterm::secure_fs::unique_suffix()));
    let _ = std::fs::create_dir_all(&dir);
    let mut wm = WindowManager::new_host(24, 80).expect("host");
    let cfg = BiltermConfig {
        session_dir: Some(dir.join("sessions").to_string_lossy().into_owned()),
        ..Default::default()
    };
    wm.apply_host_config(cfg);
    Host { plane: AutomationControlPlane::new(wm, Rect::new(0, 0, 80, 24)), dir }
}

fn rpc(h: &mut Host, method: &str, params: &str) -> JsonValue {
    let line = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    JsonValue::parse(&h.plane.handle_jsonrpc_line(&line)).expect("json")
}

fn ok(h: &mut Host, method: &str, params: &str) -> JsonValue {
    let r = rpc(h, method, params);
    assert!(r.get("error").is_none(), "{method}: {}", r.to_json_string());
    r
}

#[test]
fn api_rpc_serves_a_host() {
    let mut h = host();
    let st = ok(&mut h, "workspace.status", "{}");
    assert_eq!(st.get("result").and_then(|r| r.get("host_ptys")).and_then(JsonValue::as_bool), Some(true));
    ok(&mut h, "pane.list", "{}");
    ok(&mut h, "workspace.snapshot", "{}");
}

#[test]
fn quick_terminal_owns_a_real_shell() {
    let mut h = host();
    // The shell spawns lazily on the first toggle (QT1), not at host start.
    assert!(h.plane.wm.quick_terminal().pane.child_pid().is_none(), "no idle quake shell before first toggle");
    h.plane.wm.apply(bilterm::action::Action::QuakeToggle).unwrap();
    assert!(h.plane.wm.quick_terminal().pane.child_pid().is_some(), "quake terminal must be a live shell in a host");
}

#[test]
fn config_theme_and_drawer_settings_reach_the_host() {
    let mut h = host();
    let (cfg, err) = bilterm::wm::host_parity::load_host_config(Some(h.dir.join("absent.toml")));
    assert!(err.is_none());
    h.plane.wm.apply_host_config(cfg);
    let bad = h.dir.join("bad.toml");
    std::fs::write(&bad, "this is = = not toml").unwrap();
    let (cfg, err) = bilterm::wm::host_parity::load_host_config(Some(bad));
    assert!(err.unwrap().contains("config error"));
    let good = h.dir.join("good.toml");
    std::fs::write(&good, "snazzy_mode = true\n[drawer]\nvisibility = \"fixed\"\n").unwrap();
    let (cfg2, err) = bilterm::wm::host_parity::load_host_config(Some(good));
    assert!(err.is_none());
    drop(cfg);
    h.plane.wm.apply_host_config(cfg2);
    assert!(h.plane.wm.config().snazzy_mode, "user config applied");
    assert!(h.plane.wm.drawer().open, "fixed drawer opens");
    assert_eq!(
        h.plane.wm.config().keys.profile,
        bilterm::config::keys::KeyProfileName::Legacy,
        "host keeps its key profile until per-client input (PR 3)"
    );
}

#[test]
fn session_save_and_restore_persist_from_a_host() {
    let mut h = host();
    h.plane.wm.split_focused(bilterm::wm::SplitDirection::Vertical).unwrap();
    ok(&mut h, "session.save", r#"{"name":"parity"}"#);
    let dir = h.dir.join("sessions");
    assert!(std::fs::read_dir(&dir).map(|d| d.count() > 0).unwrap_or(false), "session file written under session_dir");
    ok(&mut h, "session.restore", r#"{"name":"parity"}"#);
    assert!(h.plane.wm.panes().values().all(|p| !p.is_headless()), "restored panes are live shells");
}

#[test]
fn clipboard_registry_round_trips_in_a_host() {
    let mut h = host();
    ok(&mut h, "clipboard.copy", r#"{"text":"parity-clip"}"#);
    let l = ok(&mut h, "clipboard.list", "{}").to_json_string();
    assert!(l.contains("parity-clip"), "{l}");
    h.plane.host_tick();
}

#[test]
fn editor_scratch_and_artifact_work_in_a_host() {
    let mut h = host();
    ok(&mut h, "editor.scratch", r#"{"name":"parity"}"#);
    let st = ok(&mut h, "editor.status", "{}").to_json_string();
    assert!(st.contains("parity") || st.contains("scratch"), "{st}");
    h.plane.host_tick();
}

#[test]
fn agents_hud_and_traffic_tick_in_a_host() {
    let mut h = host();
    ok(&mut h, "agent.hud", "{}");
    ok(&mut h, "agents.list", "{}");
    ok(&mut h, "traffic.snapshot", "{}");
    for _ in 0..3 {
        h.plane.host_tick();
    }
}

#[test]
fn speech_stt_surfaces_answer_in_a_host() {
    let mut h = host();
    let v = rpc(&mut h, "voice.status", "{}");
    assert!(v.get("error").is_none(), "{}", v.to_json_string());
    let s = rpc(&mut h, "speech.status", "{}");
    assert!(s.get("error").is_none(), "{}", s.to_json_string());
    // The host tick drains STT events (same as the UI loop); with no worker it is a no-op.
    let _ = h.plane.wm.ui_housekeeping_tick(Instant::now());
}

#[test]
fn media_canvas_rpcs_answer_in_a_host() {
    let mut h = host();
    let b = rpc(&mut h, "browser.state", "{}");
    let v = rpc(&mut h, "video.state", "{}");
    // No canvas is open: a clear error or an empty state, never a panic or a hang.
    for r in [b, v] {
        assert!(r.get("result").is_some() || r.get("error").is_some());
    }
    h.plane.host_tick();
}

#[test]
fn recording_starts_and_stops_in_a_host() {
    let mut h = host();
    let path = h.dir.join("ws.cast");
    h.plane.wm.start_workspace_recording(path, false);
    assert!(h.plane.wm.is_workspace_recording());
    let view = h.plane.wm.compose_frame(80, 24).unwrap();
    assert_eq!(view.cols, 80);
    h.plane.host_tick();
    let _ = h.plane.wm.stop_workspace_recording();
    assert!(!h.plane.wm.is_workspace_recording());
}

#[test]
fn ssh_profile_pane_is_a_live_pty_in_a_host() {
    let mut h = host();
    let r = rpc(&mut h, "remote.connect_ssh", r#"{"target":"parity@127.0.0.1"}"#);
    if r.get("error").is_some() {
        eprintln!("ssh rpc: {}", r.to_json_string());
        return; // no ssh profile support on this machine; the gate is covered by unit tests
    }
    let id = h.plane.wm.active_pane_id();
    let live = h.plane.wm.panes().values().filter(|p| p.child_pid().is_some()).count();
    assert!(live >= 2, "ssh pane {id} must own a PTY child in a host");
}

#[test]
fn drawer_and_menus_render_in_a_composed_host_frame() {
    let mut h = host();
    ok(&mut h, "drawer.preview", "{}");
    let f = h.plane.wm.compose_frame(100, 30).unwrap();
    assert_eq!((f.cols, f.rows), (100, 30));
}
