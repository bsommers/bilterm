//! BW1 (`docs/plans/milestone-browser-window.md`): the web browser as its own window.
//!
//! A browser window is a PTY-less window whose content is the browser canvas. It is reachable from
//! every surface (Window mode `W`, `:browser window [url]`, `browser.window` RPC, MCP
//! `bilterm_browser` action `window`, CLI `bilterm ctl browser.window`), all lowering to
//! `Action::Browser(BrowserOp::Window)`. It tiles/tabs like any window, is listed with
//! `"kind": "browser"`, closes through `remove_pane`, and is saved/restored as its URL. Headless,
//! synthetic browser engine (the test harness never launches Chrome).
#![cfg(unix)]

use bilterm::action::{Action, BrowserOp, WindowModeOp};
use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::handle_wm_key_event;
use bilterm::pane::WindowKind;
use bilterm::ui::modals::PALETTE_CATALOG;
use bilterm::wm::drawer::DrawerRowKind;
use bilterm::wm::drawer::navigator::DrawerStyle;
use bilterm::wm::{WindowManager, WorkspaceLayoutMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

fn sandbox() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    // SAFETY: serialized by ENV_LOCK; every test calls sandbox() first.
    unsafe {
        std::env::set_var("XDG_STATE_HOME", d.path().join("state"));
        std::env::set_var("XDG_DATA_HOME", d.path().join("data"));
        std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
        std::env::set_var("XDG_RUNTIME_DIR", d.path().join("run"));
        std::env::set_var("HOME", d.path());
        std::env::set_var("BILTERM_BROWSER_SYNTHETIC", "1");
    }
    (g, d)
}

fn colon(wm: &mut WindowManager, c: &str) {
    wm.apply(parse_colon_command(c).unwrap().unwrap()).unwrap();
}

fn press(wm: &mut WindowManager, code: KeyCode) {
    let _ = handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
}

fn json(s: &str) -> JsonValue {
    JsonValue::parse(s).unwrap()
}

fn browser_ids(wm: &WindowManager) -> Vec<usize> {
    wm.browser_window_ids()
}

fn dump(wm: &WindowManager, screen: Rect) -> String {
    let mut buf = ratatui::buffer::Buffer::empty(screen);
    ratatui::widgets::Widget::render(bilterm::ui::WorkspaceWidget::new(wm), screen, &mut buf);
    (0..screen.height)
        .map(|y| (0..screen.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn colon_opens_a_browser_window_without_a_pty_and_keeps_the_terminal() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    let term = wm.active_pane_id();
    colon(&mut wm, ":browser window https://example.com");
    assert_eq!(wm.pane_count(), 2, "a new window, not an overlay");
    let id = wm.active_pane_id();
    assert_ne!(id, term);
    let p = wm.pane(id).unwrap();
    assert_eq!(p.window_kind(), WindowKind::Browser);
    assert!(p.child_pid().is_none(), "no PTY child process");
    let b = p.browser_canvas().expect("browser canvas");
    assert_eq!(b.current_url(), "https://example.com");
    assert!(b.viewport_focused, "the page takes the keyboard");
    assert!(!p.is_prompt_visible(), "floating prompt hidden while the page has focus");
    assert!(p.title().contains("example.com"), "{}", p.title());
    // The terminal underneath is untouched.
    let t = wm.pane(term).unwrap();
    assert_eq!(t.window_kind(), WindowKind::Terminal);
    assert!(t.browser_canvas().is_none());
    // Typed keys go to the page, never to a prompt or a shell.
    for c in "hello".chars() {
        press(&mut wm, KeyCode::Char(c));
    }
    assert_eq!(wm.pane(id).unwrap().prompt().text(), "");
    // Default URL when none is given.
    colon(&mut wm, ":browser window");
    assert_eq!(browser_ids(&wm).len(), 2);
    assert_eq!(wm.active_pane().browser_canvas().unwrap().current_url(), "https://example.com");
}

#[test]
fn refused_url_opens_nothing() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    colon(&mut wm, ":browser window javascript:alert(1)");
    assert_eq!(wm.pane_count(), 1);
    assert!(wm.active_pane().status_message().unwrap().contains("Browser window"));
    let data = wm.take_command_data().unwrap();
    assert!(data.contains("\"status\":\"error\""), "{data}");
}

#[test]
fn window_mode_w_opens_a_browser_window() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    wm.apply(Action::WindowMode(WindowModeOp::Enter)).unwrap();
    press(&mut wm, KeyCode::Char('W'));
    assert_eq!(browser_ids(&wm), vec![wm.active_pane_id()]);
}

#[test]
fn every_surface_lowers_to_the_same_action() {
    let (_g, _d) = sandbox();
    // Colon (and its aliases) -> Action::Browser(BrowserOp::Window).
    for (c, url) in [(":browser window", None), (":browser window https://a.test", Some("https://a.test")), (":bcanvas win https://b.test", Some("https://b.test"))] {
        let a = parse_colon_command(c).unwrap().unwrap();
        assert_eq!(a, Action::Browser(BrowserOp::Window { url: url.map(str::to_string) }), "{c}");
    }
    // Window mode table row.
    assert!(
        bilterm::input::window_mode_tables::WINDOW_MODE_BINDINGS
            .iter()
            .any(|(_, _, k, a)| *k == KeyCode::Char('W') && *a == Action::Browser(BrowserOp::Window { url: None }))
    );
    assert!(PALETTE_CATALOG.iter().any(|e| e.0 == ":browser window"));
    assert!(RPC_METHODS.contains(&"browser.window"));
    let mcp_src = include_str!("../src/api/mcp.rs");
    assert!(mcp_src.contains("\"window\" => Some(\"browser.window\")"));
}

#[test]
fn rpc_mcp_and_listings_report_the_browser_kind() {
    let (_g, _d) = sandbox();
    let mut cp = AutomationControlPlane::new_headless(30, 120);
    let r = cp.dispatch_method("browser.window", &json(r#"{"url":"https://example.com/docs"}"#)).unwrap();
    assert_eq!(r.get("kind").and_then(JsonValue::as_str), Some("browser"));
    let id = r.get("pane_id").and_then(JsonValue::as_usize).unwrap();
    assert_eq!(r.get("url").and_then(JsonValue::as_str), Some("https://example.com/docs"));
    assert!(cp.dispatch_method("browser.window", &json(r#"{"url":"chrome://settings"}"#)).is_err());
    assert!(cp.dispatch_method("browser.window", &json(r#"{"url":5}"#)).is_err());
    // MCP routes to the same handler.
    let out = cp
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_browser","arguments":{"action":"window","url":"https://example.org"}}}"#,
        )
        .unwrap();
    assert!(out.contains("browser") && !out.contains("\"isError\":true"), "{out}");
    assert_eq!(cp.wm.browser_window_ids().len(), 2);
    // window.list and pane.list carry the derived kind.
    let wl = cp.dispatch_method("window.list", &json("{}")).unwrap();
    let kinds: Vec<(usize, String)> = match wl.get("windows") {
        Some(JsonValue::Array(ws)) => ws
            .iter()
            .map(|w| (w.get("id").and_then(JsonValue::as_usize).unwrap(), w.get("kind").and_then(JsonValue::as_str).unwrap().to_string()))
            .collect(),
        other => panic!("{other:?}"),
    };
    assert!(kinds.contains(&(1, "terminal".to_string())), "{kinds:?}");
    assert!(kinds.contains(&(id, "browser".to_string())), "{kinds:?}");
    let pl = cp.dispatch_method("pane.list", &json("{}")).unwrap();
    let s = pl.to_json_string();
    assert!(s.contains("\"kind\":\"browser\"") && s.contains("\"kind\":\"terminal\""), "{s}");
    // A browser window is not a terminal: pane.send refuses it.
    let e = cp.dispatch_method("pane.send", &json(&format!(r#"{{"pane_id":{id},"text":"ls"}}"#))).unwrap_err();
    assert!(e.contains("not a terminal"), "{e}");
    // browser.control drives the browser window like the overlay.
    cp.dispatch_method("browser.control", &json(&format!(r#"{{"action":"open","url":"https://example.net","pane_id":{id}}}"#))).unwrap();
    let st = cp.dispatch_method("browser.state", &json(&format!(r#"{{"pane_id":{id}}}"#))).unwrap();
    assert_eq!(st.get("url").and_then(JsonValue::as_str), Some("https://example.net"));
}

#[test]
fn close_goes_through_remove_pane_from_colon_and_window_close() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    colon(&mut wm, ":browser window https://example.com");
    let id = wm.active_pane_id();
    colon(&mut wm, ":browser close");
    assert!(wm.pane(id).is_none(), "closing the browser closes the window");
    assert_eq!(wm.pane_count(), 1);
    assert!(wm.active_pane().child_pid().is_none() || wm.active_pane().window_kind() == WindowKind::Terminal);
    // The ordinary window close works too.
    colon(&mut wm, ":browser window https://example.com");
    let id = wm.active_pane_id();
    assert!(wm.close_focused_pane());
    assert!(wm.pane(id).is_none());
    // A path that drops only the canvas (the nav bar close button) closes the window on the tick.
    colon(&mut wm, ":browser window https://example.com");
    let id = wm.active_pane_id();
    wm.pane_mut(id).unwrap().close_browser();
    wm.poll_all_ptys();
    assert!(wm.pane(id).is_none());
}

#[test]
fn old_overlay_browser_open_is_unchanged() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    let id = wm.active_pane_id();
    colon(&mut wm, ":browser open https://example.com");
    assert_eq!(wm.pane_count(), 1, "overlay, not a window");
    let p = wm.pane(id).unwrap();
    assert_eq!(p.window_kind(), WindowKind::Terminal);
    assert!(p.browser_canvas().is_some());
    assert!(p.is_prompt_visible(), "the overlay keeps the prompt");
    colon(&mut wm, ":browser close");
    assert!(wm.pane(id).is_some(), "closing the overlay keeps the terminal");
    assert!(wm.pane(id).unwrap().browser_canvas().is_none());
    let saved = wm.snapshot_session("overlay");
    assert!(saved.panes.iter().all(|p| p.browser.is_none()), "an overlay is not saved as a browser window");
}

#[test]
fn session_round_trip_restores_the_url_without_spawning_a_shell() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    colon(&mut wm, ":browser window https://example.com/a");
    let id = wm.active_pane_id();
    colon(&mut wm, ":browser open https://example.com/b");
    let saved = wm.snapshot_session("bw1");
    let sp = saved.panes.iter().find(|p| p.id == id).unwrap();
    assert_eq!(sp.browser.as_ref().map(|b| b.url.as_str()), Some("https://example.com/b"));
    assert!(sp.scrollback_lines.is_empty(), "no terminal text saved for a browser window");
    let toml = toml::to_string_pretty(&saved).unwrap();
    assert!(toml.contains("[panes.browser]") && toml.contains("url = \"https://example.com/b\""), "{toml}");
    let terminal = saved.panes.iter().find(|p| p.id != id).unwrap();
    assert!(terminal.browser.is_none());
    // Older files (no `browser` key) still parse.
    let old = toml.replace("[panes.browser]\nurl = \"https://example.com/b\"\n", "");
    let old: bilterm::wm::SavedWorkspaceSession = toml::from_str(&old).unwrap();
    assert!(old.panes.iter().all(|p| p.browser.is_none()));
    // Restore into a fresh window manager.
    let back: bilterm::wm::SavedWorkspaceSession = toml::from_str(&toml).unwrap();
    let mut fresh = WindowManager::new_headless(30, 120);
    fresh.apply_saved_session_snapshot(&back);
    let p = fresh.pane(id).unwrap();
    assert_eq!(p.window_kind(), WindowKind::Browser);
    assert!(p.child_pid().is_none(), "no shell on restore");
    assert_eq!(p.browser_canvas().unwrap().current_url(), "https://example.com/b");
    assert_eq!(fresh.pane_count(), 2);
    // A saved URL the policy refuses restores on a blank page with the reason.
    let mut bad = back.clone();
    bad.panes.iter_mut().find(|p| p.id == id).unwrap().browser.as_mut().unwrap().url = "javascript:alert(1)".into();
    let mut fresh = WindowManager::new_headless(30, 120);
    fresh.apply_saved_session_snapshot(&bad);
    let p = fresh.pane(id).unwrap();
    assert_eq!(p.browser_canvas().unwrap().current_url(), "about:blank");
    assert!(p.status_message().is_some_and(|m| m.contains("refused")), "{:?}", p.status_message());
}

#[test]
fn drawer_tags_browser_windows_web() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 120);
    colon(&mut wm, ":browser window https://example.com");
    let id = wm.active_pane_id();
    for style in [DrawerStyle::Classic, DrawerStyle::Navigator] {
        wm.config_mut().drawer.style = style;
        let rows = wm.drawer_rows();
        let row = rows.iter().find(|r| matches!(r.kind, DrawerRowKind::Pane(p) if p == id)).unwrap();
        let text = format!("{} {}", row.title, row.mode_badges.join(" "));
        assert!(text.contains("WEB"), "{style:?}: {text}");
        let term = rows.iter().find(|r| matches!(r.kind, DrawerRowKind::Pane(1))).unwrap();
        assert!(!term.title.contains("WEB") && !term.mode_badges.iter().any(|b| b == "WEB"), "{style:?}");
    }
}

#[test]
fn tiles_and_tabs_with_a_synthetic_frame() {
    let (_g, _d) = sandbox();
    let screen = Rect::new(0, 0, 100, 24);
    let mut wm = WindowManager::new_headless(24, 100);
    colon(&mut wm, ":browser window https://example.com");
    let id = wm.active_pane_id();
    wm.resize_all(screen).unwrap();
    let tiled = dump(&wm, screen);
    assert!(tiled.contains("Synthetic") && tiled.contains("[FOCUS:WEB]"), "{tiled}");
    let (rows, cols) = wm.pane(id).unwrap().vt().size();
    assert!(cols < 100, "tiled beside the terminal ({cols}x{rows})");
    insta::assert_snapshot!("browser_window_tiled", tiled);
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    wm.resize_all(screen).unwrap();
    let tabbed = dump(&wm, screen);
    assert!(tabbed.contains("[FOCUS:WEB]"), "{tabbed}");
    insta::assert_snapshot!("browser_window_tabbed", tabbed);
    wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
    wm.resize_all(screen).unwrap();
    assert!(dump(&wm, screen).contains("[FOCUS:WEB]"));
}
