use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{
    SessionFormatEvent, SessionFormatJsonObject, session_format_count, session_format_safe_integer,
    unsupported_migration,
};

pub fn format_error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

pub fn refusal(message: impl Into<String>) -> SessionFormatError {
    unsupported_migration(message.into())
}

pub fn object<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    value
        .as_object()
        .ok_or_else(|| format_error(format!("{label} must be an object")))
}

pub fn event_type(event: &SessionFormatEvent) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

pub fn event_seq(event: &SessionFormatEvent) -> u64 {
    event.get("seq").and_then(Value::as_u64).unwrap_or(0)
}

pub fn event_time(event: &SessionFormatEvent) -> i64 {
    event
        .get("time")
        .and_then(Value::as_i64)
        .or_else(|| {
            event
                .get("time")
                .and_then(Value::as_u64)
                .and_then(|v| i64::try_from(v).ok())
        })
        .unwrap_or(0)
}

pub fn event_data(event: &SessionFormatEvent) -> SessionFormatJsonObject {
    event
        .get("data")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub fn make_event(kind: &str, seq: u64, time: i64, data: Value) -> SessionFormatEvent {
    let mut event = SessionFormatEvent::new();
    event.insert("type".into(), json!(kind));
    event.insert("seq".into(), json!(seq));
    event.insert("time".into(), json!(time));
    event.insert("data".into(), data);
    event
}

pub fn count(value: Option<&Value>, label: &str) -> Result<u64, SessionFormatError> {
    session_format_count(value.unwrap_or(&Value::Null), label)
}

pub fn integer(value: Option<&Value>, label: &str) -> Result<i64, SessionFormatError> {
    session_format_safe_integer(value.unwrap_or(&Value::Null), label)
}

pub fn string<'a>(value: &'a Value, label: &str) -> Result<&'a str, SessionFormatError> {
    value
        .as_str()
        .ok_or_else(|| format_error(format!("{label} must be a string")))
}

pub fn nonempty_string<'a>(value: &'a Value, label: &str) -> Result<&'a str, SessionFormatError> {
    let value = string(value, label)?;
    if value.is_empty() {
        return Err(format_error(format!("{label} must be a nonempty string")));
    }
    Ok(value)
}

pub fn exact_keys(
    record: &SessionFormatJsonObject,
    required: &[&str],
    optional: &[&str],
    label: &str,
) -> Result<(), SessionFormatError> {
    for key in required {
        if !record.contains_key(*key) {
            return Err(format_error(format!("{label} lacks required field {key}")));
        }
    }
    for key in record.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(format_error(format!("{label} has unexpected field {key}")));
        }
    }
    Ok(())
}

pub fn is_object(value: &Value) -> bool {
    value.is_object()
}
