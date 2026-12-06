//! JSON builder behind `:groupview show`, RPC `groupview.tree` and MCP `bilterm_agents_list`
//! `view: "tree"` (one builder, byte-identical results on every surface).

use super::model::{NodeRef, PaneRow, Rollup, SessionNode};
use crate::api::json::JsonValue;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;

fn num(n: usize) -> JsonValue {
    JsonValue::Number(i64::try_from(n).unwrap_or(i64::MAX))
}

fn text(s: &str) -> JsonValue {
    JsonValue::String(sanitize_display(s, 200))
}

pub fn rollup_json(r: &Rollup) -> JsonValue {
    JsonValue::obj([
        ("total", num(r.total())),
        ("attention", num(r.attention())),
        ("errored", num(r.errored)),
        ("blocked", num(r.blocked)),
        ("done", num(r.done)),
        ("working", num(r.working)),
        ("idle", num(r.idle)),
        ("untracked", num(r.untracked)),
        ("worst", r.worst().map_or(JsonValue::Null, |s| JsonValue::String(s.as_str().to_string()))),
        ("badge", JsonValue::String(r.badge())),
    ])
}

fn pane_json(session: &str, p: &PaneRow) -> JsonValue {
    JsonValue::obj([
        ("kind", JsonValue::String("pane".into())),
        ("ref", text(&NodeRef::Pane(session.to_string(), p.id).colon_arg())),
        ("id", num(p.id)),
        ("title", text(&p.title)),
        ("state", p.state.map_or(JsonValue::Null, |s| JsonValue::String(s.as_str().to_string()))),
        ("focused", JsonValue::Bool(p.focused)),
    ])
}

fn session_json(s: &SessionNode, expanded: bool, depth: usize, only_pane: Option<usize>) -> JsonValue {
    let mut o = vec![
        ("kind", JsonValue::String("session".into())),
        ("ref", text(&NodeRef::Session(s.name.clone()).colon_arg())),
        ("name", text(&s.name)),
        ("status", JsonValue::String(s.status.as_str().into())),
        ("expanded", JsonValue::Bool(expanded)),
        ("windows", num(s.panes.len())),
        ("rollup", rollup_json(&s.rollup)),
    ];
    if depth >= 1 {
        let kids = s.panes.iter().filter(|p| only_pane.is_none_or(|id| id == p.id)).map(|p| pane_json(&s.name, p)).collect();
        o.push(("children", JsonValue::Array(kids)));
    }
    JsonValue::obj(o)
}

impl WindowManager {
    /// Tree below `root` (all sessions when `None`) down to `depth` (0 = sessions only, 1 = windows).
    pub fn group_view_value(&self, root: Option<&NodeRef>, depth: usize) -> Result<JsonValue, String> {
        let sessions = self.group_view_sessions();
        let st = &self.group_view;
        let active = self.config.history_session.as_str();
        let shown: Vec<&SessionNode> = match root {
            None => sessions.iter().collect(),
            Some(r) => {
                let s = sessions
                    .iter()
                    .find(|s| s.name == r.session())
                    .ok_or_else(|| format!("unknown node '{}'", r.colon_arg()))?;
                if let NodeRef::Pane(_, id) = r
                    && !s.panes.iter().any(|p| p.id == *id)
                {
                    return Err(format!("unknown node '{}'", r.colon_arg()));
                }
                vec![s]
            }
        };
        let only_pane = match root {
            Some(NodeRef::Pane(_, id)) => Some(*id),
            _ => None,
        };
        let mut total = Rollup::default();
        for s in &shown {
            total.errored += s.rollup.errored;
            total.blocked += s.rollup.blocked;
            total.done += s.rollup.done;
            total.working += s.rollup.working;
            total.idle += s.rollup.idle;
            total.untracked += s.rollup.untracked;
        }
        let nodes = shown
            .iter()
            .map(|s| {
                let expanded = if st.seeded { st.expanded.contains(&s.name) } else { s.name == active };
                session_json(s, expanded, depth, only_pane)
            })
            .collect();
        Ok(JsonValue::obj([
            ("view", JsonValue::String("tree".into())),
            ("mode", JsonValue::String("tree".into())),
            ("source", JsonValue::String("sessions".into())),
            ("active_session", text(active)),
            ("depth", num(depth)),
            ("open", JsonValue::Bool(st.visible)),
            ("rollup", rollup_json(&total)),
            ("nodes", JsonValue::Array(nodes)),
        ]))
    }

    /// [`Self::group_view_value`] as text; an unknown root yields `{"error":...}`.
    pub fn group_view_json(&self, root: Option<&NodeRef>, depth: usize) -> String {
        match self.group_view_value(root, depth) {
            Ok(v) => v.to_json_string(),
            Err(e) => JsonValue::obj([("error", JsonValue::String(e))]).to_json_string(),
        }
    }
}
