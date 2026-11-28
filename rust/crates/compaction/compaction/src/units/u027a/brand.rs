//! Opaque branded identities used by compaction transactions.

use serde::{Deserialize, Serialize};

/// Stable identity shared by one compact start/summary/checkpoint/end transaction.
///
/// Branding is intentionally validation-free, matching the TypeScript
/// `Branded<'CompactionId'>` contract: construction preserves the exact opaque
/// string supplied by the implementation that minted it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CompactionId(String);

impl CompactionId {
    /// Brand an implementation-minted identity without validation.
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl From<String> for CompactionId {
    fn from(value: String) -> Self {
        Self::new_unchecked(value)
    }
}

impl From<&str> for CompactionId {
    fn from(value: &str) -> Self {
        Self::new_unchecked(value)
    }
}

impl std::fmt::Display for CompactionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Stable identity of a user-visible command invocation.
///
/// CROSS-LANE FACADE: the commands package has not landed in this Rust
/// migration slice yet. This transparent brand preserves the exact stringly
/// wire semantics of TypeScript `CommandId`; integration should replace this
/// local facade with the commands crate's brand when that unit exists.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandId(String);

impl CommandId {
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for CommandId {
    fn from(value: String) -> Self {
        Self::new_unchecked(value)
    }
}

impl From<&str> for CommandId {
    fn from(value: &str) -> Self {
        Self::new_unchecked(value)
    }
}

impl std::fmt::Display for CommandId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
