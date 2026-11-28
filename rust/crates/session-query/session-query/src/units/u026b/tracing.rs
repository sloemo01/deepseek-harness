//! One-shot session-lineage and event-relationship tracing helpers.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::config::{SessionQueryError, SessionQueryErrorCode, SessionQueryResult};
use super::surface::fold_surface;
use super::types::{
    SessionEvent, SessionEventRecord, SessionEventSurface, SessionEventTrace, SessionId,
    SessionLineageNode, SessionLineageTrace, SessionRecord, SessionSeq,
};

struct EventLogAnalysis {
    records: Vec<SessionEventRecord>,
    replaced_by: BTreeMap<SessionSeq, SessionSeq>,
    replaced_event_seqs: BTreeMap<SessionSeq, Vec<SessionSeq>>,
    current_seqs: Vec<SessionSeq>,
}

fn analyze_event_log(
    session_id: &str,
    events: &[SessionEvent],
) -> SessionQueryResult<EventLogAnalysis> {
    let folded = fold_surface(events)?;
    let current: HashSet<_> = folded.nodes.iter().copied().collect();
    let mut replaced_by = BTreeMap::new();
    let mut replaced_event_seqs = BTreeMap::new();
    for replacement in folded.replacements {
        replaced_event_seqs.insert(replacement.seq, replacement.shadowed_seqs.clone());
        for removed in replacement.shadowed_seqs {
            replaced_by.insert(removed, replacement.seq);
        }
    }
    let records = events
        .iter()
        .map(|event| SessionEventRecord {
            session_id: session_id.to_owned(),
            seq: event.seq,
            event_type: event.event_type.clone(),
            time: event.time,
            surface: if current.contains(&event.seq) {
                SessionEventSurface::Current
            } else if replaced_by.contains_key(&event.seq) {
                SessionEventSurface::Shadowed
            } else {
                SessionEventSurface::LogOnly
            },
        })
        .collect();
    Ok(EventLogAnalysis {
        records,
        replaced_by,
        replaced_event_seqs,
        current_seqs: folded.nodes,
    })
}

/// Classify a raw event log with one canonical surface fold.
pub fn event_records(
    session_id: &str,
    events: &[SessionEvent],
) -> SessionQueryResult<Vec<SessionEventRecord>> {
    analyze_event_log(session_id, events).map(|analysis| analysis.records)
}

/// Fold and return the current model surface after validating the whole log.
pub fn current_surface_events(
    session_id: &str,
    events: &[SessionEvent],
) -> SessionQueryResult<Vec<SessionEvent>> {
    let analysis = analyze_event_log(session_id, events)?;
    analysis
        .current_seqs
        .iter()
        .map(|seq| {
            events
                .get(*seq as usize)
                .filter(|event| event.seq == *seq && event.surface_op.is_some())
                .cloned()
                .ok_or_else(|| {
                    SessionQueryError::new(
                        format!(
                            "invalid session surface: current node {seq} is not a surface event"
                        ),
                        SessionQueryErrorCode::InvalidSurface,
                    )
                })
        })
        .collect()
}

/// Trace one target after one canonical surface fold and whole-log validation.
pub fn trace_event(
    session_id: &str,
    events: &[SessionEvent],
    seq: SessionSeq,
) -> SessionQueryResult<SessionEventTrace> {
    let target = events
        .get(seq as usize)
        .filter(|event| event.seq == seq)
        .ok_or_else(|| {
            SessionQueryError::new(
                format!("session \"{session_id}\" has no event at seq {seq}"),
                SessionQueryErrorCode::EventNotFound,
            )
        })?;
    let analysis = analyze_event_log(session_id, events)?;
    let mut replacement_chain = Vec::new();
    let mut replacement = analysis.replaced_by.get(&seq).copied();
    while let Some(next) = replacement {
        replacement_chain.push(next);
        replacement = analysis.replaced_by.get(&next).copied();
    }
    let derived_event_seqs = events
        .iter()
        .filter(|event| event.seq > seq && event.source_event_seqs.contains(&seq))
        .map(|event| event.seq)
        .collect();
    Ok(SessionEventTrace {
        target: analysis.records[seq as usize].clone(),
        replaced_by: analysis.replaced_by.get(&seq).copied(),
        replacement_chain,
        replaced_event_seqs: analysis
            .replaced_event_seqs
            .get(&seq)
            .cloned()
            .unwrap_or_default(),
        source_event_seqs: target.source_event_seqs.clone(),
        derived_event_seqs,
    })
}

fn clone_record(record: &SessionRecord) -> SessionRecord {
    record.clone()
}

fn build_descendants(
    children_by_parent: &HashMap<SessionId, Vec<SessionRecord>>,
    session_id: &SessionId,
) -> Vec<SessionLineageNode> {
    fn build_one(
        children_by_parent: &HashMap<SessionId, Vec<SessionRecord>>,
        record: &SessionRecord,
    ) -> SessionLineageNode {
        SessionLineageNode {
            session: clone_record(record),
            descendants: children_by_parent
                .get(&record.header.id)
                .into_iter()
                .flatten()
                .map(|child| build_one(children_by_parent, child))
                .collect(),
        }
    }
    children_by_parent
        .get(session_id)
        .into_iter()
        .flatten()
        .map(|child| build_one(children_by_parent, child))
        .collect()
}

/// Trace one target's known ancestry and recursively known descendants.
pub fn trace_session(
    records: &[SessionRecord],
    session_id: &SessionId,
) -> SessionQueryResult<SessionLineageTrace> {
    let by_id: HashMap<_, _> = records
        .iter()
        .map(|record| (record.header.id.clone(), record))
        .collect();
    let target = by_id
        .get(session_id)
        .ok_or_else(|| SessionQueryError::not_found(session_id))?;

    let mut ancestors = Vec::new();
    let mut ancestry_seen = HashSet::from([session_id.clone()]);
    let mut unresolved_parent_id = None;
    let mut parent_id = target.header.parent_session.clone();
    while let Some(id) = parent_id {
        if ancestry_seen.contains(&id) {
            return Err(SessionQueryError::new(
                format!("session lineage contains a cycle at \"{id}\""),
                SessionQueryErrorCode::InvalidLineage,
            ));
        }
        ancestry_seen.insert(id.clone());
        let Some(parent) = by_id.get(&id) else {
            unresolved_parent_id = Some(id);
            break;
        };
        ancestors.push((*parent).clone());
        parent_id = parent.header.parent_session.clone();
    }

    let mut children_by_parent: HashMap<SessionId, Vec<SessionRecord>> = HashMap::new();
    for record in records {
        if let Some(parent) = &record.header.parent_session {
            children_by_parent
                .entry(parent.clone())
                .or_default()
                .push(record.clone());
        }
    }
    for children in children_by_parent.values_mut() {
        children.sort_by(|a, b| {
            a.header
                .created_at
                .cmp(&b.header.created_at)
                .then_with(|| a.header.id.cmp(&b.header.id))
        });
    }
    let descendants = build_descendants(&children_by_parent, session_id);
    let complete = unresolved_parent_id.is_none();
    Ok(SessionLineageTrace {
        target: clone_record(target),
        ancestors: ancestors.clone(),
        descendants,
        complete,
        root: complete.then(|| {
            Box::new(
                ancestors
                    .last()
                    .cloned()
                    .unwrap_or_else(|| clone_record(target)),
            )
        }),
        unresolved_parent_id,
    })
}
