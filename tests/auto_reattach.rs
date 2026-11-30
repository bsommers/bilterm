//! Auto-reattach: starting the UI pulls the terminals of a live `kept-*` host back, same shells.
//! In-process UI workspace + REAL host daemons (the host half of the quit handoff).
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use bilterm::daemon::auto_reattach::{discover_kept_hosts, reattach_to_kept_host};
use bilterm::wm::WindowManager;

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

fn dir(tag: &str) -> PathBuf {
    let d = common::short_root().join(format!("bt-ar-{tag}-{}", bilterm::secure_fs::unique_suffix()));
    bilterm::secure_fs::create_private_dir_all(&d).unwrap();
    d
}

fn run(dir: &Path, args: &[&str]) -> String {
    let o = Command::new(EXE).args(args).env("BILTERM_RUNTIME_DIR", dir).output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

fn ctl(dir: &Path, name: &str, method: &str, params: &str) -> Option<JsonValue> {
    JsonValue::parse(run(dir, &["ctl", "--daemon-name", name, method, params]).trim())
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn screen(dir: &Path, name: &str) -> String {
    let Some(v) = ctl(dir, name, "pane.read", "{}") else { return String::new() };
    let r = v.get("result").cloned().unwrap_or(v);
    match r.get("lines") {
        Some(JsonValue::Array(a)) => a.iter().filter_map(|l| l.as_str()).map(str::trim_end).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

fn shell_pid(screen: &str) -> Option<u32> {
    let i = screen.rfind("PID=")? + 4;
    screen[i..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok().filter(|p| *p > 1)
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn spawn_host(dir: &Path, name: &str) -> Child {
    Command::new(EXE)
        .args(["--headless", "--host-ptys", "--name", name])
        .env("BILTERM_RUNTIME_DIR", dir)
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// A kept host with a second session `work`; returns (host, pid in `default`, pid in `work`).
fn kept_host_with_two_sessions(dir: &Path, name: &str) -> (Child, u32, u32) {
    let host = spawn_host(dir, name);
    wait_for("host", || ctl(dir, name, "workspace.status", "{}").is_some());
    let cmd = r#"{"command":"echo PID=$$.; cat"}"#;
    assert!(ctl(dir, name, "pane.exec", cmd).is_some());
    wait_for("default shell", || shell_pid(&screen(dir, name)).is_some());
    let a = shell_pid(&screen(dir, name)).unwrap();
    assert!(ctl(dir, name, "wm.command", r#"{"command":":session new work"}"#).is_some());
    assert!(ctl(dir, name, "pane.exec", cmd).is_some());
    wait_for("work shell", || shell_pid(&screen(dir, name)).is_some_and(|p| p != a));
    let b = shell_pid(&screen(dir, name)).unwrap();
    (host, a, b)
}

fn ui() -> WindowManager {
    WindowManager::spawn_default(24, 80).expect("ui workspace")
}

#[test]
fn startup_reattaches_to_the_live_kept_host_with_same_sessions_and_pids() {
    let d = dir("ok");
    let (mut host, pid_default, pid_work) = kept_host_with_two_sessions(&d, "kept-100");
    wait_for("registered", || discover_kept_hosts(&d).len() == 1);
    assert_eq!(discover_kept_hosts(&d)[0].name, "kept-100");

    let mut wm = ui();
    let r = reattach_to_kept_host(&mut wm, &d).expect("reattach").expect("a kept host was found");
    assert_eq!(r.host, "kept-100");
    assert!(r.others.is_empty());
    let mut sessions = r.sessions.clone();
    sessions.sort();
    assert_eq!(sessions, vec!["default".to_string(), "work".to_string()]);
    let mut pids = r.pids.clone();
    pids.sort_unstable();
    let mut want = vec![pid_default, pid_work];
    want.sort_unstable();
    assert_eq!(pids, want, "same shells");
    assert_eq!(wm.config().history_session, "work", "the host's active session is active again");

    for (name, pid) in [("default", pid_default), ("work", pid_work)] {
        let dump = wm.session_window_dump(name);
        assert_eq!(dump.len(), 1, "{name}");
        let (id, child, replay) = &dump[0];
        assert_eq!(*id, 1, "pane id is kept");
        assert_eq!(*child, Some(pid), "{name}: same pid");
        assert!(String::from_utf8_lossy(replay).contains(&format!("PID={pid}.")), "{name}: terminal content kept");
        assert!(alive(pid));
    }
    // Issue #93 on this path: switching sessions after a reattach parks the outgoing one alive.
    wm.switch_or_create_session("default").expect("switch to a live session");
    wm.switch_or_create_session("brand-new").expect("switch to a new session");
    assert!(alive(pid_default) && alive(pid_work), "switching sessions must not end the outgoing programs");
    assert_eq!(wm.session_window_dump("work").len(), 1);
    wm.switch_or_create_session("work").expect("switch back");
    assert_eq!(wm.active_pane().child_pid(), Some(pid_work));
    // The consumed keeper retires on its own, so a later quit cannot accumulate keepers.
    let _ = host.wait();
    assert!(discover_kept_hosts(&d).is_empty());
    assert!(alive(pid_default) && alive(pid_work), "nothing was signalled");
    wm.keep_sessions_on_exit(false);
    drop(wm);
    for p in [pid_default, pid_work] {
        unsafe { libc::kill(p as i32, libc::SIGKILL) };
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn no_kept_host_means_a_fresh_workspace() {
    let d = dir("none");
    let mut wm = ui();
    assert_eq!(reattach_to_kept_host(&mut wm, &d), Ok(None));
    assert_eq!(wm.pane_count(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn stale_registry_entries_are_ignored_and_cleaned() {
    use bilterm::daemon::registry::{DaemonRegistry, DaemonRegistryEntry};
    let d = dir("stale");
    // A dead pid: a child that already exited.
    let mut c = Command::new("true").spawn().unwrap();
    let dead = c.id();
    c.wait().unwrap();
    // Another record whose pid is alive (ours) but that has no lock and no socket.
    let mk = |name: &str, pid: u32| DaemonRegistryEntry {
        id: format!("id-{name}"),
        name: name.into(),
        pid,
        socket_path: d.join(format!("daemon-{name}.sock")),
        host_ptys: Some(true),
        started_at_ms: 1,
        ..Default::default()
    };
    DaemonRegistry::register(&d, &mk("kept-1", dead)).unwrap();
    DaemonRegistry::register(&d, &mk("kept-2", std::process::id())).unwrap();
    assert!(discover_kept_hosts(&d).is_empty(), "nothing reachable behind either record");
    assert!(!DaemonRegistry::entry_path_in(&d, "kept-1").unwrap().exists(), "dead entry is pruned");
    let mut wm = ui();
    assert_eq!(reattach_to_kept_host(&mut wm, &d), Ok(None));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn several_kept_hosts_attach_the_newest_and_name_the_others() {
    let d = dir("many");
    let mut a = spawn_host(&d, "kept-201");
    wait_for("a", || ctl(&d, "kept-201", "workspace.status", "{}").is_some());
    std::thread::sleep(Duration::from_millis(1100)); // distinct started_at_ms
    let mut b = spawn_host(&d, "kept-202");
    wait_for("b", || ctl(&d, "kept-202", "workspace.status", "{}").is_some());
    wait_for("both registered", || discover_kept_hosts(&d).len() == 2);
    assert_eq!(discover_kept_hosts(&d)[0].name, "kept-202", "newest first");
    let mut wm = ui();
    let r = reattach_to_kept_host(&mut wm, &d).unwrap().unwrap();
    assert_eq!((r.host.as_str(), r.others.as_slice()), ("kept-202", ["kept-201".to_string()].as_slice()));
    assert!(r.message().contains("kept-201"), "{}", r.message());
    assert!(alive(a.id()), "the other keeper is left alone");
    let _ = b.wait();
    wm.keep_sessions_on_exit(false);
    drop(wm);
    let _ = run(&d, &["daemon", "stop", "kept-201", "--force"]);
    let _ = (a.kill(), a.wait());
    let _ = std::fs::remove_dir_all(&d);
}
