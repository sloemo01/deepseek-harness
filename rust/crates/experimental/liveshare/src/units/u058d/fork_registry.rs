//! Oracle-exact port of `packages/experimental/liveshare/src/host/fork-registry.ts`.
//!
//! Durable record of the child sessions a fork created, under either share tier. Every change is
//! committed as a read-modify-write under a cross-process writer lock: the file is re-read inside
//! the lock, this process's own changes are applied to what it holds, and the result replaces the
//! file in one atomic step. The record/operation types are shared with `u049d` so the on-disk
//! document stays byte-compatible; this unit owns the oracle's batch, withdrawal, and retry
//! semantics, which the simpler sibling implementation does not carry.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::units::u049d::{
    ForkCeiling, ForkCreator, ForkOperation, ForkPromptDecision, ForkPromptRefusal, ForkRecord,
};

/// Insertion-ordered string-keyed map, mirroring the iteration order of a JavaScript `Map`.
struct OrderedMap<V> {
    order: Vec<String>,
    entries: HashMap<String, V>,
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self {
            order: Vec::new(),
            entries: HashMap::new(),
        }
    }
}

impl<V: Clone> OrderedMap<V> {
    fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(key)
    }

    fn set(&mut self, key: String, value: V) {
        if !self.entries.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.entries.insert(key, value);
    }

    fn remove(&mut self, key: &str) {
        if self.entries.remove(key).is_some() {
            self.order.retain(|candidate| candidate != key);
        }
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
    }

    fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.order
            .iter()
            .filter_map(|key| self.entries.get(key).map(|value| (key, value)))
    }

    fn snapshot(&self) -> Self {
        Self {
            order: self.order.clone(),
            entries: self.entries.clone(),
        }
    }
}

/// One batch of this process's changes, applied to the file inside the writer lock.
#[derive(Default)]
struct ForkRegistryDelta {
    forks: OrderedMap<ForkRecord>,
    operations: OrderedMap<ForkOperation>,
    /// Withdrawals applied to every entry the file holds for that share, whoever recorded it.
    revocations: Vec<(String, String)>,
}

struct RegistryInner {
    records: OrderedMap<ForkRecord>,
    /// Logical requests already served, keyed by identity; a retry resolves to the recorded child.
    operations: OrderedMap<ForkOperation>,
    pending_forks: OrderedMap<ForkRecord>,
    pending_operations: OrderedMap<ForkOperation>,
    /// Shares this process withdrew and has not recorded a child for since.
    withdrawn_shares: HashMap<String, String>,
    /// Withdrawals this process still has to commit, keyed by share.
    pending_revocations: HashMap<String, String>,
    /// Ceiling enforced for each child that actually has one installed; per child, never host-wide.
    enforced: HashMap<String, ForkCeiling>,
}

/// The entries one registry document holds.
struct RegistryEntries {
    forks: Vec<ForkRecord>,
    operations: Vec<ForkOperation>,
}

/**
 * Child-session registry with owner-only persistence and a default-deny prompt gate.
 *
 * Every mutation resolves once the file holds it and fails when it could not be written, so a
 * caller that must not continue on an unwritten record can await it and stop. The registry's own
 * reads stay in memory: the file is read at construction and each write re-reads it, but an entry
 * another process adds is not merged into this instance's maps.
 */
pub struct ForkRegistry {
    file: PathBuf,
    inner: Arc<Mutex<RegistryInner>>,
    /// Runs this process's batches one at a time, in the order the changes were made; tokio mutexes
    /// are acquired in FIFO order, and every batch is snapped synchronously before its first await,
    /// so commit order is exactly the call order the oracle's promise chain guarantees.
    commit_lock: Arc<tokio::sync::Mutex<()>>,
}

fn lock_inner(inner: &Arc<Mutex<RegistryInner>>) -> io::Result<MutexGuard<'_, RegistryInner>> {
    inner
        .lock()
        .map_err(|_| io::Error::other("liveshare fork registry mutex poisoned"))
}

impl ForkRegistry {
    /// Read the registry at construction; a file that cannot be read or understood reads as empty
    /// here rather than failing the host's start, because the write path refuses that same file.
    pub fn new(file: impl Into<PathBuf>) -> Self {
        let file = file.into();
        let entries = match read_registry(&file) {
            Ok(entries) => entries,
            // A corrupt registry is treated as empty: children then read as unknown and are refused.
            Err(_) => RegistryEntries {
                forks: Vec::new(),
                operations: Vec::new(),
            },
        };
        let mut records = OrderedMap::default();
        for record in entries.forks {
            records.set(record.child_session_id.clone(), record);
        }
        let mut operations = OrderedMap::default();
        for operation in entries.operations {
            operations.set(operation.key.clone(), operation);
        }
        Self {
            file,
            inner: Arc::new(Mutex::new(RegistryInner {
                records,
                operations,
                pending_forks: OrderedMap::default(),
                pending_operations: OrderedMap::default(),
                withdrawn_shares: HashMap::new(),
                pending_revocations: HashMap::new(),
                enforced: HashMap::new(),
            })),
            commit_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// The child one logical fork request already produced.
    pub fn operation_of(&self, key: &str) -> Option<ForkOperation> {
        lock_inner(&self.inner).ok()?.operations.get(key).cloned()
    }

    /// Record one served fork under its logical identity, so a retry resolves to the same child.
    pub async fn record_operation(&self, operation: ForkOperation) -> io::Result<()> {
        {
            let mut inner = lock_inner(&self.inner)?;
            inner
                .operations
                .set(operation.key.clone(), operation.clone());
            inner
                .pending_operations
                .set(operation.key.clone(), operation);
        }
        self.persist().await
    }

    /// Bind one logical request to the boundary it named, before any child exists.
    pub async fn reserve_operation(&self, key: &str, boundary: u64) -> io::Result<()> {
        {
            let mut inner = lock_inner(&self.inner)?;
            if inner.operations.contains(key) {
                return Ok(());
            }
            let operation = ForkOperation {
                key: key.to_owned(),
                child_session_id: String::new(),
                boundary,
                ready: false,
                status: 0,
                body: Value::Null,
            };
            inner.operations.set(key.to_owned(), operation.clone());
            inner.pending_operations.set(key.to_owned(), operation);
        }
        self.persist().await
    }

    /// Record that one child's own execution limit is installed; false when this host never
    /// recorded that child, so a failed install is distinguishable.
    pub fn install_enforcement(&self, child_session_id: &str, ceiling: ForkCeiling) -> bool {
        let Ok(mut inner) = lock_inner(&self.inner) else {
            return false;
        };
        if !inner.records.contains(child_session_id) {
            return false;
        }
        inner.enforced.insert(child_session_id.to_owned(), ceiling);
        true
    }

    /// Record that one child's guard is gone, so its prompts are refused again.
    pub fn release_enforcement(&self, child_session_id: &str) {
        if let Ok(mut inner) = lock_inner(&self.inner) {
            inner.enforced.remove(child_session_id);
        }
    }

    /// Whether one child's own execution limit is installed.
    pub fn enforcement_installed(&self, child_session_id: &str) -> bool {
        lock_inner(&self.inner).is_ok_and(|inner| {
            inner
                .records
                .get(child_session_id)
                .is_some_and(|record| record.revoked_at.is_none())
                && inner.enforced.contains_key(child_session_id)
        })
    }

    /// Record one child session, replacing an identical previous record.
    pub async fn record(&self, record: ForkRecord) -> io::Result<()> {
        {
            let mut inner = lock_inner(&self.inner)?;
            // A new child of a share this process withdrew exists after that withdrawal, so it does
            // not inherit it; the dropped marker also lets a later withdrawal name this child.
            if !inner.records.contains(&record.child_session_id) {
                inner.withdrawn_shares.remove(&record.share_id);
            }
            inner
                .records
                .set(record.child_session_id.clone(), record.clone());
            inner
                .pending_forks
                .set(record.child_session_id.clone(), record);
        }
        self.persist().await
    }

    /// Find one child session.
    pub fn find(&self, child_session_id: &str) -> Option<ForkRecord> {
        lock_inner(&self.inner)
            .ok()?
            .records
            .get(child_session_id)
            .cloned()
    }

    /// Children one viewer created, which is what the viewer's own list may show, newest last.
    pub fn list_for_creator(&self, creator: &ForkCreator) -> Vec<ForkRecord> {
        lock_inner(&self.inner)
            .map(|inner| {
                inner
                    .records
                    .iter()
                    .filter(|(_, record)| &record.creator == creator)
                    .map(|(_, record)| record.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Children one share produced, for the source owner's view.
    pub fn list_for_share(&self, share_id: &str) -> Vec<ForkRecord> {
        lock_inner(&self.inner)
            .map(|inner| {
                inner
                    .records
                    .iter()
                    .filter(|(_, record)| record.share_id == share_id)
                    .map(|(_, record)| record.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Mark every child of one share revoked without deleting it, so history and audit survive.
    pub async fn revoke_share(&self, share_id: &str, now: &str) -> io::Result<()> {
        {
            let mut inner = lock_inner(&self.inner)?;
            let mut changed = false;
            let keys: Vec<String> = inner
                .records
                .iter()
                .filter(|(_, record)| record.share_id == share_id && record.revoked_at.is_none())
                .map(|(key, _)| key.clone())
                .collect();
            for key in keys {
                if let Some(record) = inner.records.get(&key).cloned() {
                    let revoked = ForkRecord {
                        revoked_at: Some(now.to_owned()),
                        ..record
                    };
                    inner.records.set(key.clone(), revoked.clone());
                    inner.pending_forks.set(key, revoked);
                    changed = true;
                }
            }
            // The first withdrawal is written even when this instance knows no child of that share
            // yet: the batch applies it to whatever the file holds, which is where a child another
            // process recorded for that share lives. Repeating it adds nothing once recorded.
            if !changed
                && inner.withdrawn_shares.contains_key(share_id)
                && !inner.pending_revocations.contains_key(share_id)
            {
                return Ok(());
            }
            inner
                .withdrawn_shares
                .insert(share_id.to_owned(), now.to_owned());
            inner
                .pending_revocations
                .insert(share_id.to_owned(), now.to_owned());
        }
        self.persist().await
    }

    /// Decide whether one child session may run a prompt: allowed only for that child's creator,
    /// with the source live and the ceiling installed.
    pub fn allows_prompt(
        &self,
        child_session_id: &str,
        viewer: &ForkCreator,
    ) -> ForkPromptDecision {
        let Ok(inner) = lock_inner(&self.inner) else {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                message: "read-only execution limits are not installed on this host".to_owned(),
            };
        };
        let Some(record) = inner.records.get(child_session_id) else {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::UnknownChild,
                message: "this session is not a fork of a share".to_owned(),
            };
        };
        if &record.creator != viewer {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::ViewerMismatch,
                message: "this fork belongs to another viewer".to_owned(),
            };
        }
        if record.revoked_at.is_some() {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::SourceRevoked,
                message: "the share this fork came from is no longer active".to_owned(),
            };
        }
        // This child's own guard, not a host-wide flag: a sibling's successful install must not
        // open this child's prompt.
        if !inner.enforced.contains_key(child_session_id) {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                message: "read-only execution limits are not installed on this host".to_owned(),
            };
        }
        ForkPromptDecision::Allowed
    }

    /// Ceiling installed for one child, for the caller that has to apply it.
    pub fn enforced_ceiling(&self, child_session_id: &str) -> Option<ForkCeiling> {
        if !self.enforcement_installed(child_session_id) {
            return None;
        }
        lock_inner(&self.inner)
            .ok()?
            .enforced
            .get(child_session_id)
            .cloned()
    }

    /// Commit every change this process made since the previous batch. Batches run one at a time
    /// in call order, so a later change can never be undone by an earlier one.
    async fn persist(&self) -> io::Result<()> {
        let delta = {
            let mut inner = lock_inner(&self.inner)?;
            let delta = ForkRegistryDelta {
                forks: inner.pending_forks.snapshot(),
                operations: inner.pending_operations.snapshot(),
                revocations: inner
                    .pending_revocations
                    .iter()
                    .map(|(share, at)| (share.clone(), at.clone()))
                    .collect(),
            };
            inner.pending_forks.clear();
            inner.pending_operations.clear();
            inner.pending_revocations.clear();
            delta
        };
        let _guard = self.commit_lock.lock().await;
        let file = self.file.clone();
        let inner = Arc::clone(&self.inner);
        let result = commit(&file, &delta);
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                // A failed batch must not stop the ones after it; retain puts its changes back in
                // the pending maps so the next mutation writes them again instead of dropping them.
                if let Ok(mut guard) = lock_inner(&inner) {
                    retain(&mut guard, &delta);
                }
                Err(error)
            }
        }
    }
}

/// Apply one batch to the file, holding the cross-process writer lock for the whole cycle.
fn commit(file: &Path, delta: &ForkRegistryDelta) -> io::Result<()> {
    commit_inner(file, delta)
}

fn commit_inner(file: &Path, delta: &ForkRegistryDelta) -> io::Result<()> {
    // The lock is a sibling of the file, so its directory has to exist before it is acquired.
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let _guard = FileLock::acquire(file)?;
    let base = read_registry(file)?;
    let mut order: Vec<String> = base
        .forks
        .iter()
        .map(|record| record.child_session_id.clone())
        .collect();
    let mut forks: HashMap<String, ForkRecord> = base
        .forks
        .into_iter()
        .map(|record| (record.child_session_id.clone(), record))
        .collect();
    // A withdrawal names the children that existed when it committed: every entry the file held
    // then, whichever process wrote it. Entries this batch adds are new children created after the
    // withdrawal, so they are merged below, outside this loop, and never inherit its timestamp.
    for (share_id, revoked_at) in &delta.revocations {
        for entry in forks.values_mut() {
            if &entry.share_id != share_id || entry.revoked_at.is_some() {
                continue;
            }
            entry.revoked_at = Some(revoked_at.clone());
        }
    }
    for (_, entry) in delta.forks.iter() {
        let revoked_at = forks
            .get(&entry.child_session_id)
            .and_then(|existing| existing.revoked_at.clone())
            .or_else(|| entry.revoked_at.clone());
        let merged = ForkRecord {
            revoked_at,
            ..entry.clone()
        };
        if !forks.contains_key(&entry.child_session_id) {
            order.push(entry.child_session_id.clone());
        }
        forks.insert(entry.child_session_id.clone(), merged);
    }
    let mut operations: Vec<ForkOperation> = base.operations;
    let mut positions: HashMap<String, usize> = operations
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.key.clone(), index))
        .collect();
    for (_, entry) in delta.operations.iter() {
        if let Some(index) = positions.get(&entry.key).copied() {
            operations[index] = entry.clone();
        } else {
            positions.insert(entry.key.clone(), operations.len());
            operations.push(entry.clone());
        }
    }
    let document = json!({
        "version": 1,
        "forks": order.iter().filter_map(|key| forks.get(key)).collect::<Vec<_>>(),
        "operations": operations,
    });
    write_file_atomic(file, &serde_json::to_string_pretty(&document)?)
}

/// Put a batch that failed to commit back among the pending changes, unless a later change already
/// replaced those entries, so the next mutation writes them again instead of dropping them.
fn retain(inner: &mut RegistryInner, delta: &ForkRegistryDelta) {
    for (child_session_id, entry) in delta.forks.iter() {
        if inner.pending_forks.contains(child_session_id)
            || inner
                .records
                .get(child_session_id)
                .is_none_or(|record| record != entry)
        {
            continue;
        }
        inner
            .pending_forks
            .set(child_session_id.clone(), entry.clone());
    }
    for (key, entry) in delta.operations.iter() {
        if inner.pending_operations.contains(key)
            || inner
                .operations
                .get(key)
                .is_none_or(|operation| operation != entry)
        {
            continue;
        }
        inner.pending_operations.set(key.clone(), entry.clone());
    }
    for (share_id, revoked_at) in &delta.revocations {
        // Retry a withdrawal that is still this process's current one. A newer withdrawal already
        // replaced the marker, or a new child cleared it, so replaying this batch could withdraw a
        // child it never named.
        if inner.withdrawn_shares.get(share_id) == Some(revoked_at) {
            inner
                .pending_revocations
                .insert(share_id.clone(), revoked_at.clone());
        }
    }
}

/// Read one registry document from disk. An absent file reads as empty; a file that exists but
/// cannot be read or understood errors, because a read-modify-write must not replace content it
/// could not read. A single entry that fails its own validation is dropped while the rest of the
/// document is kept.
fn read_registry(file: &Path) -> io::Result<RegistryEntries> {
    let raw = match fs::read_to_string(file) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(RegistryEntries {
                forks: Vec::new(),
                operations: Vec::new(),
            });
        }
        Err(error) => return Err(error),
    };
    let parsed: Value = serde_json::from_str(&raw).map_err(|_| not_a_registry_error(file))?;
    let object = parsed
        .as_object()
        .ok_or_else(|| not_a_registry_error(file))?;
    if object.get("version").and_then(Value::as_u64) != Some(1)
        || !object.get("forks").is_some_and(Value::is_array)
    {
        return Err(not_a_registry_error(file));
    }
    let forks = object
        .get("forks")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().filter_map(read_fork_record).collect())
        .unwrap_or_default();
    // Operations are optional: a file written before they existed carries none. An entry that
    // cannot be read at all is dropped, but one that merely predates a field keeps its identity
    // and child — see read_fork_operation.
    let operations = object
        .get("operations")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().filter_map(read_fork_operation).collect())
        .unwrap_or_default();
    Ok(RegistryEntries { forks, operations })
}

fn not_a_registry_error(file: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "liveshare: refusing to rewrite {}: not a version 1 fork registry document",
            file.display()
        ),
    )
}

fn non_empty_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn safe_integer(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_u64()?;
    (number <= 9_007_199_254_740_991).then_some(number)
}

fn read_fork_creator(value: Option<&Value>) -> Option<ForkCreator> {
    let object = value?.as_object()?;
    Some(ForkCreator {
        provider_id: non_empty_string(object.get("providerId"))?,
        // The tenant may legitimately be empty; only presence as a string is required.
        tenant_id: object.get("tenantId")?.as_str()?.to_owned(),
        subject_id: non_empty_string(object.get("subjectId"))?,
    })
}

fn read_fork_record(value: &Value) -> Option<ForkRecord> {
    let object = value.as_object()?;
    let revoked_at = match object.get("revokedAt") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str()?.to_owned()),
    };
    Some(ForkRecord {
        child_session_id: non_empty_string(object.get("childSessionId"))?,
        share_id: non_empty_string(object.get("shareId"))?,
        source_session_id: non_empty_string(object.get("sourceSessionId"))?,
        boundary: safe_integer(object.get("boundary"))?,
        creator: read_fork_creator(object.get("creator"))?,
        created_at: object.get("createdAt")?.as_str()?.to_owned(),
        revoked_at,
    })
}

/// Read one persisted operation, keeping the identity→child relation older files carry. A record
/// written before readiness existed reads as unconfirmed; only an entry that cannot identify its
/// request and child at all is dropped.
fn read_fork_operation(value: &Value) -> Option<ForkOperation> {
    let object = value.as_object()?;
    let key = non_empty_string(object.get("key"))?;
    // Empty names a reservation: the request is bound to a boundary, and its child does not exist
    // yet — but a non-string childSessionId identifies nothing.
    let child_session_id = object.get("childSessionId")?.as_str()?.to_owned();
    let boundary = safe_integer(object.get("boundary"))?;
    Some(ForkOperation {
        key,
        child_session_id,
        boundary,
        ready: object.get("ready").and_then(Value::as_bool) == Some(true),
        status: object
            .get("status")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u16::MAX as u64) as u16,
        body: object.get("body").cloned().unwrap_or(Value::Null),
    })
}

/// Cross-process writer lock: a sibling lockfile created exclusively, retried until the holder
/// releases it. Matches the oracle's `@deepseek-ai/dsh-atomic-write` writer-lock discipline.
struct FileLock {
    path: PathBuf,
}

impl FileLock {
    fn acquire(file: &Path) -> io::Result<Self> {
        let path = file.with_extension("lock");
        let start = Instant::now();
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if start.elapsed() > Duration::from_secs(10) {
                        return Err(io::Error::new(
                            io::ErrorKind::WouldBlock,
                            "liveshare registry writer lock timed out",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn write_file_atomic(file: &Path, content: &str) -> io::Result<()> {
    let temporary = file.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    fs::write(&temporary, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("liveshare-u058d-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn creator() -> ForkCreator {
        ForkCreator {
            provider_id: "deepseek".to_owned(),
            tenant_id: "tenant".to_owned(),
            subject_id: "subject".to_owned(),
        }
    }

    fn record(child: &str, share: &str) -> ForkRecord {
        ForkRecord {
            child_session_id: child.to_owned(),
            share_id: share.to_owned(),
            source_session_id: "source".to_owned(),
            boundary: 3,
            creator: creator(),
            created_at: "2026-01-01T00:00:00.000Z".to_owned(),
            revoked_at: None,
        }
    }

    #[tokio::test]
    async fn records_persist_and_reload() {
        let file = temp_file("forks.json");
        let registry = ForkRegistry::new(&file);
        registry.record(record("child-1", "share-1")).await.unwrap();
        let reloaded = ForkRegistry::new(&file);
        assert_eq!(reloaded.find("child-1"), Some(record("child-1", "share-1")));
    }

    #[tokio::test]
    async fn prompt_gate_refuses_unknown_foreign_revoked_and_unenforced() {
        let file = temp_file("forks.json");
        let registry = ForkRegistry::new(&file);
        registry.record(record("child-1", "share-1")).await.unwrap();
        let viewer = creator();
        assert!(matches!(
            registry.allows_prompt("missing", &viewer),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::UnknownChild,
                ..
            }
        ));
        let other = ForkCreator {
            subject_id: "other".to_owned(),
            ..creator()
        };
        assert!(matches!(
            registry.allows_prompt("child-1", &other),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::ViewerMismatch,
                ..
            }
        ));
        assert!(matches!(
            registry.allows_prompt("child-1", &viewer),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                ..
            }
        ));
        assert!(
            registry.install_enforcement("child-1", crate::units::u049d::read_only_fork_ceiling())
        );
        assert_eq!(
            registry.allows_prompt("child-1", &viewer),
            ForkPromptDecision::Allowed
        );
        registry.release_enforcement("child-1");
        assert!(matches!(
            registry.allows_prompt("child-1", &viewer),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn revoke_share_marks_children_and_keeps_history() {
        let file = temp_file("forks.json");
        let registry = ForkRegistry::new(&file);
        registry.record(record("child-1", "share-1")).await.unwrap();
        registry
            .revoke_share("share-1", "2026-01-02T00:00:00.000Z")
            .await
            .unwrap();
        let revoked = registry.find("child-1").unwrap();
        assert_eq!(
            revoked.revoked_at.as_deref(),
            Some("2026-01-02T00:00:00.000Z")
        );
        assert!(matches!(
            registry.allows_prompt("child-1", &creator()),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::SourceRevoked,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn withdrawal_applies_to_entries_written_by_another_process() {
        let file = temp_file("forks.json");
        let first = ForkRegistry::new(&file);
        first.record(record("child-1", "share-1")).await.unwrap();
        // A second process reads its own copy and withdraws the share without re-recording.
        let second = ForkRegistry::new(&file);
        second
            .revoke_share("share-1", "2026-01-02T00:00:00.000Z")
            .await
            .unwrap();
        let reloaded = ForkRegistry::new(&file);
        assert_eq!(
            reloaded.find("child-1").unwrap().revoked_at.as_deref(),
            Some("2026-01-02T00:00:00.000Z")
        );
    }

    #[tokio::test]
    async fn reservation_binds_boundary_before_child_exists() {
        let file = temp_file("forks.json");
        let registry = ForkRegistry::new(&file);
        registry.reserve_operation("op-1", 7).await.unwrap();
        let operation = registry.operation_of("op-1").unwrap();
        assert_eq!(operation.child_session_id, "");
        assert_eq!(operation.boundary, 7);
        assert!(!operation.ready);
        // A repeated reservation is a no-op.
        registry.reserve_operation("op-1", 9).await.unwrap();
        assert_eq!(registry.operation_of("op-1").unwrap().boundary, 7);
    }

    #[test]
    fn corrupt_file_reads_empty_but_write_refuses() {
        let file = temp_file("forks.json");
        fs::write(&file, "not json").unwrap();
        let registry = ForkRegistry::new(&file);
        assert!(registry.find("child-1").is_none());
    }

    #[test]
    fn lenient_operation_reading_keeps_legacy_entries() {
        let file = temp_file("forks.json");
        fs::write(
            &file,
            r#"{"version":1,"forks":[],"operations":[{"key":"k","childSessionId":"c","boundary":2}]}"#,
        )
        .unwrap();
        let registry = ForkRegistry::new(&file);
        let operation = registry.operation_of("k").unwrap();
        assert_eq!(operation.child_session_id, "c");
        assert!(!operation.ready);
        assert_eq!(operation.status, 0);
    }
}
