//! Pure client-safe subagent projection vocabulary.

use dsh_core::ids::{SessionId, SessionSeq};
use dsh_prelude::serde::{Deserialize, Serialize};

/// One current direct-child discovery row materialized from parent facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "mode", rename_all = "camelCase")]
pub enum SubagentCatalogEntry {
    #[serde(rename = "one-shot")]
    OneShot {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    #[serde(rename = "external")]
    External {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    #[serde(rename = "continuable")]
    Continuable {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: u64,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    #[serde(rename = "unknown")]
    Unknown {
        id: SessionId,
        #[serde(rename = "createdAt")]
        created_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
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

    pub fn created_at(&self) -> u64 {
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
            Self::OneShot { .. } | Self::Unknown { .. } => None,
        }
    }
}

/// Same-cut bounds of the currently open turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", deny_unknown_fields)]
pub struct SubagentActiveInterval {
    pub since: u64,
    pub through: u64,
}

/// Durable active-turn timing for one descriptor-backed child session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct SubagentTimingProjection {
    pub settled_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<SubagentActiveInterval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_completed: Option<bool>,
}

/// Durable identity of one descriptor-backed subagent session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "mode")]
pub enum SubagentIdentityProjection {
    #[serde(rename = "one-shot")]
    OneShot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        seq: SessionSeq,
    },
    #[serde(rename = "continuable")]
    Continuable { label: String, seq: SessionSeq },
}

impl SubagentIdentityProjection {
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::OneShot { label, .. } => label.as_deref(),
            Self::Continuable { label, .. } => Some(label),
        }
    }

    pub fn seq(&self) -> SessionSeq {
        match self {
            Self::OneShot { seq, .. } | Self::Continuable { seq, .. } => *seq,
        }
    }
}
