//! Platform-neutral chat transport seam (plan section 3.2): the [`ChatTransport`] trait, the
//! [`InboundMessage`] / [`OutboundAlert`] types every platform lowers to, and [`MockTransport`]
//! for tests and `bilterm bridge run --mock`. Discord (CB3) and Slack (CB4) implement the trait.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// A chat platform the bridge can talk to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Discord,
    Slack,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discord => "discord",
            Self::Slack => "slack",
        }
    }
}

/// The message an inbound message replies to (Discord `message_reference`, Slack `thread_ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRef {
    /// Platform id of the replied-to message (Slack: the thread parent `ts`).
    pub message_id: String,
    /// True when the replied-to message was posted by this bridge (an alert). Replies to anything
    /// else are treated as plain chat: no target is taken from them.
    #[serde(default)]
    pub from_bridge: bool,
    /// Text of the replied-to message (used to recover a target when the reply map has no entry).
    #[serde(default)]
    pub content: String,
}

/// One inbound chat message, already lowered from the platform payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundMessage {
    pub platform: Platform,
    /// Platform message id (Discord snowflake, Slack `ts`); used for dedupe and audit.
    pub id: String,
    pub user_id: String,
    pub channel_id: String,
    /// Discord guild id or Slack team id; `None` for a Discord DM.
    #[serde(default)]
    pub guild_or_team: Option<String>,
    #[serde(default)]
    pub is_dm: bool,
    #[serde(default)]
    pub author_is_bot: bool,
    #[serde(default)]
    pub webhook_id: Option<String>,
    /// Slack message `subtype` (`bot_message`, `message_changed`, ...); any subtype drops.
    #[serde(default)]
    pub subtype: Option<String>,
    /// An edit of an earlier message (Discord `MESSAGE_UPDATE`); edits never execute.
    #[serde(default)]
    pub is_edit: bool,
    /// Sender timestamp in Unix milliseconds (0 = unknown, treated as stale).
    #[serde(default)]
    pub sent_at_ms: u64,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<ReplyRef>,
}

/// An alert the bridge posts (CB2 formats these from `agent.events`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundAlert {
    pub platform: Platform,
    pub channel_id: String,
    pub text: String,
    /// Stable pane identity the alert is about; recorded in the reply map when posted.
    pub pane_key: Option<String>,
}

/// A chat platform connection. Methods are synchronous in CB1; the network transports run them
/// on their own task and feed this interface.
pub trait ChatTransport {
    fn platform(&self) -> Platform;
    /// Opens the connection (Gateway / Socket Mode); the mock always succeeds.
    fn connect(&mut self) -> Result<(), String>;
    /// The bridge's own user id on the platform (loop guard), once connected.
    fn self_user_id(&self) -> Option<&str>;
    /// Next inbound message, or `None` when the stream ended.
    fn next_event(&mut self) -> Option<InboundMessage>;
    /// Posts an alert; returns the platform message id.
    fn post(&mut self, alert: &OutboundAlert) -> Result<String, String>;
    /// Replies to `to` (Discord `message_reference`, Slack thread); returns the new message id.
    fn reply(&mut self, to: &InboundMessage, text: &str) -> Result<String, String>;
    /// Edits a message the bridge posted.
    fn edit(&mut self, channel_id: &str, message_id: &str, text: &str) -> Result<(), String>;
}

/// In-memory transport: queued inbound messages, recorded posts/replies/edits.
#[derive(Debug)]
pub struct MockTransport {
    platform: Platform,
    self_id: String,
    inbound: VecDeque<InboundMessage>,
    next_id: u64,
    pub connected: bool,
    pub posts: Vec<(String, OutboundAlert)>,
    /// `(id of the message replied to, reply text)`.
    pub replies: Vec<(String, String)>,
    pub edits: Vec<(String, String)>,
}

impl MockTransport {
    pub fn new(platform: Platform, self_id: &str) -> Self {
        Self {
            platform,
            self_id: self_id.to_string(),
            inbound: VecDeque::new(),
            next_id: 1,
            connected: false,
            posts: Vec::new(),
            replies: Vec::new(),
            edits: Vec::new(),
        }
    }

    pub fn push(&mut self, msg: InboundMessage) {
        self.inbound.push_back(msg);
    }

    /// Reply texts sent in answer to message `id`.
    pub fn replies_to(&self, id: &str) -> Vec<&str> {
        self.replies.iter().filter(|(to, _)| to == id).map(|(_, t)| t.as_str()).collect()
    }

    fn mint_id(&mut self) -> String {
        let id = format!("mock-{}", self.next_id);
        self.next_id += 1;
        id
    }
}

impl ChatTransport for MockTransport {
    fn platform(&self) -> Platform {
        self.platform
    }

    fn connect(&mut self) -> Result<(), String> {
        self.connected = true;
        Ok(())
    }

    fn self_user_id(&self) -> Option<&str> {
        Some(&self.self_id)
    }

    fn next_event(&mut self) -> Option<InboundMessage> {
        self.inbound.pop_front()
    }

    fn post(&mut self, alert: &OutboundAlert) -> Result<String, String> {
        let id = self.mint_id();
        self.posts.push((id.clone(), alert.clone()));
        Ok(id)
    }

    fn reply(&mut self, to: &InboundMessage, text: &str) -> Result<String, String> {
        self.replies.push((to.id.clone(), text.to_string()));
        Ok(self.mint_id())
    }

    fn edit(&mut self, _channel_id: &str, message_id: &str, text: &str) -> Result<(), String> {
        self.edits.push((message_id.to_string(), text.to_string()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_records_and_mints_ids() {
        let mut t = MockTransport::new(Platform::Discord, "999");
        t.connect().unwrap();
        let alert = OutboundAlert { platform: Platform::Discord, channel_id: "1".into(), text: "hi".into(), pane_key: None };
        let a = t.post(&alert).unwrap();
        let msg: InboundMessage = serde_json::from_str(
            r#"{"platform":"discord","id":"m1","user_id":"u","channel_id":"c","text":"!help"}"#,
        )
        .unwrap();
        let b = t.reply(&msg, "help text").unwrap();
        assert_ne!(a, b);
        assert_eq!(t.replies_to("m1"), ["help text"]);
        assert_eq!(t.self_user_id(), Some("999"));
        assert!(msg.reply_to.is_none() && !msg.author_is_bot);
    }
}
