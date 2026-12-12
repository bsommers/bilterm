//! `bilterm sem resolve|explain|go <phrase> [--json]` (semantic addressing, `UNI-R01`).
//!
//! Lowers to `sem.resolve` with `phrase` and `mode`, the same params as RPC/MCP. The reply is
//! always JSON, so `--json` is accepted for scripts and changes nothing.

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::wm::semantic::op::clean_phrase;

const USAGE: &str = "usage: bilterm sem <resolve|explain|go> <phrase> [--json]   (example: bilterm sem resolve @build)";

pub(super) fn parse_sem(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (mode, words) = p.pos.split_first().ok_or_else(|| USAGE.to_string())?;
    if !matches!(mode.as_str(), "resolve" | "explain" | "go") {
        return Err(format!("unknown sem verb '{mode}'\n{USAGE}"));
    }
    let phrase = clean_phrase(&words.join(" ")).map_err(|e| format!("{e}\n{USAGE}"))?;
    Ok(RpcCall {
        method: "sem.resolve".to_string(),
        params: base_params(
            env,
            vec![("phrase", str_val(&phrase)), ("mode", str_val(mode))],
        ),
        poll: None,
    })
}
