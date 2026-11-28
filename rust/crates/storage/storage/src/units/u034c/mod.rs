//! Rust port of `@deepseek-ai/dsh-storage`.
//!
//! The storage hub is deliberately medium-agnostic: backends own durable
//! media, while this crate owns the backend contract, stable error codes and
//! the named registry. Values crossing the boundary are opaque JSON exactly
//! as in the TypeScript implementation.

use std::any::Any;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, RwLock, Weak};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Returns whether `name` is legal as a unit or table segment.
///
/// This is the Rust equivalent of `/^[a-z][a-z0-9_]*$/`: the same segment is
/// safe as a file name and as an SQL identifier component without quoting
/// user-controlled characters.
pub fn is_valid_unit_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

/// Stable storage failure discriminants mirrored from the TypeScript contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageErrorCode {
    BackendNotFound,
    FormNotMounted,
    DuplicateBackend,
    DuplicateMount,
    VersionMismatch,
    MalformedMedium,
    UnknownState,
    Closed,
}

impl StorageErrorCode {
    /// The exact kebab-case code used on the wire and in diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BackendNotFound => "backend-not-found",
            Self::FormNotMounted => "form-not-mounted",
            Self::DuplicateBackend => "duplicate-backend",
            Self::DuplicateMount => "duplicate-mount",
            Self::VersionMismatch => "version-mismatch",
            Self::MalformedMedium => "malformed-medium",
            Self::UnknownState => "unknown-state",
            Self::Closed => "closed",
        }
    }
}

/// Error thrown by the hub and backend implementations.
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

    pub fn closed(message: impl Into<String>) -> Self {
        Self::new(StorageErrorCode::Closed, message)
    }

    pub fn malformed(message: impl Into<String>) -> Self {
        Self::new(StorageErrorCode::MalformedMedium, message)
    }

    pub fn version_mismatch(message: impl Into<String>) -> Self {
        Self::new(StorageErrorCode::VersionMismatch, message)
    }

    pub fn unknown_state(message: impl Into<String>) -> Self {
        Self::new(StorageErrorCode::UnknownState, message)
    }
}

impl Display for StorageError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl Error for StorageError {}

/// Document layout requested by a unit descriptor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KvUnitLayout {
    /// The complete unit is one document.
    #[default]
    Single,
    /// Each record (and the global singleton) is a separate document.
    PerRecord,
}

/// Static identity and shape of one key-value unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KvUnitDescriptor {
    pub name: String,
    pub version: u32,
    pub tables: Vec<String>,
    pub has_global: bool,
    #[serde(default)]
    pub layout: KvUnitLayout,
    #[serde(default)]
    pub compatible_versions: Vec<u32>,
}

impl KvUnitDescriptor {
    /// Validate all load-bearing invariants at the parser/config boundary.
    pub fn validate(&self) -> Result<(), StorageError> {
        if !is_valid_unit_name(&self.name) {
            return Err(StorageError::new(
                StorageErrorCode::MalformedMedium,
                format!("kv unit name '{}' violates ^[a-z][a-z0-9_]*$", self.name),
            ));
        }
        for table in &self.tables {
            if !is_valid_unit_name(table) {
                return Err(StorageError::new(
                    StorageErrorCode::MalformedMedium,
                    format!(
                        "kv table name '{}' in unit '{}' violates ^[a-z][a-z0-9_]*$",
                        table, self.name
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Versions accepted when reading this unit: current plus compatible.
    pub fn accepted_versions(&self) -> Vec<u32> {
        let mut versions = vec![self.version];
        versions.extend(self.compatible_versions.iter().copied());
        versions
    }
}

/// Complete snapshot of one opened unit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KvSnapshot {
    /// table -> key -> opaque record.
    #[serde(default)]
    pub tables: HashMap<String, HashMap<String, Value>>,
    /// JSON null means "never written" or "not declared".
    #[serde(default)]
    pub global: Value,
}

/// One registered backend. A backend owns one medium and any number of
/// optional operation facets.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Key-value operations, when supported by this backend.
    fn kv(&self) -> Option<Arc<dyn KvFacet>> {
        None
    }

    /// Drain in-flight writes and release the medium. Implementations must be
    /// idempotent and concurrent-close safe.
    async fn close(&self) -> Result<(), StorageError>;
}

/// Key-value operation group of a backend.
#[async_trait]
pub trait KvFacet: Send + Sync {
    /// Open one unit, rejecting double-opens and incompatible medium stamps.
    async fn open(&self, descriptor: KvUnitDescriptor) -> Result<Arc<dyn KvUnit>, StorageError>;
}

/// One opened key-value unit. Implementations are required to make resolved
/// writes durable before returning; callers own write ordering.
#[async_trait]
pub trait KvUnit: Send + Sync {
    async fn load_all(&self) -> Result<KvSnapshot, StorageError>;
    async fn put_record(&self, table: &str, key: &str, value: Value) -> Result<(), StorageError>;
    async fn delete_record(&self, table: &str, key: &str) -> Result<(), StorageError>;
    async fn delete_records(&self, table: &str, keys: &[String]) -> Result<(), StorageError>;
    /// Move one per-record document out of the readable set when the medium
    /// supports it. The default is `None`, matching optional TypeScript member.
    async fn backup_record(
        &self,
        _table: &str,
        _key: &str,
    ) -> Option<Result<String, StorageError>> {
        None
    }
    async fn set_global(&self, value: Value) -> Result<(), StorageError>;
    async fn close(&self) -> Result<(), StorageError>;
}

/// Derive the lifecycle service key for one named backend.
pub fn storage_backend_service_key(name: &str) -> String {
    format!("storage.backend.{name}")
}

type BackendMap = HashMap<String, Arc<dyn StorageBackend>>;

#[derive(Default)]
struct RegistryInner {
    backends: RwLock<BackendMap>,
}

/// Mutable named backend table. Cloning the registry clones the same hub.
#[derive(Clone, Default)]
pub struct BackendRegistry {
    inner: Arc<RegistryInner>,
}

impl BackendRegistry {
    /// Register a backend and return the registration whose drop unregisters
    /// exactly this contribution (a stale drop cannot remove a successor).
    pub fn register(
        &self,
        name: impl Into<String>,
        backend: Arc<dyn StorageBackend>,
    ) -> Result<BackendRegistration, StorageError> {
        let name = name.into();
        let mut backends = self
            .inner
            .backends
            .write()
            .expect("backend registry poisoned");
        if backends.contains_key(&name) {
            return Err(StorageError::new(
                StorageErrorCode::DuplicateBackend,
                format!("storage backend '{name}' is already registered"),
            ));
        }
        backends.insert(name.clone(), Arc::clone(&backend));
        drop(backends);
        Ok(BackendRegistration {
            registry: Arc::downgrade(&self.inner),
            name,
            backend,
        })
    }

    /// Remove a registration if and only if it still owns the current entry.
    pub fn unregister(&self, name: &str, backend: &Arc<dyn StorageBackend>) {
        let mut backends = self
            .inner
            .backends
            .write()
            .expect("backend registry poisoned");
        let owned = backends
            .get(name)
            .is_some_and(|current| Arc::ptr_eq(current, backend));
        if owned {
            backends.remove(name);
        }
    }

    /// Resolve one backend, failing loud with the registered set in the message.
    pub fn get(&self, name: &str) -> Result<Arc<dyn StorageBackend>, StorageError> {
        let backends = self
            .inner
            .backends
            .read()
            .expect("backend registry poisoned");
        backends.get(name).cloned().ok_or_else(|| {
            let registered = if backends.is_empty() {
                "none".to_string()
            } else {
                backends.keys().cloned().collect::<Vec<_>>().join(", ")
            };
            StorageError::new(
                StorageErrorCode::BackendNotFound,
                format!("storage backend '{name}' is not registered (registered: {registered})"),
            )
        })
    }

    /// Snapshot of registered names for diagnostics.
    pub fn names(&self) -> Vec<String> {
        self.inner
            .backends
            .read()
            .expect("backend registry poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

/// RAII registration handle returned by [`BackendRegistry::register`].
pub struct BackendRegistration {
    registry: Weak<RegistryInner>,
    name: String,
    backend: Arc<dyn StorageBackend>,
}

impl Drop for BackendRegistration {
    fn drop(&mut self) {
        if let Some(inner) = self.registry.upgrade() {
            let mut backends = inner.backends.write().expect("backend registry poisoned");
            let owned = backends
                .get(&self.name)
                .is_some_and(|current| Arc::ptr_eq(current, &self.backend));
            if owned {
                backends.remove(&self.name);
            }
        }
    }
}

/// The storage hub service: backend registry plus typed mounted data forms.
#[derive(Clone, Default)]
pub struct Storage {
    pub backend: BackendRegistry,
    forms: Arc<RwLock<HashMap<String, Arc<dyn Any + Send + Sync>>>>,
}

impl Storage {
    /// Mount one typed data-form facility. The returned guard unmounts only
    /// this contribution when dropped.
    pub fn mount<T: Any + Send + Sync>(
        &self,
        form: impl Into<String>,
        facility: Arc<T>,
    ) -> Result<FormRegistration, StorageError> {
        let form = form.into();
        let erased: Arc<dyn Any + Send + Sync> = facility;
        let mut forms = self.forms.write().expect("storage forms poisoned");
        if forms.contains_key(&form) {
            return Err(StorageError::new(
                StorageErrorCode::DuplicateMount,
                format!("storage form '{form}' is already mounted"),
            ));
        }
        forms.insert(form.clone(), erased);
        drop(forms);
        Ok(FormRegistration {
            forms: Arc::downgrade(&self.forms),
            form,
        })
    }

    /// Resolve and downcast one mounted data form.
    pub fn form<T: Any + Send + Sync>(&self, form: &str) -> Result<Arc<T>, StorageError> {
        let forms = self.forms.read().expect("storage forms poisoned");
        let value = forms.get(form).ok_or_else(|| {
            StorageError::new(
                StorageErrorCode::FormNotMounted,
                format!("storage form '{form}' is not mounted"),
            )
        })?;
        Arc::clone(value).downcast::<T>().map_err(|_| {
            StorageError::new(
                StorageErrorCode::FormNotMounted,
                format!("storage form '{form}' is mounted with a different Rust type"),
            )
        })
    }
}

/// RAII unmount handle for one mounted storage form.
pub struct FormRegistration {
    forms: Weak<RwLock<HashMap<String, Arc<dyn Any + Send + Sync>>>>,
    form: String,
}

impl Drop for FormRegistration {
    fn drop(&mut self) {
        if let Some(forms) = self.forms.upgrade() {
            forms
                .write()
                .expect("storage forms poisoned")
                .remove(&self.form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoopBackend;

    #[async_trait]
    impl StorageBackend for NoopBackend {
        async fn close(&self) -> Result<(), StorageError> {
            Ok(())
        }
    }

    #[test]
    fn validates_unit_names_like_the_typescript_regexp() {
        assert!(is_valid_unit_name("a"));
        assert!(is_valid_unit_name("abc_123"));
        assert!(!is_valid_unit_name(""));
        assert!(!is_valid_unit_name("0abc"));
        assert!(!is_valid_unit_name("Abc"));
        assert!(!is_valid_unit_name("a-b"));
    }

    #[test]
    fn stale_registration_does_not_remove_successor() {
        let registry = BackendRegistry::default();
        let first = registry.register("json", Arc::new(NoopBackend)).unwrap();
        drop(first);
        let second = registry.register("json", Arc::new(NoopBackend)).unwrap();
        let stale = BackendRegistration {
            registry: Weak::new(),
            name: "json".into(),
            backend: Arc::new(NoopBackend),
        };
        drop(stale);
        assert!(registry.get("json").is_ok());
        drop(second);
        assert!(registry.get("json").is_err());
    }
}
