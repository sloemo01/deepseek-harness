//! Shared event metadata and semantic-document projection.

use std::collections::BTreeMap;

use super::extraction::extract_session_event_text;
use super::surface::fold_surface;
use super::types::{
    SessionEvent, SessionEventRecord, SessionEventSearchDocument, SessionEventSurface, SessionId,
    SessionSeq,
};

fn classify_surface(
    events: &[SessionEvent],
) -> super::config::SessionQueryResult<BTreeMap<SessionSeq, SessionEventSurface>> {
    let folded = fold_surface(events)?;
    let mut result = BTreeMap::new();
    for seq in &folded.nodes {
        result.insert(*seq, SessionEventSurface::Current);
    }
    for replacement in folded.replacements {
        for seq in replacement.shadowed_seqs {
            result.insert(seq, SessionEventSurface::Shadowed);
        }
    }
    Ok(result)
}

/// Project a raw log into lightweight surface-aware event records.
pub fn build_session_event_records(
    session_id: &SessionId,
    events: &[SessionEvent],
) -> super::config::SessionQueryResult<Vec<SessionEventRecord>> {
    let surface = classify_surface(events)?;
    Ok(events
        .iter()
        .map(|event| SessionEventRecord {
            session_id: session_id.clone(),
            seq: event.seq,
            event_type: event.event_type.clone(),
            time: event.time,
            surface: surface
                .get(&event.seq)
                .copied()
                .unwrap_or(SessionEventSurface::LogOnly),
        })
        .collect())
}

/// Build first-party semantic documents for one complete raw event log.
pub fn build_session_event_search_documents(
    session_id: &SessionId,
    events: &[SessionEvent],
) -> super::config::SessionQueryResult<Vec<SessionEventSearchDocument>> {
    let surface = classify_surface(events)?;
    let mut documents = Vec::new();
    for event in events {
        let text = extract_session_event_text(event);
        if text.is_empty() {
            continue;
        }
        documents.push(SessionEventSearchDocument {
            record: SessionEventRecord {
                session_id: session_id.clone(),
                seq: event.seq,
                event_type: event.event_type.clone(),
                time: event.time,
                surface: surface
                    .get(&event.seq)
                    .copied()
                    .unwrap_or(SessionEventSurface::LogOnly),
            },
            text,
        });
    }
    Ok(documents)
}
