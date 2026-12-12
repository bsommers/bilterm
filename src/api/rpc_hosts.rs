//! `hosts.*` RPC methods (SOS phase 1). Each lowers to `Action::Hosts` and runs through
//! `WindowManager::apply`; `hosts.call` params are parsed and re-serialised, never spliced.

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::action::Action;
use crate::hosts::HostsOp;

fn s<'a>(p: &'a JsonValue, k: &str) -> Result<&'a str, String> {
    p.get(k).and_then(JsonValue::as_str).ok_or_else(|| format!("missing '{k}' parameter"))
}

impl AutomationControlPlane {
    pub(super) fn rpc_hosts(&mut self, method: &str, p: &JsonValue) -> Result<JsonValue, String> {
        let op = match method {
            "hosts.list" => HostsOp::List,
            "hosts.connect" => HostsOp::Connect { target: s(p, "target")?.to_string(), as_name: p.get("name").and_then(JsonValue::as_str).map(str::to_string) },
            "hosts.disconnect" => HostsOp::Disconnect(s(p, "name")?.to_string()),
            "hosts.reconnect" => HostsOp::Reconnect(s(p, "name")?.to_string()),
            _ => HostsOp::Call {
                name: s(p, "name")?.to_string(),
                method: s(p, "method")?.to_string(),
                params: p.get("params").map_or_else(|| "{}".to_string(), JsonValue::to_json_string),
            },
        };
        self.apply_with_data(Action::Hosts(op))
    }
}
