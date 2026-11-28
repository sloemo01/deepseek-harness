//! Exact durable relay-message shape constructed by `session_send_message`.

use dsh_core::ids::SessionId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Provider-neutral content blocks needed by this text-only tool.
///
/// The variant serialization is the harness-wide content wire shape. The tool
/// intentionally exposes no attachment constructors: the oracle accepts and
/// relays text only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// The `agent-message` source declared by the subagent package.
///
/// `kind` and `form` are private because this unit may mint only the relay
/// form. `senderSessionId` remains exact durable JSON through serde.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessageSource {
    #[serde(rename = "kind")]
    kind: String,
    form: String,
    #[serde(rename = "senderSessionId")]
    pub sender_session_id: SessionId,
}

impl AgentMessageSource {
    pub fn relay(sender_session_id: SessionId) -> Self {
        Self {
            kind: "agent-message".to_owned(),
            form: "relay".to_owned(),
            sender_session_id,
        }
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn form(&self) -> &str {
        &self.form
    }
}

/// User-role steering message accepted by an ordinary Session inbox.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayUserMessage {
    pub id: String,
    pub role: String,
    pub content: Vec<ContentBlock>,
    pub source: AgentMessageSource,
}

impl RelayUserMessage {
    pub fn message_id(&self) -> &str {
        &self.id
    }
}

/// Construct the exact two-block message the TypeScript `createUserMessage`
/// call produces, including its fresh UUID identity and unchanged body text.
pub fn create_relay_user_message(caller: &SessionId, message: &str) -> RelayUserMessage {
    RelayUserMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".to_owned(),
        content: vec![
            ContentBlock::text(format!("Session {caller} sent a message: ")),
            ContentBlock::text(message),
        ],
        source: AgentMessageSource::relay(caller.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn relay_message_serializes_to_the_durable_v4_shape() {
        let caller = SessionId::from("sender");
        let message = create_relay_user_message(&caller, "  Keep whitespace.  ");
        let wire = serde_json::to_value(&message).unwrap();
        assert_eq!(wire["role"], json!("user"));
        assert_eq!(
            wire["source"],
            json!({
                "kind": "agent-message",
                "form": "relay",
                "senderSessionId": "sender",
            })
        );
        assert_eq!(
            wire["content"],
            json!([
                { "type": "text", "text": "Session sender sent a message: " },
                { "type": "text", "text": "  Keep whitespace.  " },
            ])
        );
        assert!(uuid::Uuid::parse_str(&message.id).is_ok());
    }
}
