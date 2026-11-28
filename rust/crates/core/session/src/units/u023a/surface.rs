//! Canonical model-visible session surface fold.
//!
//! This compatibility module is the live-runtime spelling of the single
//! canonical implementation in `u023b::surface`. It intentionally contains no
//! independent fold logic: append admission, replacement provenance, tool-result
//! rewrite rules, system-head protection, and message projections must never
//! diverge between live sessions and offline validation.

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde_json::Value;

pub use crate::units::u023b::surface::{
    IntoMessageProjectionRegistry, MESSAGE_PROJECTION_EVENT_TYPES, ProjectedMessages,
    SessionMessageProjection, SessionMessageProjectionContext, SharedMessageProjection,
    SharedMessageProjectionRegistry, SharedSessionLog, SurfaceFoldReplacement, SurfaceFoldResult,
    SurfaceManager, SystemSurfaceNode, derive_event_message, is_append_surface_event,
    is_replacement_surface_event, is_surface_eligible_type, is_surface_event,
    shared_message_projections, shared_session_log, validate_session_event_data,
    validate_surface_metadata,
};

use crate::units::u023b::surface as canonical;

/// Replay a complete session log through the canonical surface fold without
/// plugin-owned message projections.
///
/// Owners that have projection definitions call
/// [`canonical::fold_surface`] directly with those definitions; this live-session
/// convenience keeps the historical one-argument port shape while delegating
/// every semantic decision to the canonical implementation.
pub fn fold_surface(events: &[EventEnvelope]) -> Result<SurfaceFoldResult, String> {
    canonical::fold_surface(events, &[])
}

/// Project one event into the raw LLM message value it derives to, or `None`
/// when it produces none. This is the pre-unification helper name retained for
/// live-runtime callers; projection-aware callers use [`derive_event_message`].
pub fn derive_event_message_value(event: &EventEnvelope) -> Option<Value> {
    canonical::derive_event_message(event, None)
}

/// Derive the active raw model-visible messages from a valid event slice.
pub fn derive_message_values(events: &[EventEnvelope]) -> Result<Vec<Value>, String> {
    canonical::derive_messages(events, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use dsh_prelude::serde_json::json;

    fn ev(
        kind: &str,
        seq: u64,
        data: Value,
        op: Option<Value>,
        sources: Option<Value>,
    ) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            surface_op: op,
            source_event_seqs: sources,
            ignorable: None,
        }
    }

    #[test]
    fn compatibility_fold_delegates_to_the_canonical_surface() {
        let events = vec![
            ev(
                "user/message",
                0,
                json!({ "role": "user", "content": [{ "type": "text", "text": "old" }] }),
                Some(json!("append")),
                None,
            ),
            ev(
                "user/message",
                1,
                json!({ "role": "user", "content": [{ "type": "text", "text": "new" }] }),
                Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
                Some(json!([0])),
            ),
        ];
        let fold = fold_surface(&events).unwrap();
        assert_eq!(fold.nodes, vec![SessionSeq::try_from(1).unwrap()]);
        assert_eq!(
            fold.replacements[0].shadowed_seqs,
            vec![SessionSeq::try_from(0).unwrap()]
        );
        let messages = derive_message_values(&events).unwrap();
        assert_eq!(messages[0]["content"][0]["text"], "new");
    }

    #[test]
    fn canonical_tool_result_rewrite_rules_apply() {
        let original = ev(
            "tool/result",
            0,
            json!({
                "turn": 1, "step": 1,
                "message": { "role": "tool", "content": [], "isError": false, "source": { "callId": "x" } }
            }),
            Some(json!("append")),
            None,
        );
        let mut replacement_data = original.data.clone();
        replacement_data["turn"] = json!(2);
        let replacement = ev(
            "tool/result",
            1,
            replacement_data,
            Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
            Some(json!([0])),
        );
        assert!(
            fold_surface(&[original, replacement])
                .unwrap_err()
                .contains("may change only content")
        );
    }
}
