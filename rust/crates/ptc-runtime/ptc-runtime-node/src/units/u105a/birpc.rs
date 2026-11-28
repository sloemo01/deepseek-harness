//! birpc-compatible newline JSON message codec used on the PTC control pipe.
//!
//! birpc uses single-character fields to keep worker control frames small:
//! `t` is `q` for a call and `s` for settlement, `i` the correlation id,
//! `m` the method, `a` positional arguments, `r` the result, and `e` a
//! rejection. Event calls omit `i`. Error objects cross the wire only as their
//! diagnostic message; the peer reconstructs an Error-like failure.

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum BirpcMessage {
    Call {
        id: u64,
        method: String,
        args: Vec<Value>,
    },
    Event {
        method: String,
        args: Vec<Value>,
    },
    Result {
        id: u64,
        value: Value,
    },
    Rejection {
        id: u64,
        message: String,
    },
}

fn args_of(message: &Value) -> Option<Vec<Value>> {
    match message.get("a") {
        Some(Value::Array(args)) => Some(args.clone()),
        _ => None,
    }
}

/// Decode one already-framed JSON object. Unknown message shapes are protocol
/// failures, never silently ignored.
pub fn decode_birpc_message(line: &str) -> Result<BirpcMessage, String> {
    let message = serde_json::from_str::<Value>(line)
        .map_err(|error| format!("invalid RPC JSON: {error}"))?;
    if !message.is_object() {
        return Err("RPC message is not an object".into());
    }
    match message.get("t").and_then(Value::as_str) {
        Some("q") => {
            let method = message
                .get("m")
                .and_then(Value::as_str)
                .ok_or("RPC call is missing its method")?
                .to_owned();
            let args = args_of(&message).ok_or("RPC call arguments are not an array")?;
            if let Some(id) = message.get("i").and_then(Value::as_u64) {
                Ok(BirpcMessage::Call { id, method, args })
            } else {
                Ok(BirpcMessage::Event { method, args })
            }
        }
        Some("s") => {
            let id = message
                .get("i")
                .and_then(Value::as_u64)
                .ok_or("RPC settlement is missing its id")?;
            if let Some(error) = message.get("e") {
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown remote error")
                    .to_owned();
                Ok(BirpcMessage::Rejection { id, message })
            } else if let Some(value) = message.get("r") {
                Ok(BirpcMessage::Result {
                    id,
                    value: value.clone(),
                })
            } else {
                Err("RPC settlement has neither result nor error".into())
            }
        }
        _ => Err("RPC message has an unknown type".into()),
    }
}

pub fn encode_call(id: u64, method: &str, args: &[Value]) -> Value {
    json!({"t":"q","i":id,"m":method,"a":args})
}

pub fn encode_event(method: &str, args: &[Value]) -> Value {
    json!({"t":"q","m":method,"a":args})
}

pub fn encode_result(id: u64, value: &Value) -> Value {
    json!({"t":"s","i":id,"r":value})
}

/// Error values intentionally reduce to `{message}` because JavaScript Error
/// fields do not survive JSON serialization.
pub fn encode_rejection(id: u64, message: &str) -> Value {
    json!({"t":"s","i":id,"e":{"message":message}})
}

/// Return the wire names this endpoint may invoke as notifications. A remote
/// method not in this set requires a settlement response.
pub fn is_event_method<'a>(event_names: impl IntoIterator<Item = &'a str>, method: &str) -> bool {
    event_names.into_iter().any(|event| event == method)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birpc_wire_shape_is_exact_and_round_trips() {
        let call = encode_call(7, "run", &[json!("cwd"), json!({"code":"1"})]);
        assert_eq!(
            serde_json::to_string(&call).unwrap(),
            "{\"t\":\"q\",\"i\":7,\"m\":\"run\",\"a\":[\"cwd\",{\"code\":\"1\"}]}"
        );
        assert_eq!(
            decode_birpc_message(&serde_json::to_string(&call).unwrap()).unwrap(),
            BirpcMessage::Call {
                id: 7,
                method: "run".into(),
                args: vec![json!("cwd"), json!({"code":"1"})],
            }
        );
    }

    #[test]
    fn events_omit_ids_and_rejections_reduce_errors() {
        assert_eq!(
            decode_birpc_message(&serde_json::to_string(&encode_event("revoke", &[])).unwrap())
                .unwrap(),
            BirpcMessage::Event {
                method: "revoke".into(),
                args: vec![],
            }
        );
        assert_eq!(
            decode_birpc_message(&serde_json::to_string(&encode_rejection(3, "canceled")).unwrap())
                .unwrap(),
            BirpcMessage::Rejection {
                id: 3,
                message: "canceled".into(),
            }
        );
    }
}
