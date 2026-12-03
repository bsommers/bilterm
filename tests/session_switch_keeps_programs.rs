//! Issue #93: replacing the active session with a saved-only target (`:session restore <other>`,
//! `:profile switch <saved>`) must park the outgoing panes, never drop them (dropping a PTY pane
//! kills its program). Real PTY panes, headless-free workspace.
#![cfg(unix)]


use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::wm::WindowManager;

fn alive(pid: u32) -> bool {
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
