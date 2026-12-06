//! JSON-RPC 2.0 handler for `groupview.tree` (milestone AV, AV0). Read only: the data comes from
//! `WindowManager::group_view_value`, the same builder `:groupview show` stores, so colon, direct
//! RPC, TCP, HTTP and MCP (`bilterm_agents_list` `view: "tree"`) return identical trees. Window
//! control goes through `wm.command` (`:groupview ...`), like every other `Action`.

use crate::api::json::JsonValue;
use crate::api::rpc::AutomationControlPlane;
use crate::wm::group_view::NodeRef;

/// Deepest level the tree has in AV0 (0 = sessions, 1 = windows).
const MAX_DEPTH: usize = 1;

impl AutomationControlPlane {
    /// `groupview.tree`: `{ root?: node, depth?: 0|1 }`.
    pub(super) fn rpc_groupview_tree(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        if !matches!(params, JsonValue::Object(_) | JsonValue::Null) {
            return Err("invalid groupview.tree parameter: params must be an object".to_string());
        }
        let root = match params.get("root") {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => Some(
                NodeRef::parse(s)
                    .ok_or_else(|| "invalid groupview.tree parameter: root must be session:<name>, pane:<session>#<id>, #<id> or a session name".to_string())?
                    .resolved(&self.wm.config().history_session),
            ),
            Some(_) => return Err("invalid groupview.tree parameter: root must be a string".to_string()),
        };
        let depth = match params.get("depth") {
            None | Some(JsonValue::Null) => 1,
            Some(v) => v
                .as_usize()
                .filter(|d| *d <= MAX_DEPTH)
                .ok_or_else(|| "invalid groupview.tree parameter: depth must be 0 or 1".to_string())?,
        };
        self.wm.group_view_value(root.as_ref(), depth)
    }
}
