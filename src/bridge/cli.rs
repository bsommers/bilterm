//! `bilterm bridge init|check|run` (feature `chat-bridge`). CB1 has no network transport:
//! `run` refuses unless `--mock`, which reads [`InboundMessage`] JSON lines from stdin and prints
//! each outcome as a JSON line (a local harness for the full gate/parse/resolve/policy path
//! against a live host).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::bridge::audit::AuditLog;
use crate::bridge::config::{BridgeConfig, BridgePaths, sketch};
use crate::bridge::engine::Bridge;
use crate::bridge::rpc::SocketRpc;
use crate::bridge::secrets::{self, git_worktree_warning};
use crate::bridge::transport::InboundMessage;
use crate::secure_fs;

const USAGE: &str = "usage: bilterm bridge <init|check|run> [--config PATH]\n  \
init [--force]              write the config sketch (placeholders) and empty 0600 token files\n  \
check                       validate allowlists and token files without connecting\n  \
run [--mock] [--socket EP]  run the bridge (CB1: only --mock, JSON lines on stdin)\n";

/// Message `run` prints without `--mock` in this build phase.
pub const NO_TRANSPORT: &str = "bilterm bridge: no transport configured in this build phase (CB1 ships the mock transport only; use `bilterm bridge run --mock`)";

struct Opts {
    config: Option<PathBuf>,
    force: bool,
    mock: bool,
    socket: Option<String>,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts { config: None, force: false, mock: false, socket: None };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => o.config = Some(PathBuf::from(it.next().ok_or("--config needs a path")?)),
            "--socket" => o.socket = Some(it.next().ok_or("--socket needs an endpoint")?.clone()),
            "--force" => o.force = true,
            "--mock" => o.mock = true,
            other => return Err(format!("unknown option '{other}'")),
        }
    }
    Ok(o)
}

/// Entry point; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let paths = BridgePaths::from_process();
    let (sub, rest) = match args.split_first() {
        Some((s, r)) => (s.as_str(), r),
        None => ("help", &[][..]),
    };
    let opts = match parse_opts(rest) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("bilterm bridge: {e}\n{USAGE}");
            return 2;
        }
    };
    let Some(cfg_path) = opts.config.clone().or_else(|| paths.config_file()) else {
        eprintln!("bilterm bridge: cannot locate the config dir (set HOME or XDG_CONFIG_HOME)");
        return 2;
    };
    match sub {
        "init" => report(init(&cfg_path, opts.force)),
        "check" => {
            let (lines, ok) = check(&cfg_path, &paths);
            for l in lines {
                println!("{l}");
            }
            if ok { 0 } else { 1 }
        }
        "run" => run_bridge(&cfg_path, &paths, &opts),
        "help" | "-h" | "--help" => {
            print!("{USAGE}");
            0
        }
        other => {
            eprintln!("bilterm bridge: unknown subcommand '{other}'\n{USAGE}");
            2
        }
    }
}

fn report(r: Result<Vec<String>, String>) -> i32 {
    match r {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("bilterm bridge: {e}");
            1
        }
    }
}

/// Writes the sketch to `cfg_path` (0600, dir 0700) and creates missing token files empty 0600.
pub fn init(cfg_path: &Path, force: bool) -> Result<Vec<String>, String> {
    let dir = cfg_path.parent().ok_or("config path has no parent directory")?;
    secure_fs::create_private_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    secure_fs::ensure_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if cfg_path.exists() && !force {
        return Err(format!("{} exists (use --force to overwrite)", cfg_path.display()));
    }
    secure_fs::write_private_file(cfg_path, sketch(dir).as_bytes()).map_err(|e| format!("{}: {e}", cfg_path.display()))?;
    let mut out = vec![format!("[x] wrote {}", cfg_path.display())];
    for name in ["discord.token", "slack-bot.token", "slack-app.token"] {
        let p = dir.join(name);
        if std::fs::symlink_metadata(&p).is_ok() {
            out.push(format!("[x] kept {}", p.display()));
            continue;
        }
        secure_fs::create_private_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        out.push(format!("[x] created empty 0600 {}", p.display()));
    }
    out.push("[>] edit the ids, paste tokens into the files, then run `bilterm bridge check`".to_string());
    Ok(out)
}

/// Validates config (5.2) and token files (5.5) without connecting. `(report lines, ok)`.
pub fn check(cfg_path: &Path, paths: &BridgePaths) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let cfg = match BridgeConfig::load(cfg_path) {
        Ok(c) => c,
        Err(e) => return (vec![format!("[!] {e}")], false),
    };
    out.push(format!("[x] parsed {}", cfg_path.display()));
    let errs = cfg.validate();
    let mut ok = errs.is_empty();
    if ok {
        out.push("[x] allowlists and limits valid".to_string());
    }
    out.extend(errs.into_iter().map(|e| format!("[!] {e}")));
    if !cfg.enabled {
        out.push("[~] enabled = false: `run` will refuse".to_string());
    }
    for (key, path, _) in secrets::required_files(&cfg, paths) {
        if let Some(w) = git_worktree_warning(&path) {
            out.push(format!("[~] {key}: {w}"));
        }
    }
    match secrets::load_all(&cfg, paths) {
        Ok(_) => out.push("[x] token files readable (owner-only, non-empty, expected shape)".to_string()),
        Err(errs) => {
            ok = false;
            out.extend(errs.into_iter().map(|e| format!("[!] {e}")));
        }
    }
    out.push("[ ] connect: no network transport in this build phase (CB1)".to_string());
    (out, ok)
}

fn host_endpoint(opts: &Opts) -> Option<String> {
    if let Some(s) = &opts.socket {
        return Some(if s.starts_with("unix:") { s.clone() } else { format!("unix:{s}") });
    }
    let env = crate::cli::CliEnv::from_process();
    let runtime = secure_fs::private_runtime_dir().ok();
    let daemon_rt = crate::daemon::supervisor::resolve_runtime_dir().ok();
    crate::cli::resolve_endpoint_prefer_main(&env, runtime.as_deref(), daemon_rt.as_deref())
        .or_else(|| crate::api::default_socket_path().ok().map(|p| format!("unix:{}", p.display())))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn run_bridge(cfg_path: &Path, paths: &BridgePaths, opts: &Opts) -> i32 {
    let cfg = match BridgeConfig::load(cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bilterm bridge: {e}");
            return 1;
        }
    };
    if !cfg.enabled {
        eprintln!("bilterm bridge: [bridge] enabled = false in {}", cfg_path.display());
        return 1;
    }
    if !opts.mock {
        eprintln!("{NO_TRANSPORT}");
        return 2;
    }
    let Some(endpoint) = host_endpoint(opts) else {
        eprintln!("bilterm bridge: no bilterm host found (start one, or pass --socket PATH)");
        return 1;
    };
    let rpc = match SocketRpc::new(&endpoint) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let audit = match paths.state_dir().map(|d| AuditLog::open_in(&d)) {
        Some(Ok(a)) => Some(a),
        Some(Err(e)) => {
            eprintln!("bilterm bridge: audit log: {e}");
            return 1;
        }
        None => None,
    };
    let mut bridge = match Bridge::new(cfg, rpc, audit) {
        Ok(b) => b,
        Err(errs) => {
            for e in errs {
                eprintln!("bilterm bridge: [!] {e}");
            }
            return 1;
        }
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let mut msg: InboundMessage = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("bilterm bridge: bad mock message: {e}");
                continue;
            }
        };
        if msg.sent_at_ms == 0 {
            msg.sent_at_ms = now_ms();
        }
        let o = bridge.handle(&msg, None, now_ms());
        let v = serde_json::json!({ "id": msg.id, "verdict": o.verdict, "reply": o.reply });
        let _ = writeln!(stdout, "{v}");
    }
    0
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn init_then_check_refuses_until_filled() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("cfg/bilterm/bridge/bridge.toml");
        let lines = init(&cfg, false).unwrap();
        assert!(lines.iter().any(|l| l.contains("created empty 0600")));
        assert_eq!(std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777, 0o600);
        let tok = cfg.parent().unwrap().join("discord.token");
        assert_eq!(std::fs::metadata(&tok).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&tok).unwrap().len(), 0);
        assert!(init(&cfg, false).is_err(), "no silent overwrite");
        assert!(init(&cfg, true).unwrap().iter().any(|l| l.contains("kept")));
        let paths = BridgePaths { home: Some(dir.path().into()), ..BridgePaths::default() };
        let (report, ok) = check(&cfg, &paths);
        assert!(!ok);
        let text = report.join("\n");
        assert!(text.contains("<guild id>") && text.contains("discord.token_file"), "{text}");
    }

    #[test]
    fn check_passes_with_valid_ids_and_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let w = |name: &str, body: &str| {
            let p = d.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
            p
        };
        w("d.token", "abcdefghijklmnopqrstuvwxyz.0123456789");
        let cfg = w(
            "bridge.toml",
            &format!(
                "[bridge]\nenabled = true\n[bridge.discord]\ntoken_file = \"{}/d.token\"\nallowed_guild_ids = [\"111111111111111111\"]\n\
                 allowed_channel_ids = [\"222222222222222222\"]\nallowed_user_ids = [\"333333333333333333\"]\n",
                d.display()
            ),
        );
        let (report, ok) = check(&cfg, &BridgePaths::default());
        assert!(ok, "{report:?}");
        assert!(!report.join("\n").contains("abcdefghij"), "token never echoed");
    }
}
