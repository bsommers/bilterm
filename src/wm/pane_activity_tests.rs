use std::time::Instant;

use ratatui::layout::Rect;

use super::detect_activity;
use crate::action::Action;
use crate::config::BiltermConfig;
use crate::pane::PaneActivity;
use crate::ui::glyphs::GlyphPack;
use crate::wm::WindowManager;
use crate::wm::pane_names::KindSignals;
use crate::wm::tray::{TrayOp, TrayTarget};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn act(sig: KindSignals<'_>) -> PaneActivity {
    detect_activity(&sig, &[])
}

fn agent(sig: KindSignals<'_>) -> Option<String> {
    act(sig).agent
}

#[test]
fn every_agent_is_found_by_program_name() {
    for (prog, id) in [
        ("claude", "claude"),
        ("codex", "codex"),
        ("gemini", "gemini"),
        ("agy", "agy"),
        ("antigravity", "agy"),
        ("cursor-agent", "cursor-agent"),
        ("grok", "grok"),
        ("grok-cli", "grok"),
        ("pi", "pi"),
        ("opencode", "opencode"),
        ("aider", "aider"),
        ("goose", "goose"),
        ("amp", "amp"),
        ("qwen", "qwen"),
        ("crush", "crush"),
        ("copilot", "copilot"),
        ("ollama", "ollama"),
    ] {
        let fg = s(&[prog]);
        assert_eq!(agent(KindSignals { foreground: &fg, ..Default::default() }).as_deref(), Some(id), "comm {prog}");
        assert_eq!(agent(KindSignals { running_command: Some(&format!("/opt/bin/{prog} --flag")), ..Default::default() }).as_deref(), Some(id), "cmd {prog}");
    }
    let exe = s(&["Claude.EXE"]);
    assert_eq!(agent(KindSignals { foreground: &exe, ..Default::default() }).as_deref(), Some("claude"));
}

#[test]
fn node_python_bun_wrappers_match_on_argv1() {
    for (fg, id) in [
        (s(&["node", "node", "gemini"]), "gemini"),
        (s(&["node", "node", "codex"]), "codex"),
        (s(&["bun", "bun", "opencode"]), "opencode"),
        (s(&["python3", "python3", "aider"]), "aider"),
        (s(&["node", "node", "pi"]), "pi"),
        (s(&["node", "node", "claude"]), "claude"),
    ] {
        assert_eq!(agent(KindSignals { foreground: &fg, ..Default::default() }).as_deref(), Some(id), "{fg:?}");
    }
    let plain = s(&["node", "node", "vite"]);
    assert_eq!(agent(KindSignals { foreground: &plain, ..Default::default() }), None);
}

#[test]
fn title_words_match_but_short_names_never_do() {
    assert_eq!(agent(KindSignals { title: "Gemini CLI - repo", ..Default::default() }).as_deref(), Some("gemini"));
    assert_eq!(agent(KindSignals { title: "✳ claude: fix bug", ..Default::default() }).as_deref(), Some("claude"));
    assert_eq!(agent(KindSignals { title: "agy - task", ..Default::default() }).as_deref(), Some("agy"));
    // Substrings and look-alikes.
    for title in ["claudette", "pip install", "pi calculation", "Pi", "amp", "ampere meter", "crush the build", "pimp", "campaign"] {
        assert_eq!(agent(KindSignals { title, ..Default::default() }), None, "{title}");
    }
    // Exact program names still count for the short ones.
    for prog in ["pi", "amp", "crush"] {
        let fg = s(&[prog]);
        assert!(agent(KindSignals { foreground: &fg, ..Default::default() }).is_some(), "{prog}");
    }
    for prog in ["pip", "pi3", "ampd", "crushing", "ssh-agent", "cursor"] {
        let fg = s(&[prog]);
        assert_eq!(agent(KindSignals { foreground: &fg, ..Default::default() }), None, "{prog}");
    }
}

#[test]
fn grok_build_command_and_profiles() {
    assert_eq!(agent(KindSignals { running_command: Some("grok build ."), ..Default::default() }).as_deref(), Some("grok"));
    let profiles = vec!["mytool".to_string()];
    let fg = s(&["mytool"]);
    assert_eq!(detect_activity(&KindSignals { foreground: &fg, ..Default::default() }, &profiles).agent.as_deref(), Some("mytool"));
}

#[test]
fn process_falls_back_to_running_command_and_shell_name() {
    let a = act(KindSignals { running_command: Some("/usr/bin/vim notes.txt"), ..Default::default() });
    assert_eq!(a, PaneActivity { agent: None, process: "vim".into() });
    // Shell in the foreground: no foreground names, the probed label is the shell.
    let a = act(KindSignals { process: "bash", ..Default::default() });
    assert_eq!(a, PaneActivity { agent: None, process: "bash".into() });
    // An agent keeps the program underneath (node).
    let fg = s(&["node", "node", "claude"]);
    let a = act(KindSignals { foreground: &fg, process: "claude", ..Default::default() });
    assert_eq!(a, PaneActivity { agent: Some("claude".into()), process: "claude".into() });
    assert_eq!(act(KindSignals::default()), PaneActivity::default());
    let a = act(KindSignals { editor: true, running_command: Some("claude"), ..Default::default() });
    assert_eq!(a.agent, None, "editor windows are never agents");
}

fn wm2() -> WindowManager {
    let mut w = WindowManager::new_headless(24, 80);
    w.apply(Action::SplitVertical).unwrap();
    w
}

fn run_in(w: &mut WindowManager, id: usize, cmd: &str) {
    w.pane_mut(id).unwrap().prompt_mut().running_command = Some(cmd.into());
    let _ = id;
    w.agent_mail.last_probe = None;
    w.upgrade_auto_pane_names(Instant::now());
}

#[test]
fn probe_refreshes_every_pane_including_explicitly_named_ones() {
    let mut w = wm2();
    w.apply(crate::colon_command::parse_colon_command(":agent name 2 alice").unwrap().unwrap()).unwrap();
    run_in(&mut w, 2, "codex");
    assert_eq!(w.pane(2).unwrap().activity().agent.as_deref(), Some("codex"));
    assert_eq!(w.agent_mail().name_for_pane(2), Some("alice"), "name untouched");
    assert_eq!(w.pane_badge_text(2).as_deref(), Some("◈ codex"));
    run_in(&mut w, 2, "vim x");
    assert_eq!(w.pane_badge_text(2).as_deref(), Some("✎ vim"), "agent ended: plain process");
}

#[test]
fn badge_follows_toggle_ascii_pack_and_profile() {
    let mut w = wm2();
    run_in(&mut w, 2, "agy");
    assert_eq!(w.pane_badge_text(2).as_deref(), Some("▲ agy"));
    let mut cfg: BiltermConfig = toml::from_str("[agents.badges]\nenabled = false\n").unwrap();
    w.apply_config(cfg.clone());
    assert_eq!(w.pane_badge_text(2), None, "hidden");
    assert!(w.pane_badge_data(2).is_some(), "data stays for RPC");
    cfg.agents.badges.enabled = true;
    cfg.glyphs = GlyphPack::Ascii;
    w.apply_config(cfg);
    assert_eq!(w.pane_badge_text(2).as_deref(), Some("A agy"));
    let cfg: BiltermConfig =
        toml::from_str("[agents.agy]\nlabel = \"antigrav\"\nicon = \"@\"\ncolor = \"#ff0000\"\n").unwrap();
    w.apply_config(cfg);
    let b = w.pane_badge(2).unwrap();
    assert_eq!((b.glyph.as_str(), b.label.as_str(), b.color), ("@", "antigrav", (255, 0, 0)));
}

#[test]
fn drawer_rows_carry_the_badge() {
    let mut w = wm2();
    run_in(&mut w, 2, "claude");
    let rows = w.drawer_rows();
    let pane = |id: usize| rows.iter().find(|r| matches!(r.kind, crate::wm::drawer::DrawerRowKind::Pane(p) if p == id)).unwrap();
    assert_eq!(pane(2).activity, "✺ claude");
    assert_eq!(pane(1).activity, "", "no process known on a headless shell");
}

#[test]
fn tray_chip_leads_with_the_badge() {
    let mut w = WindowManager::new_headless(30, 100);
    w.config_mut().tray.enabled = Some(true);
    w.config_mut().layout_autosave = false;
    w.split_focused(crate::wm::split_tree::SplitDirection::Vertical).unwrap();
    run_in(&mut w, 2, "opencode");
    w.tray_apply(TrayOp::Minimize { target: Some(TrayTarget::Window(2)) }).unwrap();
    let ws = Rect::new(0, 0, 100, 29);
    let layout = w.tray_layout(ws).expect("strip");
    assert!(layout.chips[0].text.starts_with("[1 ◧ opencode"), "{}", layout.chips[0].text);
}

#[test]
fn rpc_status_and_agent_list_carry_activity() {
    let mut cp = crate::api::AutomationControlPlane::new_headless(24, 80);
    cp.wm.pane_mut(1).unwrap().prompt_mut().running_command = Some("pi".into());
    cp.wm.upgrade_auto_pane_names(Instant::now());
    let st = cp.workspace_status_json().to_json_string();
    for want in ["\"agent\":\"pi\"", "\"process\":\"pi\"", "\"icon\":\"π\"", "\"label\":\"pi\"", "\"color\":\"#f472b6\""] {
        assert!(st.contains(want), "{want} in {st}");
    }
}
