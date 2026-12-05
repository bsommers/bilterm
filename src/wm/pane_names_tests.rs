use std::time::{Duration, Instant};

use super::{KindSignals, detect_kind, host_label};
use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::wm::WindowManager;
use crate::wm::agent_mail::AgentMailOp;
use crate::wm::pane_origin::OriginKind;

fn wm() -> WindowManager {
    WindowManager::new_headless(24, 80)
}

fn run(wm: &mut WindowManager, line: &str) {
    let action = parse_colon_command(line).expect("command").expect("parses");
    wm.apply(action).unwrap();
}

fn name(wm: &WindowManager, id: usize) -> Option<String> {
    wm.agent_mail().name_for_pane(id).map(str::to_string)
}

#[test]
fn mailbox_is_enabled_by_default_and_config_can_turn_it_off() {
    let mut w = wm();
    assert!(w.is_agent_messaging_enabled());
    assert!(crate::config::BiltermConfig::default().agents.mail.enabled);
    let cfg: crate::config::BiltermConfig = toml::from_str("[agents.mail]\nenabled = false\n").unwrap();
    assert!(!cfg.agents.mail.enabled);
    w.apply_config(cfg);
    assert!(!w.is_agent_messaging_enabled());
    run(&mut w, ":agent enable on");
    assert!(w.is_agent_messaging_enabled(), "runtime toggle still works");
    run(&mut w, ":agent enable off");
    assert!(!w.is_agent_messaging_enabled());
}

#[test]
fn every_pane_gets_a_unique_default_name_at_creation() {
    let mut w = wm();
    assert_eq!(name(&w, 1).as_deref(), Some("shell-1"));
    w.apply(Action::SplitVertical).unwrap();
    w.apply(Action::SplitHorizontal).unwrap();
    assert_eq!(name(&w, 2).as_deref(), Some("shell-2"));
    assert_eq!(name(&w, 3).as_deref(), Some("shell-3"));
    // A split outside `apply` is named immediately too.
    let id = w.split_focused(crate::wm::split_tree::SplitDirection::Vertical).unwrap();
    assert_eq!(name(&w, id).as_deref(), Some("shell-4"));
    let mut all: Vec<String> = w.agent_mail().list().into_iter().map(|(n, _, _)| n).collect();
    let before = all.len();
    all.dedup();
    assert_eq!(all.len(), before);
    assert_eq!(before, 4);
    assert!(w.agent_mail().is_auto(1));
    // The pane carries its name too.
    assert_eq!(w.pane(2).and_then(|p| p.mail_name()).map(|m| m.name.as_str()), Some("shell-2"));
}

#[test]
fn agents_can_message_default_names_without_setup() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    let r = w.agent_mail_apply(&AgentMailOp::Send {
        from: None,
        to: "shell-1".into(),
        body: "hi".into(),
        kind: "text".into(),
        delivery: Default::default(),
        reply_to: None,
    });
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(w.agent_mail().unread_count_by_name("shell-1"), 1);
}

#[test]
fn explicit_name_overrides_and_is_never_replaced() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    run(&mut w, ":agent name 2 alice");
    assert_eq!(name(&w, 2).as_deref(), Some("alice"));
    assert!(!w.agent_mail().is_auto(2));
    w.sync_pane_names();
    w.pane_mut(2).unwrap().prompt_mut().running_command = Some("claude".into());
    w.upgrade_auto_pane_names(Instant::now());
    assert_eq!(name(&w, 2).as_deref(), Some("alice"), "upgrade leaves explicit names alone");
    // Another explicit claim on `alice` is refused.
    let err = w.agent_mail_apply(&AgentMailOp::SetName { pane_id: Some(1), name: "alice".into() });
    assert!(err.unwrap_err().contains("already used by pane #2"));
    // Claiming a default name moves the default holder to a fresh name.
    w.apply(Action::SplitVertical).unwrap();
    assert_eq!(name(&w, 3).as_deref(), Some("shell-3"));
    run(&mut w, ":agent name 1 shell-3");
    assert_eq!(name(&w, 1).as_deref(), Some("shell-3"));
    assert!(!w.agent_mail().is_auto(1));
    assert_eq!(name(&w, 3).as_deref(), Some("shell-4"));
    assert!(w.agent_mail().is_auto(3));
    assert_eq!(name(&w, 2).as_deref(), Some("alice"));
    let all: Vec<String> = w.agent_mail().list().into_iter().map(|(n, _, _)| n).collect();
    assert_eq!(all.len(), 3);
}

#[test]
fn explicit_rename_takes_the_default_inbox_along() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    w.agent_mail_apply(&AgentMailOp::Send {
        from: Some("tester".into()),
        to: "shell-1".into(),
        body: "queued".into(),
        kind: "text".into(),
        delivery: Default::default(),
        reply_to: None,
    })
    .unwrap();
    run(&mut w, ":agent name 1 worker");
    assert_eq!(w.agent_mail().unread_count_by_name("worker"), 1);
    assert_eq!(w.agent_mail().get_inbox("worker", false)[0].to, "worker");
}

#[test]
fn removal_frees_the_name_and_serials_are_not_reused() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    assert!(w.remove_pane(2));
    assert_eq!(w.agent_mail().pane_for_name("shell-2"), None);
    assert_eq!(name(&w, 2), None);
    w.apply(Action::SplitVertical).unwrap();
    let id = *w.panes().keys().max().unwrap();
    assert_eq!(name(&w, id).as_deref(), Some("shell-3"));
}

#[test]
fn shell_default_upgrades_once_to_the_detected_agent() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    w.agent_mail_apply(&AgentMailOp::Send {
        from: Some("tester".into()),
        to: "shell-2".into(),
        body: "early".into(),
        kind: "text".into(),
        delivery: Default::default(),
        reply_to: None,
    })
    .unwrap();
    w.pane_mut(2).unwrap().prompt_mut().running_command = Some("/usr/local/bin/claude --resume".into());
    let t0 = Instant::now();
    w.upgrade_auto_pane_names(t0);
    assert_eq!(name(&w, 2).as_deref(), Some("claude-2"));
    assert!(w.agent_mail().is_auto(2));
    assert_eq!(w.agent_mail().unread_count_by_name("claude-2"), 1, "inbox moved");
    // The program ends: the name stays.
    w.pane_mut(2).unwrap().prompt_mut().running_command = Some("codex".into());
    w.upgrade_auto_pane_names(t0 + Duration::from_secs(5));
    assert_eq!(name(&w, 2).as_deref(), Some("claude-2"));
    assert_eq!(name(&w, 1).as_deref(), Some("shell-1"));
}

#[test]
fn names_survive_layout_save_and_restore() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    w.apply(Action::SplitVertical).unwrap();
    run(&mut w, ":agent name 3 reviewer");
    let snap = w.snapshot_session("default");
    let sp = snap.panes.iter().find(|p| p.id == 3).unwrap();
    assert_eq!((sp.agent_name.as_deref(), sp.agent_name_auto), (Some("reviewer"), false));
    let text = toml::to_string(&snap).unwrap();
    let back: crate::wm::SavedWorkspaceSession = toml::from_str(&text).unwrap();

    let mut fresh = wm();
    fresh.apply_saved_session_snapshot(&back);
    assert_eq!(name(&fresh, 1).as_deref(), Some("shell-1"));
    assert_eq!(name(&fresh, 2).as_deref(), Some("shell-2"));
    assert_eq!(name(&fresh, 3).as_deref(), Some("reviewer"));
    assert!(fresh.agent_mail().is_auto(2) && !fresh.agent_mail().is_auto(3));
    // The serial counter moved past the restored names.
    fresh.apply(Action::SplitVertical).unwrap();
    let id = *fresh.panes().keys().max().unwrap();
    assert_eq!(name(&fresh, id).as_deref(), Some("shell-3"));
}

#[test]
fn session_files_without_names_still_load() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    let mut snap = w.snapshot_session("default");
    for p in &mut snap.panes {
        p.agent_name = None;
        p.agent_name_auto = false;
    }
    let text = toml::to_string(&snap).unwrap();
    assert!(!text.contains("agent_name"));
    let mut fresh = wm();
    fresh.apply_saved_session_snapshot(&toml::from_str(&text).unwrap());
    assert!(name(&fresh, 1).is_some() && name(&fresh, 2).is_some());
    assert_ne!(name(&fresh, 1), name(&fresh, 2));
}

#[test]
fn focus_accepts_a_pane_name() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    run(&mut w, ":agent name 1 lead");
    run(&mut w, ":focus 2");
    assert_eq!(w.active_pane_id(), 2);
    run(&mut w, ":focus @lead");
    assert_eq!(w.active_pane_id(), 1);
    run(&mut w, ":focus shell-2");
    assert_eq!(w.active_pane_id(), 2);
    assert_eq!(w.resolve_pane_ref("#1"), Some(1));
    assert_eq!(w.resolve_pane_ref("@lead"), Some(1));
    assert_eq!(w.resolve_pane_ref("nobody"), None);
}

#[test]
fn kind_detection_rules() {
    let p: Vec<String> = vec!["agy".into()];
    let k = |s: KindSignals<'_>| detect_kind(&s, &p);
    assert_eq!(k(KindSignals::default()), "shell");
    assert_eq!(k(KindSignals { running_command: Some("claude -p hi"), ..Default::default() }), "claude");
    assert_eq!(k(KindSignals { running_command: Some("agy"), ..Default::default() }), "agy");
    assert_eq!(k(KindSignals { title: "Gemini CLI - repo", ..Default::default() }), "gemini");
    assert_eq!(k(KindSignals { title: "claudette", ..Default::default() }), "shell");
    let fg = vec!["node".to_string(), "node".to_string(), "codex".to_string()];
    assert_eq!(k(KindSignals { foreground: &fg, ..Default::default() }), "codex");
    assert_eq!(k(KindSignals { editor: true, running_command: Some("claude"), ..Default::default() }), "editor");
    let ssh = Some((OriginKind::Ssh, Some("me@buildbox.example.com:22".to_string())));
    assert_eq!(k(KindSignals { origin: ssh, ..Default::default() }), "ssh-buildbox");
    let tmux = Some((OriginKind::TmuxLink, None));
    assert_eq!(k(KindSignals { origin: tmux, ..Default::default() }), "tmux");
    assert_eq!(k(KindSignals { running_command: Some("ssh -p 2222 buildbox"), ..Default::default() }), "ssh-buildbox");
    assert_eq!(host_label("10.0.0.5"), "10-0-0-5");
}

#[test]
fn workspace_status_lists_pane_names() {
    let plane = crate::api::AutomationControlPlane::new_headless(24, 80);
    let st = plane.workspace_status_json();
    let panes = st.get("panes").and_then(crate::api::JsonValue::as_array).unwrap();
    assert_eq!(panes[0].get("agent_name").and_then(crate::api::JsonValue::as_str), Some("shell-1"));
    assert_eq!(st.get("agent_mail_enabled").and_then(crate::api::JsonValue::as_bool), Some(true));
}

#[test]
fn mail_traffic_is_drawn_from_the_real_sender() {
    use crate::wm::traffic::{TrafficEndpoint, TrafficKind};
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    w.apply(Action::SplitVertical).unwrap();
    let send = |from: Option<&str>, to: &str| AgentMailOp::Send {
        from: from.map(str::to_string),
        to: to.into(),
        body: "x".into(),
        kind: "text".into(),
        delivery: Default::default(),
        reply_to: None,
    };
    // An operator sender with no pane is the local user (`you`), not `api`.
    w.agent_mail_apply(&send(Some("operator"), "shell-2")).unwrap();
    let last = w.traffic().iter().last().unwrap();
    assert_eq!((last.from.clone(), last.kind), (TrafficEndpoint::User, TrafficKind::Message));
    // A broadcast from pane 1's name is drawn from pane 1, whichever pane is active.
    assert_ne!(w.active_pane_id(), 1);
    w.agent_mail_apply(&AgentMailOp::Broadcast {
        from: Some("shell-1".into()),
        subtree: None,
        body: "all".into(),
        kind: "text".into(),
    })
    .unwrap();
    let bcast: Vec<_> = w.traffic().iter().filter(|e| e.kind == TrafficKind::Broadcast).collect();
    assert_eq!(bcast.len(), 2);
    assert!(bcast.iter().all(|e| e.from == TrafficEndpoint::Pane(1)));
    // An operator broadcast is the local user.
    w.agent_mail_apply(&AgentMailOp::Broadcast {
        from: Some("operator".into()),
        subtree: None,
        body: "c".into(),
        kind: "text".into(),
    })
    .unwrap();
    assert_eq!(w.traffic().iter().last().unwrap().from, TrafficEndpoint::User);
}

#[test]
fn frames_show_only_informative_names() {
    let mut w = wm();
    w.apply(Action::SplitVertical).unwrap();
    assert_eq!(w.agent_mail().frame_name_for_pane(1), None, "plain shell default adds nothing to #1");
    w.pane_mut(2).unwrap().prompt_mut().running_command = Some("claude".into());
    w.upgrade_auto_pane_names(Instant::now());
    assert_eq!(w.agent_mail().frame_name_for_pane(2), Some("claude-2"));
    run(&mut w, ":agent name 1 shell-9");
    assert_eq!(w.agent_mail().frame_name_for_pane(1), Some("shell-9"), "explicit names always show");
}
