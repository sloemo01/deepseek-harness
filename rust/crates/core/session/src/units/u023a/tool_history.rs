//! Stateful reconstruction of historical tool definitions for request projection.
//!
//! The live-runtime port uses the single canonical projection in
//! `u023b::tool_history`. Keeping independent folding logic here previously
//! made numeric canonicalization and branded sequence handling diverge from
//! the oracle implementation.

/// One resolved historical tool-update record.
pub type ToolHistoryUpdate = crate::units::u023b::tool_history::ToolHistoryUpdate;

/// Immutable request snapshot of the current baseline and resolved updates.
///
/// `ToolHistorySnapshot` is the compatibility spelling used by the live
/// runtime; it is exactly the canonical [`ToolHistory`](crate::units::u023b::tool_history::ToolHistory),
/// not a parallel representation.
pub type ToolHistorySnapshot = crate::units::u023b::tool_history::ToolHistory;

/// Canonical capability-independent tool-history fold.
pub type ToolHistoryProjection = crate::units::u023b::tool_history::ToolHistoryProjection;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::events::EventEnvelope;
    use dsh_core::ids::SessionSeq;
    use dsh_prelude::serde_json::{Value, json};

    fn ev(kind: &str, seq: u64, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 0,
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }
    }

    #[test]
    fn compatibility_projection_is_the_canonical_projection() {
        let tool = json!({ "name": "read", "description": "Read", "parameters": {"x": 1} });
        let same_number =
            json!({ "name": "read", "description": "Read", "parameters": {"x": 1.0} });
        let mut projection = ToolHistoryProjection::new();
        projection
            .apply(&ev(
                "request/header",
                0,
                json!({ "header": { "tools": [tool.clone()] }, "reason": "initial" }),
            ))
            .unwrap();
        projection
            .apply(&ev(
                "request/header",
                1,
                json!({ "header": { "tools": [same_number] }, "reason": "change" }),
            ))
            .unwrap();
        // JavaScript numeric equality does not observe the JSON spelling
        // difference between 1 and 1.0, so this is not a redeclaration reset.
        assert_eq!(
            projection.snapshot().tools,
            vec![
                dsh_prelude::serde_json::from_value::<dsh_llm_llm::units::u085b::ToolSchema>(tool)
                    .unwrap()
            ]
        );
    }
}
