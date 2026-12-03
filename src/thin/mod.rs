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

/// Pure choice rule: `--in-process` wins, then `--thin`, then `ui_mode = "thin"` (which only
/// applies to a bare launch: with session subcommands/flags the in-process UI keeps its meaning).
pub fn choose(args: &[String], ui_mode: &str) -> UiChoice {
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

    use crate::attach::client::link::{ComposeOpts, LinkError};
    use crate::attach::client::{EXIT_IO, EXIT_REFUSED};

    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("bilterm: --thin needs an interactive terminal");
        return EXIT_IO;
    }
    let runtime_dir = match crate::daemon::supervisor::resolve_runtime_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("bilterm: runtime directory error: {e}");
            return EXIT_IO;
        }
    };
    let dir = runtime_dir.clone();
    let mut sock = match tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            eprintln!("bilterm: cannot start or reach the host '{}': {e}", ensure::HOST_NAME);
            return EXIT_IO;
        }
        Err(e) => {
            eprintln!("bilterm: host start task failed: {e}");
            return EXIT_IO;
        }
    };
    term::raise_oom_score_adj();
    let kitty = load_config(args).map_or(crate::config::keys::KittyProtocol::Auto, |c| c.keys.kitty_protocol);
    // Raw mode, alternate screen, mouse, bracketed paste (+ kitty keys); restored on drop and by the panic hook.
    let guard = match crate::error::TerminalRestoreGuard::enter_host_tui_with(kitty) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("bilterm: cannot enter raw mode: {e}");
            return EXIT_IO;
        }
    };
    let opts = ComposeOpts { client_name: "bilterm-thin".into(), info: term::client_info(), env: term::current_env(), extra_caps: term::sideband_caps() };
    let (cols, rows) = crossterm::terminal::size().map_or((80, 24), |(c, r)| (c.max(1), r.max(1)));
    let mut link = connect_with_retry(&sock, cols, rows, &opts).await;
    // The host we found can be ending at this very moment (`daemon stop main` raced our launch):
    // when it is gone, find or start a fresh one once instead of failing.
    if matches!(link, Err(LinkError::Io(_) | LinkError::Eof)) && !ensure::host_may_return(&runtime_dir, ensure::HOST_NAME) {
        let dir = runtime_dir.clone();
        if let Ok(Ok(fresh)) = tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
            sock = fresh;
            link = connect_with_retry(&sock, cols, rows, &opts).await;
        }
    }
    let outcome = match link {
        Ok(link) => {
            let image_limits = load_config(args).map_or_else(Default::default, |c| c.clipboard.images.settings().limits);
            let target = session::Target { runtime_dir, name: ensure::HOST_NAME.to_string(), sock, opts, image_limits };
            session::run(&target, link).await
        }
        Err(e @ (LinkError::HostTooOld { .. } | LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_))) => {
            session::Outcome { code: EXIT_REFUSED, message: e.to_string() }
        }
        Err(e) => session::Outcome { code: EXIT_IO, message: format!("cannot attach to the host: {e}") },
    };
    drop(guard);
    if !outcome.message.is_empty() {
        eprintln!("bilterm: {}", outcome.message);
    }
    outcome.code
}

/// The listener may not be accepting for a moment after the socket file appears.
#[cfg(unix)]
async fn connect_with_retry(
    sock: &std::path::Path,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<crate::attach::client::link::Link<tokio::net::UnixStream>, crate::attach::client::link::LinkError> {
    use crate::attach::client::link::{connect_unix_with, LinkError};
    use crate::attach::msg::Role;
    let start = std::time::Instant::now();
    loop {
        match connect_unix_with(sock, Role::Rw, cols, rows, Some(opts)).await {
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
    fn ui_mode_defaults_to_in_process_and_parses_from_toml() {
        assert_eq!(crate::config::BiltermConfig::default().ui_mode, "in-process");
        let c = crate::config::BiltermConfig::from_toml_str("ui_mode = \"thin\"\n").unwrap();
        assert_eq!(c.ui_mode, "thin");
    }
}
