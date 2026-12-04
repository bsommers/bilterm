//! Live host upgrade from the thin client (thin-client plan PR 12) with the REAL binary on a
//! pseudo-terminal: a client attached to an older host offers `daemon restart --live`; only an
//! explicit `y` (or `--upgrade-host`) hands every session over to a host running this binary,
//! shells keep their PIDs, the client reconnects, and the new host is supervised. A hand-over
//! whose commit fails rolls back: the old host keeps serving every pane.
//!
//! The "older host" is this binary advertising an older version (`BILTERM_FAKE_HOST_VERSION`, a
//! debug-build-only seam): building a real previous release takes a second full compile, so that
//! check is opt-in: `scripts/handover-n1.sh [TAG]` builds the tag and runs
//! `a_real_previous_release_host_hands_over_to_this_build` with `BILTERM_N1_EXE` set.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");
const ROWS: u16 = 30;
const COLS: u16 = 110;
const FAKE: (&str, &str) = ("BILTERM_FAKE_HOST_VERSION", "0.0.1");
const FAULT: (&str, &str) = ("BILTERM_FAULT_TAKEOVER_COMMIT", "1");

struct Rig {
    rt: PathBuf,
    home: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-up-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        let (rt, home) = (root.join("rt"), root.join("home"));
        for d in [&root, &rt, &home] {
            bilterm::secure_fs::create_private_dir_all(d).unwrap();
        }
        Self { rt, home }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }

    fn host_pid(&self) -> Option<u32> {
        let raw = std::fs::read_to_string(self.rt.join("daemons/daemon-main.lock")).ok()?;
        bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).ok().map(|r| r.pid).filter(|p| alive(*p))
    }

    fn shells(&self) -> Vec<u32> {
        let Ok(o) = self.cmd(&["ctl", "--daemon-name", "main", "daemon.host_state", "{}"]).output() else { return vec![] };
        let Some(v) = JsonValue::parse(String::from_utf8_lossy(&o.stdout).trim()) else { return vec![] };
        let r = v.get("result").cloned().unwrap_or(v);
        let Some(JsonValue::Array(panes)) = r.get("state").and_then(|s| s.get("panes")).cloned() else { return vec![] };
        let mut p: Vec<u32> = panes.iter().filter_map(|p| p.get("child_pid")?.as_i64().map(|n| n as u32)).collect();
        p.sort_unstable();
        p
    }

    fn supervisor(&self) -> Option<bilterm::daemon::supervise::SupervisorRecord> {
        bilterm::daemon::supervise::read_supervisor_record(&self.rt, "main")
    }

    fn thin(&self, extra: &[&str], env: &[(&str, &str)]) -> Thin {
        Thin::spawn(self, EXE, extra, env)
    }

    /// Processes (other than this test) whose environment names this runtime dir.
    fn tagged_pids(&self) -> Vec<u32> {
        let needle = format!("BILTERM_RUNTIME_DIR={}", self.rt.display()).into_bytes();
        let me = std::process::id();
        let mut out = Vec::new();
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if pid == me {
                continue;
            }
            let Ok(env) = std::fs::read(e.path().join("environ")) else { continue };
            if env.split(|b| *b == 0).any(|kv| kv == needle.as_slice()) {
                out.push(pid);
            }
        }
        out
    }

    /// Live processes started with `--takeover` for this rig (a takeover supervisor or host; none
    /// may outlive a rollback).
    fn takeover_pids(&self) -> Vec<u32> {
        self.tagged_pids().into_iter().filter(|p| alive(*p) && has_arg(*p, "--takeover")).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.cmd(&["daemon", "stop", "main", "--force"]).output();
        for _ in 0..3 {
            for p in self.tagged_pids() {
                unsafe { libc::kill(p as i32, libc::SIGKILL) };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(self.rt.parent().unwrap());
    }
}

fn has_arg(pid: u32, arg: &str) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|b| *b == 0).any(|a| a == arg.as_bytes()))
}

fn alive(pid: u32) -> bool {
    if unsafe { libc::kill(pid as i32, 0) } != 0 {
        return false;
    }
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| !s.contains(") Z "))
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A thin client on a pty; its screen is tracked by a vt100 parser.
struct Thin {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
    parser: Arc<Mutex<vt100_ctt::Parser>>,
}

impl Thin {
    fn spawn(rig: &Rig, exe: &str, extra: &[&str], env: &[(&str, &str)]) -> Self {
        let pair = native_pty_system().openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(exe);
        cmd.arg("--thin");
        for a in extra {
            cmd.arg(a);
        }
        cmd.env("BILTERM_RUNTIME_DIR", &rig.rt);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            cmd.env(k, &rig.home);
        }
        cmd.env("SHELL", "/bin/sh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("BILTERM_GUI", "0");
        cmd.env_remove("BILTERM_DAEMON");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let parser = Arc::new(Mutex::new(vt100_ctt::Parser::new(ROWS, COLS, 0)));
        let mut reader = pair.master.try_clone_reader().unwrap();
        let p = parser.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                p.lock().unwrap().process(&buf[..n]);
            }
        });
        let writer = pair.master.take_writer().unwrap();
        Self { child, writer, _master: pair.master, parser }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    fn screen(&self) -> String {
        self.parser.lock().unwrap().screen().contents()
    }

    /// Screen text with whitespace collapsed, so a wrapped notice reads as one sentence.
    fn flat(&self) -> String {
        self.screen().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn wait_text(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(60);
        while !self.flat().contains(what) {
            assert!(Instant::now() < end, "timeout waiting for {what:?}; screen:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_none()
    }

    fn pid(&self) -> u32 {
        self.child.process_id().unwrap()
    }

    fn hang_up(&mut self) {
        unsafe { libc::kill(self.pid() as i32, libc::SIGHUP) };
        let end = Instant::now() + Duration::from_secs(20);
        while self.running() {
            assert!(Instant::now() < end, "client did not exit");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Thin {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// Has the shell compute `M<value>` (the literal never appears in what was typed) and waits for it.
fn type_marker(t: &mut Thin, value: u32) {
    let mark = format!("M{value}");
    let (a, b) = (format!("M{}", value / 100), format!("{:02}", value % 100));
    t.send(format!("A={a}; B={b}; printf '\\n\\n\\n%s\\n' $A$B\r").as_bytes());
    t.wait_text(&mark);
}

/// An attached client on an old host with a working shell: (client, host pid, shell pids).
fn old_host(rig: &Rig, env: &[(&str, &str)]) -> (Thin, u32, Vec<u32>) {
    let t = rig.thin(&[], env);
    t.wait_text("[y then Enter] upgrade");
    wait_for("the host's shell", || !rig.shells().is_empty());
    let host = rig.host_pid().expect("a host is running");
    (t, host, rig.shells())
}

/// After a hand-over: a different host process serves the same shells, supervised.
fn assert_upgraded(rig: &Rig, old: u32, shells: &[u32], old_supervisor: u32) -> u32 {
    wait_for("a new host process", || rig.host_pid().is_some_and(|p| p != old));
    wait_for("the old host to leave", || !alive(old));
    let new = rig.host_pid().unwrap();
    assert_eq!(rig.shells(), shells, "every shell kept its PID");
    assert!(shells.iter().all(|p| alive(*p)), "no shell was signalled");
    wait_for("the new supervisor's record", || rig.supervisor().is_some_and(|r| r.daemon_pid == Some(new)));
    let sup = rig.supervisor().unwrap();
    assert_ne!(sup.supervisor_pid, old_supervisor, "a fresh supervisor owns the new host");
    assert!(alive(sup.supervisor_pid), "the new host is supervised");
    assert_eq!(sup.state.as_str(), "running");
    new
}

#[test]
fn accepting_the_prompt_upgrades_the_host_live_and_the_client_reconnects() {
    let rig = Rig::new("yes");
    let (mut t, old, shells) = old_host(&rig, &[FAKE]);
    let old_sup = rig.supervisor().expect("ensure_host supervises the host").supervisor_pid;
    assert!(t.flat().contains("host is older") && t.flat().contains("host v0.0.1"), "{}", t.screen());

    // `y` alone does nothing yet; Enter confirms.
    t.send(b"y");
    t.wait_text("press Enter to upgrade");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.host_pid(), Some(old), "y alone does not upgrade");
    t.send(b"\r");
    t.wait_text("upgraded live to v");
    let new = assert_upgraded(&rig, old, &shells, old_sup);
    assert!(t.running(), "the client reconnected instead of exiting");
    type_marker(&mut t, 12345);

    // The new host is this build: another client attaches with no skew notice.
    let mut t2 = rig.thin(&[], &[]);
    t2.wait_text("M12345");
    std::thread::sleep(Duration::from_secs(2));
    assert!(!t2.flat().contains("host is "), "no skew notice from the upgraded host: {}", t2.screen());
    t2.hang_up();

    // Supervised after the upgrade: a crash is restarted (fresh shells, journal restore).
    unsafe { libc::kill(new as i32, libc::SIGKILL) };
    wait_for("the supervisor to restart the crashed host", || rig.host_pid().is_some_and(|p| p != new));
    assert!(!has_arg(rig.host_pid().unwrap(), "--takeover"), "a crash restart is an ordinary start, not --takeover");
}

#[test]
fn a_failed_commit_rolls_back_and_the_old_host_keeps_every_pane() {
    let rig = Rig::new("rollback");
    let (mut t, old, shells) = old_host(&rig, &[FAKE, FAULT]);
    let sup = rig.supervisor().unwrap();
    t.send(b"y");
    t.wait_text("press Enter to upgrade");
    t.send(b"\r");
    t.wait_text("upgrade failed and was rolled back");
    assert!(t.flat().contains("fault injected"), "the reason is shown: {}", t.screen());
    assert_eq!(rig.host_pid(), Some(old), "the old host keeps serving");
    assert_eq!(rig.shells(), shells, "every pane is still there with the same shell");
    wait_for("the new host and its supervisor to be gone", || rig.takeover_pids().is_empty());
    let now = rig.supervisor().unwrap();
    assert_eq!((now.supervisor_pid, now.daemon_pid), (sup.supervisor_pid, Some(old)), "the old supervisor's record is untouched");
    assert!(t.running());
    type_marker(&mut t, 24680);
}

#[test]
fn declining_the_prompt_leaves_the_host_alone() {
    let rig = Rig::new("no");
    let (mut t, old, shells) = old_host(&rig, &[FAKE]);
    // Typing blind: `y` then something other than Enter declines, and both keys reach the shell.
    t.send(b"y");
    t.wait_text("press Enter to upgrade");
    t.send(b"a");
    t.wait_text("host left as it is");
    t.send(b"\x15"); // Ctrl-U: clear the "ya" on the prompt line
    type_marker(&mut t, 13579);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(rig.host_pid(), Some(old));
    assert_eq!(rig.shells(), shells);
    assert!(rig.takeover_pids().is_empty(), "nothing was started");
}

#[test]
fn upgrade_host_flag_upgrades_an_older_host_without_asking() {
    let rig = Rig::new("flag");
    let (mut t1, old, shells) = old_host(&rig, &[FAKE]);
    t1.send(b"\x1b"); // Esc: keep the host for now
    t1.wait_text("host left as it is");
    type_marker(&mut t1, 11111);
    let old_sup = rig.supervisor().unwrap().supervisor_pid;
    t1.hang_up();
    assert_eq!(rig.host_pid(), Some(old), "detaching changed nothing");

    let mut t2 = rig.thin(&["--upgrade-host"], &[FAKE]);
    t2.wait_text("upgraded live to v");
    assert!(!t2.flat().contains("[y then Enter]"), "no question asked");
    assert_upgraded(&rig, old, &shells, old_sup);
    t2.wait_text("M11111");
    type_marker(&mut t2, 22222);
}

#[test]
fn upgrade_host_flag_refuses_a_remote_host() {
    let o = Command::new(EXE).args(["--upgrade-host", "--remote", "nowhere.invalid"]).env("BILTERM_RUNTIME_DIR", "/nonexistent-bt").output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("local host only"), "{o:?}");
}

/// N-1 -> N with a real previous release (opt-in, see the module docs): the old binary's own thin
/// client starts the old host, then this build attaches with `--upgrade-host`.
#[test]
fn a_real_previous_release_host_hands_over_to_this_build() {
    let Some(n1) = std::env::var_os("BILTERM_N1_EXE").map(PathBuf::from).filter(|p| Path::new(p).is_file()) else {
        common::skip("set BILTERM_N1_EXE to a previous release binary (scripts/handover-n1.sh)");
        return;
    };
    let rig = Rig::new("n1");
    let mut t1 = Thin::spawn(&rig, n1.to_str().unwrap(), &[], &[]);
    wait_for("the old host's shell", || !rig.shells().is_empty());
    type_marker(&mut t1, 31313);
    let (old, shells) = (rig.host_pid().unwrap(), rig.shells());
    let old_sup = rig.supervisor().unwrap().supervisor_pid;
    t1.hang_up();

    let mut t2 = rig.thin(&["--upgrade-host"], &[]);
    t2.wait_text("upgraded live to v");
    assert_upgraded(&rig, old, &shells, old_sup);
    t2.wait_text("M31313");
    type_marker(&mut t2, 42424);
}
