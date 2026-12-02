//! `tmux.list` and `tmux.op` RPC methods (remote tmux manager, UNI-R01 API leg).
//!
//! Both build a typed [`RemoteTmuxOp`] from validated parameters (no colon string is assembled
//! from user text) and run it through `apply_with_policy`, exactly like `:tmux ...`.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::colon_command::tmux_tree_json;
use crate::input::AppAction;
use crate::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp};

/// Longest string parameter accepted.
const PARAM_CAP: usize = 128;

fn bad(reason: &str) -> String {
    format!("invalid tmux parameter: {reason}")
}

fn opt_str(params: &JsonValue, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => {
            if s.chars().count() > PARAM_CAP || s.chars().any(char::is_control) {
                Err(bad(&format!("{key} is too long or has control characters")))
            } else {
                Ok(Some(s.clone()))
            }
        }
        Some(_) => Err(bad(&format!("{key} must be a string"))),
    }
}

fn need(params: &JsonValue, key: &str) -> Result<String, String> {
    opt_str(params, key)?.ok_or_else(|| bad(&format!("{key} is required")))
}

fn window(params: &JsonValue) -> Result<usize, String> {
    match params.get("window") {
        Some(JsonValue::Number(n)) if *n >= 0 => Ok(*n as usize),
        Some(JsonValue::String(s)) => s.trim_start_matches('@').parse().map_err(|_| bad("window must be @N or N")),
        _ => Err(bad("window is required (@N or N)")),
    }
}

/// Builds the typed operation of a `tmux.op` call.
pub(super) fn op_from_params(params: &JsonValue) -> Result<RemoteTmuxOp, String> {
    if !matches!(params, JsonValue::Object(_)) {
        return Err(bad("params must be an object"));
    }
    // MCP passes the verb as `action`, RPC/CLI as `op`.
    let op = match opt_str(params, "op")? {
        Some(o) => o,
        None => need(params, "action")?,
    }
    .replace('-', "_");
    let remote = opt_str(params, "remote")?;
    let session = opt_str(params, "session")?;
    let at = RemoteRef { remote: remote.clone(), session: session.clone() };
    Ok(match op.as_str() {
        "manager_open" | "manager" => RemoteTmuxOp::Open,
        "manager_close" => RemoteTmuxOp::Close,
        "manager_toggle" => RemoteTmuxOp::Toggle,
        "list" => RemoteTmuxOp::List { remote },
        "refresh" => RemoteTmuxOp::Refresh { remote },
        "new_window" => RemoteTmuxOp::NewWindow { at, name: opt_str(params, "name")? },
        "split" => RemoteTmuxOp::Split { horizontal: params.get("horizontal").and_then(JsonValue::as_bool).unwrap_or(true) },
        "new_session" => RemoteTmuxOp::NewSession {
            remote,
            name: need(params, "name")?,
            detach: params.get("detach").and_then(JsonValue::as_bool).unwrap_or(false),
        },
        "attach" => RemoteTmuxOp::Attach { remote: need(params, "remote")?, session },
        "detach" => RemoteTmuxOp::Detach { at },
        "kill_session" => RemoteTmuxOp::KillSession { at },
        "kill_window" => RemoteTmuxOp::KillWindow { at, window: window(params)? },
        "rename_session" => RemoteTmuxOp::RenameSession { at, new: need(params, "name")? },
        "rename_window" => RemoteTmuxOp::RenameWindow { at, window: window(params)?, new: need(params, "name")? },
        "select_window" => RemoteTmuxOp::SelectWindow { at, window: window(params)? },
        _ => {
            return Err(bad(
                "op must be one of list, refresh, new_window, split, new_session, attach, detach, kill_session, kill_window, rename_session, rename_window, select_window, manager_open, manager_close, manager_toggle",
            ));
        }
    })
}

impl AutomationControlPlane {
    fn run_tmux_op(&mut self, op: RemoteTmuxOp) -> Result<JsonValue, String> {
        let colon = op.colon_form();
        let app_action = self
            .apply_with_policy(crate::action::Action::RemoteTmux(op), SnapshotPolicy::Confined)
            .map_err(|e| format!("tmux error: {e}"))?;
        let status = if app_action == AppAction::Quit { "quit" } else { "handled" };
        let message = self.wm.active_pane().status_message().unwrap_or("").to_string();
        let mut out = vec![
            ("status", JsonValue::String(status.to_string())),
            ("command", JsonValue::String(colon)),
            ("message", JsonValue::String(message)),
        ];
        if let Some(data) = self.wm.take_command_data().and_then(|d| JsonValue::parse(&d)) {
            out.push(("data", data));
        } else {
            out.push(("data", tmux_tree_json(&self.wm.tmux_tree(), self.wm.tmux_link_summaries().len())));
        }
        Ok(JsonValue::obj(out))
    }

    /// `tmux.list {remote?}`: linked remotes -> sessions -> windows. The first call on a link also
    /// asks the remote, so call again (or `tmux.op refresh`) for fresh data.
    pub(super) fn rpc_tmux_list(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        if !matches!(params, JsonValue::Object(_) | JsonValue::Null) {
            return Err(bad("params must be an object"));
        }
        self.run_tmux_op(RemoteTmuxOp::List { remote: opt_str(params, "remote")? })
    }

    /// `tmux.op {op, remote?, session?, window?, name?, detach?, horizontal?}`.
    pub(super) fn rpc_tmux_op(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        self.run_tmux_op(op_from_params(params)?)
    }
}
