//! Spill store capability definition (`SpillStore`, `SpillHandle`, `SpillMetadata`).
//!
//! Ported from `packages/spill/spill/src/index.ts`.

use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};

/// Metadata describing a spilled tool output blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SpillMetadata {
    pub id: String,
    pub session_id: String,
    pub path: String,
    pub byte_len: usize,
    pub line_count: usize,
    pub created_at_ms: i64,
}

/// Errors from spill storage operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpillError {
    NotConfigured,
    Io(String),
    NotFound(String),
    InvalidPath(String),
}

impl std::fmt::Display for SpillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(f, "no spill store registered"),
            Self::Io(msg) => write!(f, "spill io error: {msg}"),
            Self::NotFound(id) => write!(f, "spill `{id}` not found"),
            Self::InvalidPath(msg) => write!(f, "invalid spill path: {msg}"),
        }
    }
}

impl std::error::Error for SpillError {}

/// Trait implemented by spill backends (e.g. `dsh-spill-spill-local`).
#[async_trait]
pub trait SpillStore: Send + Sync {
    async fn write_spill(
        &self,
        session_id: &str,
        label: &str,
        content: &str,
    ) -> Result<SpillMetadata, SpillError>;

    async fn read_spill(&self, path: &str) -> Result<String, SpillError>;
    async fn delete_spill(&self, path: &str) -> Result<bool, SpillError>;
    async fn cleanup_older_than_days(&self, retention_days: u32) -> Result<usize, SpillError>;
}

/// Registry holding the active spill store.
#[derive(Clone, Default)]
pub struct SpillRegistry {
    store: Arc<RwLock<Option<Arc<dyn SpillStore>>>>,
}

impl SpillRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_store(&self, store: Arc<dyn SpillStore>) {
        *self.store.write().expect("spill registry lock poisoned") = Some(store);
    }

    pub fn store(&self) -> Result<Arc<dyn SpillStore>, SpillError> {
        self.store
            .read()
            .expect("spill registry lock poisoned")
            .clone()
            .ok_or(SpillError::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_reports_not_configured_until_set() {
        let reg = SpillRegistry::new();
        assert_eq!(reg.store().err(), Some(SpillError::NotConfigured));
    }
}
