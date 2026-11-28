//! Branch facts the owner host publishes for the branch children of a shared Session.

use serde::{Deserialize, Serialize};

/// Projection key carrying [`ForkLineage`] for one session list row.
pub const FORK_LINEAGE_KEY: &str = "forkLineage";

/// Branch facts one reader was given for one branch of a shared Session.
///
/// Presence of the value marks a Session as a branch: a Session the reader was not given carries
/// no `forkLineage` value at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkLineage {
    /// How the Session came to exist; only `fork` is published under this key.
    pub origin: ForkLineageOrigin,
    /// Session the branch was cut from.
    pub source_session_id: String,
    /// True when the reader created the branch it is reading.
    pub authored_by_viewer: bool,
    /// True when the branch's workspace stays read-only for its reader.
    pub workspace_read_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ForkLineageOrigin {
    Fork,
}

/// Branch facts a reader was given for the branch cut from one Session.
///
/// A reader reaches a branch only through the share it created it from, so the facts are the same
/// for every branch it is shown: the reader authored it, and its workspace stays read-only.
pub fn fork_lineage_value(source_session_id: impl Into<String>) -> ForkLineage {
    ForkLineage {
        origin: ForkLineageOrigin::Fork,
        source_session_id: source_session_id.into(),
        authored_by_viewer: true,
        workspace_read_only: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineage_uses_the_projection_wire_shape() {
        let lineage = fork_lineage_value("source");
        let json = serde_json::to_value(&lineage).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "origin": "fork",
                "sourceSessionId": "source",
                "authoredByViewer": true,
                "workspaceReadOnly": true,
            })
        );
    }
}
