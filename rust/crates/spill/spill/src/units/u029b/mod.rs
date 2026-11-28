//! Spill storage service vocabulary ported from `packages/spill/spill`.
//!
//! A spill backend persists oversized text verbatim and returns an opaque
//! model-facing locator plus retrieval guidance. The service definition is
//! intentionally narrow: retention policy and tool-result replacement live in
//! sibling crates.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Opaque model-facing handle for one spilled artifact.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpillLocator(pub String);

/// Save-time storage namespace for one artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpillOwner {
    pub session_id: String,
}

/// Producer of a spilled artifact. Descriptive provenance only, never access control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SpillSource {
    Tool {
        tool_name: String,
        call_id: String,
        label: String,
    },
    SessionReference {
        session_id: String,
        label: String,
    },
}

/// One request to persist text to a spill artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveTextSpill {
    pub owner: SpillOwner,
    pub source: SpillSource,
    /// Caller-supplied base-name hint. Backends sanitize it and never treat it as a path.
    pub suggested_name: String,
    /// Full UTF-8 text to persist verbatim.
    pub content: String,
}

/// Saved artifact location, exact byte length, and backend-specific retrieval guidance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpillRef {
    pub locator: SpillLocator,
    pub bytes: usize,
    pub retrieval_hint: String,
}

/// Abstract spill backend contract.
#[async_trait]
pub trait SpillStore: Send + Sync {
    /// Persist the complete content verbatim. Implementations reject real
    /// storage failures rather than silently truncating or dropping content.
    async fn save_text(&self, input: SaveTextSpill) -> std::io::Result<SpillRef>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_json_uses_typescript_discriminators() {
        let source = SpillSource::Tool {
            tool_name: "web_fetch".into(),
            call_id: "call".into(),
            label: "result".into(),
        };
        let json = serde_json::to_value(source).unwrap();
        assert_eq!(json["kind"], "tool");
    }
}
