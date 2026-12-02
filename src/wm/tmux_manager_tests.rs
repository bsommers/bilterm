use super::*;
use crate::tmux::inventory::RemoteInventory;
use crate::wm::tmux_manage_cmd::RemoteTmuxOp as Op;

fn feed(wm: &mut WindowManager, idx: usize, sessions: &[&str], windows: &[&str]) {
    wm.with_slot(idx, |wm| {
        let mut inv = RemoteInventory::default();
        inv.apply_sessions(&sessions.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 1);
        inv.apply_windows(&windows.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 1);
        wm.tmux_link.inventory = inv;
    });
}

/// alpha/main linked (inventory: main, scratch with windows) + beta/ops linked.
/// Rows (newest slot first): 0 beta, 1 ops, 2 alpha, 3 main, 4 win@0, 5 scratch, 6 win@5.
fn setup() -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
    wm.connect_ssh_tmux("me@beta", "ops", vec![]).unwrap();
    let ia = wm.slot_of_target("me@alpha", "main").unwrap();
    feed(&mut wm, ia, &["$0 1 1 main", "$1 1 0 scratch"], &["$0 @0 0 1 1 sh", "$1 @5 0 1 2 top"]);
    wm
}

fn sel(wm: &WindowManager) -> usize {
    wm.tmux_manager_state().unwrap().0
}

#[test]
fn open_without_links_shows_hint_and_still_opens() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply_tmux_manager_op(&Op::Open);
    assert!(wm.is_tmux_manager_visible());
    assert_eq!(wm.active_pane().status_message(), Some(NO_LINKS_MSG));
    wm.apply_tmux_manager_op(&Op::Toggle);
    assert!(!wm.is_tmux_manager_visible());
    wm.apply_tmux_manager_op(&Op::Toggle);
    assert!(wm.is_tmux_manager_visible());
    wm.apply_tmux_manager_op(&Op::Close);
    assert!(!wm.is_tmux_manager_visible());
}

#[test]
fn moves_clamp_and_ends_jump() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    assert_eq!(sel(&wm), 0);
    wm.apply_tmux_manager_op(&Op::Move(-1));
    assert_eq!(sel(&wm), 0);
    wm.apply_tmux_manager_op(&Op::Move(2));
    assert_eq!(sel(&wm), 2);
    wm.apply_tmux_manager_op(&Op::Move(i16::MAX));
    assert_eq!(sel(&wm), 6);
    wm.apply_tmux_manager_op(&Op::Move(10));
    assert_eq!(sel(&wm), 6);
    wm.apply_tmux_manager_op(&Op::Move(i16::MIN));
    assert_eq!(sel(&wm), 0);
    wm.apply_tmux_manager_op(&Op::Select(99));
    assert_eq!(sel(&wm), 6);
}

#[test]
fn selection_stays_valid_when_rows_shrink() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(6));
    let ia = wm.slot_of_target("me@alpha", "main").unwrap();
    feed(&mut wm, ia, &["$0 1 1 main"], &[]);
    assert_eq!(wm.tmux_tree_rows().len(), 4);
    assert_eq!(sel(&wm), 3);
}

#[test]
fn activate_linked_session_focuses_primary_pane_and_closes() {
    let mut wm = setup();
    let beta_pane = wm.tmux_tree().remotes[0].links[0].primary_pane.unwrap();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(1));
    wm.apply_tmux_manager_op(&Op::Activate);
    assert!(!wm.is_tmux_manager_visible());
    assert_eq!(wm.active_pane_id(), beta_pane);
    // Remote row focuses its primary pane too.
    let alpha_pane = wm.tmux_tree().remotes[1].links[0].primary_pane.unwrap();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(2));
    wm.apply_tmux_manager_op(&Op::Activate);
    assert_eq!(wm.active_pane_id(), alpha_pane);
}

#[test]
fn kill_needs_two_presses_and_any_other_op_cancels() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(5));
    wm.apply_tmux_manager_op(&Op::KillSel);
    assert_eq!(wm.tmux_manager_state(), Some((5, true)));
    assert!(wm.active_pane().status_message().unwrap().starts_with("Press x again to kill scratch"));
    wm.apply_tmux_manager_op(&Op::Move(1));
    assert_eq!(wm.tmux_manager_state(), Some((6, false)));
    wm.apply_tmux_manager_op(&Op::KillSel);
    assert_eq!(wm.tmux_manager_state(), Some((6, true)));
    // Second press executes: the link is not connected, so the error is reported, not a panic.
    wm.apply_tmux_manager_op(&Op::KillSel);
    assert!(wm.active_pane().status_message().unwrap().contains("not connected"));
}

#[test]
fn kill_refuses_a_remote_row() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::KillSel);
    assert_eq!(wm.tmux_manager_state(), Some((0, false)));
    assert!(wm.active_pane().status_message().unwrap().contains("Cannot kill a remote"));
}

#[test]
fn rename_and_new_session_prefill_the_prompt_and_close() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(6));
    wm.apply_tmux_manager_op(&Op::RenameSel);
    assert!(!wm.is_tmux_manager_visible());
    assert_eq!(wm.active_pane().prompt().text(), ":tmux rename-window -r me@alpha -s scratch -w @5 ");
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(5));
    wm.apply_tmux_manager_op(&Op::RenameSel);
    assert_eq!(wm.active_pane().prompt().text(), ":tmux rename-session -r me@alpha -s scratch ");
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(0));
    wm.apply_tmux_manager_op(&Op::NewSessionSel);
    assert!(!wm.is_tmux_manager_visible());
    assert_eq!(wm.active_pane().prompt().text(), ":tmux new-session -r me@beta ");
}

#[test]
fn detach_remote_row_detaches_each_link() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.apply_tmux_manager_op(&Op::Select(0));
    wm.apply_tmux_manager_op(&Op::DetachSel);
    let state = |wm: &WindowManager, remote: &str| {
        wm.tmux_tree().remotes.iter().find(|r| r.remote == remote).map(|r| r.links[0].state)
    };
    assert_ne!(state(&wm, "me@beta"), Some("connecting"), "{:?}", wm.active_pane().status_message());
    assert_eq!(state(&wm, "me@alpha"), Some("connecting"));
}

#[test]
fn manager_is_an_exclusive_modal() {
    let mut wm = setup();
    wm.apply_tmux_manager_op(&Op::Open);
    wm.open_find(crate::wm::find_cmd::FindKind::Agent, "");
    assert!(!wm.is_tmux_manager_visible());
    wm.apply_tmux_manager_op(&Op::Open);
    assert!(!wm.is_find_visible());
    wm.apply_tmux_manager_op(&Op::Close);
    wm.apply_tmux_manager_op(&Op::Move(1));
    assert!(wm.active_pane().status_message().unwrap().contains("not open"));
}
