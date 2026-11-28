use super::client::CancellationToken;
use super::types::{
    MAX_TIMER_DELAY_MS, McpCloseResult, McpConnectionFailureReason, McpConnectionStatus,
    McpManagedServerEntry, McpManagedServerStatus, McpManagedServerView, McpOAuthAttemptView,
    McpProbeResult, McpServerRegistration, McpTransport,
};
use async_trait::async_trait;
use dsh_prelude::serde::de::{MapAccess, Visitor};
use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, broadcast, watch};

/// Insertion-ordered string-keyed map. JSON object order is externally visible
/// in `list()`, so the migration cannot use a sorted or hash-backed map here.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderedMap<V> {
    entries: Vec<(String, V)>,
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V> OrderedMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&String, &mut V)> {
        self.entries.iter_mut().map(|(key, value)| (&*key, value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.entries.iter_mut().map(|(_, value)| value)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.iter().any(|(candidate, _)| candidate == key)
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.entries
            .iter_mut()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }

    pub fn insert(&mut self, key: String, value: V) -> Option<V> {
        if let Some((_, existing)) = self
            .entries
            .iter_mut()
            .find(|(candidate, _)| candidate == &key)
        {
            return Some(std::mem::replace(existing, value));
        }
        self.entries.push((key, value));
        None
    }

    pub fn shift_remove(&mut self, key: &str) -> Option<V> {
        let index = self
            .entries
            .iter()
            .position(|(candidate, _)| candidate == key)?;
        Some(self.entries.remove(index).1)
    }

    pub fn extend(&mut self, values: impl IntoIterator<Item = (String, V)>) {
        for (key, value) in values {
            self.insert(key, value);
        }
    }
}

impl<V> From<Vec<(String, V)>> for OrderedMap<V> {
    fn from(entries: Vec<(String, V)>) -> Self {
        let mut map = Self::new();
        map.extend(entries);
        map
    }
}

impl<V> FromIterator<(String, V)> for OrderedMap<V> {
    fn from_iter<T: IntoIterator<Item = (String, V)>>(iter: T) -> Self {
        Self::from(iter.into_iter().collect::<Vec<_>>())
    }
}

impl<V> IntoIterator for OrderedMap<V> {
    type Item = (String, V);
    type IntoIter = std::vec::IntoIter<(String, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, V> IntoIterator for &'a OrderedMap<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (String, V)>,
        fn(&'a (String, V)) -> (&'a String, &'a V),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(|(key, value)| (key, value))
    }
}

impl<V: Serialize> Serialize for OrderedMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.entries.iter().map(|(key, value)| (key, value)))
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for OrderedVisitor<V> {
            type Value = OrderedMap<V>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string-keyed object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = OrderedMap::new();
                while let Some((key, value)) = access.next_entry::<String, V>()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }
        deserializer.deserialize_map(OrderedVisitor(std::marker::PhantomData))
    }
}

/// Server entries keyed by server name, preserving settings document order.
pub type ManagedServerEntries = OrderedMap<McpManagedServerEntry>;

/// Manager configuration with live server entries. In the Cordis source the
/// map is volatile; native composition updates it through `set_configured`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Config {
    pub servers: ManagedServerEntries,
}

/// Host-owned MCP client behavior used by the manager. Validation includes
/// client-owned server-name, template, OAuth, reconnect, and transport rules;
/// the manager owns cross-transport entry shape and lifecycle reconciliation.
#[async_trait]
pub trait McpClientHost: Send + Sync {
    fn validate(&self, name: &str, entry: &McpManagedServerEntry) -> Result<(), String>;
    async fn mount(
        &self,
        name: &str,
        entry: &McpManagedServerEntry,
    ) -> Result<Arc<dyn McpServerInstance>, String>;
    async fn probe(
        &self,
        name: &str,
        entry: &McpManagedServerEntry,
        cancellation: CancellationToken,
    ) -> Result<McpProbeResult, String>;

    /// Create or reuse the host's OAuth attempt supervisor for an entry.
    /// Hosts without OAuth support reject here just as the source host rejects
    /// an entry whose client configuration cannot provide authorization.
    fn authorization(
        &self,
        _name: &str,
        _entry: &McpManagedServerEntry,
    ) -> Result<Arc<dyn McpOAuthAuthorization>, String> {
        Err("mcp-manager: OAuth is not configured for this server".into())
    }
}

/// Explicit OAuth authorization owned by one managed entry. Implementations
/// redact secrets and expose only the client-safe attempt view.
#[async_trait]
pub trait McpOAuthAuthorization: Send + Sync {
    fn current(&self) -> Option<McpOAuthAttemptView>;
    fn subscribe(&self) -> watch::Receiver<Option<McpOAuthAttemptView>>;
    async fn start(&self) -> Result<McpOAuthAttemptView, String>;
    async fn cancel(&self, id: &str) -> Result<(), String>;
    fn retire(&self);
    async fn close(&self) -> McpCloseResult;
}

/// Credential-record deletion needed by sign-out. Scoping and storage are
/// owned by the credentials service outside this crate boundary.
#[async_trait]
pub trait CredentialsProvider: Send + Sync {
    async fn delete_record(&self, key: &str) -> Result<(), String>;
}

/// One mounted supervised MCP server generation.
#[async_trait]
pub trait McpServerInstance: Send + Sync {
    fn subscribe(&self) -> watch::Receiver<McpConnectionStatus>;
    /// The closure diagnostic associated with an `unclosed-generation` status.
    fn closure(&self) -> Option<McpCloseResult>;
    async fn close(&self) -> McpCloseResult;
}

#[derive(Clone)]
struct ManagedRecord {
    entry_snapshot: McpManagedServerEntry,
    instance: Option<Arc<dyn McpServerInstance>>,
    oauth: Option<Arc<dyn McpOAuthAuthorization>>,
    signing_out: bool,
    probes: ProbeSet,
    failure: Option<McpCloseResult>,
    retired: bool,
    generation: Arc<()>,
}

impl ManagedRecord {
    fn new(entry: &McpManagedServerEntry) -> Self {
        Self {
            entry_snapshot: entry.clone(),
            instance: None,
            oauth: None,
            signing_out: false,
            probes: ProbeSet::default(),
            failure: None,
            retired: false,
            generation: Arc::new(()),
        }
    }
}

#[derive(Clone, Default)]
struct ProbeSet {
    state: Arc<ProbeState>,
}

struct ProbeState {
    active: watch::Sender<usize>,
    tokens: Mutex<Vec<CancellationToken>>,
}

impl Default for ProbeState {
    fn default() -> Self {
        Self {
            active: watch::channel(0).0,
            tokens: Mutex::new(Vec::new()),
        }
    }
}

impl ProbeSet {
    fn begin(&self, token: CancellationToken) {
        self.state.active.send_modify(|active| *active += 1);
        self.state
            .tokens
            .lock()
            .expect("MCP probe cancellation")
            .push(token);
    }

    fn finish(&self, token: &CancellationToken) {
        let mut tokens = self.state.tokens.lock().expect("MCP probe cancellation");
        if let Some(index) = tokens.iter().position(|candidate| candidate == token) {
            tokens.remove(index);
        }
        drop(tokens);
        self.state.active.send_modify(|active| {
            *active = active.saturating_sub(1);
        });
    }

    fn retire(&self) {
        for token in self
            .state
            .tokens
            .lock()
            .expect("MCP probe cancellation")
            .iter()
        {
            token.cancel();
        }
    }

    async fn wait_empty(&self) {
        let mut receiver = self.state.active.subscribe();
        while *receiver.borrow() != 0 {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

struct State {
    configured: ManagedServerEntries,
    registrations: ManagedServerEntries,
    records: OrderedMap<ManagedRecord>,
    statuses: OrderedMap<McpManagedServerStatus>,
    stopped: bool,
}

/// Native managed-server lifecycle service. Lifecycle operations serialize on
/// one async tail; probes run independently and are cancelled when their entry
/// is retired. The host trait is the boundary at which the MCP client owns
/// transport construction, authorization, templates, and connection supervision.
#[derive(Clone)]
pub struct McpServerManager {
    host: Arc<dyn McpClientHost>,
    credentials: Option<Arc<dyn CredentialsProvider>>,
    state: Arc<Mutex<State>>,
    lifecycle: Arc<AsyncMutex<()>>,
    views: watch::Sender<Vec<McpManagedServerView>>,
    status_events: broadcast::Sender<(String, McpManagedServerStatus)>,
}

impl McpServerManager {
    /// Create a manager after validating the complete configured entry set.
    pub fn new(
        host: Arc<dyn McpClientHost>,
        configured: ManagedServerEntries,
    ) -> Result<Self, String> {
        validate_entries(host.as_ref(), &configured)?;
        let state = State {
            configured,
            registrations: OrderedMap::new(),
            records: OrderedMap::new(),
            statuses: OrderedMap::new(),
            stopped: false,
        };
        let manager = Self {
            host,
            credentials: None,
            state: Arc::new(Mutex::new(state)),
            lifecycle: Arc::new(AsyncMutex::new(())),
            views: watch::channel(Vec::new()).0,
            status_events: broadcast::channel(128).0,
        };
        manager.publish();
        Ok(manager)
    }

    /// Attach the credentials provider used by explicit OAuth sign-out.
    pub fn with_credentials(mut self, credentials: Arc<dyn CredentialsProvider>) -> Self {
        self.credentials = Some(credentials);
        self
    }

    /// Reconcile the initial configured server set. Construction does not
    /// mount eagerly so embedders can match the source service's activation
    /// point; this method is that explicit activation hook in native Rust.
    pub async fn start(&self) -> Result<(), String> {
        self.reconcile().await
    }

    /// Read configured and registered servers plus retained runtime records.
    pub fn list(&self) -> Vec<McpManagedServerView> {
        list_from(&self.state.lock().expect("MCP manager state"))
    }

    /// Subscribe to the complete list. The receiver initially contains the
    /// current list and receives one coalesced replacement after each change.
    pub fn watch(&self) -> watch::Receiver<Vec<McpManagedServerView>> {
        self.views.subscribe()
    }

    /// Subscribe to the source `mcp-manager/status` event payload. Events are
    /// emitted only while the manager is live; lifecycle operations do not
    /// wait for subscribers, matching the source parallel-event semantics.
    pub fn subscribe_status(&self) -> broadcast::Receiver<(String, McpManagedServerStatus)> {
        self.status_events.subscribe()
    }

    /// Replace the volatile configured server map and reconcile its effects.
    pub async fn set_configured(&self, configured: ManagedServerEntries) -> Result<(), String> {
        {
            let mut state = self.state.lock().expect("MCP manager state");
            if state.stopped {
                return Err("mcp-manager: the manager is disposed".into());
            }
            if let Some(taken) = configured
                .keys()
                .find(|name| state.registrations.contains_key(*name))
            {
                return Err(format!(
                    "servers.{taken}: a plugin already registers this server name — rename the entry key"
                ));
            }
            let mut combined = configured.clone();
            combined.extend(state.registrations.clone());
            validate_entries(self.host.as_ref(), &combined)?;
            state.configured = configured;
        }
        self.entries_changed().await
    }

    /// Contribute one enabled server until `unregister` is called.
    pub async fn register(
        &self,
        name: impl Into<String>,
        registration: McpServerRegistration,
    ) -> Result<(), String> {
        let name = name.into();
        let entry = registration.resolve()?;
        {
            let mut state = self.state.lock().expect("MCP manager state");
            if state.stopped {
                return Err("mcp-manager: the manager is disposed".into());
            }
            if state.configured.contains_key(&name) || state.registrations.contains_key(&name) {
                return Err(format!(
                    "mcp-manager: server \"{name}\" is already configured or registered"
                ));
            }
            let mut entries = entries_from(&state);
            entries.insert(name.clone(), entry.clone());
            validate_entries(self.host.as_ref(), &entries)?;
            state.registrations.insert(name, entry);
        }
        self.entries_changed().await
    }

    /// Remove a plugin-contributed server and await its unmount.
    pub async fn unregister(&self, name: &str) -> Result<(), String> {
        let stopped = {
            let mut state = self.state.lock().expect("MCP manager state");
            state.registrations.shift_remove(name);
            state.stopped
        };
        if stopped {
            Ok(())
        } else {
            self.entries_changed().await
        }
    }

    /// Rebuild one server from its current entry and fresh reconnect budget.
    pub async fn restart(&self, name: &str) -> Result<(), String> {
        let _guard = self.lifecycle.lock().await;
        self.ensure_live()?;
        if !self.entries().contains_key(name) {
            return Err(format!(
                "mcp-manager: unknown server \"{name}\" — it is neither configured nor registered"
            ));
        }
        self.remount_locked(name).await
    }

    /// Probe one entry without touching its live instance. A disabled entry is
    /// probeable; entry retirement cancels the probe through its token.
    pub async fn probe(
        &self,
        name: &str,
        caller: Option<CancellationToken>,
    ) -> Result<McpProbeResult, String> {
        let (entry, probes) = self.record_for(name)?;
        let cancellation = CancellationToken::new();
        probes.begin(cancellation.clone());
        let bridge = caller.map(|caller| {
            let cancellation = cancellation.clone();
            tokio::spawn(async move {
                caller.cancelled().await;
                cancellation.cancel();
            })
        });
        let result = self.host.probe(name, &entry, cancellation.clone()).await;
        if let Some(bridge) = bridge {
            bridge.abort();
        }
        probes.finish(&cancellation);
        if let Ok(result) = &result
            && (!result.close_confirmed() || result.cleanup_error().is_some())
        {
            let failure = self.retain_cleanup_failure(name, result.close_result());
            self.set_status(name, McpManagedServerStatus::cleanup(failure));
        }
        result
    }

    /// Remote-operation spelling of `probe`; the caller cancellation token is
    /// owned by the remote invocation rather than the manager.
    pub async fn probe_from_client(
        &self,
        name: &str,
        cancellation: CancellationToken,
    ) -> Result<McpProbeResult, String> {
        self.probe(name, Some(cancellation)).await
    }

    /// Start explicit OAuth authorization, retaining the active grant until a
    /// successful commit. Disabled entries may authorize before being enabled.
    pub async fn start_authorization(&self, name: &str) -> Result<McpOAuthAttemptView, String> {
        let authorization = self.authorization_for(name)?;
        let result = authorization.start().await;
        self.publish();
        result
    }

    /// Cancel the selected attempt. Stale or absent attempts are ignored,
    /// matching the source Remote operation.
    pub async fn cancel_authorization(&self, name: &str, id: &str) -> Result<(), String> {
        let authorization = self
            .state
            .lock()
            .expect("MCP manager state")
            .records
            .get(name)
            .and_then(|record| record.oauth.clone());
        if let Some(authorization) = authorization {
            let result = authorization.cancel(id).await;
            self.publish();
            result
        } else {
            Ok(())
        }
    }

    /// Drain authorization, probes, and connections before deleting the local
    /// OAuth grant. Configuration changes or incomplete cleanup preserve it.
    pub async fn sign_out(&self, name: &str) -> Result<(), String> {
        let (entry, signing_record, generation, credential_key) = {
            let state = self.state.lock().expect("MCP manager state");
            if state.stopped {
                return Err("mcp-manager: the manager is disposed".into());
            }
            let entries = entries_from(&state);
            let entry = entries
                .get(name)
                .ok_or_else(|| format!("mcp-manager: unknown server \"{name}\""))?
                .clone();
            let credential_key = entry
                .oauth
                .as_ref()
                .ok_or_else(|| "mcp-manager: OAuth is not configured for this server".to_string())?
                .credential_key
                .clone();
            let record = state
                .records
                .get(name)
                .cloned()
                .unwrap_or_else(|| ManagedRecord::new(&entry));
            if record.failure.is_some() {
                return Err(format!(
                    "mcp-manager: cleanup for \"{name}\" is incomplete; restart the Host"
                ));
            }
            (
                entry,
                record.clone(),
                record.generation.clone(),
                credential_key,
            )
        };
        let credentials = self
            .credentials
            .clone()
            .ok_or_else(|| "mcp-manager: OAuth requires a credentials provider".to_string())?;
        {
            let mut state = self.state.lock().expect("MCP manager state");
            if !state.records.contains_key(name) {
                state.records.insert(name.into(), signing_record.clone());
            }
            let record = state.records.get_mut(name).expect("inserted MCP record");
            record.signing_out = true;
            retire(record);
        }
        let _guard = self.lifecycle.lock().await;
        let outcome = async {
            self.assert_unchanged(name, &entry, &generation)?;
            let record = self
                .state
                .lock()
                .expect("MCP manager state")
                .records
                .get(name)
                .cloned()
                .ok_or_else(|| {
                    "mcp-manager: server configuration changed before sign-out".to_string()
                })?;
            if !self.close_record(name, &record).await {
                return Err(
                    "mcp-manager: sign-out requires completed connection and authorization cleanup"
                        .into(),
                );
            }
            self.assert_unchanged(name, &entry, &generation)?;
            let deletion = credentials.delete_record(&credential_key).await;
            self.state
                .lock()
                .expect("MCP manager state")
                .records
                .shift_remove(name);
            self.remount_locked(name).await?;
            deletion
        }
        .await;
        if let Some(record) = self
            .state
            .lock()
            .expect("MCP manager state")
            .records
            .get_mut(name)
        {
            record.signing_out = false;
        }
        self.publish();
        outcome
    }

    /// Stop admitting operations, cancel probes, and close every retained
    /// instance in lifecycle order. Cleanup failures remain in the final list.
    pub async fn dispose(&self) {
        {
            let mut state = self.state.lock().expect("MCP manager state");
            state.stopped = true;
            for record in state.records.values_mut() {
                retire(record);
            }
        }
        let _guard = self.lifecycle.lock().await;
        let records = {
            let state = self.state.lock().expect("MCP manager state");
            state
                .records
                .iter()
                .map(|(name, record)| (name.clone(), record.clone()))
                .collect::<Vec<_>>()
        };
        for (name, record) in records {
            let _ = self.close_record(&name, &record).await;
        }
    }

    fn authorization_for(&self, name: &str) -> Result<Arc<dyn McpOAuthAuthorization>, String> {
        let entry = {
            let state = self.state.lock().expect("MCP manager state");
            if state.stopped {
                return Err("mcp-manager: the manager is disposed".into());
            }
            let entries = entries_from(&state);
            let entry = entries
                .get(name)
                .ok_or_else(|| format!("mcp-manager: unknown server \"{name}\""))?
                .clone();
            if entry.transport != McpTransport::StreamableHttp || entry.oauth.is_none() {
                return Err("mcp-manager: OAuth is not configured for this server".into());
            }
            if let Some(record) = state.records.get(name) {
                if record.retired || record.entry_snapshot != entry {
                    return Err(format!(
                        "mcp-manager: configuration for \"{name}\" is changing"
                    ));
                }
                if record.failure.is_some() {
                    return Err(format!(
                        "mcp-manager: cleanup for \"{name}\" is incomplete; restart the Host"
                    ));
                }
                if let Some(oauth) = &record.oauth {
                    return Ok(oauth.clone());
                }
            }
            entry
        };
        let created = self.host.authorization(name, &entry)?;
        let mut receiver = created.subscribe();
        let state_weak = Arc::downgrade(&self.state);
        let views = self.views.clone();
        let status_events = self.status_events.clone();
        let watched = name.to_owned();
        tokio::spawn(async move {
            while receiver.changed().await.is_ok() {
                let Some(shared) = state_weak.upgrade() else {
                    return;
                };
                let publish = {
                    let state = shared.lock().expect("MCP manager state");
                    if state.records.get(&watched).is_none() {
                        return;
                    }
                    let entries = entries_from(&state);
                    let status = state.statuses.get(&watched).cloned().unwrap_or_else(|| {
                        if entries.get(&watched).is_some_and(|entry| entry.enabled) {
                            McpManagedServerStatus::connecting()
                        } else {
                            McpManagedServerStatus::disabled()
                        }
                    });
                    (list_from(&state), status, state.stopped)
                };
                let _ = views.send(publish.0);
                if !publish.2 {
                    let _ = status_events.send((watched.clone(), publish.1));
                }
            }
        });
        let mut state = self.state.lock().expect("MCP manager state");
        if !state.records.contains_key(name) {
            state
                .records
                .insert(name.into(), ManagedRecord::new(&entry));
        }
        let record = state.records.get_mut(name).expect("inserted MCP record");
        if let Some(existing) = &record.oauth {
            return Ok(existing.clone());
        }
        record.oauth = Some(created.clone());
        drop(state);
        self.publish();
        Ok(created)
    }

    fn assert_unchanged(
        &self,
        name: &str,
        entry: &McpManagedServerEntry,
        generation: &Arc<()>,
    ) -> Result<(), String> {
        let state = self.state.lock().expect("MCP manager state");
        let unchanged = entries_from(&state).get(name) == Some(entry)
            && state
                .records
                .get(name)
                .is_some_and(|record| Arc::ptr_eq(&record.generation, generation));
        if unchanged {
            Ok(())
        } else {
            Err("mcp-manager: server configuration changed before sign-out".into())
        }
    }

    async fn entries_changed(&self) -> Result<(), String> {
        let entries = self.entries();
        {
            let mut state = self.state.lock().expect("MCP manager state");
            let snapshots = state
                .records
                .iter()
                .map(|(name, record)| (name.clone(), record.entry_snapshot.clone()))
                .collect::<Vec<_>>();
            for (name, snapshot) in snapshots {
                if entries.get(&name) != Some(&snapshot)
                    && let Some(record) = state.records.get_mut(&name)
                {
                    retire(record);
                }
            }
        }
        self.publish();
        self.reconcile().await
    }

    async fn reconcile(&self) -> Result<(), String> {
        let _guard = self.lifecycle.lock().await;
        self.ensure_live()?;
        self.reconcile_locked().await
    }

    async fn reconcile_locked(&self) -> Result<(), String> {
        // Match the source reconciliation pass: each current record is considered
        // once. A retained cleanup failure blocks replacement until restart of the
        // owning host instead of spinning in this reconciliation pass.
        let records = {
            let state = self.state.lock().expect("MCP manager state");
            let entries = entries_from(&state);
            state
                .records
                .iter()
                .filter_map(|(name, record)| {
                    let current = entries.get(name);
                    let unchanged = current == Some(&record.entry_snapshot);
                    if unchanged && (!record.retired || record.signing_out) {
                        None
                    } else {
                        Some((name.clone(), record.clone()))
                    }
                })
                .collect::<Vec<_>>()
        };
        for (name, record) in records {
            self.unmount(&name, &record).await;
        }

        let entries = self.entries();
        {
            let mut state = self.state.lock().expect("MCP manager state");
            let absent = state
                .statuses
                .keys()
                .filter(|name| !entries.contains_key(*name) && !state.records.contains_key(*name))
                .cloned()
                .collect::<Vec<_>>();
            for name in absent {
                state.statuses.shift_remove(&name);
            }
        }
        self.publish();

        for (name, entry) in entries {
            let action = {
                let state = self.state.lock().expect("MCP manager state");
                let record = state.records.get(&name);
                if record.is_some_and(|record| record.retired || record.failure.is_some()) {
                    None
                } else if !entry.enabled {
                    Some(false)
                } else if record.and_then(|record| record.instance.as_ref()).is_none() {
                    Some(true)
                } else {
                    None
                }
            };
            match action {
                Some(false) => self.set_status(&name, McpManagedServerStatus::disabled()),
                Some(true) => self.mount(&name, &entry).await,
                None => {}
            }
        }
        Ok(())
    }

    async fn remount_locked(&self, name: &str) -> Result<(), String> {
        let record = self
            .state
            .lock()
            .expect("MCP manager state")
            .records
            .get(name)
            .cloned();
        if let Some(record) = record
            && !self.unmount(name, &record).await
        {
            return Err(format!(
                "mcp-manager: cleanup for \"{name}\" is incomplete; restart the Host"
            ));
        }
        let entries = self.entries();
        let Some(entry) = entries.get(name).cloned() else {
            return Ok(());
        };
        if self.is_stopped() {
            return Ok(());
        }
        if !entry.enabled {
            self.set_status(name, McpManagedServerStatus::disabled());
            return Ok(());
        }
        self.mount(name, &entry).await;
        Ok(())
    }

    async fn mount(&self, name: &str, entry: &McpManagedServerEntry) {
        if self.is_stopped() || self.entries().get(name) != Some(entry) {
            return;
        }
        let generation = {
            let mut state = self.state.lock().expect("MCP manager state");
            if !state.records.contains_key(name) {
                state.records.insert(name.into(), ManagedRecord::new(entry));
            }
            let record = state.records.get_mut(name).expect("inserted MCP record");
            record.entry_snapshot = entry.clone();
            record.generation.clone()
        };
        self.set_status(name, McpManagedServerStatus::connecting());
        match self.host.mount(name, entry).await {
            Ok(instance) => {
                let (retired, generation) = {
                    let mut state = self.state.lock().expect("MCP manager state");
                    if let Some(record) = state.records.get_mut(name)
                        && Arc::ptr_eq(&record.generation, &generation)
                    {
                        record.instance = Some(instance.clone());
                        (record.retired, record.generation.clone())
                    } else {
                        (true, generation)
                    }
                };
                if retired {
                    let _ = instance.close().await;
                    return;
                }
                self.watch_instance(name.to_owned(), generation, instance);
            }
            Err(error) => {
                if self
                    .state
                    .lock()
                    .expect("MCP manager state")
                    .records
                    .get(name)
                    .is_some_and(|record| record.retired)
                {
                    return;
                }
                if self.unmount_generation(name, &generation).await {
                    self.set_status(name, McpManagedServerStatus::load(error));
                }
            }
        }
    }

    fn watch_instance(
        &self,
        name: String,
        generation: Arc<()>,
        instance: Arc<dyn McpServerInstance>,
    ) {
        let mut receiver = instance.subscribe();
        let state_weak = Arc::downgrade(&self.state);
        let views = self.views.clone();
        tokio::spawn(async move {
            let mut initial = true;
            loop {
                if !initial && receiver.changed().await.is_err() {
                    break;
                }
                initial = false;
                let status = receiver.borrow().clone();
                let Some(shared) = state_weak.upgrade() else {
                    return;
                };
                let mut publish = None;
                {
                    let mut state = shared.lock().expect("MCP manager state");
                    let Some(record) = state.records.get_mut(&name) else {
                        return;
                    };
                    if record.retired || !Arc::ptr_eq(&record.generation, &generation) {
                        return;
                    }
                    let managed = if is_unclosed_generation(&status) {
                        if let Some(result) = instance.closure() {
                            let had_failure = record.failure.is_some();
                            let retained = retain_failure(&mut record.failure, result);
                            if had_failure {
                                McpManagedServerStatus::cleanup(retained)
                            } else {
                                McpManagedServerStatus::Connection(status)
                            }
                        } else {
                            McpManagedServerStatus::Connection(status)
                        }
                    } else if record.failure.is_none() {
                        McpManagedServerStatus::Connection(status)
                    } else {
                        continue;
                    };
                    if state.statuses.get(&name) != Some(&managed) {
                        state.statuses.insert(name.clone(), managed);
                        publish = Some(list_from(&state));
                    }
                }
                if let Some(list) = publish {
                    let _ = views.send(list);
                }
            }
        });
    }

    async fn unmount(&self, name: &str, record: &ManagedRecord) -> bool {
        if !self.close_record(name, record).await {
            return false;
        }
        self.state
            .lock()
            .expect("MCP manager state")
            .records
            .shift_remove(name);
        true
    }

    async fn unmount_generation(&self, name: &str, generation: &Arc<()>) -> bool {
        let record = self
            .state
            .lock()
            .expect("MCP manager state")
            .records
            .get(name)
            .cloned();
        let Some(record) = record else {
            return true;
        };
        if !Arc::ptr_eq(&record.generation, generation) {
            return false;
        }
        self.unmount(name, &record).await
    }

    async fn close_record(&self, name: &str, record: &ManagedRecord) -> bool {
        {
            let mut state = self.state.lock().expect("MCP manager state");
            if let Some(current) = state.records.get_mut(name)
                && Arc::ptr_eq(&current.generation, &record.generation)
            {
                retire(current);
            }
        }
        let (instance, oauth) = {
            let current = self
                .state
                .lock()
                .expect("MCP manager state")
                .records
                .get(name)
                .cloned();
            (
                current
                    .as_ref()
                    .and_then(|current| current.instance.clone())
                    .or_else(|| record.instance.clone()),
                current
                    .as_ref()
                    .and_then(|current| current.oauth.clone())
                    .or_else(|| record.oauth.clone()),
            )
        };
        let probes = record.probes.wait_empty();
        let instance_close = async {
            match instance {
                Some(instance) => Some(instance.close().await),
                None => None,
            }
        };
        let oauth_close = async {
            match oauth {
                Some(oauth) => Some(oauth.close().await),
                None => None,
            }
        };
        let ((), closure, oauth_closure) = tokio::join!(probes, instance_close, oauth_close);
        if let Some(closure) = closure
            && (!closure.close_confirmed || closure.cleanup_error.is_some())
        {
            self.retain_cleanup_failure(name, closure);
        }
        if let Some(oauth_closure) = oauth_closure
            && oauth_closure.cleanup_error.is_some()
        {
            self.retain_cleanup_failure(name, oauth_closure);
        }
        let failure = self
            .state
            .lock()
            .expect("MCP manager state")
            .records
            .get(name)
            .and_then(|record| record.failure.clone());
        if let Some(failure) = failure {
            self.set_status(name, McpManagedServerStatus::cleanup(failure));
            return false;
        }
        let clear_oauth = {
            let mut state = self.state.lock().expect("MCP manager state");
            state.records.get_mut(name).is_some_and(|record| {
                let clear = record
                    .oauth
                    .as_ref()
                    .is_some_and(|oauth| oauth.current().is_none());
                if clear {
                    record.oauth = None;
                }
                clear
            })
        };
        if clear_oauth {
            self.publish();
        }
        true
    }

    fn record_for(&self, name: &str) -> Result<(McpManagedServerEntry, ProbeSet), String> {
        let mut state = self.state.lock().expect("MCP manager state");
        if state.stopped {
            return Err("mcp-manager: the manager is disposed".into());
        }
        let entries = entries_from(&state);
        let Some(entry) = entries.get(name).cloned() else {
            return Err(format!("mcp-manager: unknown server \"{name}\""));
        };
        if !state.records.contains_key(name) {
            state
                .records
                .insert(name.into(), ManagedRecord::new(&entry));
        }
        let record = state
            .records
            .get(name)
            .expect("inserted MCP record")
            .clone();
        if record.retired || record.entry_snapshot != entry {
            return Err(format!(
                "mcp-manager: configuration for \"{name}\" is changing"
            ));
        }
        if record.failure.is_some() {
            return Err(format!(
                "mcp-manager: cleanup for \"{name}\" is incomplete; restart the Host"
            ));
        }
        Ok((record.entry_snapshot.clone(), record.probes))
    }

    fn retain_cleanup_failure(&self, name: &str, result: McpCloseResult) -> McpCloseResult {
        let mut state = self.state.lock().expect("MCP manager state");
        if let Some(record) = state.records.get_mut(name) {
            retain_failure(&mut record.failure, result)
        } else {
            result
        }
    }

    fn set_status(&self, name: &str, status: McpManagedServerStatus) {
        let publish = {
            let mut state = self.state.lock().expect("MCP manager state");
            let entries = entries_from(&state);
            if !entries.contains_key(name) && !state.records.contains_key(name) {
                return;
            }
            if state.statuses.get(name) == Some(&status) {
                return;
            }
            let stopped = state.stopped;
            state.statuses.insert(name.into(), status.clone());
            (!stopped).then(|| list_from(&state))
        };
        if let Some(publish) = publish {
            let _ = self.views.send(publish);
            let _ = self.status_events.send((name.into(), status));
        }
    }

    fn publish(&self) {
        let list = list_from(&self.state.lock().expect("MCP manager state"));
        let _ = self.views.send(list);
    }

    fn entries(&self) -> ManagedServerEntries {
        entries_from(&self.state.lock().expect("MCP manager state"))
    }

    fn ensure_live(&self) -> Result<(), String> {
        if self.is_stopped() {
            Err("mcp-manager: the manager is disposed".into())
        } else {
            Ok(())
        }
    }

    fn is_stopped(&self) -> bool {
        self.state.lock().expect("MCP manager state").stopped
    }
}

fn entries_from(state: &State) -> ManagedServerEntries {
    let mut entries = state.configured.clone();
    entries.extend(state.registrations.clone());
    entries
}

fn list_from(state: &State) -> Vec<McpManagedServerView> {
    let entries = entries_from(state);
    let mut names = entries.keys().cloned().collect::<Vec<_>>();
    for name in state.records.keys() {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
        .into_iter()
        .map(|name| {
            let status = state.statuses.get(&name).cloned().unwrap_or_else(|| {
                match entries.get(&name).is_some_and(|entry| entry.enabled) {
                    true => McpManagedServerStatus::connecting(),
                    false => McpManagedServerStatus::disabled(),
                }
            });
            McpManagedServerView {
                authorization: state
                    .records
                    .get(&name)
                    .and_then(|record| record.oauth.as_ref())
                    .and_then(|oauth| oauth.current()),
                configured: entries.contains_key(&name),
                name,
                status,
            }
        })
        .collect()
}

fn retire(record: &mut ManagedRecord) {
    record.retired = true;
    if let Some(oauth) = &record.oauth {
        oauth.retire();
    }
    record.probes.retire();
}

fn retain_failure(existing: &mut Option<McpCloseResult>, result: McpCloseResult) -> McpCloseResult {
    let retained = McpCloseResult {
        close_confirmed: result.close_confirmed
            && existing
                .as_ref()
                .is_none_or(|failure| failure.close_confirmed),
        cleanup_error: existing
            .as_ref()
            .and_then(|failure| failure.cleanup_error.clone())
            .or(result.cleanup_error),
    };
    *existing = Some(retained.clone());
    retained
}

fn is_unclosed_generation(status: &McpConnectionStatus) -> bool {
    matches!(
        status,
        McpConnectionStatus::Failed {
            reason: McpConnectionFailureReason::UnclosedGeneration,
            ..
        }
    )
}

fn validate_entries(
    host: &dyn McpClientHost,
    entries: &ManagedServerEntries,
) -> Result<(), String> {
    let mut oauth_keys = BTreeSet::new();
    for (name, entry) in entries {
        let path = format!("servers.{name}");
        host.validate(name, entry)?;
        validate_timeout(
            entry.startup_timeout_ms,
            &format!("{path}.startupTimeoutMs"),
        )?;
        if let Some(timeout) = entry.close_timeout_ms {
            validate_timeout(timeout, &format!("{path}.closeTimeoutMs"))?;
        }
        if let Some(oauth) = &entry.oauth {
            if entry.transport != McpTransport::StreamableHttp {
                return Err(format!("{path}: OAuth requires streamable-http"));
            }
            validate_credential_key(&oauth.credential_key)
                .map_err(|error| format!("{path}.oauth.credentialKey: {error}"))?;
            if !oauth_keys.insert(oauth.credential_key.clone()) {
                return Err(format!(
                    "{path}: OAuth credentialKey is already assigned to another server"
                ));
            }
        }
        if entry.transport == McpTransport::Stdio {
            if entry.command.is_empty() {
                return Err(format!("{path}: a stdio server requires \"command\""));
            }
            if !entry.url.is_empty() {
                return Err(format!(
                    "{path}: \"url\" is not a stdio field — remove it or set transport: streamable-http"
                ));
            }
            if !entry.headers.is_empty() {
                return Err(format!(
                    "{path}: \"headers\" is not a stdio field — remove it or set transport: streamable-http"
                ));
            }
        } else {
            if entry.url.is_empty() {
                return Err(format!("{path}: a streamable-http server requires \"url\""));
            }
            if !entry.command.is_empty() {
                return Err(format!(
                    "{path}: \"command\" is not a streamable-http field — remove it or set transport: stdio"
                ));
            }
            if !entry.args.is_empty() {
                return Err(format!(
                    "{path}: \"args\" is not a streamable-http field — remove it or set transport: stdio"
                ));
            }
            if !entry.env.is_empty() {
                return Err(format!(
                    "{path}: \"env\" is not a streamable-http field — remove it or set transport: stdio"
                ));
            }
            if !entry.cwd.is_empty() {
                return Err(format!(
                    "{path}: \"cwd\" is not a streamable-http field — remove it or set transport: stdio"
                ));
            }
        }
    }
    Ok(())
}

fn validate_timeout(value: f64, path: &str) -> Result<(), String> {
    if !value.is_finite() || value < 1.0 || value > MAX_TIMER_DELAY_MS {
        return Err(format!(
            "{path} must be a positive finite number no greater than {}",
            MAX_TIMER_DELAY_MS as u64
        ));
    }
    Ok(())
}

fn validate_credential_key(value: &str) -> Result<(), String> {
    let segments = value.split('/').collect::<Vec<_>>();
    if segments.len() != 2 {
        return Err(format!(
            "credential key \"{value}\" must be \"<scope>/<id>\""
        ));
    }
    for segment in segments {
        let valid = segment
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase())
            && segment
                .chars()
                .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '-');
        if !valid {
            return Err(format!(
                "credential key segment \"{segment}\" must match /^[a-z][a-z0-9-]*$/"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u109b::EntryToolLoading;

    struct Host;

    #[async_trait]
    impl McpClientHost for Host {
        fn validate(&self, _name: &str, _entry: &McpManagedServerEntry) -> Result<(), String> {
            Ok(())
        }
        async fn mount(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
        ) -> Result<Arc<dyn McpServerInstance>, String> {
            Err("not connected".into())
        }
        async fn probe(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
            _cancellation: CancellationToken,
        ) -> Result<McpProbeResult, String> {
            Err("not connected".into())
        }
    }

    fn stdio() -> McpManagedServerEntry {
        McpManagedServerEntry {
            oauth: None,
            transport: McpTransport::Stdio,
            command: "server".into(),
            args: Vec::new(),
            env: Default::default(),
            cwd: String::new(),
            url: String::new(),
            headers: Default::default(),
            enabled: true,
            tool_call_timeout_ms: None,
            startup_timeout_ms: 30_000.0,
            close_timeout_ms: None,
            reconnect: None,
            tool_loading: EntryToolLoading::Eager,
        }
    }

    #[tokio::test]
    async fn rejects_cross_transport_fields_with_manager_paths() {
        let mut entry = stdio();
        entry.url = "https://example.invalid".into();
        let error = match McpServerManager::new(
            Arc::new(Host),
            ManagedServerEntries::from(vec![("bad".to_string(), entry)]),
        ) {
            Ok(_) => panic!("invalid entry mounted"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            "servers.bad: \"url\" is not a stdio field — remove it or set transport: streamable-http"
        );
    }

    #[tokio::test]
    async fn exposes_disabled_views_in_configured_order() {
        let mut first = stdio();
        first.enabled = false;
        let mut second = stdio();
        second.enabled = false;
        let manager = McpServerManager::new(
            Arc::new(Host),
            ManagedServerEntries::from(vec![("z".to_string(), first), ("a".to_string(), second)]),
        )
        .unwrap();
        manager.start().await.unwrap();
        assert_eq!(
            manager
                .list()
                .iter()
                .map(|view| (view.name.as_str(), view.status.clone()))
                .collect::<Vec<_>>(),
            vec![
                ("z", McpManagedServerStatus::disabled()),
                ("a", McpManagedServerStatus::disabled())
            ]
        );
    }

    struct Instance {
        status: watch::Sender<McpConnectionStatus>,
        closes: Arc<std::sync::atomic::AtomicUsize>,
        close_result: McpCloseResult,
    }

    #[async_trait]
    impl McpServerInstance for Instance {
        fn subscribe(&self) -> watch::Receiver<McpConnectionStatus> {
            self.status.subscribe()
        }
        fn closure(&self) -> Option<McpCloseResult> {
            None
        }
        async fn close(&self) -> McpCloseResult {
            self.closes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.close_result.clone()
        }
    }

    struct MountHost {
        instance: Arc<Instance>,
        probe_result: Option<McpProbeResult>,
    }

    #[async_trait]
    impl McpClientHost for MountHost {
        fn validate(&self, _name: &str, _entry: &McpManagedServerEntry) -> Result<(), String> {
            Ok(())
        }
        async fn mount(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
        ) -> Result<Arc<dyn McpServerInstance>, String> {
            Ok(self.instance.clone())
        }
        async fn probe(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
            _cancellation: CancellationToken,
        ) -> Result<McpProbeResult, String> {
            self.probe_result
                .clone()
                .ok_or_else(|| "probe failed".into())
        }
    }

    fn probe_result(cleanup_error: Option<&str>) -> McpProbeResult {
        McpProbeResult::Success(crate::units::u109b::McpProbeSuccess {
            ok: true,
            server_info: None,
            tool_names: Vec::new(),
            truncated: false,
            duration_ms: 1.0,
            close_confirmed: true,
            cleanup_error: cleanup_error.map(str::to_owned),
        })
    }

    #[tokio::test]
    async fn publishes_instance_status_and_unmounts_removed_entries() {
        let closes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let instance = Arc::new(Instance {
            status: watch::channel(McpConnectionStatus::Connecting { attempt: 0 }).0,
            closes: closes.clone(),
            close_result: McpCloseResult {
                close_confirmed: true,
                cleanup_error: None,
            },
        });
        let manager = McpServerManager::new(
            Arc::new(MountHost {
                instance: instance.clone(),
                probe_result: None,
            }),
            ManagedServerEntries::from(vec![("one".to_string(), stdio())]),
        )
        .unwrap();
        manager.start().await.unwrap();
        instance
            .status
            .send(McpConnectionStatus::Connected {
                tool_count: 2,
                connected_at: 10,
            })
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                if matches!(
                    manager.list()[0].status,
                    McpManagedServerStatus::Connection(McpConnectionStatus::Connected { .. })
                ) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        manager
            .set_configured(ManagedServerEntries::new())
            .await
            .unwrap();
        assert!(manager.list().is_empty());
        assert_eq!(closes.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn retains_probe_cleanup_failure_and_blocks_replacement() {
        let closes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let instance = Arc::new(Instance {
            status: watch::channel(McpConnectionStatus::Connecting { attempt: 0 }).0,
            closes,
            close_result: McpCloseResult {
                close_confirmed: true,
                cleanup_error: None,
            },
        });
        let mut entry = stdio();
        entry.enabled = false;
        let manager = McpServerManager::new(
            Arc::new(MountHost {
                instance,
                probe_result: Some(probe_result(Some("probe cleanup failure"))),
            }),
            ManagedServerEntries::from(vec![("one".to_string(), entry)]),
        )
        .unwrap();
        let result = manager.probe("one", None).await.unwrap();
        assert_eq!(result.cleanup_error(), Some("probe cleanup failure"));
        assert!(matches!(
            manager.list()[0].status,
            McpManagedServerStatus::Cleanup { .. }
        ));
        assert!(
            manager
                .restart("one")
                .await
                .unwrap_err()
                .contains("cleanup")
        );
    }

    struct OAuth {
        view: watch::Sender<Option<McpOAuthAttemptView>>,
    }

    #[async_trait]
    impl McpOAuthAuthorization for OAuth {
        fn current(&self) -> Option<McpOAuthAttemptView> {
            self.view.borrow().clone()
        }
        fn subscribe(&self) -> watch::Receiver<Option<McpOAuthAttemptView>> {
            self.view.subscribe()
        }
        async fn start(&self) -> Result<McpOAuthAttemptView, String> {
            Err("not started".into())
        }
        async fn cancel(&self, _id: &str) -> Result<(), String> {
            Ok(())
        }
        fn retire(&self) {}
        async fn close(&self) -> McpCloseResult {
            McpCloseResult {
                close_confirmed: true,
                cleanup_error: None,
            }
        }
    }

    struct OAuthHost {
        oauth: Arc<OAuth>,
    }

    #[async_trait]
    impl McpClientHost for OAuthHost {
        fn validate(&self, _name: &str, _entry: &McpManagedServerEntry) -> Result<(), String> {
            Ok(())
        }
        async fn mount(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
        ) -> Result<Arc<dyn McpServerInstance>, String> {
            Err("not connected".into())
        }
        async fn probe(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
            _cancellation: CancellationToken,
        ) -> Result<McpProbeResult, String> {
            Err("not probed".into())
        }
        fn authorization(
            &self,
            _name: &str,
            _entry: &McpManagedServerEntry,
        ) -> Result<Arc<dyn McpOAuthAuthorization>, String> {
            Ok(self.oauth.clone())
        }
    }

    struct Credentials {
        deleted: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl CredentialsProvider for Credentials {
        async fn delete_record(&self, key: &str) -> Result<(), String> {
            self.deleted
                .lock()
                .expect("deleted credentials")
                .push(key.into());
            Ok(())
        }
    }

    #[tokio::test]
    async fn sign_out_closes_oauth_deletes_the_grant_and_remounts_disabled() {
        use crate::units::u109b::McpOAuthConfigInput;
        let oauth = Arc::new(OAuth {
            view: watch::channel(None).0,
        });
        let deleted = Arc::new(Mutex::new(Vec::new()));
        let entry = McpManagedServerEntry {
            oauth: Some(McpOAuthConfigInput {
                credential_key: "mcp-client/oauth".into(),
                client_id: None,
                scope: None,
                request_timeout_ms: None,
                authorization_timeout_ms: None,
                extra: Default::default(),
            }),
            transport: McpTransport::StreamableHttp,
            command: String::new(),
            args: Vec::new(),
            env: Default::default(),
            cwd: String::new(),
            url: "https://example.invalid/mcp".into(),
            headers: Default::default(),
            enabled: false,
            tool_call_timeout_ms: None,
            startup_timeout_ms: 30_000.0,
            close_timeout_ms: None,
            reconnect: None,
            tool_loading: EntryToolLoading::Eager,
        };
        let manager = McpServerManager::new(
            Arc::new(OAuthHost { oauth }),
            ManagedServerEntries::from(vec![("remote".to_string(), entry)]),
        )
        .unwrap()
        .with_credentials(Arc::new(Credentials {
            deleted: deleted.clone(),
        }));
        manager.sign_out("remote").await.unwrap();
        assert_eq!(
            deleted.lock().expect("deleted credentials").as_slice(),
            ["mcp-client/oauth"]
        );
        assert_eq!(manager.list()[0].status, McpManagedServerStatus::disabled());
    }

    #[tokio::test]
    async fn rejects_oauth_on_stdio_malformed_keys_and_duplicate_keys() {
        use crate::units::u109b::McpOAuthConfigInput;
        let oauth = |key: &str| McpOAuthConfigInput {
            credential_key: key.into(),
            client_id: None,
            scope: None,
            request_timeout_ms: None,
            authorization_timeout_ms: None,
            extra: Default::default(),
        };
        let mut stdio_oauth = stdio();
        stdio_oauth.oauth = Some(oauth("mcp-client/a"));
        let error = match McpServerManager::new(
            Arc::new(Host),
            ManagedServerEntries::from(vec![("one".to_string(), stdio_oauth)]),
        ) {
            Ok(_) => panic!("stdio OAuth mounted"),
            Err(error) => error,
        };
        assert_eq!(error, "servers.one: OAuth requires streamable-http");

        let mut remote = stdio();
        remote.transport = McpTransport::StreamableHttp;
        remote.command.clear();
        remote.url = "https://example.invalid".into();
        remote.oauth = Some(oauth("bad key"));
        let error = match McpServerManager::new(
            Arc::new(Host),
            ManagedServerEntries::from(vec![("one".to_string(), remote.clone())]),
        ) {
            Ok(_) => panic!("malformed credential key mounted"),
            Err(error) => error,
        };
        assert!(error.starts_with("servers.one.oauth.credentialKey: credential key "));

        let mut second = remote.clone();
        second.oauth = Some(oauth("mcp-client/a"));
        remote.oauth = Some(oauth("mcp-client/a"));
        let error = match McpServerManager::new(
            Arc::new(Host),
            ManagedServerEntries::from(vec![
                ("one".to_string(), remote),
                ("two".to_string(), second),
            ]),
        ) {
            Ok(_) => panic!("duplicate credential key mounted"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            "servers.two: OAuth credentialKey is already assigned to another server"
        );
    }
}
