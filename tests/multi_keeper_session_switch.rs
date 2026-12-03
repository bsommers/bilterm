//! Issue #93 multi-keeper recheck: several adopted `kept-*` hosts, then every kind of session
//! switch (live, saved-only, new, restore by name, in-place reload, undo): no adopted program ends.
//! In-process UI workspace + REAL host daemons.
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

/// A kept host with one session whose shell prints and records `PID=`; returns (host, shell pid).
fn kept_host_one_session(dir: &Path, name: &str) -> (Child, u32) {
    let host = spawn_host(dir, name);
    wait_for("host", || ctl(dir, name, "workspace.status", "{}").is_some());
    assert!(ctl(dir, name, "pane.exec", r#"{"command":"echo PID=$$.; cat"}"#).is_some());
    wait_for("shell", || shell_pid(&screen(dir, name)).is_some());
    let pid = shell_pid(&screen(dir, name)).unwrap();
    (host, pid)
}

fn ui() -> WindowManager {
    WindowManager::spawn_default(24, 80).expect("ui workspace")
}

#[test]
fn several_adopted_keepers_survive_every_kind_of_session_switch() {
    let d = dir("mk93");
    let sess_dir = d.join("sessions");
    let (mut a, pid_a) = kept_host_one_session(&d, "kept-301");
    std::thread::sleep(Duration::from_millis(1100)); // distinct started_at_ms
    let (mut b, pid_b) = kept_host_one_session(&d, "kept-302");
    std::thread::sleep(Duration::from_millis(1100));
    let (mut c, pid_c) = kept_host_one_session(&d, "kept-303");
    wait_for("all registered", || discover_kept_hosts(&d).len() == 3);

    let mut wm = ui();
    wm.config_mut().session_dir = Some(sess_dir.to_string_lossy().into_owned());
    let r = reattach_to_kept_host(&mut wm, &d).unwrap().unwrap();
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    for h in [&mut a, &mut b, &mut c] {
        let _ = h.wait();
    }
    let pids = [pid_a, pid_b, pid_c];
    let all_alive = |what: &str| {
        std::thread::sleep(Duration::from_millis(200)); // the PTY reaper is asynchronous
        for p in pids {
            assert!(alive(p), "{what}: pid {p} ended");
        }
    };
    all_alive("adopted");
    // A saved-only target (exists only on disk), switched to and restored by name.
    wm.save_session("saved-only").unwrap();
    for target in ["default-2", "default-3", "saved-only", "brand-new", "default"] {
        wm.switch_or_create_session(target).expect(target);
        all_alive(target);
    }
    use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
    for line in [":session restore saved-only", ":session restore default-3", ":session restore", ":profile switch default-2"] {
        execute_wm_colon_command(&mut wm, parse_colon_command(line).unwrap().unwrap());
        all_alive(line);
    }
    wm.capture_topology_undo("t", Vec::new());
    wm.undo_topology().expect("undo");
    all_alive("undo");
    for (name, pid) in [("default", pid_c), ("default-2", pid_b), ("default-3", pid_a)] {
        wm.switch_or_create_session(name).expect(name);
        assert_eq!(wm.active_pane().child_pid(), Some(pid), "{name}: same shell reachable");
    }
    wm.keep_sessions_on_exit(false);
    drop(wm);
    for p in pids {
        unsafe { libc::kill(p as i32, libc::SIGKILL) };
    }
    let _ = std::fs::remove_dir_all(&d);
}
