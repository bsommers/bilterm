//! QT1: per-session quick terminal, size presets and the UNI-R01 surfaces (key, colon, RPC, MCP, mouse).

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::QuickScope;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::wm::WindowManager;
use bilterm::wm::quick_terminal::{QuickOp, QuickPreset};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = std::env::temp_dir().join(format!("bt-qt1-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("home"));
        // SAFETY: runs once before any WM exists in this test binary.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", root.join("state"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("HOME", root.join("home"));
        }
    });
}

fn marker(wm: &mut WindowManager, text: &str) {
    wm.quick_terminal_mut().pane.process_pty_output(format!("{text}\r\n").as_bytes());
}

fn has(wm: &WindowManager, text: &str) -> bool {
    wm.quick_terminal().pane.vt().contents().contains(text)
}

#[test]
fn each_session_keeps_its_own_quick_terminal() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    let orig = wm.config().history_session.clone();
    marker(&mut wm, "ALPHA_MARK");
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Full))).unwrap();
    assert!(wm.is_quick_terminal_visible());
    wm.switch_to_session_preserving_panes("qt-b").unwrap();
    assert!(!has(&wm, "ALPHA_MARK"), "new session starts with its own quick terminal");
    assert!(!wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Drop);
    marker(&mut wm, "BETA_MARK");
    // Back to the original session: its marker, visibility and preset follow it.
    wm.switch_to_session_preserving_panes(&orig).unwrap();
    assert!(has(&wm, "ALPHA_MARK") && !has(&wm, "BETA_MARK"));
    assert!(wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
}

#[test]
fn global_scope_shares_one_quick_terminal() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    let mut cfg = wm.config().clone();
    cfg.quick_terminal.scope = QuickScope::Global;
    wm.apply_config(cfg);
    marker(&mut wm, "SHARED_MARK");
    wm.switch_to_session_preserving_panes("qt-g").unwrap();
    assert!(has(&wm, "SHARED_MARK"));
}

#[test]
fn key_and_colon_and_action_lower_to_the_same_state() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('`'), KeyModifiers::ALT)).unwrap();
    assert!(wm.is_quick_terminal_visible());
    let cmd = parse_colon_command(":quake size half-v left").unwrap().unwrap();
    wm.apply(cmd).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::HalfLeft);
    wm.apply(parse_colon_command(":quake hide").unwrap().unwrap()).unwrap();
    assert!(!wm.is_quick_terminal_visible());
    wm.apply(parse_colon_command(":quake").unwrap().unwrap()).unwrap();
    assert!(wm.is_quick_terminal_visible());
}

#[test]
fn window_mode_size_keys_only_act_when_quick_terminal_focused() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    wm.apply(Action::WindowMode(bilterm::action::WindowModeOp::Enter)).unwrap();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT)).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT)).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Tl);
}

#[test]
fn rpc_and_mcp_surfaces() {
    isolate();
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let p = |k: &str, v: &str| JsonValue::obj([(k, JsonValue::String(v.to_string()))]);
    let r = cp.dispatch_method("quick.size", &p("preset", "half-h bottom")).unwrap();
    assert_eq!(r.get("preset").and_then(JsonValue::as_str), Some("half-h bottom"));
    assert_eq!(r.get("visible").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(cp.wm.quick_terminal().preset, QuickPreset::HalfBottom);
    let r = cp.dispatch_method("quick.toggle", &p("op", "hide")).unwrap();
    assert_eq!(r.get("visible").and_then(JsonValue::as_bool), Some(false));
    let r = cp.dispatch_method("quick.state", &JsonValue::obj([] as [(&str, JsonValue); 0])).unwrap();
    assert_eq!(r.get("scope").and_then(JsonValue::as_str), Some("session"));
    assert!(cp.dispatch_method("quick.size", &p("preset", "nope")).is_err());
    // MCP: bilterm_window_manage quick_* actions reach the same handlers.
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"quick_size","preset":"tl"}}}"#;
    let out = cp.handle_mcp_line(line).unwrap();
    assert!(out.contains("\\\"preset\\\":\\\"tl\\\""), "{out}");
    assert_eq!(cp.wm.quick_terminal().preset, QuickPreset::Tl);
}

#[test]
fn title_chips_and_badges_lower_to_actions() {
    isolate();
    let mut wm = WindowManager::new_headless(30, 120);
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    let area = Rect::new(0, 0, 120, 30);
    let ws = wm.shell_layout(area).workspace;
    let outer = wm.quick_terminal().overlay_rect(ws);
    let badges = bilterm::ui::quick_terminal_ui::badge_cols(&wm.config().glyph_set());
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    assert!(!chips.is_empty(), "120-column quick terminal shows chips");
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[full]").cloned().unwrap();
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: outer.y, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(&mut wm, click, area).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
    let outer = wm.quick_terminal().overlay_rect(ws);
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[x]").cloned().unwrap();
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: outer.y, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(&mut wm, click, area).unwrap();
    assert!(!wm.is_quick_terminal_visible());
}

#[test]
fn quick_terminal_preset_survives_session_snapshot() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    assert!(wm.snapshot_session("s").quick_terminal.is_none(), "default quick terminal is not saved");
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Br))).unwrap();
    let snap = wm.snapshot_session("s");
    let saved = snap.quick_terminal.clone().expect("preset saved");
    assert_eq!(saved.preset, "br");
    let toml = toml::to_string(&snap).unwrap();
    let back: bilterm::wm::SavedWorkspaceSession = toml::from_str(&toml).unwrap();
    assert_eq!(back.quick_terminal, Some(saved));
}
