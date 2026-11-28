//! Shared Session history pagination, address validation, and wire conversion.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::wire::{
    SessionAddress, SessionEventEntry, SessionEventsPage, SessionFormatStatus,
    SessionHistoryRecord, SessionOrigin, SessionPageRequest, SessionTurnWindow, SessionWireEvent,
    SessionWireHeader,
};
use dsh_prelude::serde_json::{Value, json};

/// Validate an external history window.
pub fn validate_history_window(
    max_messages: Option<usize>,
    turn_window: Option<SessionTurnWindow>,
) -> RemoteResult<()> {
    if max_messages == Some(0) {
        return Err(RemoteError::bad_request(
            "maxMessages must be a positive safe integer",
        ));
    }
    if let Some(window) = turn_window {
        let maximum = max_messages.unwrap_or(crate::units::u002::wire::DEFAULT_MAX_MESSAGES);
        if window.min_messages == 0 || window.min_messages > maximum {
            return Err(RemoteError::bad_request(
                "turnWindow.minMessages must be a positive safe integer no greater than maxMessages",
            ));
        }
        if window.min_turns == 0 {
            return Err(RemoteError::bad_request(
                "turnWindow.minTurns must be a positive safe integer",
            ));
        }
    }
    Ok(())
}

/// Validate cursor fields and resolve the default message budget.
pub fn resolve_history_request(
    request: &SessionPageRequest,
) -> RemoteResult<(i64, Option<usize>, usize)> {
    if let Some(through_seq) = request.through_seq {
        if through_seq < -1 {
            return Err(RemoteError::bad_request(
                "throughSeq must be an integer greater than or equal to -1",
            ));
        }
    }
    if let Some(before_seq) = request.before_seq {
        if before_seq < 0 {
            return Err(RemoteError::bad_request(
                "beforeSeq must be a non-negative safe integer",
            ));
        }
    }
    validate_history_window(request.max_messages, request.turn_window)?;
    Ok((
        request.through_seq.unwrap_or(i64::MAX),
        request.before_seq.map(|value| value as usize),
        request
            .max_messages
            .unwrap_or(crate::units::u002::wire::DEFAULT_MAX_MESSAGES),
    ))
}

/// Reject an address that does not match the observed Session.
pub fn validate_address(
    address: &SessionAddress,
    header: &SessionWireHeader,
    inherited_event_count: usize,
    projections: Option<&crate::units::u002::wire::JsonMap>,
) -> RemoteResult<()> {
    match address {
        SessionAddress::Session { .. } => {
            if header.origin == Some(SessionOrigin::Subagent) {
                return Err(RemoteError::new(
                    "session/agent-busy",
                    "subagent Sessions require their durable parent address",
                    json!({ "reason": "use subagent delivery for this child session" }),
                ));
            }
            Ok(())
        }
        SessionAddress::Subagent {
            parent_session_id,
            child_session_id,
            mode,
        } => {
            if header.origin != Some(SessionOrigin::Subagent)
                || header.parent_session.as_ref() != Some(parent_session_id)
            {
                return Err(RemoteError::new(
                    "subagent/unauthorized",
                    "subagent does not belong to the supplied parent",
                    json!({ "childSessionId": child_session_id }),
                ));
            }
            let identity = projections.and_then(|values| values.get("subagent"));
            if identity == Some(&Value::Null) {
                return Err(RemoteError::new(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is corrupt",
                    json!({
                        "parentSessionId": parent_session_id,
                        "childSessionId": child_session_id,
                        "reason": "corrupt",
                    }),
                ));
            }
            let Some(identity) = identity.and_then(Value::as_object) else {
                return Err(RemoteError::new(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is unavailable",
                    json!({
                        "parentSessionId": parent_session_id,
                        "childSessionId": child_session_id,
                        "reason": "unsupported",
                    }),
                ));
            };
            let seq = identity.get("seq").and_then(Value::as_i64).unwrap_or(-1);
            if seq < inherited_event_count as i64 {
                return Err(RemoteError::new(
                    "subagent/catalog-diagnostic",
                    "subagent descriptor is unavailable",
                    json!({
                        "parentSessionId": parent_session_id,
                        "childSessionId": child_session_id,
                        "reason": "unsupported",
                    }),
                ));
            }
            let identity_mode = identity
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let requested_mode = match mode {
                crate::units::u002::wire::SubagentMode::OneShot => "one-shot",
                crate::units::u002::wire::SubagentMode::Continuable => "continuable",
                crate::units::u002::wire::SubagentMode::Unknown => "unknown",
            };
            if requested_mode != "unknown" && identity_mode != requested_mode {
                return Err(RemoteError::new(
                    "subagent/unauthorized",
                    "subagent mode does not match the supplied address",
                    json!({ "childSessionId": child_session_id }),
                ));
            }
            Ok(())
        }
    }
}

/// Reject a missing Session using its address-specific error.
pub fn reject_not_found(address: &SessionAddress) -> RemoteError {
    match address {
        SessionAddress::Session { session_id } => RemoteError::session_not_found(session_id),
        SessionAddress::Subagent {
            parent_session_id,
            child_session_id,
            ..
        } => RemoteError::new(
            "subagent/not-found",
            "subagent is unavailable",
            json!({
                "parentSessionId": parent_session_id,
                "childSessionId": child_session_id,
            }),
        ),
    }
}

/// Cut one message-aligned backwards page from a contiguous event prefix.
pub fn paginate(
    events: &[SessionWireEvent],
    before_seq: Option<usize>,
    max_messages: usize,
    through_seq: i64,
    turn_window: Option<SessionTurnWindow>,
) -> (Vec<SessionWireEvent>, bool) {
    let through_end = if through_seq < 0 {
        0usize
    } else {
        through_seq as usize + 1
    };
    let end = through_end
        .min(before_seq.unwrap_or(through_end))
        .min(events.len());
    let mut count = 0usize;
    let mut turns = 0usize;
    let mut cut = 0usize;
    for index in (0..end).rev() {
        let event = &events[index];
        if let Some(window) = turn_window {
            if event.event_type == "turn/start" {
                turns += 1;
                if count >= window.min_messages && turns >= window.min_turns {
                    cut = index;
                    break;
                }
            }
        }
        if !matches!(
            event.event_type.as_str(),
            "user/message" | "assistant/message"
        ) || !event.is_append_surface_event()
        {
            continue;
        }
        count += 1;
        let mut group_start = event.seq as usize;
        for source in event.source_seqs() {
            if source >= 0 && (source as usize) < group_start {
                group_start = source as usize;
            }
        }
        if count >= max_messages {
            cut = group_start;
            break;
        }
    }
    (events[cut..end].to_vec(), cut > 0)
}

/// Convert a committed event to its wire entry.
pub fn entry_for(event: &SessionWireEvent) -> SessionEventEntry {
    SessionEventEntry::event(event.clone())
}

/// Encode one bounded logical page without changing its pagination cut.
pub fn page_records(events: &[SessionWireEvent]) -> Vec<SessionHistoryRecord> {
    events.iter().map(entry_for).collect()
}

/// Convert a borrowed exact observation to one page.
pub fn history_page(
    events: &[SessionWireEvent],
    cursor: i64,
    request: &SessionPageRequest,
) -> RemoteResult<SessionEventsPage> {
    let (_, before_seq, max_messages) = resolve_history_request(request)?;
    let cut = match request.through_seq {
        None => cursor,
        Some(-1) => -1,
        Some(value) => value,
    };
    if cut > cursor {
        return Err(RemoteError::bad_request(format!(
            "session history cut {cut} exceeds {cursor}"
        )));
    }
    let (page_events, has_more) =
        paginate(events, before_seq, max_messages, cut, request.turn_window);
    Ok(SessionEventsPage {
        cursor: cut,
        records: page_records(&page_events),
        has_more,
    })
}

/// Resolve the omitted-`atSeq` default to the latest completed-turn prefix,
/// including standalone events before the next turn begins.
pub fn latest_completed_prefix_boundary(events: &[SessionWireEvent]) -> Option<i64> {
    let last_turn_end = events
        .iter()
        .rposition(|event| event.event_type == "turn/end")?;
    let mut boundary = events[last_turn_end].seq;
    for next in events.iter().skip(boundary as usize + 1) {
        if next.event_type == "turn/start"
            || (next.event_type == "user/message"
                && next.surface_op.as_ref().and_then(Value::as_str) == Some("append"))
            || next.event_type == "agent/inbox/spliced"
        {
            break;
        }
        boundary = next.seq;
    }
    Some(boundary)
}

/// Read bounded committed assistant messages through a stopping cursor.
pub fn assistant_output(
    events: &[SessionWireEvent],
    after_seq: i64,
    through_seq: i64,
    max_messages: usize,
) -> (Vec<SessionHistoryRecord>, bool) {
    let mut records = Vec::new();
    let mut truncated = false;
    let mut index = through_seq.min(events.len() as i64 - 1);
    while index > after_seq && index >= 0 {
        let event = &events[index as usize];
        if event.event_type == "assistant/message" && event.is_append_surface_event() {
            if records.len() == max_messages {
                truncated = true;
                break;
            }
            records.push(entry_for(event));
        }
        index -= 1;
    }
    (records, truncated)
}

/// Cold row format status helper retained for integration adapters.
pub fn format_status_is_current(status: Option<SessionFormatStatus>) -> bool {
    matches!(status, None | Some(SessionFormatStatus::Current))
}
