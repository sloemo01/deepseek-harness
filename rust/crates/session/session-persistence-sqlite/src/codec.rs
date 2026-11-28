//! SQLite logical Session header and event JSON codecs.
//!
//! Matches `packages/session/session-persistence-sqlite/src/codec.ts`:
//! logical events keep flat `sourceEventSeqs` arrays (never JSONL ranges).

use dsh_core::events::{EventEnvelope, EventError, validate_v4_row_admission};
use dsh_core::ids::SessionLogOffset;
use dsh_core::session_header::{SessionHeader, SessionHeaderError, validate_session_header_value};
use dsh_session_session_persistence::{
    SessionPersistenceError, session_format_version_refusal, validate_create_header,
};
use serde_json::Value;

/// Validate and serialize a logical `SessionHeader` for SQLite `traces.header` JSON storage.
pub fn encode_header_json(
    header: &SessionHeader,
    inherited_event_count: Option<SessionLogOffset>,
) -> Result<String, SessionPersistenceError> {
    let _ = validate_create_header(header, inherited_event_count)?;
    let mut normalized = header.clone();
    if normalized.delegation_depth.is_none() {
        normalized.delegation_depth = Some(0);
    }
    serde_json::to_string(&normalized)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))
}

/// Decode and validate a logical `SessionHeader` from SQLite `traces.header` JSON.
pub fn decode_header_json(raw: &str) -> Result<SessionHeader, SessionPersistenceError> {
    let parsed: Value = serde_json::from_str(raw).map_err(|err| {
        SessionPersistenceError::corruption(format!("invalid SQLite session header JSON: {err}"))
    })?;
    let mut header = validate_session_header_value(&parsed, None).map_err(|err| match err {
        SessionHeaderError::UnsupportedVersion { id, actual, .. } => {
            SessionPersistenceError::format_unsupported(
                session_format_version_refusal(id.as_deref().unwrap_or("<unknown>"), actual),
                None,
            )
        }
        other => SessionPersistenceError::corruption(other.to_string()),
    })?;
    if header.delegation_depth.is_none() {
        header.delegation_depth = Some(0);
    }
    Ok(header)
}

/// Serialize one logical `EventEnvelope` for SQLite frame storage (no JSONL range encoding).
pub fn encode_event_json(event: &EventEnvelope) -> Result<String, SessionPersistenceError> {
    serde_json::to_string(event)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))
}

/// Decode one logical `EventEnvelope` from a SQLite frame line, enforcing V4 admission.
pub fn decode_event_json(raw: &str) -> Result<EventEnvelope, SessionPersistenceError> {
    let value: Value = serde_json::from_str(raw).map_err(|err| {
        SessionPersistenceError::corruption(format!("invalid SQLite event JSON: {err}"))
    })?;
    if let Err(err) = validate_v4_row_admission(&value) {
        return Err(match err {
            EventError::UnknownRequired(_) | EventError::LegacyFallbackHeader { .. } => {
                SessionPersistenceError::format_unsupported(err.to_string(), None)
            }
            other => SessionPersistenceError::corruption(other.to_string()),
        });
    }
    serde_json::from_value(value).map_err(|err| {
        SessionPersistenceError::corruption(format!("invalid SQLite event envelope: {err}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::{SessionId, SessionSeq};
    use serde_json::json;

    #[test]
    fn round_trips_header_and_flat_event_json() {
        let header = SessionHeader::new(SessionId::from("s1"), 1725000000000);
        let raw_header = encode_header_json(&header, None).unwrap();
        let decoded_header = decode_header_json(&raw_header).unwrap();
        assert_eq!(decoded_header.delegation_depth, Some(0));
        assert_eq!(decoded_header.id, header.id);

        let ev = EventEnvelope {
            kind: "user/message".into(),
            seq: SessionSeq::try_from(3).unwrap(),
            time: 100,
            data: json!({"content": "hi"}),
            ignorable: None,
            surface_op: Some(json!({"op": "replace", "startSeq": 0, "endSeq": 2})),
            source_event_seqs: Some(json!([0, 1, 2])),
        };
        let raw_ev = encode_event_json(&ev).unwrap();
        // SQLite never range-encodes sourceEventSeqs.
        assert!(raw_ev.contains("[0,1,2]"));
        assert_eq!(decode_event_json(&raw_ev).unwrap(), ev);
    }
}
