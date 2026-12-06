//! `Action::AgentInterrupt` executor (chat bridge CB0, plan section 4.1).
//!
//! Sends ETX (Ctrl-C) to one pane through the same guards as `agent.prompt` / `agent.approve`:
//! a read-only (PROT) pane and a pane at an `!ECHO LOCK` password prompt refuse. There is no
//! override flag (Ctrl-C into `sudo` is harmless, but one rule is simpler to audit). The result
//! `{pane_id, coord, pane_key, prev_state, source}` is left in the command data for the RPC.

use std::time::Instant;

use crate::api::JsonValue;
use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::traffic::{TrafficEndpoint, TrafficKind};

/// Longest accepted audit `source` label.
pub const MAX_SOURCE_LEN: usize = 64;

/// Validates an audit `source` label: 1..=64 chars of `[A-Za-z0-9._:@#-]`.
pub fn validate_source(source: &str) -> Result<(), String> {
    let ok = !source.is_empty()
        && source.len() <= MAX_SOURCE_LEN
        && source.chars().all(|c| c.is_ascii_alphanumeric() || "._:@#-".contains(c));
    if ok { Ok(()) } else { Err(format!("invalid 'source' (1..={MAX_SOURCE_LEN} chars of A-Z a-z 0-9 . _ : @ # -)")) }
}

impl WindowManager {
    /// Interrupts pane `pane` (default: the focused pane). Returns the status line.
    pub fn agent_interrupt_apply(&mut self, pane: Option<PaneId>, source: Option<&str>) -> Result<String, String> {
        if let Some(src) = source {
            validate_source(src)?;
        }
        let id = pane.unwrap_or_else(|| self.active_pane_id());
        let target = self.pane(id).ok_or_else(|| format!("pane #{id} not found"))?;
        if target.is_read_only() {
            return Err(format!("pane #{id} is locked read-only (PROT)"));
        }
        if target.is_injection_password_locked() {
            return Err(format!("pane #{id} is in !ECHO LOCK password prompt; interrupt refused"));
        }
        let prev = self.agent_state(id).map_or("unknown", |st| st.as_str());
        self.pane_mut(id)
            .ok_or_else(|| format!("pane #{id} not found"))?
            .write_input(b"\x03")
            .map_err(|e| e.to_string())?;
        let from = if self.is_api_origin() { TrafficEndpoint::Api } else { TrafficEndpoint::User };
        let label = source.map_or_else(|| "^C".to_string(), |s| format!("^C (source {s})"));
        self.record_traffic_with(from, TrafficEndpoint::Pane(id), TrafficKind::Keys, &label, false, Instant::now());
        let opt = |v: Option<String>| v.map_or(JsonValue::Null, JsonValue::String);
        let data = JsonValue::obj([
            ("status", JsonValue::String("interrupted".to_string())),
            ("pane_id", JsonValue::Number(id as i64)),
            ("coord", opt(self.coord_of(id).map(|c| c.to_path()))),
            ("pane_key", opt(self.pane_key(id))),
            ("prev_state", JsonValue::String(prev.to_string())),
            ("source", opt(source.map(str::to_string))),
        ]);
        self.set_command_data(data.to_json_string());
        Ok(format!("Interrupted pane #{id} (was {prev})"))
    }
}
