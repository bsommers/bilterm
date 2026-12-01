//! Executor for `:tmux ...` (`Action::RemoteTmux`): remote tmux manager (UNI-R01).
//!
//! Structured results go through `set_command_data`; `tmux_tree_json` is shared with the
//! `tmux.list` RPC method and the MCP tool.

use crate::api::JsonValue;
use crate::wm::WindowManager;
use crate::wm::tmux_manage_cmd::RemoteTmuxOp;
use crate::wm::tmux_tree::TmuxTree;

/// Executes one operation; always returns `false` (never quits).
pub(super) fn execute_tmux_command(wm: &mut WindowManager, op: &RemoteTmuxOp) -> bool {
    if op.is_manager() {
        wm.apply_tmux_manager_op(op);
        return false;
    }
    if let RemoteTmuxOp::List { remote } = op {
        list(wm, remote.as_deref());
        return false;
    }
    let msg = match wm.remote_tmux_exec(op) {
        Ok(m) => m,
        Err(e) => {
            wm.record_automation_error(e.clone());
            e
        }
    };
    wm.active_pane_mut().set_status_message(Some(msg));
    false
}

fn list(wm: &mut WindowManager, remote: Option<&str>) {
    let asked = wm.request_tmux_inventory(remote);
    let mut tree = wm.tmux_tree();
    if let Some(r) = remote {
        tree.remotes.retain(|x| x.remote == r || x.links.iter().any(|l| format!("{}/{}", x.remote, l.session) == r));
    }
    wm.set_command_data(tmux_tree_json(&tree, wm.tmux_link_summaries().len()).to_json_string());
    let sessions: usize = tree.remotes.iter().map(|r| r.sessions.len()).sum();
    let line = if tree.remotes.is_empty() {
        "No remote tmux links (use :ssh-tmux <dest> [session])".to_string()
    } else {
        format!(
            "{} remote(s), {} session(s){}",
            tree.remotes.len(),
            sessions,
            if asked > 0 { " (refreshing; :tmux list again for the latest)" } else { "" }
        )
    };
    wm.active_pane_mut().set_status_message(Some(line));
}

/// `{"remotes":[{remote, links:[{session,state,primary_pane,panes}], refreshed_ms, sessions:[{id,name,windows,attached,linked,windows_list:[...]}]}], "links": n}`.
pub fn tmux_tree_json(tree: &TmuxTree, links: usize) -> JsonValue {
    let num = |n: usize| JsonValue::Number(n as i64);
    let s = |t: &str| JsonValue::String(t.to_string());
    let remotes = tree
        .remotes
        .iter()
        .map(|r| {
            JsonValue::obj([
                ("remote", s(&r.remote)),
                (
                    "links",
                    JsonValue::Array(
                        r.links
                            .iter()
                            .map(|l| {
                                JsonValue::obj([
                                    ("session", s(&l.session)),
                                    ("state", s(l.state)),
                                    ("primary_pane", l.primary_pane.map_or(JsonValue::Null, num)),
                                    ("panes", num(l.panes)),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("refreshed_ms", r.refreshed_ms.map_or(JsonValue::Null, |m| JsonValue::Number(m as i64))),
                (
                    "sessions",
                    JsonValue::Array(
                        r.sessions
                            .iter()
                            .map(|x| {
                                JsonValue::obj([
                                    ("id", if x.info.id == usize::MAX { JsonValue::Null } else { num(x.info.id) }),
                                    ("name", s(&x.info.name)),
                                    ("windows", num(x.info.windows)),
                                    ("attached", num(x.info.attached)),
                                    ("linked", x.linked.map_or(JsonValue::Null, s)),
                                    (
                                        "windows_list",
                                        JsonValue::Array(
                                            x.windows
                                                .iter()
                                                .map(|w| {
                                                    JsonValue::obj([
                                                        ("id", num(w.id)),
                                                        ("index", num(w.index)),
                                                        ("name", s(&w.name)),
                                                        ("panes", num(w.panes)),
                                                        ("active", JsonValue::Bool(w.active)),
                                                    ])
                                                })
                                                .collect(),
                                        ),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    JsonValue::obj([("remotes", JsonValue::Array(remotes)), ("links", num(links))])
}
