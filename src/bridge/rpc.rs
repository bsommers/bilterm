//! The bridge is an RPC client of a bilterm host (plan 3.1): [`HostRpc`] is the seam,
//! [`SocketRpc`] the real client over the private `0600` Unix socket, reusing the `bilterm ctl`
//! request code ([`crate::api::send_rpc_request_with_token`]). Tests implement `HostRpc` over a
//! headless `AutomationControlPlane`.

use crate::api::{JsonValue, send_rpc_request_with_token};

/// One JSON-RPC call to the host: `Ok(result)` or `Err(error message)`.
pub trait HostRpc {
    fn call(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String>;
}

/// Splits a JSON-RPC 2.0 response line into result / error message.
pub fn parse_response(line: &str) -> Result<JsonValue, String> {
    let v = JsonValue::parse(line).ok_or_else(|| "host sent a malformed JSON-RPC reply".to_string())?;
    if let Some(err) = v.get("error").filter(|e| !matches!(e, JsonValue::Null)) {
        let msg = err.get("message").and_then(JsonValue::as_str).unwrap_or("unknown host error");
        return Err(msg.to_string());
    }
    v.get("result").cloned().ok_or_else(|| "host reply has no result".to_string())
}

/// Blocking client over the host's Unix socket (its own single-thread runtime; must not be used
/// from inside another tokio runtime).
#[derive(Debug)]
pub struct SocketRpc {
    endpoint: String,
    rt: tokio::runtime::Runtime,
}

impl SocketRpc {
    /// `endpoint` must be `unix:PATH` (the bridge never talks to a TCP listener).
    pub fn new(endpoint: &str) -> Result<Self, String> {
        if !endpoint.starts_with("unix:") {
            return Err(format!("bridge: host endpoint must be a unix: socket, got '{endpoint}'"));
        }
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        Ok(Self { endpoint: endpoint.to_string(), rt })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl HostRpc for SocketRpc {
    fn call(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String> {
        let line = self
            .rt
            .block_on(send_rpc_request_with_token(&self.endpoint, method, params, None))
            .map_err(|e| format!("host unreachable at {}: {e}", self.endpoint))?;
        parse_response(&line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_split() {
        assert_eq!(parse_response(r#"{"jsonrpc":"2.0","id":1,"result":{"a":1}}"#).unwrap().get("a").and_then(JsonValue::as_i64), Some(1));
        assert_eq!(parse_response(r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"nope"}}"#).unwrap_err(), "nope");
        assert!(parse_response("garbage").is_err());
        assert!(SocketRpc::new("127.0.0.1:9000").is_err());
    }
}
