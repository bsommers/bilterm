//! JSON-RPC `agent.session.report`: an agent's hook names the conversation of its own pane.
//! Same access as the other `agent.*` methods (the private RPC socket); the report can only
//! change the stored session identity of the pane it names.

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;

impl AutomationControlPlane {
    pub(super) fn rpc_agent_session_report(&mut self, p: &JsonValue) -> Result<JsonValue, String> {
        let pane = match p.get("pane").or_else(|| p.get("pane_id")) {
            Some(JsonValue::Number(n)) if *n >= 0 => *n as usize,
            _ => return Err("'pane' must be a pane id".to_string()),
        };
        let text = |k: &str| p.get(k).and_then(JsonValue::as_str);
        let agent = text("agent").ok_or("missing 'agent' parameter")?;
        let id = text("id").or_else(|| text("session_id")).ok_or("missing 'id' parameter")?;
        // The hook sends its pid so a nested agent's report can be told apart.
        let reporter = match p.get("pid") {
            Some(JsonValue::Number(n)) => u32::try_from(*n).ok(),
            _ => None,
        };
        self.wm.report_agent_session(pane, agent, id, text("state"), reporter)?;
        Ok(JsonValue::obj([("status", JsonValue::String("recorded".into())), ("pane_id", JsonValue::Number(pane as i64))]))
    }
}
