//! Domain data form ported from `packages/storage/storage-domain`.
//!
//! A domain is schema-validated, authoritative in-memory state over one backend
//! KV unit. Every write is serialized per domain, reaches durable storage before
//! memory is mutated, and emits a change event only after both commit points.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_storage_storage::units::u034c::{
    KvSnapshot, KvUnit, KvUnitDescriptor, KvUnitLayout, Storage, StorageBackend, StorageError,
    StorageErrorCode, is_valid_unit_name,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, broadcast};

/// Discriminant codes carried by [`DomainError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DomainErrorCode {
    AlreadyOpen,
    FacetUnsupported,
    InvalidRecord,
    MissingKey,
    Closed,
}

impl DomainErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AlreadyOpen => "already-open",
            Self::FacetUnsupported => "facet-unsupported",
            Self::InvalidRecord => "invalid-record",
            Self::MissingKey => "missing-key",
            Self::Closed => "closed",
        }
    }
}

/// Location of a schema-invalid durable record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidRecordDetail {
    /// Empty for the global singleton.
    pub table: String,
    /// Empty for the global singleton.
    pub key: String,
}

/// Error type of the domain layer. Backend `StorageError`s pass through the
/// public API unchanged rather than being rewrapped.
#[derive(Debug, Clone, PartialEq)]
pub struct DomainError {
    pub code: DomainErrorCode,
    pub message: String,
    pub detail: Option<InvalidRecordDetail>,
}

impl DomainError {
    pub fn new(code: DomainErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
        }
    }

    pub fn invalid_record(domain: &str, table: &str, key: &str, cause: impl Display) -> Self {
        let slot = if table.is_empty() {
            "global".to_string()
        } else {
            format!("record '{key}' in table '{table}'")
        };
        Self {
            code: DomainErrorCode::InvalidRecord,
            message: format!("domain '{domain}': stored {slot} does not match its schema: {cause}"),
            detail: Some(InvalidRecordDetail {
                table: table.into(),
                key: key.into(),
            }),
        }
    }

    pub fn closed(domain: &str) -> Self {
        Self::new(
            DomainErrorCode::Closed,
            format!("domain '{domain}' is closed"),
        )
    }
}

impl Display for DomainError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}
impl Error for DomainError {}

/// Public error type of domain operations: domain errors and backend errors
/// remain distinguishable, matching the TypeScript pass-through contract.
#[derive(Debug)]
pub enum DomainFailure {
    Domain(DomainError),
    Storage(StorageError),
}

impl Display for DomainFailure {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Domain(error) => error.fmt(f),
            Self::Storage(error) => error.fmt(f),
        }
    }
}
impl Error for DomainFailure {}

impl From<DomainError> for DomainFailure {
    fn from(value: DomainError) -> Self {
        Self::Domain(value)
    }
}
impl From<StorageError> for DomainFailure {
    fn from(value: StorageError) -> Self {
        Self::Storage(value)
    }
}

/// One durable domain change. `table` and `key` are empty for global writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "lowercase")]
pub enum DomainChanged {
    Put {
        domain: String,
        table: String,
        key: String,
        value: Value,
    },
    Deleted {
        domain: String,
        table: String,
        key: String,
    },
}

/// Validates one durable JSON value. The returned value permits validators to
/// apply schema defaults/coercion, like zod's parse output.
pub type RecordValidator = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

/// One table declaration.
#[derive(Clone)]
pub struct DomainTableSpec {
    pub value_schema: RecordValidator,
}

/// Global singleton declaration: schema plus pre-first-write initial value.
#[derive(Clone)]
pub struct DomainGlobalSpec {
    pub schema: RecordValidator,
    pub initial: Value,
}

/// Static declaration of one domain.
#[derive(Clone)]
pub struct DomainSpec {
    pub name: String,
    pub version: u32,
    pub layout: Option<KvUnitLayout>,
    pub compatible_versions: Vec<u32>,
    pub invalid_records: Option<InvalidRecordsPolicy>,
    pub global: Option<DomainGlobalSpec>,
    pub tables: HashMap<String, DomainTableSpec>,
}

/// Policy for schema-invalid records that represent disposable derived data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InvalidRecordsPolicy {
    BackupAndSkip,
}

/// Declare one table.
pub fn domain_table<F>(schema: F) -> DomainTableSpec
where
    F: Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
{
    DomainTableSpec {
        value_schema: Arc::new(schema),
    }
}

/// Validate and return a domain declaration. Misconfiguration fails loud
/// before a medium is touched.
pub fn define_domain(spec: DomainSpec) -> Result<DomainSpec, DomainError> {
    if !is_valid_unit_name(&spec.name) {
        return Err(DomainError::new(
            DomainErrorCode::InvalidRecord,
            format!("domain name '{}' must match ^[a-z][a-z0-9_]*$", spec.name),
        ));
    }
    for compatible in &spec.compatible_versions {
        if *compatible >= spec.version {
            return Err(DomainError::new(
                DomainErrorCode::InvalidRecord,
                format!(
                    "domain '{}' compatibleVersions entries must be below version {}, got {compatible}",
                    spec.name, spec.version
                ),
            ));
        }
    }
    for table in spec.tables.keys() {
        if !is_valid_unit_name(table) {
            return Err(DomainError::new(
                DomainErrorCode::InvalidRecord,
                format!(
                    "domain '{}' table name '{table}' must match ^[a-z][a-z0-9_]*$",
                    spec.name
                ),
            ));
        }
    }
    if let Some(global) = &spec.global {
        if (global.schema)(&Value::Null).is_ok() {
            return Err(DomainError::new(
                DomainErrorCode::InvalidRecord,
                format!(
                    "domain '{}' global schema must not accept null: null is the medium's never-written sentinel",
                    spec.name
                ),
            ));
        }
    }
    Ok(spec)
}

/// Project a domain spec onto the backend-facing unit descriptor.
pub fn descriptor_of(spec: &DomainSpec) -> KvUnitDescriptor {
    KvUnitDescriptor {
        name: spec.name.clone(),
        version: spec.version,
        tables: spec.tables.keys().cloned().collect(),
        has_global: spec.global.is_some(),
        layout: spec.layout.unwrap_or_default(),
        compatible_versions: spec.compatible_versions.clone(),
    }
}

/// Plugin configuration: route each domain to a named backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub backend: String,
    #[serde(default)]
    pub routes: HashMap<String, String>,
}

struct DomainState {
    tables: HashMap<String, HashMap<String, Value>>,
    global: Value,
    failure: Option<StorageError>,
    closed: bool,
}

struct DomainInner {
    name: String,
    unit: Arc<dyn KvUnit>,
    has_global: bool,
    state: Mutex<DomainState>,
    write_lock: AsyncMutex<()>,
    disposing: AtomicBool,
    events: broadcast::Sender<DomainChanged>,
    on_closed: Mutex<Option<Box<dyn FnOnce() + Send + Sync>>>,
}

impl DomainInner {
    fn assert_readable(&self) -> Result<(), DomainFailure> {
        let state = self.state.lock().expect("domain state poisoned");
        if state.closed {
            return Err(DomainError::closed(&self.name).into());
        }
        if let Some(error) = &state.failure {
            return Err(error.clone().into());
        }
        Ok(())
    }

    fn emit(&self, change: DomainChanged) {
        // A lagging or absent listener cannot retract an already committed write.
        let _ = self.events.send(change);
    }

    fn record_failure_if_unknown(&self, error: &DomainFailure) {
        if let DomainFailure::Storage(storage) = error {
            if storage.code == StorageErrorCode::UnknownState {
                self.state.lock().expect("domain state poisoned").failure = Some(storage.clone());
            }
        }
    }
}

/// Global singleton handle of an open domain.
#[derive(Clone)]
pub struct DomainGlobal {
    inner: Arc<DomainInner>,
}

impl DomainGlobal {
    /// Current value synchronously from authoritative memory.
    pub fn get(&self) -> Result<Value, DomainFailure> {
        self.inner.assert_readable()?;
        Ok(self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .global
            .clone())
    }

    /// Durably replace the singleton and emit after commit.
    pub async fn set(&self, value: Value) -> Result<(), DomainFailure> {
        if self.inner.disposing.load(Ordering::SeqCst) {
            return Err(DomainError::closed(&self.inner.name).into());
        }
        let _serialization = self.inner.write_lock.lock().await;
        if let Some(error) = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .failure
            .clone()
        {
            return Err(error.into());
        }
        let result = self.inner.unit.set_global(value.clone()).await;
        match result {
            Ok(()) => {
                self.inner
                    .state
                    .lock()
                    .expect("domain state poisoned")
                    .global = value.clone();
                self.inner.emit(DomainChanged::Put {
                    domain: self.inner.name.clone(),
                    table: String::new(),
                    key: String::new(),
                    value,
                });
                Ok(())
            }
            Err(error) => {
                let failure = DomainFailure::from(error);
                self.inner.record_failure_if_unknown(&failure);
                Err(failure)
            }
        }
    }
}

/// Handle on one declared table.
#[derive(Clone)]
pub struct KvTable {
    inner: Arc<DomainInner>,
    table: String,
}

impl KvTable {
    pub fn get(&self, key: &str) -> Result<Option<Value>, DomainFailure> {
        self.inner.assert_readable()?;
        Ok(self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .and_then(|records| records.get(key).cloned()))
    }

    pub fn entries(&self) -> Result<Vec<(String, Value)>, DomainFailure> {
        self.inner.assert_readable()?;
        Ok(self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .map(|records| {
                records
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn keys(&self) -> Result<Vec<String>, DomainFailure> {
        self.inner.assert_readable()?;
        Ok(self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .map(|records| records.keys().cloned().collect())
            .unwrap_or_default())
    }

    pub fn size(&self) -> Result<usize, DomainFailure> {
        self.inner.assert_readable()?;
        Ok(self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .map_or(0, HashMap::len))
    }

    pub async fn put(&self, key: &str, value: Value) -> Result<(), DomainFailure> {
        self.write_one(key, Some(value)).await.map(|_| ())
    }

    pub async fn delete(&self, key: &str) -> Result<bool, DomainFailure> {
        if self.inner.disposing.load(Ordering::SeqCst) {
            return Err(DomainError::closed(&self.inner.name).into());
        }
        let _serialization = self.inner.write_lock.lock().await;
        if let Some(error) = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .failure
            .clone()
        {
            return Err(error.into());
        }
        let exists = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .is_some_and(|records| records.contains_key(key));
        if !exists {
            return Ok(false);
        }
        match self.inner.unit.delete_record(&self.table, key).await {
            Ok(()) => {
                self.inner
                    .state
                    .lock()
                    .expect("domain state poisoned")
                    .tables
                    .get_mut(&self.table)
                    .expect("declared table")
                    .remove(key);
                self.inner.emit(DomainChanged::Deleted {
                    domain: self.inner.name.clone(),
                    table: self.table.clone(),
                    key: key.into(),
                });
                Ok(true)
            }
            Err(error) => {
                let failure = DomainFailure::from(error);
                self.inner.record_failure_if_unknown(&failure);
                Err(failure)
            }
        }
    }

    /// Delete several records in one serialized write slot and one backend batch.
    pub async fn delete_many(&self, keys: &[String]) -> Result<usize, DomainFailure> {
        if self.inner.disposing.load(Ordering::SeqCst) {
            return Err(DomainError::closed(&self.inner.name).into());
        }
        let _serialization = self.inner.write_lock.lock().await;
        if let Some(error) = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .failure
            .clone()
        {
            return Err(error.into());
        }
        let present: Vec<String> = {
            let state = self.inner.state.lock().expect("domain state poisoned");
            let records = state.tables.get(&self.table).expect("declared table");
            keys.iter()
                .collect::<HashSet<_>>()
                .into_iter()
                .filter(|key| records.contains_key(key.as_str()))
                .map(|key| key.to_string())
                .collect()
        };
        if present.is_empty() {
            return Ok(0);
        }
        match self.inner.unit.delete_records(&self.table, &present).await {
            Ok(()) => {
                {
                    let mut state = self.inner.state.lock().expect("domain state poisoned");
                    let records = state.tables.get_mut(&self.table).expect("declared table");
                    for key in &present {
                        records.remove(key);
                    }
                }
                for key in &present {
                    self.inner.emit(DomainChanged::Deleted {
                        domain: self.inner.name.clone(),
                        table: self.table.clone(),
                        key: key.clone(),
                    });
                }
                Ok(present.len())
            }
            Err(error) => {
                let failure = DomainFailure::from(error);
                self.inner.record_failure_if_unknown(&failure);
                Err(failure)
            }
        }
    }

    /// Atomic read-modify-write at the operation's write-chain slot.
    pub async fn update<F>(&self, key: &str, update: F) -> Result<Value, DomainFailure>
    where
        F: FnOnce(Value) -> Value + Send,
    {
        if self.inner.disposing.load(Ordering::SeqCst) {
            return Err(DomainError::closed(&self.inner.name).into());
        }
        let _serialization = self.inner.write_lock.lock().await;
        if let Some(error) = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .failure
            .clone()
        {
            return Err(error.into());
        }
        let current = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .get(&self.table)
            .and_then(|records| records.get(key).cloned())
            .ok_or_else(|| {
                DomainError::new(
                    DomainErrorCode::MissingKey,
                    format!(
                        "domain '{}' table '{}' has no record '{key}' to update",
                        self.inner.name, self.table
                    ),
                )
            })?;
        let next = update(current);
        self.write_one_locked(key, next).await
    }

    async fn write_one(&self, key: &str, value: Option<Value>) -> Result<Value, DomainFailure> {
        let value = value.expect("write_one is only used for puts");
        if self.inner.disposing.load(Ordering::SeqCst) {
            return Err(DomainError::closed(&self.inner.name).into());
        }
        let _serialization = self.inner.write_lock.lock().await;
        if let Some(error) = self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .failure
            .clone()
        {
            return Err(error.into());
        }
        self.write_one_locked(key, value).await
    }

    async fn write_one_locked(&self, key: &str, value: Value) -> Result<Value, DomainFailure> {
        match self
            .inner
            .unit
            .put_record(&self.table, key, value.clone())
            .await
        {
            Ok(()) => {
                self.inner
                    .state
                    .lock()
                    .expect("domain state poisoned")
                    .tables
                    .get_mut(&self.table)
                    .expect("declared table")
                    .insert(key.into(), value.clone());
                self.inner.emit(DomainChanged::Put {
                    domain: self.inner.name.clone(),
                    table: self.table.clone(),
                    key: key.into(),
                    value: value.clone(),
                });
                Ok(value)
            }
            Err(error) => {
                let failure = DomainFailure::from(error);
                self.inner.record_failure_if_unknown(&failure);
                Err(failure)
            }
        }
    }
}

/// One open domain. Handles are cheap clones of the same runtime.
#[derive(Clone)]
pub struct Domain {
    inner: Arc<DomainInner>,
    close_lock: Arc<AsyncMutex<bool>>,
}

impl Domain {
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DomainChanged> {
        self.inner.events.subscribe()
    }

    pub fn global(&self) -> Result<DomainGlobal, DomainError> {
        if !self.inner.has_global {
            return Err(DomainError::new(
                DomainErrorCode::InvalidRecord,
                format!("domain '{}' declares no global", self.inner.name),
            ));
        }
        Ok(DomainGlobal {
            inner: Arc::clone(&self.inner),
        })
    }

    pub fn table(&self, name: &str) -> Result<KvTable, DomainError> {
        if !self
            .inner
            .state
            .lock()
            .expect("domain state poisoned")
            .tables
            .contains_key(name)
        {
            return Err(DomainError::new(
                DomainErrorCode::InvalidRecord,
                format!("domain '{}' declares no table '{name}'", self.inner.name),
            ));
        }
        Ok(KvTable {
            inner: Arc::clone(&self.inner),
            table: name.into(),
        })
    }

    /// Reject new writes, drain accepted writes, close the backend unit, then
    /// free the domain name. Idempotent and concurrent-close safe.
    pub async fn close(&self) -> Result<(), DomainFailure> {
        let mut close_complete = self.close_lock.lock().await;
        if *close_complete {
            return Ok(());
        }
        self.inner.disposing.store(true, Ordering::SeqCst);
        let _drain = self.inner.write_lock.lock().await;
        self.inner.unit.close().await?;
        self.inner
            .state
            .lock()
            .expect("domain state poisoned")
            .closed = true;
        if let Some(on_closed) = self
            .inner
            .on_closed
            .lock()
            .expect("domain close hook poisoned")
            .take()
        {
            on_closed();
        }
        *close_complete = true;
        Ok(())
    }
}

struct FacilityShared {
    storage: Storage,
    config: Config,
    domains: Mutex<HashMap<String, Domain>>,
    reserved: Mutex<HashSet<String>>,
}

/// Mounted domain facility. It owns route resolution, single-open enforcement
/// and durable-boundary schema validation.
pub struct DomainFacility {
    shared: Arc<FacilityShared>,
}

impl DomainFacility {
    pub fn new(storage: Storage, config: Config) -> Self {
        Self {
            shared: Arc::new(FacilityShared {
                storage,
                config,
                domains: Mutex::new(HashMap::new()),
                reserved: Mutex::new(HashSet::new()),
            }),
        }
    }

    /// Open one declared domain over its routed backend.
    pub async fn open(&self, spec: DomainSpec) -> Result<Domain, DomainFailure> {
        define_domain(spec.clone()).map_err(DomainFailure::from)?;
        if !self
            .shared
            .reserved
            .lock()
            .expect("domain reservations poisoned")
            .insert(spec.name.clone())
        {
            return Err(DomainError::new(
                DomainErrorCode::AlreadyOpen,
                format!("domain '{}' is already open", spec.name),
            )
            .into());
        }
        self.open_reserved(spec).await
    }

    async fn open_reserved(&self, spec: DomainSpec) -> Result<Domain, DomainFailure> {
        let name = spec.name.clone();
        let open_result = self.open_reserved_inner(spec).await;
        if open_result.is_err() {
            self.shared
                .reserved
                .lock()
                .expect("domain reservations poisoned")
                .remove(&name);
        }
        open_result
    }

    async fn open_reserved_inner(&self, spec: DomainSpec) -> Result<Domain, DomainFailure> {
        let backend_name = self
            .shared
            .config
            .routes
            .get(&spec.name)
            .unwrap_or(&self.shared.config.backend)
            .clone();
        let backend: Arc<dyn StorageBackend> = self.shared.storage.backend.get(&backend_name)?;
        let facet = backend.kv().ok_or_else(|| {
            DomainError::new(
                DomainErrorCode::FacetUnsupported,
                format!(
                    "backend '{backend_name}' routed for domain '{}' has no kv facet",
                    spec.name
                ),
            )
        })?;
        let unit = facet.open(descriptor_of(&spec)).await?;
        let snapshot = match unit.load_all().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let _ = unit.close().await;
                return Err(error.into());
            }
        };
        match self.construct_domain(spec, unit, snapshot).await {
            Ok(domain) => Ok(domain),
            Err(error) => Err(error),
        }
    }

    async fn construct_domain(
        &self,
        spec: DomainSpec,
        unit: Arc<dyn KvUnit>,
        snapshot: KvSnapshot,
    ) -> Result<Domain, DomainFailure> {
        let mut tables = HashMap::new();
        for (table, table_spec) in &spec.tables {
            let mut records = HashMap::new();
            for (key, raw) in snapshot.tables.get(table).cloned().unwrap_or_default() {
                match (table_spec.value_schema)(&raw) {
                    Ok(parsed) => {
                        records.insert(key, parsed);
                    }
                    Err(cause) => {
                        if spec.invalid_records != Some(InvalidRecordsPolicy::BackupAndSkip) {
                            let _ = unit.close().await;
                            return Err(DomainError::invalid_record(
                                &spec.name, table, &key, cause,
                            )
                            .into());
                        }
                        match unit.backup_record(table, &key).await {
                            Some(Ok(moved)) => {
                                tracing::error!(
                                    domain = spec.name,
                                    table,
                                    key,
                                    moved,
                                    cause,
                                    "stored record failed schema validation; moved aside and treated as absent"
                                );
                            }
                            Some(Err(error)) => {
                                let _ = unit.close().await;
                                return Err(error.into());
                            }
                            None => {
                                let _ = unit.close().await;
                                return Err(DomainError::invalid_record(
                                    &spec.name, table, &key, cause,
                                )
                                .into());
                            }
                        }
                    }
                }
            }
            tables.insert(table.clone(), records);
        }
        let global = if let Some(global_spec) = &spec.global {
            if snapshot.global.is_null() {
                global_spec.initial.clone()
            } else {
                match (global_spec.schema)(&snapshot.global) {
                    Ok(value) => value,
                    Err(cause) => {
                        let _ = unit.close().await;
                        return Err(DomainError::invalid_record(&spec.name, "", "", cause).into());
                    }
                }
            }
        } else {
            Value::Null
        };

        let (events, _) = broadcast::channel(256);
        let domain_name = spec.name.clone();
        let weak_facility = Arc::downgrade(&self.shared);
        let inner = Arc::new(DomainInner {
            name: spec.name.clone(),
            unit,
            has_global: spec.global.is_some(),
            state: Mutex::new(DomainState {
                tables,
                global,
                failure: None,
                closed: false,
            }),
            write_lock: AsyncMutex::new(()),
            disposing: AtomicBool::new(false),
            events,
            on_closed: Mutex::new(Some(Box::new(move || {
                if let Some(facility) = weak_facility.upgrade() {
                    facility
                        .domains
                        .lock()
                        .expect("open domains poisoned")
                        .remove(&domain_name);
                    facility
                        .reserved
                        .lock()
                        .expect("domain reservations poisoned")
                        .remove(&domain_name);
                }
            }))),
        });
        let domain = Domain {
            inner,
            close_lock: Arc::new(AsyncMutex::new(false)),
        };
        self.shared
            .domains
            .lock()
            .expect("open domains poisoned")
            .insert(spec.name.clone(), domain.clone());
        Ok(domain)
    }

    /// Look up one open domain by name, for diagnostics.
    pub fn get(&self, name: &str) -> Option<Domain> {
        self.shared
            .domains
            .lock()
            .expect("open domains poisoned")
            .get(name)
            .cloned()
    }

    /// Close every domain left open when the facility unmounts.
    pub async fn close_all(&self) -> Result<(), DomainFailure> {
        let domains: Vec<Domain> = self
            .shared
            .domains
            .lock()
            .expect("open domains poisoned")
            .values()
            .cloned()
            .collect();
        for domain in domains {
            domain.close().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_projection_matches_spec() {
        let spec = DomainSpec {
            name: "settings".into(),
            version: 3,
            layout: Some(KvUnitLayout::PerRecord),
            compatible_versions: vec![2],
            invalid_records: None,
            global: None,
            tables: HashMap::from([("records".into(), domain_table(|v| Ok(v.clone())))]),
        };
        let descriptor = descriptor_of(&spec);
        assert_eq!(descriptor.name, "settings");
        assert_eq!(descriptor.version, 3);
        assert_eq!(descriptor.tables, vec!["records"]);
        assert_eq!(descriptor.layout, KvUnitLayout::PerRecord);
        assert_eq!(descriptor.compatible_versions, vec![2]);
    }
}
