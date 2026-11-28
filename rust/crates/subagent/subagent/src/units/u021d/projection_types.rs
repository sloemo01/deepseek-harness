//! Pure client-safe subagent projection vocabulary.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::types::{SessionId, SessionSeq};

/// One current direct-child discovery row materialized from parent facts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum SubagentCatalogEntry {
    /// A terminal one-shot child.
    #[serde(rename = "one-shot")]
    OneShot {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// An external execution without a local child Session.
    #[serde(rename = "external")]
    External {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A resumable conversation.
    #[serde(rename = "continuable")]
    Continuable {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: i64,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A historical entry whose lifecycle mode this runtime does not recognize.
    #[serde(rename = "unknown")]
    Unknown {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}

impl SubagentCatalogEntry {
    pub fn id(&self) -> &SessionId {
        match self {
            Self::OneShot { id, .. }
            | Self::External { id, .. }
            | Self::Continuable { id, .. }
            | Self::Unknown { id, .. } => id,
        }
    }

    pub fn created_at(&self) -> i64 {
        match self {
            Self::OneShot { created_at, .. }
            | Self::External { created_at, .. }
            | Self::Continuable { created_at, .. }
            | Self::Unknown { created_at, .. } => *created_at,
        }
    }

    pub fn mode(&self) -> &'static str {
        match self {
            Self::OneShot { .. } => "one-shot",
            Self::External { .. } => "external",
            Self::Continuable { .. } => "continuable",
            Self::Unknown { .. } => "unknown",
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::OneShot { label, .. }
            | Self::External { label, .. }
            | Self::Unknown { label, .. } => label.as_deref(),
            Self::Continuable { label, .. } => Some(label),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::External { name, .. } | Self::Continuable { name, .. } => name.as_deref(),
            _ => None,
        }
    }
}

/// Same-cut bounds of the currently open turn.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentActiveTiming {
    pub since: i64,
    pub through: i64,
}

/// Durable active-turn timing for one descriptor-backed child session.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentTimingProjection {
    pub settled_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<SubagentActiveTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_turn_completed: Option<bool>,
}

/// Durable identity of one descriptor-backed subagent session.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "mode")]
pub enum SubagentIdentityProjection {
    #[serde(rename = "one-shot")]
    OneShot {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        seq: SessionSeq,
    },
    #[serde(rename = "continuable")]
    Continuable { label: String, seq: SessionSeq },
}

impl SubagentIdentityProjection {
    pub fn seq(&self) -> SessionSeq {
        match self {
            Self::OneShot { seq, .. } | Self::Continuable { seq, .. } => *seq,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entry_wire_shape() {
        let entry = SubagentCatalogEntry::Continuable {
            id: "child".into(),
            created_at: 10,
            label: "task".into(),
            name: Some("agent-1".into()),
        };
        let value = serde_json::to_value(entry).unwrap();
        assert_eq!(value["mode"], "continuable");
        assert_eq!(value["createdAt"], 10);
    }
}
