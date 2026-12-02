//! `bilterm tmux ...` (remote tmux manager): lowers to the `tmux.list` / `tmux.op` RPC methods.
//!
//! ```text
//! bilterm tmux list [--remote R]
//! bilterm tmux refresh|manager [--remote R]
//! bilterm tmux new-window [--remote R] [--session S] [--name N]
//! bilterm tmux split [h|v]
//! bilterm tmux new-session NAME [--remote R] [--detach]
//! bilterm tmux attach REMOTE [SESSION]
//! bilterm tmux detach|kill-session [--remote R] --session S
//! bilterm tmux kill-window|select-window [--remote R] [--session S] WINDOW
//! bilterm tmux rename-session|rename-window [--remote R] [--session S] [WINDOW] NEW
//! ```

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::api::JsonValue;

const USAGE: &str = "usage: bilterm tmux <list|refresh|manager|new-window|split|new-session|attach|detach|kill-session|kill-window|rename-session|rename-window|select-window> [--remote R] [--session S] [--name N] [--detach] [WINDOW] [NAME]";

pub(super) fn parse_tmux(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(|| USAGE.to_string())?;
    let mut e: Vec<(&str, JsonValue)> = Vec::new();
    if let Some(r) = p.flag("remote") {
        e.push(("remote", str_val(r)));
    }
    if let Some(s) = p.flag("session") {
        e.push(("session", str_val(s)));
    }
    let op = sub.replace('-', "_");
    let mut positional = rest.iter();
    match sub.as_str() {
        "list" | "ls" => {
            return Ok(RpcCall { method: "tmux.list".into(), params: base_params(env, e), poll: None });
        }
        "refresh" | "manager" | "detach" | "kill-session" => {}
        "new-window" => {
            if let Some(n) = p.flag("name") {
                e.push(("name", str_val(n)));
            }
        }
        "split" => {
            let horizontal = !matches!(positional.next().map(String::as_str), Some("v" | "vertical"));
            e.push(("horizontal", JsonValue::Bool(horizontal)));
        }
        "new-session" => {
            let name = positional.next().map(String::as_str).or_else(|| p.flag("name")).ok_or_else(|| USAGE.to_string())?;
            e.push(("name", str_val(name)));
            if p.has("detach") {
                e.push(("detach", JsonValue::Bool(true)));
            }
        }
        "attach" => {
            let remote = positional.next().ok_or_else(|| USAGE.to_string())?;
            e.retain(|(k, _)| *k != "remote");
            e.push(("remote", str_val(remote)));
            if let Some(s) = positional.next() {
                e.retain(|(k, _)| *k != "session");
                e.push(("session", str_val(s)));
            }
        }
        "kill-window" | "select-window" => {
            e.push(("window", str_val(positional.next().ok_or_else(|| USAGE.to_string())?)));
        }
        "rename-session" => {
            let new = positional.map(String::as_str).collect::<Vec<_>>().join(" ");
            e.push(("name", str_val(if new.is_empty() { p.flag("name").ok_or_else(|| USAGE.to_string())? } else { &new })));
            return Ok(RpcCall { method: "tmux.op".into(), params: with_op(env, e, &op), poll: None });
        }
        "rename-window" => {
            e.push(("window", str_val(positional.next().ok_or_else(|| USAGE.to_string())?)));
            let new = positional.map(String::as_str).collect::<Vec<_>>().join(" ");
            e.push(("name", str_val(if new.is_empty() { p.flag("name").ok_or_else(|| USAGE.to_string())? } else { &new })));
        }
        _ => return Err(USAGE.to_string()),
    }
    Ok(RpcCall { method: "tmux.op".into(), params: with_op(env, e, &op), poll: None })
}

fn with_op(env: &CliEnv, mut e: Vec<(&'static str, JsonValue)>, op: &str) -> JsonValue {
    e.push(("op", str_val(op)));
    base_params(env, e)
}
