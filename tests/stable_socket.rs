//! A shell keeps the `BILTERM_SOCKET` it was spawned with. Across quit and reattach the shells
//! stay, so that path must keep reaching the live UI (`api::stable_socket`), and so must the
//! `instances/<pid>.sock` a pre-upgrade UI exported. In-process "UIs" (one per generation) +
//! the real `bilterm ctl` binary run with the shell's original environment variable.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bilterm::api::instance_registry::instance_socket_path;
use bilterm::api::live::GuiLive;
use bilterm::api::stable_socket;
use bilterm::wm::WindowManager;

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

/// `bilterm ctl workspace.status` as a shell would run it, while the UI pumps its requests.
fn ctl_as_shell(live: &mut GuiLive, wm: &mut WindowManager, sock: &Path) -> String {
    let mut child = Command::new(EXE)
        .args(["ctl", "workspace.status", "{}"])
        .env("BILTERM_SOCKET", sock)
        .env_remove("BILTERM_DAEMON")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "ctl never finished");
        live.pump(wm);
        std::thread::sleep(Duration::from_millis(10));
    }
    let o = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

/// `bilterm ctl` with no UI behind the path (nothing to pump).
fn ctl_dead(sock: &Path) -> String {
    let o = Command::new(EXE).args(["ctl", "workspace.status", "{}"]).env("BILTERM_SOCKET", sock).output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

#[test]
fn shell_env_socket_keeps_reaching_the_live_ui_across_quit_and_reattach() {
    let root = common::short_tempdir();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    // SAFETY: single test in this binary; set before any runtime/thread reads them.
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", root.path());
        std::env::set_var("BILTERM_RUNTIME_DIR", root.path());
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let _enter = rt.enter();
    let runtime = bilterm::secure_fs::private_runtime_dir().unwrap();
    let pid = std::process::id();
    let own_instance = instance_socket_path(&runtime, pid);
    let keeper = "kept-4242424"; // the previous UI's pid is part of the keeper name
    let legacy = instance_socket_path(&runtime, 4_242_424); // what a pre-upgrade UI exported

    // Generation 1: shells get the stable path, not the per-process socket.
    stable_socket::reset_for_tests();
    bilterm::api::live::LiveRpc::announce();
    let shell_env = bilterm::pty::live_socket().expect("announced");
    assert_ne!(shell_env, own_instance);
    assert!(shell_env.starts_with(runtime.join("stable")), "{shell_env:?}");
    let mut wm = WindowManager::new_headless(24, 80);
    let mut live = GuiLive::start(wm.traffic_meter()).expect("bind");
    assert_eq!(std::fs::read_link(&shell_env).unwrap(), own_instance);
    assert!(ctl_as_shell(&mut live, &mut wm, &shell_env).contains("pane_count"));

    // Quit: the lineage is recorded for the keeper, then the UI goes away. The shells survive
    // with the old env, which now points nowhere.
    stable_socket::record_for_keeper(&runtime, keeper).unwrap();
    let alias_file = runtime.join("stable").join(format!("{keeper}.aliases"));
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&alias_file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(runtime.join("stable")).unwrap().permissions().mode() & 0o777, 0o700);
    }
    drop(live);
    assert!(std::fs::symlink_metadata(&shell_env).is_err(), "link removed with the UI");
    assert!(ctl_dead(&shell_env).contains("stale") || ctl_dead(&shell_env).contains("no longer exists"));

    // Generation 2 (a fresh process model): reattaches, then binds. Old env must work again.
    stable_socket::reset_for_tests();
    bilterm::api::live::LiveRpc::announce();
    let fresh = bilterm::pty::live_socket().unwrap();
    assert_ne!(fresh, shell_env, "a fresh lineage starts with its own path");
    let adopted = stable_socket::adopt_aliases(&runtime, keeper);
    assert!(adopted.contains(&shell_env) && adopted.contains(&legacy), "{adopted:?}");
    assert!(!alias_file.exists(), "consumed");
    assert_eq!(bilterm::pty::live_socket().unwrap(), shell_env, "new shells keep the inherited path");
    assert!(std::fs::symlink_metadata(&fresh).is_err(), "the discarded primary leaves no link");
    let mut wm = WindowManager::new_headless(24, 80);
    let mut live = GuiLive::start(wm.traffic_meter()).expect("bind");
    assert_eq!(live.socket_path(), own_instance);
    assert!(ctl_as_shell(&mut live, &mut wm, &shell_env).contains("pane_count"), "stable path reaches the new UI");
    assert!(ctl_as_shell(&mut live, &mut wm, &legacy).contains("pane_count"), "pre-upgrade instances/<pid>.sock too");
    // list_live_instances never lists or prunes the alias.
    assert!(bilterm::api::instance_registry::list_live_instances(&runtime).iter().all(|i| i.pid == pid));
    assert!(std::fs::symlink_metadata(&legacy).is_ok());

    // Generation 3 adopts first, binds later: same path again, one primary for the whole chain.
    stable_socket::record_for_keeper(&runtime, "kept-4242425").unwrap();
    drop(live);
    assert!(std::fs::symlink_metadata(&legacy).is_err() && std::fs::symlink_metadata(&shell_env).is_err());
    stable_socket::reset_for_tests();
    bilterm::api::live::LiveRpc::announce();
    stable_socket::adopt_aliases(&runtime, "kept-4242425");
    assert_eq!(bilterm::pty::live_socket().unwrap(), shell_env);
    let mut wm = WindowManager::new_headless(24, 80);
    let mut live = GuiLive::start(wm.traffic_meter()).expect("bind");
    assert!(ctl_as_shell(&mut live, &mut wm, &shell_env).contains("pane_count"));
    assert!(ctl_as_shell(&mut live, &mut wm, &legacy).contains("pane_count"));

    // A forged alias file cannot make us write links outside the runtime dirs.
    let outside: PathBuf = root.path().join("outside.sock");
    std::fs::write(runtime.join("stable").join("kept-77.aliases"), format!("{}\n../x.sock\n", outside.display())).unwrap();
    let got = stable_socket::adopt_aliases(&runtime, "kept-77");
    assert!(!got.contains(&outside), "{got:?}");
    assert!(std::fs::symlink_metadata(&outside).is_err());
    drop(live);
}
