//! Standalone command identities and compatibility constructors, without
//! registration effects. Mirrors `packages/interaction/commands/src/brand.ts`.
//!
//! The branded TypeScript types are bare strings on the wire; the Rust
//! newtypes serialize transparently to preserve that format exactly.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Stable, plugin-owned identity of a command definition, independent of its
/// name and copy.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandDefinitionId(String);

impl CommandDefinitionId {
    /// Brand a plugin-namespaced command definition identity.
    ///
    /// No validation is performed, matching the TypeScript constructor.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommandDefinitionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Pairs one command execution's `command/run`/`command/done` lifecycle
/// records with each other and with the `command.execute` admission response.
/// Minted by the executor, monotonic per service instance.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandId(String);

impl CommandId {
    /// Brand a string as a [`CommandId`]. No validation is performed.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brands_serialize_as_bare_strings() {
        let id = CommandId::new("cmd-abcd1234-1");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"cmd-abcd1234-1\"");
        let back: CommandId = serde_json::from_str("\"cmd-abcd1234-1\"").unwrap();
        assert_eq!(back, id);
    }
}
