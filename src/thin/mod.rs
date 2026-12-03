//! Thin TUI client (`bilterm --thin`, config `ui_mode = "thin"`; `docs/plans/thin-client-ui.md`
//! PR 5): this process owns no terminals. It finds or starts the per-user supervised host `main`,
//! attaches to its composed `@screen`, paints the frames it receives and forwards input events.
//! Killing it (crash, SIGKILL, OOM, closed terminal) changes nothing on the host: relaunching
//! shows the same workspace with the same child PIDs.
//!
//! * [`ensure`]    start/find the host, race-safe
//! * [`translate`] crossterm events -> wire events, paced queue, paste chunking
//! * [`screen`]    client model of the composed frame and host notices
//! * [`blit`]      painting, title, bell and OSC 52 side effects
//! * [`session`]   the event loop and reconnect
//! * [`skew`]     host/client version-skew and host-restart notices (never acts on the host)
//! * [`surfaces`]  pixel sideband: host `Surfaces` painted as kitty graphics (opt-in), cells otherwise
//! * [`imgup`]     client-side image paste: local clipboard image uploaded to the host
//! * [`term`]      `ClientInfo`, allowlisted env, `oom_score_adj`
//! * [`transport`] `--remote [USER@]HOST` / `--socket PATH` parsing and the remote command template
//! * [`connect`]   opens links over the local socket, a named socket, or a spawned `ssh` relay
//!
//! `:quit` / Ctrl-quit detach only (the client exits, the host and every terminal keep running,
//! nothing is signalled); `:quit --end` ends the host. The in-process UI stays the default.

pub mod blit;
pub mod imgup;
pub mod screen;
pub mod skew;
pub mod surfaces;
pub mod term;
pub mod translate;
pub mod transport;

#[cfg(unix)]
pub mod connect;
#[cfg(unix)]
pub mod ensure;
#[cfg(unix)]
pub mod session;

use std::path::PathBuf;

/// Which UI a launch wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiChoice {
    InProcess,
    Thin,
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn config_arg(args: &[String]) -> Option<PathBuf> {
    let i = args.iter().position(|a| a == "-c" || a == "--config")?;
    args.get(i + 1).map(PathBuf::from)
}

/// Pure choice rule: `--remote`/`--socket` always mean the thin client (they mean nothing else),
/// then `--in-process` wins, then `--thin`, then `ui_mode = "thin"` (which only
/// applies to a bare launch: with session subcommands/flags the in-process UI keeps its meaning).
pub fn choose(args: &[String], ui_mode: &str) -> UiChoice {
    if transport::has_transport_flag(args) {
        return UiChoice::Thin;
    }
    if has(args, "--in-process") {
        return UiChoice::InProcess;
    }
    if has(args, "--thin") {
        return UiChoice::Thin;
    }
    let bare = args.iter().enumerate().all(|(i, a)| a == "-c" || a == "--config" || (i > 0 && matches!(args[i - 1].as_str(), "-c" | "--config")));
    if bare && ui_mode.trim().eq_ignore_ascii_case("thin") {
        UiChoice::Thin
    } else {
        UiChoice::InProcess
    }
}

/// The user's config (`-c FILE` or the default path); `None` when absent or unreadable.
fn load_config(args: &[String]) -> Option<crate::config::BiltermConfig> {
    let path = config_arg(args).or_else(crate::config::BiltermConfig::default_path)?;
    crate::config::BiltermConfig::load(&path).ok().flatten()
}

/// Whether this launch should be the thin client.
pub fn selected(args: &[String]) -> bool {
    if transport::has_transport_flag(args) {
        return true;
    }
    if has(args, "--in-process") {
        return false;
    }
    let mode = if has(args, "--thin") { String::new() } else { load_config(args).map(|c| c.ui_mode).unwrap_or_default() };
    choose(args, &mode) == UiChoice::Thin
}

#[cfg(not(unix))]
pub async fn run(_args: &[String]) -> i32 {
    eprintln!("bilterm: the thin client is Unix-only for now (it needs the attach socket; named pipes are a later PR)");
    crate::attach::client::EXIT_IO
}

/// Entry point: returns the process exit code. Never starts an in-process UI: if the host cannot
/// be reached or is too old, it says so and exits non-zero rather than spawning competing shells.
#[cfg(unix)]
pub async fn run(args: &[String]) -> i32 {
    use std::io::IsTerminal;

    use crate::attach::client::link::ComposeOpts;
    use crate::attach::client::{EXIT_IO, EXIT_USAGE};

    let transport = match transport::parse(args) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("bilterm: {e}");
            return EXIT_USAGE;
        }
    };
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("bilterm: --thin needs an interactive terminal");
        return EXIT_IO;
    }
    let opts = ComposeOpts { client_name: "bilterm-thin".into(), info: term::client_info(), env: term::current_env(), extra_caps: term::sideband_caps() };
    let (cols, rows) = crossterm::terminal::size().map_or((80, 24), |(c, r)| (c.max(1), r.max(1)));
    let kitty = load_config(args).map_or(crate::config::keys::KittyProtocol::Auto, |c| c.keys.kitty_protocol);
    let enter_tui = || crate::error::TerminalRestoreGuard::enter_host_tui_with(kitty).map_err(|e| eprintln!("bilterm: cannot enter raw mode: {e}"));
    // Raw mode, alternate screen, mouse, bracketed paste (+ kitty keys); restored on drop and by the panic hook.
    let (connector, link, guard) = match connect::Connector::for_transport(&transport) {
        // `--socket` / `--remote`: connect BEFORE raw mode, so `ssh` can ask for a passphrase or a
        // host-key confirmation on the terminal as usual. Nothing local is started or checked.
        Some(c) => {
            let link = connect_other(&c, cols, rows, &opts).await;
            term::raise_oom_score_adj();
            // A failed connect prints its error on the normal screen: no alternate-screen flash.
            let guard = match &link {
                Ok(_) => match enter_tui() {
                    Ok(g) => Some(g),
                    Err(()) => return EXIT_IO,
                },
                Err(_) => None,
            };
            (c, link, guard)
        }
        None => {
            let Some((c, link, guard)) = connect_local(cols, rows, &opts, enter_tui).await else { return EXIT_IO };
            (c, link, Some(guard))
        }
    };
    let outcome = match link {
        Ok(link) => {
            let image_limits = load_config(args).map_or_else(Default::default, |c| c.clipboard.images.settings().limits);
            let target = session::Target { connector, opts, image_limits };
            session::run(&target, link).await
        }
        Err(e) => first_failure(&connector, e).await,
    };
    drop(guard);
    if !outcome.message.is_empty() {
        eprintln!("bilterm: {}", outcome.message);
    }
    outcome.code
}

/// The outcome for a first connect that failed.
#[cfg(unix)]
async fn first_failure(connector: &connect::Connector, e: crate::attach::client::link::LinkError) -> session::Outcome {
    use crate::attach::client::link::LinkError;
    use crate::attach::client::{EXIT_IO, EXIT_REFUSED};
    match e {
        e @ (LinkError::HostTooOld { .. } | LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_)) => {
            session::Outcome { code: EXIT_REFUSED, message: connector.explain(&e.to_string()).await }
        }
        e if connector.is_remote() => session::Outcome { code: EXIT_IO, message: format!("cannot attach to {}: {}", connector.label(), connector.explain(&e.to_string()).await) },
        e => session::Outcome { code: EXIT_IO, message: format!("cannot attach to the host: {e}") },
    }
}

/// Today's local path: find or start host `main`, enter raw mode, then attach (once more against a
/// fresh host when the one we found was ending). `None` after an error was already printed.
#[cfg(unix)]
async fn connect_local<G>(
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
    enter_tui: impl FnOnce() -> Result<G, ()>,
) -> Option<(connect::Connector, Result<connect::ThinLink, crate::attach::client::link::LinkError>, G)> {
    use crate::attach::client::link::LinkError;
    let runtime_dir = match crate::daemon::supervisor::resolve_runtime_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("bilterm: runtime directory error: {e}");
            return None;
        }
    };
    let dir = runtime_dir.clone();
    let sock = match tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            eprintln!("bilterm: cannot start or reach the host '{}': {e}", ensure::HOST_NAME);
            return None;
        }
        Err(e) => {
            eprintln!("bilterm: host start task failed: {e}");
            return None;
        }
    };
    term::raise_oom_score_adj();
    let guard = enter_tui().ok()?;
    let mut connector = connect::Connector::local(runtime_dir.clone(), ensure::HOST_NAME.to_string(), sock);
    let mut link = connect_with_retry(&connector, cols, rows, opts).await;
    // The host we found can be ending at this very moment (`daemon stop main` raced our launch):
    // when it is gone, find or start a fresh one once instead of failing.
    if matches!(link, Err(LinkError::Io(_) | LinkError::Eof)) && !ensure::host_may_return(&runtime_dir, ensure::HOST_NAME) {
        let dir = runtime_dir.clone();
        if let Ok(Ok(fresh)) = tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
            connector = connect::Connector::local(runtime_dir, ensure::HOST_NAME.to_string(), fresh);
            link = connect_with_retry(&connector, cols, rows, opts).await;
        }
    }
    Some((connector, link, guard))
}

/// `--socket`: retried briefly like the local socket; `--remote`: one spawn (a failing `ssh` says why).
#[cfg(unix)]
async fn connect_other(
    c: &connect::Connector,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<connect::ThinLink, crate::attach::client::link::LinkError> {
    if c.is_remote() {
        c.connect(cols, rows, opts, true).await
    } else {
        connect_with_retry(c, cols, rows, opts).await
    }
}

/// The listener may not be accepting for a moment after the socket file appears.
#[cfg(unix)]
async fn connect_with_retry(
    c: &connect::Connector,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<connect::ThinLink, crate::attach::client::link::LinkError> {
    use crate::attach::client::link::LinkError;
    let start = std::time::Instant::now();
    loop {
        match c.connect(cols, rows, opts, true).await {
            Err(LinkError::Io(_) | LinkError::Eof) if start.elapsed() < std::time::Duration::from_secs(5) => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_beat_config_and_in_process_is_the_default() {
        assert_eq!(choose(&v(&[]), "in-process"), UiChoice::InProcess);
        assert_eq!(choose(&v(&[]), ""), UiChoice::InProcess);
        assert_eq!(choose(&v(&["--thin"]), "in-process"), UiChoice::Thin);
        assert_eq!(choose(&v(&[]), "thin"), UiChoice::Thin);
        assert_eq!(choose(&v(&[]), " Thin "), UiChoice::Thin);
        assert_eq!(choose(&v(&["--in-process"]), "thin"), UiChoice::InProcess);
        assert_eq!(choose(&v(&["--thin", "--in-process"]), "thin"), UiChoice::InProcess);
        assert_eq!(choose(&v(&[]), "bogus"), UiChoice::InProcess);
    }

    #[test]
    fn config_thin_only_applies_to_a_bare_launch() {
        assert_eq!(choose(&v(&["-c", "x.toml"]), "thin"), UiChoice::Thin);
        assert_eq!(choose(&v(&["new", "s"]), "thin"), UiChoice::InProcess);
        assert_eq!(choose(&v(&["-n"]), "thin"), UiChoice::InProcess);
        assert_eq!(choose(&v(&["--fresh"]), "thin"), UiChoice::InProcess);
        assert_eq!(choose(&v(&["--thin", "new"]), ""), UiChoice::Thin, "an explicit flag always wins");
    }

    #[test]
    fn remote_and_socket_select_the_thin_client_without_thin() {
        for a in [&["--remote", "h"][..], &["--socket", "/s"], &["--remote=h"], &["--in-process", "--socket", "/s"]] {
            assert_eq!(choose(&v(a), "in-process"), UiChoice::Thin, "{a:?}");
            assert!(selected(&v(a)), "{a:?}");
        }
        assert!(!selected(&v(&["--in-process"])));
    }

    #[test]
    fn ui_mode_defaults_to_in_process_and_parses_from_toml() {
        assert_eq!(crate::config::BiltermConfig::default().ui_mode, "in-process");
        let c = crate::config::BiltermConfig::from_toml_str("ui_mode = \"thin\"\n").unwrap();
        assert_eq!(c.ui_mode, "thin");
    }
}
