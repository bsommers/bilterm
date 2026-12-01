//! Parser for `:tmux ...` (remote tmux manager, `RemoteTmuxOp`).
//!
//! Flags: `-r/--remote <dest|profile|dest/session>`, `-s/--session <name>`, `-w/--window <@N|N>`,
//! `-n/--name <words...>`, `--detach`. Positional words are the new name of a `rename-*` verb
//! or the name of `new-session`.

use super::ColonCommand;
use crate::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp as Op};

pub const TMUX_USAGE: &str = "Usage: :tmux [manager [open|close|toggle]|list|refresh|new-window|split <h|v>|new-session <name> [--detach]|attach <remote> [session]|detach|kill-session|kill-window|rename-session <new>|rename-window <new>|select-window] [-r <remote>] [-s <session>] [-w <@window>] [-n <name>]";

#[derive(Default)]
struct Flags {
    remote: Option<String>,
    session: Option<String>,
    window: Option<usize>,
    name: Vec<String>,
    detach: bool,
    positional: Vec<String>,
}

fn window_id(s: &str) -> Result<usize, String> {
    s.trim_start_matches('@').parse().map_err(|_| format!("invalid window id '{s}' (use @N)"))
}

fn flags(args: &[&str]) -> Result<Flags, String> {
    let mut f = Flags::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i).map(|s| s.to_string()).ok_or_else(|| TMUX_USAGE.to_string())
        };
        match a {
            "-r" | "--remote" => f.remote = Some(value(&mut i)?),
            "-s" | "--session" => f.session = Some(value(&mut i)?),
            "-w" | "--window" => f.window = Some(window_id(&value(&mut i)?)?),
            "-n" | "--name" => {
                f.name.push(value(&mut i)?);
                while args.get(i + 1).is_some_and(|n| !n.starts_with('-')) {
                    i += 1;
                    f.name.push(args[i].to_string());
                }
            }
            "--detach" | "-d" => f.detach = true,
            _ if a.starts_with('-') && a.len() > 1 => return Err(TMUX_USAGE.to_string()),
            _ => f.positional.push(a.to_string()),
        }
        i += 1;
    }
    Ok(f)
}

fn joined(words: &[String]) -> Option<String> {
    (!words.is_empty()).then(|| words.join(" "))
}

/// Parses the arguments after `:tmux`.
pub(super) fn parse(args: &[&str]) -> Result<ColonCommand, String> {
    let (verb, rest) = match args {
        [] => return Ok(ColonCommand::RemoteTmux(Op::Toggle)),
        [v, rest @ ..] => (*v, rest),
    };
    if verb == "manager" || verb == "mgr" {
        let op = match rest {
            [] | ["toggle"] => Op::Toggle,
            ["open"] => Op::Open,
            ["close"] => Op::Close,
            ["up"] => Op::Move(-1),
            ["down"] => Op::Move(1),
            ["page-up"] => Op::Move(-10),
            ["page-down"] => Op::Move(10),
            ["first"] => Op::Move(i16::MIN),
            ["last"] => Op::Move(i16::MAX),
            ["select", n] => Op::Select(n.parse().map_err(|_| TMUX_USAGE.to_string())?),
            ["activate"] => Op::Activate,
            ["new-window"] => Op::NewWindowSel,
            ["new-session"] => Op::NewSessionSel,
            ["detach"] => Op::DetachSel,
            ["kill"] => Op::KillSel,
            ["rename"] => Op::RenameSel,
            ["refresh"] => Op::RefreshSel,
            _ => return Err(TMUX_USAGE.to_string()),
        };
        return Ok(ColonCommand::RemoteTmux(op));
    }
    let f = flags(rest)?;
    let at = RemoteRef { remote: f.remote.clone(), session: f.session.clone() };
    let need_window = |f: &Flags| f.window.ok_or_else(|| format!("{verb} needs -w @<window>"));
    let op = match verb {
        "list" | "ls" | "status" => Op::List { remote: f.remote },
        "refresh" | "reload" => Op::Refresh { remote: f.remote },
        "new-window" | "neww" | "nw" => Op::NewWindow { at, name: joined(&f.name) },
        "split" => match f.positional.first().map(String::as_str) {
            None | Some("h" | "horizontal") => Op::Split { horizontal: true },
            Some("v" | "vertical") => Op::Split { horizontal: false },
            _ => return Err(TMUX_USAGE.to_string()),
        },
        "new-session" | "new" | "ns" => {
            let name = f.positional.first().cloned().ok_or_else(|| TMUX_USAGE.to_string())?;
            Op::NewSession { remote: f.remote, name, detach: f.detach }
        }
        "attach" | "a" => {
            let remote = f.positional.first().cloned().ok_or_else(|| TMUX_USAGE.to_string())?;
            Op::Attach { remote, session: f.positional.get(1).cloned() }
        }
        "detach" => Op::Detach { at },
        "kill-session" | "kills" => Op::KillSession { at },
        "kill-window" | "killw" => Op::KillWindow { window: need_window(&f)?, at },
        "rename-session" | "renames" => {
            Op::RenameSession { at, new: joined(&f.positional).ok_or_else(|| TMUX_USAGE.to_string())? }
        }
        "rename-window" | "renamew" => Op::RenameWindow {
            window: need_window(&f)?,
            at,
            new: joined(&f.positional).ok_or_else(|| TMUX_USAGE.to_string())?,
        },
        "select-window" | "selectw" => Op::SelectWindow { window: need_window(&f)?, at },
        _ => return Err(TMUX_USAGE.to_string()),
    };
    Ok(ColonCommand::RemoteTmux(op))
}
