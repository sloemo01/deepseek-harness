//! Forwarded Remote Event frames (`$events` stream and `$events/result` RPC).

use serde_json::{Map, Value, json};

use crate::error::RemoteError;
use crate::ids::{RemoteEventAgentId, RemoteEventClientId, RemoteEventId};
use crate::json::{exact_keys, is_remote_json_value, only_keys};

/// Gateway-owned stream endpoint for forwarded Host events.
pub const REMOTE_EVENT_STREAM_ENDPOINT: &str = "$events";
/// Gateway-owned unary endpoint for a Client waterfall result.
pub const REMOTE_EVENT_RESULT_ENDPOINT: &str = "$events/result";

/// The sole valid `$events` open payload: `{ args: {} }`.
pub fn remote_event_stream_payload() -> Value {
    json!({ "args": {} })
}

/// Stable Host facts published with every Client event generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEventHostInfo {
    /// Host account home, used only to abbreviate displayed paths.
    pub home: String,
}

/// One item of the forwarded-event stream.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEventDownlinkFrame {
    Ready {
        client_id: RemoteEventClientId,
        host: RemoteEventHostInfo,
    },
    Emit {
        event: String,
        args: Vec<Value>,
    },
    Waterfall {
        event: String,
        event_id: RemoteEventId,
        agent_id: RemoteEventAgentId,
        request: Map<String, Value>,
    },
    Cancel {
        event_id: RemoteEventId,
    },
}

impl RemoteEventDownlinkFrame {
    /// The stream item value in TypeScript field order.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Ready { client_id, host } => {
                json!({ "type": "ready", "clientId": client_id, "host": { "home": host.home } })
            }
            Self::Emit { event, args } => json!({ "type": "emit", "event": event, "args": args }),
            Self::Waterfall {
                event,
                event_id,
                agent_id,
                request,
            } => json!({
                "type": "waterfall", "event": event, "eventId": event_id, "agentId": agent_id, "request": request,
            }),
            Self::Cancel { event_id } => json!({ "type": "cancel", "eventId": event_id }),
        }
    }
}

/// Validate a Host notification before broadcast.
pub fn emit_frame(event: &str, args: Vec<Value>) -> Result<RemoteEventDownlinkFrame, RemoteError> {
    if event.is_empty() {
        return Err(RemoteError::internal(
            "typert gateway: Remote event name must be a nonempty string",
        ));
    }
    if !args.iter().all(is_remote_json_value) {
        let name = crate::json::to_js_json(&Value::from(event));
        return Err(RemoteError::internal(format!(
            "typert gateway: Remote event {name} arguments are not lossless JSON data"
        )));
    }
    Ok(RemoteEventDownlinkFrame::Emit {
        event: event.to_owned(),
        args,
    })
}

/// Error fields retained when a Client listener rejects a Host waterfall.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEventRejection {
    pub name: String,
    pub message: String,
    pub code: Option<String>,
    pub details: Option<Value>,
}

impl RemoteEventRejection {
    /// Project a Remote failure to wire-safe rejection fields.
    pub fn project(error: &RemoteError) -> Self {
        Self {
            name: error.name.clone(),
            message: error.message.clone(),
            code: Some(error.code.clone()),
            details: Some(Value::Object(error.details.clone())),
        }
    }

    /// Recreate the rejection for the Host continuation.
    pub fn restore(&self) -> RemoteError {
        let details = match &self.details {
            Some(Value::Object(fields)) => fields.clone(),
            _ => Map::new(),
        };
        RemoteError {
            name: self.name.clone(),
            code: self.code.clone().unwrap_or_default(),
            message: self.message.clone(),
            details,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut fields = Map::new();
        fields.insert("name".to_owned(), Value::String(self.name.clone()));
        fields.insert("message".to_owned(), Value::String(self.message.clone()));
        if let Some(code) = &self.code {
            fields.insert("code".to_owned(), Value::String(code.clone()));
        }
        if let Some(details) = &self.details {
            fields.insert("details".to_owned(), details.clone());
        }
        Value::Object(fields)
    }

    fn parse(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        if !only_keys(fields, &["name", "message"], &["code", "details"]) {
            return None;
        }
        let name = fields
            .get("name")?
            .as_str()
            .filter(|name| !name.is_empty())?;
        let message = fields.get("message")?.as_str()?;
        let code = match fields.get("code") {
            None => None,
            Some(code) => Some(code.as_str()?.to_owned()),
        };
        let details = match fields.get("details") {
            None => None,
            Some(details) => Some(details.clone())
                .filter(is_remote_json_value)
                .map(Some)?,
        };
        Some(Self {
            name: name.to_owned(),
            message: message.to_owned(),
            code,
            details,
        })
    }
}

/// Client response outcome for one scoped Remote Event delivery.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEventOutcome {
    Next,
    /// `None` is a result without `value`.
    Result(Option<Value>),
    Rejected(RemoteEventRejection),
}

/// `$events/result` arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEventResult {
    pub client_id: RemoteEventClientId,
    pub event_id: RemoteEventId,
    pub outcome: RemoteEventOutcome,
}

const INVALID_RESULT: &str = "api gateway: invalid Remote event result";

impl RemoteEventResult {
    /// Parse untrusted result arguments.
    pub fn parse(value: &Value) -> Result<Self, RemoteError> {
        Self::parse_inner(value).ok_or_else(|| RemoteError::internal(INVALID_RESULT))
    }

    /// Parse a `$events/result` payload of exactly `{ args: {...} }`.
    pub fn parse_payload(payload: &Value) -> Result<Self, RemoteError> {
        let args = payload
            .as_object()
            .filter(|fields| fields.len() == 1)
            .and_then(|fields| fields.get("args"))
            .filter(|args| args.is_object())
            .ok_or_else(|| {
                RemoteError::internal("typert gateway: Remote event result requires exactly one plain-object args field")
            })?;
        Self::parse(args)
    }

    fn parse_inner(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        if !exact_keys(fields, &["clientId", "eventId", "outcome"]) {
            return None;
        }
        let client_id = RemoteEventClientId::parse(fields["clientId"].as_str()?)?;
        let event_id = RemoteEventId::parse(fields["eventId"].as_str()?)?;
        let outcome = fields["outcome"].as_object()?;
        let outcome = match outcome.get("kind").and_then(Value::as_str)? {
            "next" if exact_keys(outcome, &["kind"]) => RemoteEventOutcome::Next,
            "result" if exact_keys(outcome, &["kind"]) => RemoteEventOutcome::Result(None),
            "result"
                if exact_keys(outcome, &["kind", "value"])
                    && is_remote_json_value(&outcome["value"]) =>
            {
                RemoteEventOutcome::Result(Some(outcome["value"].clone()))
            }
            "rejected" if exact_keys(outcome, &["kind", "error"]) => {
                RemoteEventOutcome::Rejected(RemoteEventRejection::parse(&outcome["error"])?)
            }
            _ => return None,
        };
        Some(Self {
            client_id,
            event_id,
            outcome,
        })
    }

    pub fn to_value(&self) -> Value {
        let outcome = match &self.outcome {
            RemoteEventOutcome::Next => json!({ "kind": "next" }),
            RemoteEventOutcome::Result(None) => json!({ "kind": "result" }),
            RemoteEventOutcome::Result(Some(value)) => json!({ "kind": "result", "value": value }),
            RemoteEventOutcome::Rejected(error) => {
                json!({ "kind": "rejected", "error": error.to_value() })
            }
        };
        json!({ "clientId": self.client_id, "eventId": self.event_id, "outcome": outcome })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::to_js_json;

    #[test]
    fn downlink_frames_keep_field_order() {
        let frame = RemoteEventDownlinkFrame::Waterfall {
            event: "interaction/ask".into(),
            event_id: RemoteEventId::new_unchecked("e"),
            agent_id: RemoteEventAgentId::new_unchecked("a"),
            request: Map::new(),
        };
        assert_eq!(
            to_js_json(&frame.to_value()),
            r#"{"type":"waterfall","event":"interaction/ask","eventId":"e","agentId":"a","request":{}}"#
        );
        assert!(emit_frame("", vec![]).is_err());
    }

    #[test]
    fn results_parse_strictly_and_round_trip() {
        let value = json!({"clientId": "c", "eventId": "e", "outcome": {"kind": "rejected", "error": {"name": "Error", "message": "no", "code": "x"}}});
        let result = RemoteEventResult::parse(&value).unwrap();
        assert_eq!(result.to_value(), value);
        let RemoteEventOutcome::Rejected(rejection) = &result.outcome else {
            panic!()
        };
        assert_eq!(rejection.restore().code, "x");
        for bad in [
            json!({"clientId": "", "eventId": "e", "outcome": {"kind": "next"}}),
            json!({"clientId": "c", "eventId": "e", "outcome": {"kind": "next", "value": 1}}),
            json!({"clientId": "c", "eventId": "e", "outcome": {"kind": "rejected", "error": {"name": "", "message": ""}}}),
            json!({"clientId": "c", "eventId": "e", "outcome": {"kind": "next"}, "x": 1}),
        ] {
            assert_eq!(
                RemoteEventResult::parse(&bad).unwrap_err().message,
                INVALID_RESULT
            );
        }
        assert!(RemoteEventResult::parse_payload(&json!({"args": value})).is_ok());
    }
}
