//! Backend-independent compaction checkpoint source marker.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::brand::{CommandId, CompactionId};

/// Message source carried by a concrete compaction checkpoint.
///
/// The serialized shape is exactly the declaration-merged TypeScript source:
/// `{ "kind": "compact-checkpoint", "compactionId": ..., "sourceCommandId"? }`.
/// Field ordering is not significant in JSON. Instances constructed through
/// [`compact_checkpoint_source`] are immutable by value ownership.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionCheckpointSource {
    kind: CompactCheckpointKind,
    compaction_id: CompactionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_command_id: Option<CommandId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CompactCheckpointKind;

impl Serialize for CompactCheckpointKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("compact-checkpoint")
    }
}

impl<'de> Deserialize<'de> for CompactCheckpointKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value == "compact-checkpoint" {
            Ok(Self)
        } else {
            Err(serde::de::Error::custom(format!(
                "expected compact-checkpoint source kind, got {value}"
            )))
        }
    }
}

/// Create a checkpoint source correlated with one compaction transaction.
pub fn compact_checkpoint_source(
    compaction_id: CompactionId,
    source_command_id: Option<CommandId>,
) -> CompactionCheckpointSource {
    CompactionCheckpointSource {
        kind: CompactCheckpointKind,
        compaction_id,
        source_command_id,
    }
}

impl CompactionCheckpointSource {
    pub const KIND: &'static str = "compact-checkpoint";

    pub fn kind(&self) -> &'static str {
        Self::KIND
    }

    pub fn compaction_id(&self) -> &CompactionId {
        &self.compaction_id
    }

    pub fn source_command_id(&self) -> Option<&CommandId> {
        self.source_command_id.as_ref()
    }

    pub fn into_parts(self) -> (CompactionId, Option<CommandId>) {
        (self.compaction_id, self.source_command_id)
    }
}

/// Test whether a persisted message-source JSON value identifies a compaction checkpoint.
///
/// The TypeScript predicate is structural and checks only `source.kind`. The
/// Rust LLM message-source enum is still closed in this migration slice, so
/// persisted extension sources are represented as JSON at this boundary; unknown
/// additional fields neither disqualify nor affect the predicate.
pub fn is_compact_checkpoint_source(source: &Value) -> bool {
    source.get("kind").and_then(Value::as_str) == Some(CompactionCheckpointSource::KIND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_serializes_exact_optional_shape() {
        let source = compact_checkpoint_source(
            CompactionId::from("compact-1"),
            Some(CommandId::from("command-1")),
        );
        assert_eq!(
            serde_json::to_value(&source).unwrap(),
            serde_json::json!({
                "kind": "compact-checkpoint",
                "compactionId": "compact-1",
                "sourceCommandId": "command-1"
            })
        );

        let without_command = compact_checkpoint_source(CompactionId::from("compact-2"), None);
        let json = serde_json::to_value(&without_command).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind":"compact-checkpoint","compactionId":"compact-2"})
        );
        assert!(is_compact_checkpoint_source(&json));
        assert!(!is_compact_checkpoint_source(
            &serde_json::json!({"kind":"user"})
        ));
    }
}
