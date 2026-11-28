//! Client range access and type narrowing for aligned Session history records.

use crate::units::u003::events::SessionEventLikeEntry;
use crate::units::u003::wire::{SessionHistoryRecord, SessionWireEvent};

/// View validated wire records as Client event entries.
///
/// Rust cannot expose the zero-cost type-only cast TypeScript uses because the
/// two types have different transient branches. Durable records convert
/// one-for-one and preserve every wire field on their inner events.
pub fn history_entries(records: &[SessionHistoryRecord]) -> Vec<SessionEventLikeEntry> {
    records
        .iter()
        .map(|record| SessionEventLikeEntry::Event(record.event.clone()))
        .collect()
}

/// View durable window entries as history transport records again.
///
/// Transient rows are not durable input to this function. TypeScript encodes
/// that with the input type; Rust keeps the fallible boundary explicit rather
/// than silently dropping a row.
pub fn history_records(
    entries: &[SessionEventLikeEntry],
) -> Result<Vec<SessionHistoryRecord>, String> {
    entries
        .iter()
        .map(|entry| match entry {
            SessionEventLikeEntry::Event(event) => Ok(SessionHistoryRecord {
                event: event.clone(),
            }),
            SessionEventLikeEntry::Transient(_) => {
                Err("history_records requires durable event entries".to_owned())
            }
        })
        .collect()
}

/// Read the first logical sequence represented by one wire record.
pub fn history_record_first_seq(record: &SessionHistoryRecord) -> i64 {
    record.event.seq
}

/// Read the final logical sequence represented by one wire record.
pub fn history_record_last_seq(record: &SessionHistoryRecord) -> i64 {
    record.event.seq
}

/// Convenience conversion from one validated event envelope to its transport record.
pub fn history_record_for(event: SessionWireEvent) -> SessionHistoryRecord {
    SessionHistoryRecord { event }
}
