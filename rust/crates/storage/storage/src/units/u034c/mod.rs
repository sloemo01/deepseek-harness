//! Non-session storage hub (`ctx.storage`): backend contract, unit name validation,
//! error types, and registry lifecycle.
//!
//! Ported from `packages/storage/storage/src/{backend,error,registry,index}.ts`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Canonical storage error codes (`packages/storage/storage/src/error.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum StorageErrorCode {
    VersionMismatch,
    Corrupt,
    Closed,
    InvalidName,
    Io,
    NotFound,
}

/// Structured storage error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageError {
    pub code: StorageErrorCode,
    pub message: String,
}

impl StorageError {
    pub fn new(code: StorageErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for StorageError {}

/// Validate unit or table name against `UNIT_NAME_RE` (`^[a-z][a-z0-9_]*$`).
pub fn validate_unit_name(name: &str) -> Result<(), StorageError> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(StorageError::new(
            StorageErrorCode::InvalidName,
            "storage unit name must be nonempty",
        ));
    };
    if !first.is_ascii_lowercase()
        || !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(StorageError::new(
            StorageErrorCode::InvalidName,
            format!("invalid storage unit name `{name}`; expected ^[a-z][a-z0-9_]*$"),
        ));
    }
    Ok(())
}

/// Key-value storage unit interface backed by JSON or SQLite.
#[async_trait]
pub trait StorageKvUnit: Send + Sync {
    fn name(&self) -> &str;
    fn version(&self) -> u32;
    async fn get_global(&self) -> Result<Option<Value>, StorageError>;
    async fn set_global(&self, value: Value) -> Result<(), StorageError>;
    async fn delete_global(&self) -> Result<(), StorageError>;
    async fn get_record(&self, table: &str, key: &str) -> Result<Option<Value>, StorageError>;
    async fn set_record(&self, table: &str, key: &str, value: Value) -> Result<(), StorageError>;
    async fn delete_record(&self, table: &str, key: &str) -> Result<bool, StorageError>;
    async fn list_records(&self, table: &str) -> Result<Vec<(String, Value)>, StorageError>;
    async fn close(&self) -> Result<(), StorageError>;
}

/// Storage backend capable of opening named KV units.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    async fn open_unit(
        &self,
        name: &str,
        version: u32,
        tables: &[String],
    ) -> Result<Arc<dyn StorageKvUnit>, StorageError>;

    async fn close(&self) -> Result<(), StorageError>;
}

/// Registry owning the active storage backend and opened units.
#[derive(Clone, Default)]
pub struct StorageRegistry {
    backend: Arc<RwLock<Option<Arc<dyn StorageBackend>>>>,
    units: Arc<RwLock<HashMap<String, Arc<dyn StorageKvUnit>>>>,
}

impl StorageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_backend(&self, backend: Arc<dyn StorageBackend>) {
        *self.backend.write().expect("storage backend lock poisoned") = Some(backend);
    }

    pub async fn open_unit(
        &self,
        name: &str,
        version: u32,
        tables: &[String],
    ) -> Result<Arc<dyn StorageKvUnit>, StorageError> {
        validate_unit_name(name)?;
        for t in tables {
            validate_unit_name(t)?;
        }
        if let Some(existing) = self
            .units
            .read()
            .expect("storage units lock poisoned")
            .get(name)
            .cloned()
        {
            return Ok(existing);
        }
        let backend = self
            .backend
            .read()
            .expect("storage backend lock poisoned")
            .clone()
            .ok_or_else(|| {
                StorageError::new(StorageErrorCode::Closed, "no storage backend registered")
            })?;
        let unit = backend.open_unit(name, version, tables).await?;
        self.units
            .write()
            .expect("storage units lock poisoned")
            .insert(name.to_owned(), unit.clone());
        Ok(unit)
    }

    pub async fn close(&self) -> Result<(), StorageError> {
        let units: Vec<Arc<dyn StorageKvUnit>> = {
            let mut guard = self.units.write().expect("storage units lock poisoned");
            guard.drain().map(|(_, u)| u).collect()
        };
        for u in units {
            let _ = u.close().await;
        }
        let backend = self
            .backend
            .write()
            .expect("storage backend lock poisoned")
            .take();
        if let Some(b) = backend {
            b.close().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_name_validation_matches_regex() {
        assert!(validate_unit_name("workspace").is_ok());
        assert!(validate_unit_name("session_projcache_2").is_ok());
        assert!(validate_unit_name("").is_err());
        assert!(validate_unit_name("1abc").is_err());
        assert!(validate_unit_name("Upper").is_err());
        assert!(validate_unit_name("bad-dash").is_err());
    }
}
