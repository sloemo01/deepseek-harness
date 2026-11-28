use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
};

use dsh_prelude::{
    anyhow::{Result, anyhow},
    futures::{channel::oneshot, future::BoxFuture, try_join},
    serde_json::Value,
};

use super::{
    ConfigurableProvider, CredentialInfo, ModelsReadHost, RegisteredProvider, RemoteRefusal,
    SettingsNamespaceView, SettingsSchemaOperations,
};

const ACCOUNT: &str = "deepseek-account";
const OFFICIAL: &str = "deepseek-official";
const PROBE_ROUTE: &str = "\0probe";

/// The adapter's settings address and its live registry state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDirectoryEntry {
    pub declaration: ConfigurableProvider,
    pub active: bool,
}

/// Join in declaration order, append undeclared live routes, and stably promote DeepSeek rows.
pub fn join_provider_directory(
    registered: &[RegisteredProvider],
    directory: Vec<ConfigurableProvider>,
) -> Vec<ProviderDirectoryEntry> {
    let active: HashSet<_> = registered
        .iter()
        .map(|provider| provider.id.as_str())
        .collect();
    let mut rows: Vec<_> = directory
        .into_iter()
        .map(|declaration| ProviderDirectoryEntry {
            active: active.contains(declaration.provider.as_str()),
            declaration,
        })
        .collect();
    let declared: HashSet<_> = rows
        .iter()
        .map(|row| row.declaration.provider.clone())
        .collect();
    rows.extend(
        registered
            .iter()
            .filter(|provider| !declared.contains(&provider.id))
            .map(|provider| ProviderDirectoryEntry {
                declaration: ConfigurableProvider {
                    provider: provider.id.clone(),
                    display_name: provider.name.clone(),
                    settings_ns: String::new(),
                    settings_path: Vec::new(),
                    declared: None,
                    default_base_url: None,
                    base_url_env: None,
                    native_auth: None,
                    error: None,
                },
                active: true,
            }),
    );
    rows.sort_by_key(|row| match row.declaration.provider.as_str() {
        ACCOUNT => 0,
        OFFICIAL => 1,
        _ => 2,
    });
    rows
}

/// Redacted Models settings projection for a provider.
#[derive(Clone, Debug)]
pub struct ProviderRow {
    pub entry: ProviderDirectoryEntry,
    pub account_available: Option<bool>,
    pub configured: bool,
    pub removable: bool,
    pub api_key_env: Option<String>,
    pub credential: Option<CredentialInfo>,
    pub derived_credential: Option<CredentialInfo>,
    pub credential_checks: Option<HashMap<String, CredentialInfo>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelsStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct ModelsSettingsState {
    pub status: ModelsStatus,
    pub error: Option<String>,
    pub credential_error: Option<String>,
    pub writable: bool,
    pub rows: Vec<ProviderRow>,
    pub namespaces: HashMap<String, SettingsNamespaceView>,
}

/// The editor's conventional reference, with consecutive non-ASCII-alphanumerics folded.
pub fn derive_key_ref(provider: &str) -> String {
    let mut output = String::new();
    let mut in_separator = false;
    for ch in provider.chars().flat_map(char::to_uppercase) {
        if ch.is_ascii_alphanumeric() {
            output.push(ch);
            in_separator = false;
        } else if !in_separator {
            output.push('_');
            in_separator = true;
        }
    }
    output.push_str("_API_KEY");
    output
}

fn literal_values(node: &Value) -> Vec<String> {
    node["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["value"].as_str().map(str::to_owned))
        .collect()
}

/// Protocol choices come from the profile schema, never a hard-coded catalog.
pub fn protocol_choices(
    namespace: Option<&SettingsNamespaceView>,
    schema: &dyn SettingsSchemaOperations,
) -> Vec<String> {
    let Some(namespace) = namespace else {
        return Vec::new();
    };
    let root = schema.rehydrate(&namespace.schema);
    schema
        .node_at_path(&root, &["providers", PROBE_ROUTE, "api"])
        .filter(|node| node["type"] == "union")
        .map_or_else(Vec::new, literal_values)
}

/// Reasoning keys from the dict branch, in schema escalation order.
pub fn reasoning_level_choices(
    namespace: Option<&SettingsNamespaceView>,
    schema: &dyn SettingsSchemaOperations,
) -> Vec<String> {
    let Some(namespace) = namespace else {
        return Vec::new();
    };
    let root = schema.rehydrate(&namespace.schema);
    schema
        .node_at_path(
            &root,
            &["providers", PROBE_ROUTE, "models", "0", "reasoningEfforts"],
        )
        .and_then(|node| node["list"].as_array())
        .and_then(|branches| branches.iter().find(|branch| branch["type"] == "dict"))
        .map_or_else(Vec::new, |branch| literal_values(&branch["sKey"]))
}

type Listener = Arc<dyn Fn() + Send + Sync>;
type LoadResult = std::result::Result<(), Arc<dsh_prelude::anyhow::Error>>;

#[derive(Default)]
struct Inner {
    snapshot: Arc<ModelsSettingsState>,
    generation: u64,
    pending: Vec<oneshot::Sender<LoadResult>>,
    listeners: BTreeMap<u64, Listener>,
    next_listener: u64,
}

/// One store per settings surface, sharing the shell's settings mirror.
pub struct ModelsSettingsStore {
    inner: Mutex<Inner>,
    host: Arc<dyn ModelsReadHost>,
    schema: Arc<dyn SettingsSchemaOperations>,
}

/// A refresh's driver and its caller's completion; schedule the driver independently.
#[must_use]
pub struct ModelsLoad {
    pub refresh: BoxFuture<'static, ()>,
    pub completion: BoxFuture<'static, LoadResult>,
}

impl ModelsSettingsStore {
    pub fn new(
        host: Arc<dyn ModelsReadHost>,
        schema: Arc<dyn SettingsSchemaOperations>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::default(),
            host,
            schema,
        })
    }

    pub fn snapshot(&self) -> Arc<ModelsSettingsState> {
        self.inner.lock().unwrap().snapshot.clone()
    }

    /// Observe every publication. Dropping the returned guard unsubscribes.
    pub fn subscribe(self: &Arc<Self>, listener: Listener) -> super::Subscription {
        let mut inner = self.inner.lock().unwrap();
        let id = inner.next_listener;
        inner.next_listener += 1;
        inner.listeners.insert(id, listener);
        let weak = Arc::downgrade(self);
        super::Subscription::new(move || {
            if let Some(store) = weak.upgrade() {
                store.inner.lock().unwrap().listeners.remove(&id);
            }
        })
    }

    /// Start a new generation immediately, retaining last good rows during loading.
    pub fn load(self: &Arc<Self>) -> ModelsLoad {
        let (send, receive) = oneshot::channel();
        let (generation, listeners) = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.pending.push(send);
            let snapshot = Arc::make_mut(&mut inner.snapshot);
            snapshot.status = ModelsStatus::Loading;
            snapshot.error = None;
            (
                inner.generation,
                inner.listeners.values().cloned().collect::<Vec<_>>(),
            )
        };
        for listen in listeners {
            listen();
        }
        let store = Arc::clone(self);
        ModelsLoad {
            refresh: Box::pin(async move {
                let result = store.read(generation).await.map_err(Arc::new);
                let pending = {
                    let mut inner = store.inner.lock().unwrap();
                    if inner.generation != generation {
                        return;
                    }
                    std::mem::take(&mut inner.pending)
                };
                for load in pending {
                    let _ = load.send(result.clone());
                }
            }),
            completion: Box::pin(async move {
                receive
                    .await
                    .unwrap_or_else(|_| Err(Arc::new(anyhow!("Models settings refresh dropped"))))
            }),
        }
    }

    /// Background invalidations do not open a page that has never been loaded.
    pub fn refresh_if_loaded(self: &Arc<Self>) -> Option<ModelsLoad> {
        (self.snapshot().status != ModelsStatus::Idle).then(|| self.load())
    }

    fn publish(&self, generation: u64, update: impl FnOnce(&mut ModelsSettingsState)) {
        let listeners = {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                return;
            }
            update(Arc::make_mut(&mut inner.snapshot));
            inner.listeners.values().cloned().collect::<Vec<_>>()
        };
        for listen in listeners {
            listen();
        }
    }

    fn fail(&self, generation: u64, message: String) {
        self.publish(generation, |state| {
            state.status = ModelsStatus::Error;
            state.error = Some(message);
        });
    }

    async fn read(&self, generation: u64) -> Result<()> {
        let (registered, declared, ()) = try_join!(
            self.host.list_providers(),
            self.host.list_configurable_providers(),
            self.host.ensure_settings(),
        )?;
        if self.inner.lock().unwrap().generation != generation {
            return Ok(());
        }
        let (registered, declared) = match (registered, declared) {
            (Ok(registered), Ok(declared)) => (registered, declared),
            (Err(RemoteRefusal { message, .. }), _) | (_, Err(RemoteRefusal { message, .. })) => {
                self.fail(generation, message);
                return Ok(());
            }
        };
        let mirrored = self.host.settings_snapshot();
        let Some(view) = mirrored.view else {
            let message = mirrored.error.ok_or_else(|| {
                anyhow!("settings describe settled with neither a view nor an error")
            })?;
            self.fail(generation, message);
            return Ok(());
        };
        let namespaces: HashMap<_, _> = view
            .namespaces
            .into_iter()
            .map(|view| (view.ns.clone(), view))
            .collect();
        let mut rows: Vec<_> = join_provider_directory(&registered, declared)
            .into_iter()
            .map(|entry| {
                let route = &entry.declaration;
                let namespace = namespaces.get(&route.settings_ns);
                let path = &route.settings_path;
                let profile = namespace.and_then(|view| self.schema.get_path(&view.value, path));
                let configured = namespace.is_some() && (path.is_empty() || profile.is_some());
                let removable = namespace.is_some_and(|view| {
                    !path.is_empty()
                        && view
                            .user
                            .as_ref()
                            .is_some_and(|value| self.schema.has_path(value, path))
                        && !view
                            .base
                            .as_ref()
                            .is_some_and(|value| self.schema.has_path(value, path))
                });
                let api_key_env = (route.provider != ACCOUNT)
                    .then(|| {
                        profile
                            .and_then(|value| value.get("apiKeyEnv"))
                            .and_then(Value::as_str)
                            .filter(|reference| !reference.is_empty())
                            .map(str::to_owned)
                    })
                    .flatten();
                ProviderRow {
                    entry,
                    account_available: None,
                    configured,
                    removable,
                    api_key_env,
                    credential: None,
                    derived_credential: None,
                    credential_checks: None,
                }
            })
            .collect();
        if rows
            .iter()
            .any(|row| row.entry.declaration.provider == ACCOUNT)
        {
            let available = self
                .host
                .account_catalog_available()
                .await?
                .unwrap_or(false);
            for row in rows
                .iter_mut()
                .filter(|row| row.entry.declaration.provider == ACCOUNT)
            {
                row.account_available = Some(available);
            }
        }
        let mut seen = HashSet::new();
        let mut refs = Vec::new();
        for row in rows
            .iter()
            .filter(|row| row.entry.declaration.provider != ACCOUNT)
        {
            let first = row
                .api_key_env
                .clone()
                .unwrap_or_else(|| derive_key_ref(&row.entry.declaration.provider));
            for reference in std::iter::once(first).chain(
                check_refs(row)
                    .filter(|_| row.api_key_env.is_none())
                    .cloned(),
            ) {
                if seen.insert(reference.clone()) {
                    refs.push(reference);
                }
            }
        }
        let mut credential_error = None;
        let mut credentials = HashMap::new();
        for batch in refs.chunks(64) {
            match self.host.describe_credentials(batch).await? {
                Ok(found) => credentials.extend(found),
                Err(error) => {
                    credential_error = Some(error.message);
                    break;
                }
            }
        }
        rows.retain(|row| {
            row.entry.declaration.provider != ACCOUNT || row.account_available == Some(true)
        });
        for row in rows
            .iter_mut()
            .filter(|row| row.entry.declaration.provider != ACCOUNT)
        {
            if let Some(reference) = &row.api_key_env {
                row.credential = credentials.get(reference).cloned();
            } else {
                row.derived_credential = credentials
                    .get(&derive_key_ref(&row.entry.declaration.provider))
                    .cloned();
            }
            if credential_error.is_none() {
                row.credential_checks = Some(
                    check_refs(row)
                        .filter_map(|reference| {
                            credentials
                                .get(reference)
                                .map(|info| (reference.clone(), info.clone()))
                        })
                        .collect(),
                );
            }
        }
        self.publish(generation, |state| {
            *state = ModelsSettingsState {
                status: ModelsStatus::Ready,
                error: None,
                credential_error,
                writable: view.writable,
                rows,
                namespaces,
            };
        });
        Ok(())
    }
}

fn check_refs(row: &ProviderRow) -> impl Iterator<Item = &String> {
    match &row.api_key_env {
        Some(reference) => std::slice::from_ref(reference),
        None => row
            .entry
            .declaration
            .native_auth
            .as_ref()
            .map_or(&[][..], |auth| auth.env.as_slice()),
    }
    .iter()
}

pub fn provider_usable(row: &ProviderRow) -> bool {
    row.entry.active
        && if row.entry.declaration.provider == ACCOUNT {
            row.account_available == Some(true)
        } else {
            row.api_key_env.is_none()
                || row
                    .credential
                    .as_ref()
                    .is_some_and(|credential| credential.configured)
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingUnavailability {
    LoadFailed,
    ProviderInactive,
    CredentialsUnavailable,
    SettingsReadOnly,
    CredentialReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingReadiness {
    Loading,
    AdapterAbsent,
    ProviderReady,
    CredentialMissing,
    Unavailable(OnboardingUnavailability),
}

/// Any already-usable provider suppresses the first-run key prompt.
pub fn onboarding_readiness(state: &ModelsSettingsState) -> OnboardingReadiness {
    use OnboardingReadiness::*;
    use OnboardingUnavailability::*;
    if matches!(state.status, ModelsStatus::Idle | ModelsStatus::Loading) && state.rows.is_empty() {
        return Loading;
    }
    if state.status == ModelsStatus::Error {
        return Unavailable(LoadFailed);
    }
    if state.rows.iter().any(provider_usable) {
        return ProviderReady;
    }
    let Some(row) = state.rows.iter().find(|row| {
        let route = &row.entry.declaration;
        route.provider == OFFICIAL
            && route.settings_ns == "llm-deepseek"
            && route.settings_path.is_empty()
    }) else {
        return AdapterAbsent;
    };
    if !row.entry.active {
        return Unavailable(ProviderInactive);
    }
    let Some(credential) = row
        .credential
        .as_ref()
        .filter(|_| state.credential_error.is_none())
    else {
        return Unavailable(CredentialsUnavailable);
    };
    if !state.writable {
        return Unavailable(SettingsReadOnly);
    }
    if !credential.writable {
        return Unavailable(CredentialReadOnly);
    }
    CredentialMissing
}
