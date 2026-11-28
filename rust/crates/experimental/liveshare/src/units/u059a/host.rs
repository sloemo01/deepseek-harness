//! Host-side LiveShare configuration, owner-state bootstrap, and owner-host claims.
//!
//! The Rust workspace has no Cordis runtime; the composition boundary is therefore represented by
//! explicit host-state and claim types here while retaining the exact file formats, environment
//! variable names, validation errors, and owner-state ownership rules of `host/share-host.ts`.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock as StdRwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use dsh_experimental_liveshare_protocol::units::u083a::IdentityActor;
use serde_json::Value;
use tokio::sync::RwLock;

use crate::units::u049d::{
    ForkRegistry, ForkShareState, OwnerRelayState, OwnerShare, PendingRelayRemoval,
    ShareCapabilityGroup, StoredOwnerCredential, load_owner_credential, load_owner_state,
    write_owner_state,
};

use super::owner_operations::{
    OwnerOperationHostPort, OwnerShareOperationDeps, OwnerShareOperations,
    RelayAuthorityOperationsPort, RelayFetchPort, SourceAccessOperationsPort,
    TunnelSupervisionPort, ViewerReadOperationsPort, WorkspacePlacement, random_base64url,
};

/// Plugin name exported by the TypeScript host plugin.
pub const NAME: &str = "liveshare-share-host";
/// The only required host injection; every other capability is looked up optionally.
pub const INJECT: [&str; 1] = ["connection"];
/// Default credential file name, stored beside the owner state file.
pub const OWNER_CREDENTIAL_FILENAME: &str = "owner-credential.json";
/// Default fork registry file name, beside the owner state file.
pub const FORK_REGISTRY_FILENAME: &str = "forks.json";
/// Base name of the claim file inside the owner state directory.
pub const OWNER_HOST_CLAIM_FILENAME: &str = "owner-host.json";

/// Host plugin configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Provider subject ids allowed to view every share created by this host.
    pub allowed_subject_ids: Option<Vec<String>>,
    /// Authenticated owner identity used to scope people-directory searches.
    pub owner_identity: Option<IdentityActor>,
    pub owner_identity_provider: Option<String>,
    pub owner_identity_tenant: Option<String>,
    pub owner_identity_subject: Option<String>,
    pub owner_identity_display_name: Option<String>,
    /// Owner-local JSON file retaining share metadata and gateway tokens across host restarts.
    pub owner_state_file: Option<String>,
    /// Owner credential file. Defaults beside the owner state file.
    pub owner_credential_file: Option<String>,
}

/// The share state one viewer request is decided against, read from a published share.
pub fn published_share_state(share: &OwnerShare) -> ForkShareState {
    ForkShareState {
        share_id: share.share_id.clone(),
        session_ids: share.session_ids.clone(),
        allows_fork: share.allows_fork,
        viewer_admitted: true,
        session_mode: Some(share.session_mode),
        stopped: false,
        expires_at: share.expires_at.clone(),
        viewer_plugins: share.viewer_plugins.clone(),
        viewer_plugin_access: share.viewer_plugin_access,
    }
}

/// Resolve the owner identity this host registers with, from config fields.
pub fn owner_identity_from_config(config: &Config) -> Result<Option<IdentityActor>, String> {
    let provider_id = non_empty(config.owner_identity_provider.as_deref());
    let tenant_id = non_empty(config.owner_identity_tenant.as_deref());
    let subject_id = non_empty(config.owner_identity_subject.as_deref());
    if provider_id.is_none() && tenant_id.is_none() && subject_id.is_none() {
        return Ok(None);
    }
    let (Some(provider_id), Some(tenant_id), Some(subject_id)) =
        (provider_id, tenant_id, subject_id)
    else {
        return Err(
            "liveshare-share-host: ownerIdentity fields require provider, tenant, and subject"
                .to_owned(),
        );
    };
    Ok(Some(IdentityActor {
        identity: dsh_experimental_liveshare_protocol::units::u083a::IdentityTriple {
            provider_id,
            tenant_id,
            subject_id: subject_id.clone(),
        },
        display_name: non_empty(config.owner_identity_display_name.as_deref())
            .unwrap_or(subject_id),
        avatar_url: None,
    }))
}

/// Preserve JavaScript's `value === undefined || value === '' ? undefined : value` helper.
pub fn non_empty(value: Option<&str>) -> Option<String> {
    value.filter(|value| !value.is_empty()).map(str::to_owned)
}

/// Default owner-state path: `$DSH_HOME/liveshare/owner-shares.json`, or `~/.dsh/...`.
pub fn default_owner_state_file() -> PathBuf {
    let dsh_home = non_empty(std::env::var("DSH_HOME").ok().as_deref())
        .map(PathBuf::from)
        .unwrap_or_else(home_dir);
    dsh_home.join("liveshare").join("owner-shares.json")
}

fn home_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".dsh");
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join(".dsh");
    }
    PathBuf::from(".dsh")
}

/// Read one error value's message for the refusal this host throws.
pub fn describe_error(error: &(dyn std::error::Error + 'static)) -> String {
    error.to_string()
}

/// Read an arbitrary non-Error diagnostic in the same shape as JavaScript `String(error)`.
pub fn describe_unknown_error(error: &Value) -> String {
    match error {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Another running host already owns this owner state directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerHostClaimHeldError {
    pub holder_pid: u32,
}

impl std::fmt::Display for OwnerHostClaimHeldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the LiveShare owner state is held by dsh pid {}",
            self.holder_pid
        )
    }
}

impl std::error::Error for OwnerHostClaimHeldError {}

/// Path of the claim file for one owner state directory.
pub fn owner_host_claim_path(dir: impl AsRef<Path>) -> PathBuf {
    dir.as_ref().join(OWNER_HOST_CLAIM_FILENAME)
}

/// One held claim, released exactly once by the host that took it.
#[derive(Debug)]
pub struct OwnerHostClaim {
    path: PathBuf,
    /// Host identity this claim carries.
    pub host_id: String,
    released: Mutex<bool>,
}

impl OwnerHostClaim {
    /// Release the claim when this process still holds it.
    pub fn release(&self) {
        {
            let mut released = match self.released.lock() {
                Ok(released) => released,
                Err(poisoned) => poisoned.into_inner(),
            };
            if *released {
                return;
            }
            *released = true;
        }
        release_claim(&self.path, &self.host_id);
    }

    /// Whether the claim file still names this host.
    pub fn holds(&self) -> bool {
        claim_still_held(&self.path, &self.host_id)
    }
}

impl Drop for OwnerHostClaim {
    fn drop(&mut self) {
        release_claim(&self.path, &self.host_id);
    }
}

fn read_claim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn claim_pid_of(content: &str) -> Option<u32> {
    let parsed: Value = serde_json::from_str(content).ok()?;
    let pid = parsed.as_object()?.get("pid")?.as_u64()?;
    (pid > 0 && pid <= u32::MAX as u64).then_some(pid as u32)
}

fn remove_observed_claim(path: &Path, observed: &str) {
    if read_claim(path).as_deref() == Some(observed) {
        let _ = fs::remove_file(path);
    }
}

fn release_claim(path: &Path, host_id: &str) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&content) else {
        return;
    };
    if parsed
        .as_object()
        .and_then(|object| object.get("hostId"))
        .and_then(Value::as_str)
        != Some(host_id)
    {
        return;
    }
    let _ = fs::remove_file(path);
}

fn claim_still_held(path: &Path, host_id: &str) -> bool {
    let Ok(content) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&content) else {
        return false;
    };
    parsed
        .as_object()
        .and_then(|object| object.get("hostId"))
        .and_then(Value::as_str)
        == Some(host_id)
}

fn publish_claim(path: &Path, record: &str, host_id: &str) -> io::Result<bool> {
    let staged = path.with_extension(format!("{host_id}.tmp"));
    fs::write(&staged, record)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o600));
    }
    let published = match fs::hard_link(&staged, path) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            return Err(error);
        }
    };
    let _ = fs::remove_file(&staged);
    Ok(published)
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    // Signal zero performs exactly the kernel existence/permission probe the TypeScript host uses.
    // Safety: passing signal 0 sends no signal; it only reports process existence or permission.
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if result == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn process_alive(_pid: u32) -> bool {
    // The claim format is platform-neutral. Until the Windows process seam lands, keep a recorded
    // holder live rather than expropriating a potentially running owner host.
    true
}

/// Claim one owner state directory for this process.
pub fn claim_owner_host(dir: impl AsRef<Path>) -> Result<OwnerHostClaim, OwnerHostClaimHeldError> {
    let dir = dir.as_ref();
    let path = owner_host_claim_path(dir);
    let _ = fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let host_id = random_base64url(9);
    let pid = std::process::id();
    let record = serde_json::json!({"hostId": host_id, "pid": pid}).to_string();
    for _attempt in 0..2 {
        match publish_claim(&path, &record, &host_id) {
            Ok(true) => {
                return Ok(OwnerHostClaim {
                    path,
                    host_id,
                    released: Mutex::new(false),
                });
            }
            Ok(false) => {}
            Err(_) => {
                return Err(OwnerHostClaimHeldError { holder_pid: pid });
            }
        }
        let Some(current) = read_claim(&path) else {
            continue;
        };
        let holder = claim_pid_of(&current);
        if let Some(holder) = holder {
            if holder != pid && process_alive(holder) {
                return Err(OwnerHostClaimHeldError { holder_pid: holder });
            }
        }
        remove_observed_claim(&path, &current);
    }
    let raced = read_claim(&path);
    Err(OwnerHostClaimHeldError {
        holder_pid: raced.as_deref().and_then(claim_pid_of).unwrap_or(pid),
    })
}

/// Take this host's claim on the owner state directory; contention is a warned non-holder.
pub fn take_owner_state_claim(dir: impl AsRef<Path>) -> Option<OwnerHostClaim> {
    match claim_owner_host(dir) {
        Ok(claim) => Some(claim),
        Err(error) => {
            tracing::warn!(
                "[liveshare] the owner state is held by dsh pid {}; this instance reads the shares without registering them",
                error.holder_pid
            );
            None
        }
    }
}

/// Owner-state bootstrap restored by `share-host` before relays, remotes, and routes are mounted.
pub struct ShareHostState {
    pub owner_state_file: PathBuf,
    pub owner_credential_file: PathBuf,
    pub fork_registry_file: PathBuf,
    pub owner_shares: Arc<RwLock<std::collections::HashMap<String, OwnerShare>>>,
    pub pending_removals: Arc<RwLock<std::collections::HashMap<String, PendingRelayRemoval>>>,
    pub relay_override: Option<String>,
    pub instance_id: String,
    pub stored_credential: Option<StoredOwnerCredential>,
    pub owner_host_claim: Option<OwnerHostClaim>,
    pub allowed_subject_ids: Vec<String>,
    pub owner_identity: Option<IdentityActor>,
}

impl ShareHostState {
    /// Load and validate host configuration and owner-local state exactly as plugin startup does.
    pub fn load(config: &Config) -> Result<Self, String> {
        let owner_identity = match config.owner_identity.clone() {
            Some(identity) => Some(identity),
            None => owner_identity_from_config(config)?,
        };
        let allowed_subject_ids = config.allowed_subject_ids.clone().unwrap_or_default();
        if allowed_subject_ids.iter().any(String::is_empty) {
            return Err(
                "liveshare-share-host: allowedSubjectIds must not contain an empty subject"
                    .to_owned(),
            );
        }
        let owner_state_file = config
            .owner_state_file
            .as_deref()
            .and_then(|value| non_empty(Some(value)))
            .or_else(|| non_empty(std::env::var("LIVESHARE_OWNER_STATE_FILE").ok().as_deref()))
            .map(PathBuf::from)
            .unwrap_or_else(default_owner_state_file);
        if owner_state_file.as_os_str().is_empty() {
            return Err("liveshare-share-host: ownerStateFile must not be empty".to_owned());
        }
        let owner_state = load_owner_state(&owner_state_file).map_err(|error| error.to_string())?;
        let directory = owner_state_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let owner_host_claim = take_owner_state_claim(&directory);
        let owner_credential_file = config
            .owner_credential_file
            .as_deref()
            .and_then(|value| non_empty(Some(value)))
            .or_else(|| {
                non_empty(
                    std::env::var("LIVESHARE_OWNER_CREDENTIAL_FILE")
                        .ok()
                        .as_deref(),
                )
            })
            .map(PathBuf::from)
            .unwrap_or_else(|| directory.join(OWNER_CREDENTIAL_FILENAME));
        let fork_registry_file = directory.join(FORK_REGISTRY_FILENAME);
        let stored_credential = load_owner_credential(&owner_credential_file);
        Ok(Self {
            owner_state_file,
            owner_credential_file,
            fork_registry_file,
            owner_shares: Arc::new(RwLock::new(owner_state.shares)),
            pending_removals: Arc::new(RwLock::new(owner_state.pending_removals)),
            relay_override: owner_state.relay_url,
            instance_id: owner_state.instance_id,
            stored_credential,
            owner_host_claim,
            allowed_subject_ids,
            owner_identity,
        })
    }

    /// Whether this process currently owns the owner state directory.
    pub fn owns_owner_state(&self) -> bool {
        self.owner_host_claim
            .as_ref()
            .is_some_and(OwnerHostClaim::holds)
    }

    /// Persist owner state in the exact durable format shared with the TypeScript implementation.
    pub async fn persist_owner_state(&self) -> io::Result<()> {
        let shares = self.owner_shares.read().await;
        let removals = self.pending_removals.read().await;
        write_owner_state(
            &self.owner_state_file,
            self.relay_override.as_deref(),
            &self.instance_id,
            &shares,
            &removals,
        )
    }

    /// Release the owner-state claim after all registrations have stopped.
    pub fn release_claim(&self) {
        if let Some(claim) = &self.owner_host_claim {
            claim.release();
        }
    }
}

/// Whether one running turn was started by share-viewer input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerTurnRecord {
    pub turn: u64,
    pub confined: bool,
}

/// In-memory viewer-turn attribution used by both sandbox confinement and cancellation. It is never
/// session-log state: a restarted host recomputes it from the next admitted step.
#[derive(Debug, Default)]
pub struct ViewerTurnTracker {
    turns: StdRwLock<HashMap<String, ViewerTurnRecord>>,
}

impl ViewerTurnTracker {
    /// Record the first admitted step of one turn; viewer input in a later step narrows the turn.
    pub fn note_viewer_turn(&self, session_id: &str, turn: u64, viewer_started: bool) {
        let mut turns = lock_write(&self.turns);
        match turns.get_mut(session_id) {
            Some(current) if current.turn == turn => {
                if !current.confined && viewer_started {
                    current.confined = true;
                }
            }
            _ => {
                turns.insert(
                    session_id.to_owned(),
                    ViewerTurnRecord {
                        turn,
                        confined: viewer_started,
                    },
                );
            }
        }
    }

    /// Whether one execution is confined. An unattributable execution is confined fail-closed.
    pub fn confined_execution(&self, agent_id: Option<&str>) -> bool {
        let Some(agent_id) = agent_id else {
            return true;
        };
        lock_read(&self.turns)
            .get(agent_id)
            .is_some_and(|record| record.confined)
    }

    /// Whether cancellation treats the Session's current work as viewer driven. The TypeScript host
    /// uses `confined !== false`, so an absent record is fail-closed true.
    pub fn turn_is_viewer_driven(&self, session_id: &str) -> bool {
        lock_read(&self.turns)
            .get(session_id)
            .is_none_or(|record| record.confined)
    }
}

/// Optional composition effects supplied by the host/application lane. Rust has no Cordis context,
/// so the exact ordering of policy, Remote, and HTTP registration is owned here while the registrations
/// themselves stay behind these narrow callbacks.
pub struct ShareHostCompositionHooks {
    pub install_viewer_access_policy: Arc<dyn Fn() + Send + Sync>,
    pub register_owner_remote: Arc<dyn Fn(Arc<OwnerShareOperations>) + Send + Sync>,
    pub register_owner_http_routes: Arc<dyn Fn() + Send + Sync>,
    pub access_changed: Arc<dyn Fn() + Send + Sync>,
    pub offered_capabilities: Arc<dyn Fn() -> Vec<ShareCapabilityGroup> + Send + Sync>,
    pub workspaces: Arc<dyn Fn() -> Option<Vec<WorkspacePlacement>> + Send + Sync>,
}

impl Default for ShareHostCompositionHooks {
    fn default() -> Self {
        Self {
            install_viewer_access_policy: Arc::new(|| {}),
            register_owner_remote: Arc::new(|_| {}),
            register_owner_http_routes: Arc::new(|| {}),
            access_changed: Arc::new(|| {}),
            offered_capabilities: Arc::new(Vec::new),
            workspaces: Arc::new(|| None),
        }
    }
}

/// Already-composed sibling services consumed by `apply`. Each trait is intentionally the exact narrow
/// surface `share-host.ts` reads; their implementations are owned by their own migration units.
#[derive(Clone)]
pub struct ShareHostApplyServices {
    pub relay_fetch: Arc<dyn RelayFetchPort>,
    pub tunnel: Arc<dyn TunnelSupervisionPort>,
    pub relay: Arc<dyn RelayAuthorityOperationsPort>,
    pub viewer_read: Arc<dyn ViewerReadOperationsPort>,
    pub source_access: Arc<dyn SourceAccessOperationsPort>,
}

fn lock_read<'a, T>(lock: &'a StdRwLock<T>) -> std::sync::RwLockReadGuard<'a, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_write<'a, T>(lock: &'a StdRwLock<T>) -> std::sync::RwLockWriteGuard<'a, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Mutable owner-operation host state. The Relay address and credential are re-read for every use,
/// matching the TypeScript closures over mutable host slots.
pub struct ShareHostOperationHost {
    pub state: Arc<ShareHostState>,
    relay_override: StdRwLock<Option<String>>,
    relay_revision: AtomicU64,
    stored_credential: StdRwLock<Option<StoredOwnerCredential>>,
    hooks: Arc<ShareHostCompositionHooks>,
}

impl ShareHostOperationHost {
    pub fn relay_revision(&self) -> u64 {
        self.relay_revision.load(Ordering::SeqCst)
    }

    pub fn replace_stored_credential(&self, credential: Option<StoredOwnerCredential>) {
        *lock_write(&self.stored_credential) = credential;
    }
}

#[async_trait]
impl OwnerOperationHostPort for ShareHostOperationHost {
    fn owner_state_held(&self) -> bool {
        !self.state.owns_owner_state()
    }

    fn offered_capabilities(&self) -> Vec<ShareCapabilityGroup> {
        (self.hooks.offered_capabilities)()
    }

    fn workspaces(&self) -> Option<Vec<WorkspacePlacement>> {
        (self.hooks.workspaces)()
    }

    fn effective_relay(&self) -> Option<String> {
        lock_read(&self.relay_override).clone()
    }

    fn relay_state(&self) -> OwnerRelayState {
        let relay = lock_read(&self.relay_override).clone();
        OwnerRelayState {
            configured: None,
            override_: relay.clone(),
            effective: relay,
        }
    }

    fn select_relay_address(&self, override_: Option<String>) {
        *lock_write(&self.relay_override) = override_;
    }

    fn bump_relay_revision(&self) {
        self.relay_revision.fetch_add(1, Ordering::SeqCst);
    }

    fn stored_credential(&self) -> Option<StoredOwnerCredential> {
        lock_read(&self.stored_credential).clone()
    }

    async fn persist_owner_state(&self) -> Result<(), String> {
        let shares = self.state.owner_shares.read().await;
        let removals = self.state.pending_removals.read().await;
        write_owner_state(
            &self.state.owner_state_file,
            lock_read(&self.relay_override).as_deref(),
            &self.state.instance_id,
            &shares,
            &removals,
        )
        .map_err(|error| error.to_string())
    }

    fn access_changed(&self) {
        (self.hooks.access_changed)()
    }
}

/// Mounted owner share host. The operations object is the exact twelve-method Remote implementation;
/// registrations are performed by the hooks in `apply` order.
pub struct ShareHostApplication {
    pub state: Arc<ShareHostState>,
    pub host: Arc<ShareHostOperationHost>,
    pub forks: Arc<ForkRegistry>,
    pub operations: Arc<OwnerShareOperations>,
    services: ShareHostApplyServices,
    disposed: AtomicBool,
}

impl ShareHostApplication {
    pub fn disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }

    /// Stop viewer-driven work, close the tunnel and viewer resources, then release the owner-state
    /// claim. The claim is deliberately last so a successor cannot race this worker's shutdown.
    pub async fn close(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        let share_ids: Vec<String> = self
            .state
            .owner_shares
            .read()
            .await
            .keys()
            .cloned()
            .collect();
        for share_id in share_ids {
            self.services.source_access.cancel_share_turn(&share_id);
            self.services
                .source_access
                .cancel_child_turns(&share_id, None);
        }
        self.services.viewer_read.close();
        self.services.tunnel.dispose().await;
        self.state.release_claim();
    }
}

/// Mount the share host against narrow host-service ports.
///
/// This function owns the parts of `share-host.ts` that can be represented without a Cordis runtime:
/// configuration rejection, owner-state load and claim, fork-registry location, restoration order,
/// owner-operation construction, and teardown order. Registration hooks are invoked at the same points
/// where the TypeScript plugin registers the viewer policy, `liveshareShares` Remote, and owner HTTP
/// routes; their concrete service registries are cross-lane dependencies.
pub async fn apply(
    config: &Config,
    services: ShareHostApplyServices,
    hooks: ShareHostCompositionHooks,
) -> Result<ShareHostApplication, String> {
    // Configuration failures reject from the async function rather than throwing synchronously.
    tokio::task::yield_now().await;
    let state = Arc::new(ShareHostState::load(config)?);
    let hooks = Arc::new(hooks);
    let host = Arc::new(ShareHostOperationHost {
        relay_override: StdRwLock::new(state.relay_override.clone()),
        stored_credential: StdRwLock::new(state.stored_credential.clone()),
        state: state.clone(),
        relay_revision: AtomicU64::new(0),
        hooks: hooks.clone(),
    });
    let forks = Arc::new(ForkRegistry::new(state.fork_registry_file.clone()));

    (hooks.install_viewer_access_policy)();

    if state.owns_owner_state() {
        let shares: Vec<OwnerShare> = state.owner_shares.read().await.values().cloned().collect();
        for share in &shares {
            services.tunnel.schedule_share_expiry(share);
        }
        for share in shares {
            for session_id in share.session_ids.clone() {
                let source_access = services.source_access.clone();
                let share = share.clone();
                tokio::spawn(async move {
                    source_access
                        .apply_source_access(&share, &session_id, "restore")
                        .await;
                });
            }
        }
    }

    if let Some(effective_relay) = host.effective_relay() {
        if state.owns_owner_state() {
            let credential = host.stored_credential();
            let shares: Vec<OwnerShare> =
                state.owner_shares.read().await.values().cloned().collect();
            for share in &shares {
                let spec = services.tunnel.share_spec(share, credential.as_ref());
                services.tunnel.send_add_share(spec);
            }
            let tunnel = services.tunnel.clone();
            tokio::spawn(async move {
                tunnel.reconcile_share_titles().await;
            });
            let startup_credential = credential.as_ref().map(|stored| stored.credential.clone());
            let claimable = services
                .tunnel
                .claimable_credential_for_relay(&effective_relay)
                .or(startup_credential);
            let tunnel = services.tunnel.clone();
            let relay = effective_relay.clone();
            tokio::spawn(async move {
                let _ = tunnel
                    .claim_owned_shares(&relay, claimable.as_deref())
                    .await;
            });
            let tunnel = services.tunnel.clone();
            tokio::spawn(async move {
                tunnel
                    .probe_relay_credential_support(&effective_relay)
                    .await;
            });
        }
    }

    let operations = Arc::new(OwnerShareOperations::new(OwnerShareOperationDeps {
        owner_shares: state.owner_shares.clone(),
        pending_removals: state.pending_removals.clone(),
        relay_fetch: services.relay_fetch.clone(),
        allowed_subject_ids: Arc::new(state.allowed_subject_ids.clone()),
        forks: forks.clone(),
        viewer_read: services.viewer_read.clone(),
        relay: services.relay.clone(),
        tunnel: services.tunnel.clone(),
        source_access: services.source_access.clone(),
        host: host.clone(),
    }));
    (hooks.register_owner_remote)(operations.clone());
    (hooks.register_owner_http_routes)();
    if state.owns_owner_state() {
        services.tunnel.flush_pending_removals();
    }

    Ok(ShareHostApplication {
        state,
        host,
        forks,
        operations,
        services,
        disposed: AtomicBool::new(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_identity_requires_the_complete_triple() {
        assert!(
            owner_identity_from_config(&Config::default())
                .unwrap()
                .is_none()
        );
        assert!(
            owner_identity_from_config(&Config {
                owner_identity_provider: Some("provider".into()),
                ..Config::default()
            })
            .is_err()
        );
        let identity = owner_identity_from_config(&Config {
            owner_identity_provider: Some("provider".into()),
            owner_identity_tenant: Some("tenant".into()),
            owner_identity_subject: Some("subject".into()),
            ..Config::default()
        })
        .unwrap()
        .unwrap();
        assert_eq!(identity.display_name, "subject");
    }

    #[test]
    fn non_empty_only_preserves_non_empty_text() {
        assert_eq!(non_empty(None), None);
        assert_eq!(non_empty(Some("")), None);
        assert_eq!(non_empty(Some("x")).as_deref(), Some("x"));
    }

    #[test]
    fn claim_round_trip_and_contention() {
        let dir = std::env::temp_dir().join(format!("dsh-owner-claim-{}", uuid::Uuid::new_v4()));
        let first = claim_owner_host(&dir).unwrap();
        // A record naming this same process is reclaimable because hosts in one process share state.
        let second = claim_owner_host(&dir).unwrap();
        assert!(!first.holds());
        assert!(second.holds());
        second.release();
        assert!(!second.holds());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn viewer_turn_attribution_narrows_and_fails_closed() {
        let tracker = ViewerTurnTracker::default();
        assert!(tracker.confined_execution(None));
        assert!(!tracker.confined_execution(Some("source")));
        assert!(tracker.turn_is_viewer_driven("source"));
        tracker.note_viewer_turn("source", 2, false);
        assert!(!tracker.confined_execution(Some("source")));
        assert!(!tracker.turn_is_viewer_driven("source"));
        tracker.note_viewer_turn("source", 2, true);
        assert!(tracker.confined_execution(Some("source")));
        tracker.note_viewer_turn("source", 3, false);
        assert!(!tracker.confined_execution(Some("source")));
    }
}
