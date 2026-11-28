//! Generation classification, selection, and adjacent migration chain planning.
//!
//! Matches `packages/session/session-format/src/chain.ts` and `types.ts`.

use crate::error::SessionFormatError;
use dsh_core::ids::MAX_SAFE_INTEGER;
use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Recovery mode for scanning/decoding physical Session rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionFormatRecovery {
    Recoverable,
    Strict,
}

/// Classification of one discovered generation against the runtime's current version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GenerationStatus {
    Current,
    Historical { from_version: u64 },
    UnsupportedNewer { version: u64 },
}

/// One canonical generation entry discovered in a Session directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationEntry {
    pub version: u64,
    pub filename: String,
}

/// Classify a stored generation version relative to `current_version`.
pub fn classify_generation(
    version: u64,
    current_version: u64,
) -> Result<GenerationStatus, SessionFormatError> {
    if version > MAX_SAFE_INTEGER {
        return Err(SessionFormatError::InvalidVersion {
            subject: "stored Session format version".into(),
            value: version,
        });
    }
    if current_version > MAX_SAFE_INTEGER {
        return Err(SessionFormatError::InvalidVersion {
            subject: "current Session format version".into(),
            value: current_version,
        });
    }
    if version == current_version {
        Ok(GenerationStatus::Current)
    } else if version < current_version {
        Ok(GenerationStatus::Historical {
            from_version: version,
        })
    } else {
        Ok(GenerationStatus::UnsupportedNewer { version })
    }
}

/// Select the highest-version generation from canonical candidates.
pub fn select_highest_generation(entries: &[GenerationEntry]) -> Option<&GenerationEntry> {
    entries.iter().max_by_key(|entry| entry.version)
}

/// Metadata declaring one adjacent `vN -> v(N+1)` Session format migration step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFormatMigrationDescriptor {
    pub name: String,
    pub from_version: u64,
    pub to_version: u64,
}

impl SessionFormatMigrationDescriptor {
    pub fn new(
        name: impl Into<String>,
        from_version: u64,
        to_version: u64,
    ) -> Result<Self, SessionFormatError> {
        let name = name.into();
        if name.is_empty() {
            return Err(SessionFormatError::EmptyMigrationName);
        }
        if from_version > MAX_SAFE_INTEGER {
            return Err(SessionFormatError::InvalidVersion {
                subject: format!("{name} fromVersion"),
                value: from_version,
            });
        }
        if to_version > MAX_SAFE_INTEGER {
            return Err(SessionFormatError::InvalidVersion {
                subject: format!("{name} toVersion"),
                value: to_version,
            });
        }
        if to_version != from_version + 1 {
            return Err(SessionFormatError::NonAdjacentMigration {
                name,
                from: from_version,
                to: to_version,
                expected_to: from_version + 1,
            });
        }
        Ok(Self {
            name,
            from_version,
            to_version,
        })
    }
}

/// Compiled unique, complete adjacent migration chain from `v0` through `current_version`.
#[derive(Debug, Clone)]
pub struct SessionFormatChain {
    current_version: u64,
    migrations: Vec<SessionFormatMigrationDescriptor>,
}

impl SessionFormatChain {
    /// Compile and validate a complete adjacent chain `0 -> 1 -> ... -> current_version`.
    pub fn compile(
        current_version: u64,
        candidates: Vec<SessionFormatMigrationDescriptor>,
    ) -> Result<Self, SessionFormatError> {
        if current_version > MAX_SAFE_INTEGER {
            return Err(SessionFormatError::InvalidVersion {
                subject: "current Session format version".into(),
                value: current_version,
            });
        }
        let mut by_from: HashMap<u64, SessionFormatMigrationDescriptor> = HashMap::new();
        let mut names: HashSet<String> = HashSet::new();
        for candidate in candidates {
            let validated = SessionFormatMigrationDescriptor::new(
                candidate.name,
                candidate.from_version,
                candidate.to_version,
            )?;
            if by_from.contains_key(&validated.from_version) {
                return Err(SessionFormatError::DuplicateMigration {
                    from: validated.from_version,
                    to: validated.to_version,
                });
            }
            if !names.insert(validated.name.clone()) {
                return Err(SessionFormatError::DuplicateMigrationName(validated.name));
            }
            by_from.insert(validated.from_version, validated);
        }

        let mut ordered = Vec::with_capacity(current_version as usize);
        for version in 0..current_version {
            let Some(step) = by_from.remove(&version) else {
                return Err(SessionFormatError::MissingMigration {
                    from: version,
                    to: version + 1,
                });
            };
            ordered.push(step);
        }
        if let Some((&orphan_from, _)) = by_from.iter().next() {
            return Err(SessionFormatError::OrphanMigration {
                from: orphan_from,
                current: current_version,
            });
        }
        Ok(Self {
            current_version,
            migrations: ordered,
        })
    }

    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    /// Return the ordered adjacent migration slice needed to upgrade `from_version` to current.
    pub fn plan(
        &self,
        from_version: u64,
    ) -> Result<&[SessionFormatMigrationDescriptor], SessionFormatError> {
        if from_version > MAX_SAFE_INTEGER {
            return Err(SessionFormatError::InvalidVersion {
                subject: "stored Session format version".into(),
                value: from_version,
            });
        }
        if from_version > self.current_version {
            return Err(SessionFormatError::UnsupportedNewerVersion {
                stored: from_version,
                current: self.current_version,
            });
        }
        Ok(&self.migrations[from_version as usize..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_v4_chain() -> SessionFormatChain {
        SessionFormatChain::compile(
            4,
            vec![
                SessionFormatMigrationDescriptor::new("v0-to-v1", 0, 1).unwrap(),
                SessionFormatMigrationDescriptor::new("v1-to-v2", 1, 2).unwrap(),
                SessionFormatMigrationDescriptor::new("v2-to-v3", 2, 3).unwrap(),
                SessionFormatMigrationDescriptor::new("v3-to-v4", 3, 4).unwrap(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn compiles_adjacent_chain_and_plans_upgrades() {
        let chain = standard_v4_chain();
        assert_eq!(chain.plan(4).unwrap().len(), 0);
        assert_eq!(chain.plan(2).unwrap().len(), 2);
        assert_eq!(chain.plan(2).unwrap()[0].name, "v2-to-v3");
        assert_eq!(chain.plan(2).unwrap()[1].name, "v3-to-v4");
        assert_eq!(
            chain.plan(5),
            Err(SessionFormatError::UnsupportedNewerVersion {
                stored: 5,
                current: 4
            })
        );
    }

    #[test]
    fn rejects_gaps_duplicates_and_non_adjacent_steps() {
        assert!(matches!(
            SessionFormatMigrationDescriptor::new("skip", 0, 2),
            Err(SessionFormatError::NonAdjacentMigration { .. })
        ));
        assert!(matches!(
            SessionFormatChain::compile(
                2,
                vec![SessionFormatMigrationDescriptor::new("v0-to-v1", 0, 1).unwrap()]
            ),
            Err(SessionFormatError::MissingMigration { from: 1, to: 2 })
        ));
    }
}
