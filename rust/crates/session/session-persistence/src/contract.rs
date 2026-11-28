//! Backend-shared storage validation contract: version gate, fail-closed event
//! vocabulary, create-header validation, and contiguous append checks.
//!
//! Matches `packages/session/session-persistence/src/storage-contract.ts`.

use crate::errors::{SessionLocation, SessionPersistenceError, session_format_version_refusal};
use dsh_core::events::{
    EventEnvelope, EventError, SESSION_FORMAT_VERSION, is_known_session_event_type,
    validate_event_sequence,
};
use dsh_core::ids::{SessionId, SessionLogOffset, SessionSeq};
use dsh_core::session_header::SessionHeader;

/// Refuse stored metadata not bound to the requested Session identity.
pub fn assert_stored_id(
    expected: &SessionId,
    meta: &SessionHeader,
) -> Result<(), SessionPersistenceError> {
    if &meta.id != expected {
        return Err(SessionPersistenceError::corruption(format!(
            "stored session identity mismatch: requested \"{}\", header contains \"{}\"",
            expected.as_str(),
            meta.id.as_str(),
        )));
    }
    Ok(())
}

/// Refuse a stored header whose format version is not the current logical version.
pub fn assert_version(
    id: &str,
    version: u64,
    location: Option<SessionLocation>,
) -> Result<(), SessionPersistenceError> {
    if version != u64::from(SESSION_FORMAT_VERSION) {
        return Err(SessionPersistenceError::format_unsupported(
            session_format_version_refusal(id, version),
            location,
        ));
    }
    Ok(())
}

/// Validate stored events fail-closed: unknown non-ignorable event types and
/// legacy `request/header` `"fallback"` reasons produce `FormatUnsupported`,
/// while structural or ordering defects produce `Corruption`.
pub fn validate_stored_events(
    meta: &SessionHeader,
    events: &[EventEnvelope],
    location: Option<SessionLocation>,
) -> Result<(), SessionPersistenceError> {
    for event in events {
        if !is_known_session_event_type(&event.kind) && event.ignorable != Some(true) {
            return Err(SessionPersistenceError::format_unsupported(
                format!(
                    "session \"{}\" contains event type \"{}\" (seq {}) unknown to this harness and not marked ignorable; refusing to interpret the log — it was likely written by a newer harness",
                    meta.id.as_str(),
                    event.kind,
                    event.seq.get(),
                ),
                location,
            ));
        }
        if event.kind == "request/header"
            && event
                .data
                .as_object()
                .and_then(|d| d.get("reason"))
                .and_then(|v| v.as_str())
                == Some("fallback")
        {
            return Err(SessionPersistenceError::format_unsupported(
                format!(
                    "session \"{}\" contains a request/header event (seq {}) with the unsupported legacy reason \"fallback\"; refusing to interpret the log — it was written by a retired pre-release harness",
                    meta.id.as_str(),
                    event.seq.get(),
                ),
                location,
            ));
        }
    }

    let start_seq = SessionSeq::try_from(0).expect("0 is a valid SessionSeq");
    validate_event_sequence(events, start_seq).map_err(|err| match err {
        EventError::UnknownRequired(_) | EventError::LegacyFallbackHeader { .. } => {
            SessionPersistenceError::format_unsupported(err.to_string(), location)
        }
        other => SessionPersistenceError::corruption(format!(
            "stored session \"{}\" failed validation: {other}",
            meta.id.as_str()
        )),
    })?;

    Ok(())
}

/// Validate a header and optional inherited event count passed to `create`.
pub fn validate_create_header(
    header: &SessionHeader,
    inherited_event_count: Option<SessionLogOffset>,
) -> Result<SessionLogOffset, SessionPersistenceError> {
    header
        .validate(None)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))?;
    if header.is_seeded && inherited_event_count.is_none() {
        return Err(SessionPersistenceError::InvalidArgument(
            "seeded session header requires an inherited event count".into(),
        ));
    }
    let cut = inherited_event_count.unwrap_or_default();
    if !header.is_seeded && cut.get() != 0 {
        return Err(SessionPersistenceError::InvalidArgument(
            "unseeded session header inherited event count must be 0".into(),
        ));
    }
    Ok(cut)
}

/// Refuse an append batch that does not contiguously continue `cursor`.
pub fn assert_contiguous(
    id: &SessionId,
    events: &[EventEnvelope],
    cursor: SessionLogOffset,
) -> Result<(), SessionPersistenceError> {
    for (index, event) in events.iter().enumerate() {
        let expected = cursor
            .get()
            .checked_add(index as u64)
            .ok_or_else(|| SessionPersistenceError::InvalidArgument("seq overflow".into()))?;
        if event.seq.get() != expected {
            return Err(SessionPersistenceError::InvalidArgument(format!(
                "append seq mismatch for \"{}\": expected {} at index {}, got {}",
                id.as_str(),
                expected,
                index,
                event.seq.get()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn refuses_unknown_required_and_accepts_ignorable() {
        let header = SessionHeader::new(SessionId::from("s1"), 1000);
        let unknown_required = EventEnvelope {
            kind: "future/event".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1000,
            data: json!({}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        assert!(matches!(
            validate_stored_events(&header, &[unknown_required], None),
            Err(SessionPersistenceError::FormatUnsupported { .. })
        ));

        let unknown_ignorable = EventEnvelope {
            kind: "future/event".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1000,
            data: json!({}),
            ignorable: Some(true),
            surface_op: None,
            source_event_seqs: None,
        };
        assert!(validate_stored_events(&header, &[unknown_ignorable], None).is_ok());
    }

    #[test]
    fn enforces_contiguous_append_and_direction_aware_version_refusal() {
        let id = SessionId::from("s1");
        let ev = EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(3).unwrap(),
            time: 1000,
            data: json!({"turn": 1}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        assert!(
            assert_contiguous(&id, &[ev.clone()], SessionLogOffset::try_from(3).unwrap()).is_ok()
        );
        assert!(assert_contiguous(&id, &[ev], SessionLogOffset::try_from(2).unwrap()).is_err());

        let newer = session_format_version_refusal("s1", 5);
        assert!(newer.contains("newer harness"));
        let older = session_format_version_refusal("s1", 2);
        assert!(older.contains("older than the supported"));
    }
}
