//! Chat bridge (Discord / Slack), opt-in feature `chat-bridge`; design and phases in
//! `docs/plans/chat-bridge-discord-slack.md`.
//!
//! The bridge is a separate process (`bilterm bridge ...`) and an ordinary RPC client of a
//! bilterm host over the private Unix socket ([`rpc::SocketRpc`]); nothing here runs inside the
//! host. CB1 is the network-free skeleton:
//!
//! - [`config`]: `[bridge]` parse + fail-closed validation (5.2 item 1), paths.
//! - [`secrets`]: token files via `secure_fs::read_private_secret` (5.5); `Debug` prints `***`.
//! - [`transport`]: `ChatTransport` + `InboundMessage` / `OutboundAlert` + `MockTransport`.
//! - [`gate`]: loop guard, allowlists, age, dedupe, rate limit (5.2); write policy (5.4).
//! - [`parse`]: the fixed verb grammar (5.1). [`resolve`]: target precedence + ambiguity (5.3).
//! - [`engine`]: one message through gate -> parse -> resolve -> policy -> RPC -> reply.
//! - [`audit`]: JSONL audit log, `0600`, rotated (5.6). [`cli`]: `bilterm bridge init|check|run`.

pub mod audit;
pub mod cli;
pub mod config;
pub mod engine;
pub mod gate;
pub mod parse;
pub mod resolve;
pub mod rpc;
pub mod secrets;
pub mod transport;

pub use engine::{Bridge, Outcome};
pub use rpc::HostRpc;
