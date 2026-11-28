//! Create-header and append-batch materialization, porting
//! `materializeCreateHeader` / `materializeAppendBatch` from
//! `packages/session/session-persistence/src/storage-contract.ts`.
//!
//! The TypeScript contract: validate and deep-snapshot the caller's value in
//! one traversal so the checked value is exactly the value persisted — a
//! check followed by a copy could reread accessors into a different record.
//!
//! In Rust the inputs are typed structs rather than arbitrary object graphs,
//! so most of the TypeScript walker's rejection surface (getters, cycles,
//! non-plain prototypes, symbol keys, functions) is excluded by construction.
//! What survives the port:
//!
//! - `createdAt` must be a non-negative safe integer. The `u64` type already
//!   excludes negatives; the safe-integer ceiling is checked here because the
//!   log format is shared with JavaScript consumers.
//! - Event payloads (`data`, `surfaceOp`, `sourceEventSeqs`) cross into a
//!   JSON document consumed by both harnesses, so every integer inside them
//!   must round-trip through JavaScript number semantics.
//!
//! Failure mapping: the TypeScript contract throws `TypeError` — a caller bug
//! rejected before any backend work. [`SessionPersistenceError::InvalidArgument`]
//! is the seam's caller-bug failure and carries the exact oracle messages.

use crate::errors::SessionPersistenceError;
use crate::units::u034c::json_snapshot::is_lossless_json_value;
use dsh_core::events::EventEnvelope;
use dsh_core::ids::MAX_SAFE_INTEGER;
use dsh_core::session_header::SessionHeader;

/// Exact oracle message for a non-lossless header.
const HEADER_NOT_LOSSLESS: &str = "session metadata must be losslessly JSON-serializable";
/// Exact oracle message for an invalid `createdAt`.
const HEADER_BAD_CREATED_AT: &str =
    "session metadata createdAt must be a non-negative safe integer";
/// Exact oracle message for a non-lossless append batch.
const BATCH_NOT_LOSSLESS: &str = "session event batch is not losslessly JSON-serializable because it contains non-JSON-serializable data";

/// Validate and deep-snapshot a header passed to `create` in one traversal.
///
/// Returns the detached header. The typed input is always JSON-serializable,
/// so the lossless-JSON refusal can only fire for numeric-range loss in
/// persisted metadata; the `createdAt` check mirrors the oracle exactly.
pub fn materialize_create_header(
    header: &SessionHeader,
) -> Result<SessionHeader, SessionPersistenceError> {
    if header.created_at > MAX_SAFE_INTEGER {
        return Err(SessionPersistenceError::InvalidArgument(
            HEADER_BAD_CREATED_AT.into(),
        ));
    }
    if let Some(depth) = header.delegation_depth
        && depth > MAX_SAFE_INTEGER
    {
        return Err(SessionPersistenceError::InvalidArgument(
            HEADER_NOT_LOSSLESS.into(),
        ));
    }
    Ok(header.clone())
}

/// Validate and deep-snapshot one append batch in a single pass, so the
/// checked value is exactly the value persisted.
///
/// Every event's JSON-visible payload is validated for round-trip lossless
/// serializability; the detached batch is returned in input order.
pub fn materialize_append_batch(
    events: &[EventEnvelope],
) -> Result<Vec<EventEnvelope>, SessionPersistenceError> {
    for event in events {
        // seq is a branded safe integer by construction; time is validated at
        // adoption, not here — materializeAppendBatch checks only lossless
        // JSON serializability, exactly as in the oracle.
        if !is_lossless_json_value(&event.data)
            || event
                .surface_op
                .as_ref()
                .is_some_and(|op| !is_lossless_json_value(op))
            || event
                .source_event_seqs
                .as_ref()
                .is_some_and(|seqs| !is_lossless_json_value(seqs))
        {
            return Err(SessionPersistenceError::InvalidArgument(
                BATCH_NOT_LOSSLESS.into(),
            ));
        }
    }
    Ok(events.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::{SessionId, SessionSeq};
    use serde_json::json;

    fn event(data: serde_json::Value) -> EventEnvelope {
        EventEnvelope {
            kind: "user/message".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1000,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    #[test]
    fn materialize_create_header_detaches_and_validates_created_at() {
        let mut header = SessionHeader::new(SessionId::from("s1"), 1000);
        let snapshot = materialize_create_header(&header).unwrap();
        assert_eq!(snapshot, header);

        header.created_at = MAX_SAFE_INTEGER + 1;
        let err = materialize_create_header(&header).unwrap_err();
        assert!(matches!(err, SessionPersistenceError::InvalidArgument(_)));
        assert_eq!(err.to_string(), HEADER_BAD_CREATED_AT);
    }

    #[test]
    fn materialize_create_header_refuses_out_of_range_delegation_depth() {
        let mut header = SessionHeader::new(SessionId::from("s1"), 1000);
        header.delegation_depth = Some(MAX_SAFE_INTEGER + 1);
        let err = materialize_create_header(&header).unwrap_err();
        assert_eq!(err.to_string(), HEADER_NOT_LOSSLESS);
    }

    #[test]
    fn materialize_append_batch_accepts_lossless_batches_detached() {
        let batch = vec![
            event(json!({"role": "user", "content": "hi"})),
            EventEnvelope {
                seq: SessionSeq::try_from(1).unwrap(),
                ..event(json!({}))
            },
        ];
        let snapshot = materialize_append_batch(&batch).unwrap();
        assert_eq!(snapshot, batch);
    }

    #[test]
    fn materialize_append_batch_refuses_lossy_payloads() {
        let batch = vec![event(json!({"big": MAX_SAFE_INTEGER + 1}))];
        let err = materialize_append_batch(&batch).unwrap_err();
        assert_eq!(err.to_string(), BATCH_NOT_LOSSLESS);

        let mut lossy_surface = event(json!({}));
        lossy_surface.surface_op = Some(json!(MAX_SAFE_INTEGER + 1));
        assert!(materialize_append_batch(&[lossy_surface]).is_err());

        let mut lossy_sources = event(json!({}));
        lossy_sources.source_event_seqs = Some(json!([MAX_SAFE_INTEGER + 1]));
        assert!(materialize_append_batch(&[lossy_sources]).is_err());
    }
}
