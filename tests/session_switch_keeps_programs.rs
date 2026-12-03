//! Issue #93: replacing the active session with a saved-only target (`:session restore <other>`,
//! `:profile switch <saved>`) must park the outgoing panes, never drop them (dropping a PTY pane
//! kills its program). Real PTY panes, headless-free workspace.
#![cfg(unix)]


use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::wm::WindowManager;

/// Waits out the asynchronous PTY reaper, which is what would kill a dropped window's child.
fn alive(pid: u32) -> bool {
    std::thread::sleep(std::time::Duration::from_millis(200));
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn cmd(wm: &mut WindowManager, line: &str) {
    execute_wm_colon_command(wm, parse_colon_command(line).unwrap().unwrap());
}

fn ws() -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::spawn_default(24, 80).expect("workspace");
    wm.config_mut().session_dir = Some(dir.path().to_string_lossy().into_owned());
    (wm, dir)
}

fn reap(pid: u32) {
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

#[test]
fn session_restore_of_another_saved_session_keeps_the_outgoing_program() {
    let (mut wm, _d) = ws();
    wm.save_session("other").unwrap();
    let pid = wm.active_pane().child_pid().expect("live shell");
    let from = wm.config().history_session.clone();
    cmd(&mut wm, ":session restore other");
    assert_eq!(wm.config().history_session, "other");
    assert!(alive(pid), "outgoing shell must survive :session restore <other>");
    wm.switch_or_create_session(&from).expect("back");
    assert_eq!(wm.active_pane().child_pid(), Some(pid), "same process is reachable again");
    reap(pid);
}

#[test]
fn profile_switch_to_a_saved_profile_keeps_the_outgoing_program() {
    let (mut wm, _d) = ws();
    let from = wm.config().active_layout_profile.clone();
    wm.save_layout_profile(Some("saved")).unwrap();
    wm.config_mut().active_layout_profile = from.clone();
    let pid = wm.active_pane().child_pid().expect("live shell");
    wm.switch_layout_profile("saved").unwrap();
    assert!(alive(pid), "outgoing shell must survive a profile switch");
    wm.switch_or_create_session(&from).expect("back");
    assert_eq!(wm.active_pane().child_pid(), Some(pid));
    reap(pid);
}

#[test]
fn switch_or_create_to_saved_only_target_keeps_the_outgoing_program() {
    let (mut wm, _d) = ws();
    wm.save_session("other").unwrap();
    let pid = wm.active_pane().child_pid().expect("live shell");
    let from = wm.config().history_session.clone();
    wm.switch_or_create_session("other").unwrap();
    assert!(alive(pid));
    wm.switch_or_create_session(&from).unwrap();
    assert_eq!(wm.active_pane().child_pid(), Some(pid));
    reap(pid);
}

/// Live pid of every window in every session, active and parked.
fn all_pids(wm: &mut WindowManager) -> Vec<u32> {
    let mut names = wm.live_session_names();
    names.push(wm.config().history_session.clone());
    let mut out: Vec<u32> = names.iter().flat_map(|n| wm.session_window_dump(n)).filter_map(|w| w.1).collect();
    out.extend(wm.panes().values().filter_map(|p| p.child_pid()));
    out.sort_unstable();
    out.dedup();
    out
}

/// One saved window, then a second live window; returns (pid of window 1, pid of window 2).
fn saved_one_then_split(wm: &mut WindowManager) -> (u32, u32) {
    let pid1 = wm.active_pane().child_pid().expect("live shell");
    let from = wm.config().history_session.clone();
    wm.save_session(&from).unwrap();
    wm.split_focused(bilterm::wm::SplitDirection::Vertical).unwrap();
    let pid2 = wm.active_pane().child_pid().expect("second shell");
    assert_ne!(pid1, pid2);
    (pid1, pid2)
}

#[test]
fn restoring_the_active_session_by_its_own_name_keeps_every_program() {
    let (mut wm, _d) = ws();
    let (pid1, pid2) = saved_one_then_split(&mut wm);
    cmd(&mut wm, ":session restore");
    assert!(alive(pid1) && alive(pid2), "an in-place reload must not end programs");
    assert_eq!(wm.panes().get(&1).and_then(|p| p.child_pid()), Some(pid1), "window 1 is rebound, not respawned");
    assert!(all_pids(&mut wm).contains(&pid2), "the window not in the saved layout is parked, reachable");
    reap(pid1);
    reap(pid2);
}

#[test]
fn undo_topology_keeps_every_program() {
    let (mut wm, _d) = ws();
    let pid1 = wm.active_pane().child_pid().expect("live shell");
    wm.capture_topology_undo("test", Vec::new());
    wm.split_focused(bilterm::wm::SplitDirection::Vertical).unwrap();
    let pid2 = wm.active_pane().child_pid().expect("second shell");
    wm.undo_topology().expect("undo");
    assert!(alive(pid1) && alive(pid2), "undo must not end programs");
    assert_eq!(wm.panes().get(&1).and_then(|p| p.child_pid()), Some(pid1));
    assert!(all_pids(&mut wm).contains(&pid2));
    reap(pid1);
    reap(pid2);
}

#[test]
fn unclean_run_recovery_keeps_every_program() {
    let (mut wm, d) = ws();
    let (pid1, pid2) = saved_one_then_split(&mut wm);
    let sess = wm.config().history_session.clone();
    // A checkpoint with one window and the marker of a run that did not end cleanly.
    std::fs::copy(d.path().join(format!("{sess}.toml")), d.path().join(format!("{sess}.ckpt"))).unwrap();
    std::fs::write(d.path().join(format!("{sess}.running")), format!("{}\n", std::process::id())).unwrap();
    let note = wm.begin_run(true).expect("unclean run detected");
    assert!(note.contains("Recovered"), "{note}");
    assert!(alive(pid1) && alive(pid2), "recovery must not end programs");
    assert_eq!(wm.panes().get(&1).and_then(|p| p.child_pid()), Some(pid1));
    assert!(all_pids(&mut wm).contains(&pid2));
    wm.end_run();
    reap(pid1);
    reap(pid2);
}

#[test]
fn new_session_under_the_active_name_keeps_the_running_program() {
    let (mut wm, _d) = ws();
    let pid = wm.active_pane().child_pid().expect("live shell");
    let from = wm.config().history_session.clone();
    cmd(&mut wm, &format!(":session new {from}"));
    assert!(alive(pid), "an in-place reset must not end programs");
    assert!(all_pids(&mut wm).contains(&pid), "the running window is parked, reachable");
    reap(pid);
}
