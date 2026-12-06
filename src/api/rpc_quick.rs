//! JSON-RPC handlers for `quick.*` (`QT1`): toggle, size and state of the active session's quick
//! terminal. Every mutation lowers to `Action::QuickTerminal` through `WindowManager::apply`.

use crate::action::Action;
use crate::api::json::JsonValue;
use crate::api::rpc::AutomationControlPlane;
use crate::wm::quick_terminal::{FloatRect, QuickOp, QuickPreset};

fn state_json(wm: &crate::wm::WindowManager) -> JsonValue {
    let s = wm.quick_state();
    JsonValue::obj([
        ("visible", JsonValue::Bool(s.visible)),
        ("spawned", JsonValue::Bool(s.spawned)),
        ("preset", JsonValue::String(s.preset.label().to_string())),
        ("height_pct", JsonValue::Number(i64::from(s.height_pct))),
        (
            "float_rect",
            JsonValue::obj([
                ("x", JsonValue::Number(i64::from(s.float_rect.x))),
                ("y", JsonValue::Number(i64::from(s.float_rect.y))),
                ("w", JsonValue::Number(i64::from(s.float_rect.w))),
                ("h", JsonValue::Number(i64::from(s.float_rect.h))),
            ]),
        ),
        ("session", JsonValue::String(s.session)),
        ("scope", JsonValue::String(format!("{:?}", s.scope).to_ascii_lowercase())),
    ])
}

impl AutomationControlPlane {
    fn quick_apply(&mut self, op: QuickOp) -> Result<JsonValue, String> {
        self.wm.apply(Action::QuickTerminal(op)).map_err(|e| e.to_string())?;
        Ok(state_json(&self.wm))
    }

    /// `quick.toggle {action?: toggle|show|hide|focus}`.
    pub(super) fn rpc_quick_toggle(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let op = match params.get("op").and_then(JsonValue::as_str).unwrap_or("toggle") {
            "toggle" => QuickOp::Toggle,
            "show" | "open" => QuickOp::Show,
            "hide" | "close" => QuickOp::Hide,
            "focus" => QuickOp::Focus,
            other => return Err(format!("unknown quick.toggle op: {other} (toggle|show|hide|focus)")),
        };
        self.quick_apply(op)
    }

    /// `quick.size {preset, edge?, height_pct?, x?, y?, w?, h?}`; `preset` also accepts the colon
    /// spelling (`"half-h bottom"`).
    pub(super) fn rpc_quick_size(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let preset = params
            .get("preset")
            .and_then(JsonValue::as_str)
            .ok_or("missing 'preset' (drop|full|half-h|half-v|tl|tr|bl|br|float)")?;
        let mut words: Vec<&str> = preset.split_whitespace().collect();
        if let Some(edge) = params.get("edge").and_then(JsonValue::as_str) {
            words.push(edge);
        }
        let p = QuickPreset::parse(&words).ok_or_else(|| format!("unknown quick preset: {preset}"))?;
        let num = |k: &str| params.get(k).and_then(JsonValue::as_usize).map(|v| v.min(100) as u16);
        let op = match p {
            QuickPreset::Float if params.get("w").is_some() || params.get("x").is_some() => {
                let d = FloatRect::default();
                QuickOp::SetFloatRect(FloatRect {
                    x: num("x").unwrap_or(d.x),
                    y: num("y").unwrap_or(d.y),
                    w: num("w").unwrap_or(d.w),
                    h: num("h").unwrap_or(d.h),
                })
            }
            QuickPreset::Drop if params.get("height_pct").is_some() => {
                QuickOp::DropHeight(num("height_pct").unwrap_or(40))
            }
            other => QuickOp::Size(other),
        };
        self.quick_apply(op)
    }

    /// `quick.state`: read-only.
    pub(super) fn rpc_quick_state(&mut self, _params: &JsonValue) -> Result<JsonValue, String> {
        Ok(state_json(&self.wm))
    }
}
