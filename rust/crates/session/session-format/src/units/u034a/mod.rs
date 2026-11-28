//! Session format migration contract: linear adjacent-version migrations (`v0 -> v1 -> ... -> v4`)
//! without mutating committed predecessor generations.
//!
//! Ported from `packages/session/session-format/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Declarative description of a single adjacent-version migration step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MigrationStepInfo {
    pub from_version: u32,
    pub to_version: u32,
    pub description: String,
}

/// Errors during session format migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatMigrationError {
    DowngradeUnsupported { from: u32, to: u32 },
    MissingStep { from: u32, to: u32 },
    InvalidRecord(String),
}

impl std::fmt::Display for FormatMigrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DowngradeUnsupported { from, to } => {
                write!(f, "session format downgrade unsupported: v{from} -> v{to}")
            }
            Self::MissingStep { from, to } => {
                write!(f, "missing adjacent migration step v{from} -> v{to}")
            }
            Self::InvalidRecord(msg) => write!(f, "invalid session record during migration: {msg}"),
        }
    }
}

impl std::error::Error for FormatMigrationError {}

/// Single adjacent-version migrator (`from_version` -> `from_version + 1`).
pub trait AdjacentFormatMigrator: Send + Sync {
    fn from_version(&self) -> u32;
    fn to_version(&self) -> u32;
    fn migrate_header(&self, header: &Value) -> Result<Value, FormatMigrationError>;
    fn migrate_event(&self, event: &Value, index: u64) -> Result<Value, FormatMigrationError>;
}

/// Chain of adjacent migrators that upgrades a session snapshot to a target version.
#[derive(Default)]
pub struct SessionFormatMigrator {
    steps: Vec<Box<dyn AdjacentFormatMigrator>>,
}

impl SessionFormatMigrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, step: Box<dyn AdjacentFormatMigrator>) {
        self.steps.push(step);
        self.steps.sort_by_key(|s| s.from_version());
    }

    /// Migrate `(header, events)` from `from_version` to `target_version` in a pure copy.
    pub fn migrate(
        &self,
        from_version: u32,
        target_version: u32,
        header: &Value,
        events: &[Value],
    ) -> Result<(Value, Vec<Value>), FormatMigrationError> {
        if target_version < from_version {
            return Err(FormatMigrationError::DowngradeUnsupported {
                from: from_version,
                to: target_version,
            });
        }
        let mut cur_ver = from_version;
        let mut cur_header = header.clone();
        let mut cur_events = events.to_vec();

        while cur_ver < target_version {
            let step = self
                .steps
                .iter()
                .find(|s| s.from_version() == cur_ver && s.to_version() == cur_ver + 1)
                .ok_or(FormatMigrationError::MissingStep {
                    from: cur_ver,
                    to: cur_ver + 1,
                })?;
            cur_header = step.migrate_header(&cur_header)?;
            let mut next_events = Vec::with_capacity(cur_events.len());
            for (idx, ev) in cur_events.iter().enumerate() {
                next_events.push(step.migrate_event(ev, idx as u64)?);
            }
            cur_events = next_events;
            cur_ver += 1;
        }
        Ok((cur_header, cur_events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn rejects_downgrade_and_missing_step() {
        let m = SessionFormatMigrator::new();
        assert!(matches!(
            m.migrate(4, 3, &json!({}), &[]),
            Err(FormatMigrationError::DowngradeUnsupported { from: 4, to: 3 })
        ));
        assert!(matches!(
            m.migrate(1, 2, &json!({}), &[]),
            Err(FormatMigrationError::MissingStep { from: 1, to: 2 })
        ));
    }
}
