//! Agent skill provider registry.
//!
//! Rust port of `packages/skill/skill/src/index.ts`. This crate owns the
//! Service Definition role of the skill capability seam: concrete providers
//! decide where skills come from; this service merges provider catalogs,
//! resolves the winning skill for a name, and exposes winning summaries and
//! definitions to consumers.
//!
//! Cross-lane facades (documented, narrow):
//! - [`ScopeKey`]: opaque identity key standing in for `dsh-scope`'s scope
//!   key. The integration layer resolves `scopeOf`/`scopeChainOf` and passes
//!   the ancestor-first chain through [`SkillViewOptions::scope_chain`].
//! - [`AbortSignal`]: stands in for the DOM `AbortSignal` cancellation.
//! - [`SkillLogger`]: stands in for `ctx.logger`; the cordis integration
//!   layer forwards to the host logger.

pub mod error;

pub use error::{SkillError, SkillErrorCode};

use dsh_prelude::{async_trait, tokio};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, atomic::Ordering};

pub use error::SkillErrorCode::{
    SkillInvalidDefinition, SkillNotFound, SkillNotModelInvocable, SkillReadFailed,
};

const DEFAULT_COLLECT_CACHE_ENTRIES: usize = 128;
const MAX_COLLECT_ATTEMPTS: u32 = 2;
const RUNTIME_PROVIDER: &str = "runtime";
const RUNTIME_RANK: i64 = 250;

/// Standard precedence rank for packaged skill providers and local bundled roots.
pub const BUNDLED_SKILL_RANK: i64 = 600;

/// Return whether a string is a valid kebab-case skill name,
/// `^[a-z0-9]+(?:-[a-z0-9]+)*$`.
pub fn is_skill_name(name: &str) -> bool {
    let segments = name.split('-');
    if name.is_empty() {
        return false;
    }
    for segment in segments {
        if segment.is_empty()
            || !segment
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        {
            return false;
        }
    }
    true
}

/// Origin bucket for a skill contribution. The value is prompt-visible
/// metadata, not precedence by itself.
pub type SkillSource = String;

/// Optional provider-specific base used by loaded skill bodies to resolve
/// relative resources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillResourceBase {
    Directory { path: String },
    Url { url: String },
    Opaque { description: String },
}

/// Invocation controls shared by skill discovery consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillInvocationPolicy {
    /// Whether model-facing catalogs and loaders include this skill.
    pub model_invocable: bool,
    /// Whether human-facing command catalogs and loaders include this skill.
    pub user_invocable: bool,
}

/// Invocation-neutral skill metadata returned by `list()`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillSummary {
    /// Absolute instruction file path when supplied by the provider.
    pub path: Option<String>,
    /// Kebab-case identifier used to address the skill.
    pub name: String,
    /// Short routing description shown by discovery consumers.
    pub description: String,
    /// Optional extra routing guidance.
    pub when_to_use: Option<String>,
    /// Resolved model and user invocation controls.
    pub invocation: SkillInvocationPolicy,
    /// Discovery source that produced this winning skill.
    pub source: SkillSource,
    /// Provider that owns this skill body.
    pub provider: String,
    /// Provider-specific base for relative resources.
    pub resource_base: Option<SkillResourceBase>,
}

/// Provider catalog entry used by the registry to merge and later load skills.
#[derive(Debug, Clone)]
pub struct SkillCandidate {
    pub summary: SkillSummary,
    /// Lower ranks win duplicate skill names before provider registration
    /// order is considered.
    pub rank: i64,
    /// Opaque provider-owned handle passed back to `provider.get()`.
    pub locator: Arc<dyn std::any::Any + Send + Sync>,
    /// Parsed optional metadata object from provider-specific frontmatter.
    pub metadata: Option<Arc<dsh_prelude::serde_json::Map<String, dsh_prelude::serde_json::Value>>>,
}

/// Complete parsed skill definition, including the body loaded by `get()`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillDefinition {
    pub summary: SkillSummary,
    /// Markdown instruction body after provider-specific metadata removal.
    pub content: String,
    /// Parsed optional metadata object from frontmatter.
    pub metadata: Option<dsh_prelude::serde_json::Map<String, dsh_prelude::serde_json::Value>>,
}

/// Runtime skill contribution accepted by `register()`.
#[derive(Debug, Clone)]
pub struct SkillRegistration {
    pub summary: SkillSummary,
    pub content: String,
    pub metadata: Option<dsh_prelude::serde_json::Map<String, dsh_prelude::serde_json::Value>>,
}

/// Narrow cross-lane facade for the opaque scope identity the TypeScript
/// implementation reads through `dsh-scope`. Identity is the `id`; the
/// integration layer allocates one id per live scope object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScopeKey(pub u64);

/// Narrow cross-lane facade for the `AbortSignal` cancellation contract.
#[derive(Clone, Default)]
pub struct AbortSignal {
    state: Arc<AbortState>,
}

#[derive(Default)]
struct AbortState {
    aborted: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    pub fn abort(&self) {
        self.state.aborted.store(true, Ordering::SeqCst);
        self.state.notify.notify_waiters();
    }

    /// Wait until the signal aborts; returns immediately when already aborted.
    pub async fn wait(&self) {
        loop {
            if self.aborted() {
                return;
            }
            self.state.notify.notified().await;
        }
    }
}

/// Narrow cross-lane facade for `ctx.logger` warning output.
pub trait SkillLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Quiet logger used when the integration layer installs none.
pub struct NoopLogger;
impl SkillLogger for NoopLogger {
    fn warn(&self, _message: &str) {}
}

/// Caller context used for cwd-sensitive and abortable provider work.
#[derive(Clone, Default)]
pub struct SkillLookupOptions {
    /// Workspace selector for the current lookup.
    pub cwd: Option<String>,
    /// Abort discovery or loading work for the current caller.
    pub signal: Option<AbortSignal>,
}

/// Registry read options: provider lookup context plus the viewing scope.
/// Providers receive the same borrowed options object and read only their
/// [`SkillLookupOptions`] contract from it.
#[derive(Clone, Default)]
pub struct SkillViewOptions {
    /// Workspace selector for the current lookup.
    pub cwd: Option<String>,
    /// Abort discovery or loading work.
    pub signal: Option<AbortSignal>,
    /// Viewing scope chain, farthest ancestor first and exact scope last, as
    /// resolved by the integration layer through `scopeChainOf`. Empty reads
    /// the global layer alone.
    pub scope_chain: Vec<ScopeKey>,
}

impl SkillViewOptions {
    pub fn lookup(&self) -> SkillLookupOptions {
        SkillLookupOptions {
            cwd: self.cwd.clone(),
            signal: self.signal.clone(),
        }
    }
}

/// Return whether a skill may be advertised to and loaded by a model.
pub fn is_model_invocable(invocation: &SkillInvocationPolicy) -> bool {
    invocation.model_invocable
}

/// Return whether a skill may be advertised to and loaded by a human-facing command.
pub fn is_user_invocable(invocation: &SkillInvocationPolicy) -> bool {
    invocation.user_invocable
}

/// Durable source for the context message a user-explicit skill invocation
/// injects. Wire/persistence form is the camelCase TypeScript shape
/// `{ kind: 'skill-invocation', name, form: 'instructions' }`.
#[derive(
    Debug, Clone, PartialEq, Eq, dsh_prelude::serde::Serialize, dsh_prelude::serde::Deserialize,
)]
pub struct SkillInvocationSource {
    pub kind: String,
    pub name: String,
    pub form: String,
}

impl SkillInvocationSource {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            kind: "skill-invocation".to_string(),
            name: name.into(),
            form: "instructions".to_string(),
        }
    }
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// Escape model-facing prose embedded inside skill markup so provider-supplied
/// text cannot open or close framing tags.
pub fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Render one loaded skill for the model. The output is shared verbatim by the
/// `skill` tool result and the user-explicit invocation injection, so the model
/// sees one canonical `<skill_content>` shape on both paths.
pub fn render_skill_content(
    name: &str,
    provider: &str,
    resource_base: Option<&SkillResourceBase>,
    content: &str,
) -> String {
    let resource_hint = render_resource_hint(provider, resource_base);
    let mut lines = vec![
        format!("<skill_content name=\"{}\">", escape_attr(name)),
        "<skill_resources>".to_string(),
    ];
    lines.extend(resource_hint);
    lines.push("</skill_resources>".to_string());
    lines.push(String::new());
    lines.push("<skill_instructions>".to_string());
    lines.push(content.to_string());
    lines.push("</skill_instructions>".to_string());
    lines.push("</skill_content>".to_string());
    lines.join("\n")
}

fn render_resource_hint(provider: &str, base: Option<&SkillResourceBase>) -> Vec<String> {
    match base {
        None => vec![
            format!("Resources for this skill are managed by provider \"{}\".", escape_text(provider)),
            "Load referenced resources only as needed.".to_string(),
        ],
        Some(SkillResourceBase::Directory { path }) => vec![
            format!("Base directory for this skill: {}", escape_text(path)),
            "Resolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.".to_string(),
        ],
        Some(SkillResourceBase::Url { url }) => vec![
            format!("Base URL for this skill: {}", escape_text(url)),
            "Resolve relative URLs mentioned by this skill against the base URL before using them. Load referenced resources only as needed.".to_string(),
        ],
        Some(SkillResourceBase::Opaque { description }) => vec![
            format!("Resources for this skill: {}", escape_text(description)),
            "Load referenced resources only as needed.".to_string(),
        ],
    }
}

/// One catalog observation plus whether discovery completed within a stable
/// catalog revision.
pub struct SkillCatalogSnapshot {
    /// Sorted invocation-neutral summaries collected in this observation.
    pub skills: Vec<SkillSummary>,
    /// Whether every registered provider completed without a concurrent
    /// catalog revision.
    pub complete: bool,
}

/// Provider candidates plus whether the current discovery is authoritative.
pub struct SkillProviderObservation {
    pub candidates: Vec<SkillCandidate>,
    pub complete: bool,
}

/// Provider interface for one source of skills, such as local directories or
/// a remote registry.
#[async_trait]
pub trait SkillProvider: Send + Sync {
    /// Unique provider name in the registry.
    fn name(&self) -> &str;

    /// List available skill candidates for the current lookup context.
    /// Implementations settle promptly when `options.signal` aborts.
    async fn list(
        &self,
        options: &SkillLookupOptions,
    ) -> Result<SkillProviderObservation, SkillError>;

    /// Load a complete skill body for a previously listed candidate, or
    /// `None` when it is no longer loadable.
    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: &SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillError>;
}

/// Registration-scoped lifecycle and invalidation capability borrowed by one
/// provider.
pub struct SkillProviderControl {
    /// Aborts if registration fails or when the exact provider registration
    /// is disposed.
    pub signal: AbortSignal,
    invalidate: Box<dyn Fn() + Send + Sync>,
}

impl SkillProviderControl {
    /// Invalidate completed catalogs and notify consumers only while the
    /// exact registration remains active.
    pub fn invalidate(&self) {
        (self.invalidate)();
    }
}

/// Skill registry configuration.
#[derive(Debug, Clone, Copy)]
pub struct SkillRegistryConfig {
    /// Maximum number of completed cwd/provider catalogs kept in memory.
    pub collect_cache_max_entries: usize,
}

impl Default for SkillRegistryConfig {
    fn default() -> Self {
        Self {
            collect_cache_max_entries: DEFAULT_COLLECT_CACHE_ENTRIES,
        }
    }
}

struct IndexedCandidate {
    candidate: SkillCandidate,
    provider: Arc<dyn SkillProvider>,
    provider_order: u64,
    local_order: u64,
    /// Owning layer, so a stale-definition invalidation can verify the exact
    /// registration is still live.
    layer: LayerId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LayerId {
    Global,
    Scoped(ScopeKey),
}

/// One provider registration retained by its layer.
struct RegisteredProvider {
    provider: Arc<dyn SkillProvider>,
    /// Service-wide monotonic registration order, the within-layer rank
    /// tiebreak.
    order: u64,
}

struct LayerCollectResult {
    entries: Vec<IndexedCandidate>,
    cacheable: bool,
}

struct CollectResult {
    entries: HashMap<String, Arc<IndexedCandidate>>,
    cacheable: bool,
}

/// One scope's complete skill-registry contribution: providers insertion-
/// ordered by name plus runtime skills by name.
#[derive(Default)]
struct SkillLayer {
    providers: HashMap<String, RegisteredProvider>,
    runtime: HashMap<String, SkillDefinition>,
}

impl SkillLayer {
    fn is_empty(&self) -> bool {
        self.providers.is_empty() && self.runtime.is_empty()
    }
}

type ChangeListener = Box<dyn Fn() + Send + Sync>;

struct RegistryState {
    global: SkillLayer,
    scoped: HashMap<ScopeKey, SkillLayer>,
    collect_cache: HashMap<String, HashMap<String, Arc<IndexedCandidate>>>,
    collect_cache_order: std::collections::VecDeque<String>,
    revision: u64,
    next_provider_order: u64,
    listeners: Vec<ChangeListener>,
}

/// Layered registry of skill providers, the host+per-scope shape the tools
/// registry established. A registration files into the layer of its calling
/// context's scope: host rows and repository plugins land in the global
/// layer, while a plugin mounted by an agent preset's standing composition
/// lands in that preset's layer. A read merges the global layer with the
/// viewing scope's chain — the nearest layer's entry wins a duplicate name
/// outright, and rank order decides duplicates only within one layer.
pub struct SkillRegistry {
    state: Arc<Mutex<RegistryState>>,
    logger: Arc<dyn SkillLogger>,
    config: SkillRegistryConfig,
}

/// Dispose handle mirroring the exact Cordis effect disposer returned by the
/// TypeScript registration methods.
pub struct SkillRegistrationDisposer {
    registry: std::sync::Weak<SkillRegistry>,
    action: Mutex<Option<DisposerAction>>,
}

enum DisposerAction {
    Provider {
        layer_id: LayerId,
        name: String,
        registration_cell: Arc<Mutex<Option<(LayerId, String)>>>,
        lifecycle: AbortSignal,
    },
    Runtime {
        layer_id: LayerId,
        name: String,
    },
    Noop,
}

impl SkillRegistrationDisposer {
    /// Unregister the exact contribution, preserving composite teardown order.
    /// Repeated disposal is a no-op, matching the TypeScript undo closure.
    pub fn dispose(&self) {
        let action = self.action.lock().expect("disposer poisoned").take();
        let (Some(action), Some(registry)) = (action, self.registry.upgrade()) else {
            return;
        };
        let mut state = registry.state.lock().expect("registry poisoned");
        let action_layer = layer_id_of(&action);
        match action {
            DisposerAction::Provider {
                layer_id,
                name,
                registration_cell,
                lifecycle,
            } => {
                registration_cell
                    .lock()
                    .expect("registration poisoned")
                    .take();
                let layer = match layer_id {
                    LayerId::Global => Some(&mut state.global),
                    LayerId::Scoped(key) => state.scoped.get_mut(&key),
                };
                if let Some(layer) = layer {
                    layer.providers.remove(&name);
                }
                lifecycle.abort();
            }
            DisposerAction::Runtime { layer_id, name } => {
                let layer = match layer_id {
                    LayerId::Global => Some(&mut state.global),
                    LayerId::Scoped(key) => state.scoped.get_mut(&key),
                };
                if let Some(layer) = layer {
                    layer.runtime.remove(&name);
                }
            }
            DisposerAction::Noop => return,
        }
        if let Some(LayerId::Scoped(key)) = action_layer {
            if state.scoped.get(&key).is_some_and(SkillLayer::is_empty) {
                state.scoped.remove(&key);
            }
        }
        invalidate_cache_locked(&mut state);
        registry.notify_change(&mut state);
    }
}

fn layer_id_of(action: &DisposerAction) -> Option<LayerId> {
    match action {
        DisposerAction::Provider { layer_id, .. } => Some(*layer_id),
        DisposerAction::Runtime { layer_id, .. } => Some(*layer_id),
        DisposerAction::Noop => None,
    }
}

impl SkillRegistry {
    pub fn new(config: SkillRegistryConfig, logger: Arc<dyn SkillLogger>) -> Arc<Self> {
        assert!(
            config.collect_cache_max_entries >= 1,
            "skill: collectCacheMaxEntries must be an integer greater than or equal to 1"
        );
        Arc::new(Self {
            state: Arc::new(Mutex::new(RegistryState {
                global: SkillLayer::default(),
                scoped: HashMap::new(),
                collect_cache: HashMap::new(),
                collect_cache_order: std::collections::VecDeque::new(),
                revision: 0,
                next_provider_order: 0,
                listeners: Vec::new(),
            })),
            logger,
            config,
        })
    }

    /// Subscribe to `skills/change` invalidation notifications. Listener
    /// failures are contained and cannot veto the registry mutation.
    pub fn on_change(&self, listener: ChangeListener) {
        self.state
            .lock()
            .expect("registry poisoned")
            .listeners
            .push(listener);
    }

    /// Register a borrowed same-process provider synchronously during plugin
    /// apply, into the layer of the calling scope (`None` registers globally).
    /// Duplicate names within one layer and reserved names are errors.
    pub fn register_provider(
        self: &Arc<Self>,
        scope: Option<ScopeKey>,
        create: impl FnOnce(&SkillProviderControl) -> Arc<dyn SkillProvider>,
    ) -> Result<SkillRegistrationDisposer, SkillError> {
        let lifecycle = AbortSignal::default();
        let registration_cell: Arc<Mutex<Option<(LayerId, String)>>> = Arc::new(Mutex::new(None));
        let weak_self = Arc::downgrade(self);
        let control = SkillProviderControl {
            signal: lifecycle.clone(),
            invalidate: {
                let registration_cell = registration_cell.clone();
                let weak = weak_self.clone();
                Box::new(move || {
                    let Some(registry) = weak.upgrade() else {
                        return;
                    };
                    let mut state = registry.state.lock().expect("registry poisoned");
                    let active = registration_cell.lock().expect("registration poisoned");
                    if let Some((layer_id, name)) = &*active {
                        let layer = match layer_id {
                            LayerId::Global => Some(&state.global),
                            LayerId::Scoped(key) => state.scoped.get(key),
                        };
                        let still_live =
                            layer.and_then(|layer| layer.providers.get(name)).is_some();
                        if still_live {
                            drop(active);
                            invalidate_cache_locked(&mut state);
                            registry.notify_change(&mut state);
                        }
                    }
                })
            },
        };
        let provider = create(&control);
        let name = provider.name().to_string();
        if name == RUNTIME_PROVIDER {
            lifecycle.abort();
            return Err(SkillError::new(
                format!("\"{RUNTIME_PROVIDER}\" is reserved for runtime skill registrations"),
                SkillErrorCode::SkillInvalidDefinition,
            ));
        }
        let layer_id = match scope {
            None => LayerId::Global,
            Some(key) => LayerId::Scoped(key),
        };
        let mut state = self.state.lock().expect("registry poisoned");
        let occupied = match layer_id {
            LayerId::Global => state.global.providers.contains_key(&name),
            LayerId::Scoped(key) => state
                .scoped
                .get(&key)
                .is_some_and(|layer| layer.providers.contains_key(&name)),
        };
        if occupied {
            let message = match scope {
                None => format!("a skill provider named \"{name}\" is already registered"),
                Some(_) => {
                    format!("a skill provider named \"{name}\" is already registered in this scope")
                }
            };
            lifecycle.abort();
            return Err(SkillError::new(
                message,
                SkillErrorCode::SkillInvalidDefinition,
            ));
        }
        let order = state.next_provider_order;
        state.next_provider_order += 1;
        let layer = match layer_id {
            LayerId::Global => &mut state.global,
            LayerId::Scoped(key) => state.scoped.entry(key).or_default(),
        };
        layer.providers.insert(
            name.clone(),
            RegisteredProvider {
                provider: provider.clone(),
                order,
            },
        );
        invalidate_cache_locked(&mut state);
        *registration_cell.lock().expect("registration poisoned") = Some((layer_id, name.clone()));
        self.notify_change(&mut state);
        drop(state);

        Ok(SkillRegistrationDisposer {
            registry: Arc::downgrade(self),
            action: Mutex::new(Some(DisposerAction::Provider {
                layer_id,
                name,
                registration_cell,
                lifecycle,
            })),
        })
    }

    /// Register a borrowed readonly runtime skill into the calling scope's
    /// layer. Project entries outrank runtime entries, which outrank user
    /// entries, within one layer. Same-name runtime entries in one layer are
    /// first-wins; a duplicate logs a warning and receives a no-op disposer.
    pub fn register(
        self: &Arc<Self>,
        scope: Option<ScopeKey>,
        skill: SkillRegistration,
    ) -> Result<SkillRegistrationDisposer, SkillError> {
        validate_runtime_skill(&skill)?;
        let layer_id = match scope {
            None => LayerId::Global,
            Some(key) => LayerId::Scoped(key),
        };
        let mut state = self.state.lock().expect("registry poisoned");
        let existing = match layer_id {
            LayerId::Global => Some(&state.global),
            LayerId::Scoped(key) => state.scoped.get(&key),
        };
        if existing.is_some_and(|layer| layer.runtime.contains_key(&skill.summary.name)) {
            self.logger.warn(&format!(
                "runtime skill \"{}\" ignored because it is already registered",
                skill.summary.name
            ));
            return Ok(SkillRegistrationDisposer {
                registry: Arc::downgrade(self),
                action: Mutex::new(Some(DisposerAction::Noop)),
            });
        }
        let name = skill.summary.name.clone();
        let definition = SkillDefinition {
            summary: skill.summary.clone(),
            content: skill.content.clone(),
            metadata: skill.metadata.clone(),
        };
        let layer = match layer_id {
            LayerId::Global => &mut state.global,
            LayerId::Scoped(key) => state.scoped.entry(key).or_default(),
        };
        layer.runtime.insert(name.clone(), definition);
        invalidate_cache_locked(&mut state);
        self.notify_change(&mut state);
        drop(state);
        Ok(SkillRegistrationDisposer {
            registry: Arc::downgrade(self),
            action: Mutex::new(Some(DisposerAction::Runtime { layer_id, name })),
        })
    }

    /// List invocation-neutral skill summaries for a workspace. Consumers
    /// apply model or user invocation policy at their operational boundary.
    pub async fn list(&self, options: &SkillViewOptions) -> Result<Vec<SkillSummary>, SkillError> {
        Ok(self.snapshot(options).await?.skills)
    }

    /// Observe the current invocation-neutral catalog and whether discovery
    /// completed within a stable revision. Incomplete observations are never
    /// cached, so consumers may retain last-good state and retry on their next
    /// request boundary.
    pub async fn snapshot(
        &self,
        options: &SkillViewOptions,
    ) -> Result<SkillCatalogSnapshot, SkillError> {
        let collected = self.collect(options).await?;
        let mut skills: Vec<SkillSummary> = collected
            .entries
            .values()
            .map(|entry| entry.candidate.summary.clone())
            .collect();
        skills.sort_by(|left, right| compare_code_points(&left.name, &right.name));
        Ok(SkillCatalogSnapshot {
            skills,
            complete: collected.cacheable,
        })
    }

    /// Load and validate the winning candidate, passing its opaque discovery
    /// locator back to the provider. Cancellation is rechecked after selection,
    /// including cache hits, and raced against loading so an uncooperative
    /// provider cannot hang the caller.
    pub async fn get(
        &self,
        name: &str,
        options: &SkillViewOptions,
    ) -> Result<Option<SkillDefinition>, SkillError> {
        if !is_skill_name(name) {
            return Ok(None);
        }
        let collected = self.collect(options).await?;
        throw_if_aborted(options.signal.as_ref())?;
        let Some(lookup) = collected.entries.get(name) else {
            return Ok(None);
        };
        let provider = lookup.provider.clone();
        let candidate = lookup.candidate.clone();
        let layer = lookup.layer;
        let definition = wait_with_abort(
            provider.get(&candidate, &options.lookup()),
            options.signal.as_ref(),
        )
        .await?;
        let Some(definition) = definition else {
            return Ok(None);
        };
        validate_definition(&definition)?;
        if definition.summary.name != candidate.summary.name {
            self.invalidate_entry(layer, &provider);
            return Ok(None);
        }
        Ok(Some(definition))
    }

    /// Invalidate after a stale definition load, only while the exact
    /// registration that produced the entry is still live.
    fn invalidate_entry(&self, layer_id: LayerId, provider: &Arc<dyn SkillProvider>) {
        let mut state = self.state.lock().expect("registry poisoned");
        let layer = match layer_id {
            LayerId::Global => Some(&state.global),
            LayerId::Scoped(key) => state.scoped.get(&key),
        };
        let still_live = layer
            .and_then(|layer| layer.providers.get(provider.name()))
            .is_some_and(|registered| Arc::ptr_eq(&registered.provider, provider));
        if still_live {
            invalidate_cache_locked(&mut state);
            self.notify_change(&mut state);
        }
    }

    async fn collect(&self, options: &SkillViewOptions) -> Result<CollectResult, SkillError> {
        throw_if_aborted(options.signal.as_ref())?;
        let mut attempt = 1;
        loop {
            let (revision, key) = {
                let state = self.state.lock().expect("registry poisoned");
                (
                    state.revision,
                    collect_cache_key(options.cwd.as_deref(), &options.scope_chain, state.revision),
                )
            };
            {
                let state = self.state.lock().expect("registry poisoned");
                if let Some(cached) = state.collect_cache.get(&key) {
                    return Ok(CollectResult {
                        entries: cached.clone(),
                        cacheable: true,
                    });
                }
            }
            let result = self.collect_fresh(options).await?;
            throw_if_aborted(options.signal.as_ref())?;
            let mut state = self.state.lock().expect("registry poisoned");
            if revision != state.revision {
                if attempt < MAX_COLLECT_ATTEMPTS {
                    attempt += 1;
                    continue;
                }
                return Ok(CollectResult {
                    entries: result.entries,
                    cacheable: false,
                });
            }
            if result.cacheable {
                state
                    .collect_cache
                    .insert(key.clone(), result.entries.clone());
                state.collect_cache_order.push_back(key.clone());
                while state.collect_cache.len() > self.config.collect_cache_max_entries {
                    if let Some(oldest) = state.collect_cache_order.pop_front() {
                        state.collect_cache.remove(&oldest);
                    } else {
                        break;
                    }
                }
            }
            return Ok(result);
        }
    }

    async fn collect_fresh(&self, options: &SkillViewOptions) -> Result<CollectResult, SkillError> {
        // Global first, then existing chain overlays farthest ancestor first
        // and the exact scope last, so the nearest layer's same-name entry
        // replaces the farther ones — the tools registry's shadowing rule.
        // Rank decides duplicates only within one layer.
        let mut layers: Vec<LayerId> = vec![LayerId::Global];
        for key in &options.scope_chain {
            let exists = {
                let state = self.state.lock().expect("registry poisoned");
                state.scoped.contains_key(key)
            };
            if exists {
                layers.push(LayerId::Scoped(*key));
            }
        }
        let mut merged: HashMap<String, Arc<IndexedCandidate>> = HashMap::new();
        let mut cacheable = true;
        for layer in layers {
            let collected = self.collect_layer(layer, options).await?;
            if !collected.cacheable {
                cacheable = false;
            }
            for entry in collected.entries {
                merged.insert(entry.candidate.summary.name.clone(), Arc::new(entry));
            }
        }
        Ok(CollectResult {
            entries: merged,
            cacheable,
        })
    }

    async fn collect_layer(
        &self,
        layer_id: LayerId,
        options: &SkillViewOptions,
    ) -> Result<LayerCollectResult, SkillError> {
        let mut collected = self.list_layer_candidates(layer_id, options).await?;
        collected.entries.sort_by(compare_indexed_candidates);
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        for entry in collected.entries {
            let skill = &entry.candidate;
            if seen.contains(&skill.summary.name) {
                self.logger.warn(&format!(
                    "skill \"{}\" from {} ignored because a higher-priority skill already exists",
                    skill.summary.name, skill.summary.source
                ));
                continue;
            }
            seen.insert(skill.summary.name.clone());
            result.push(entry);
        }
        Ok(LayerCollectResult {
            entries: result,
            cacheable: collected.cacheable,
        })
    }

    async fn list_layer_candidates(
        &self,
        layer_id: LayerId,
        options: &SkillViewOptions,
    ) -> Result<LayerCollectResult, SkillError> {
        throw_if_aborted(options.signal.as_ref())?;
        let mut candidates = Vec::new();
        let mut cacheable = true;
        let mut runtime_order = 0u64;
        let runtime_entries: Vec<SkillDefinition> = {
            let state = self.state.lock().expect("registry poisoned");
            let layer = match layer_id {
                LayerId::Global => Some(&state.global),
                LayerId::Scoped(key) => state.scoped.get(&key),
            };
            let mut entries: Vec<SkillDefinition> = layer
                .map(|layer| layer.runtime.values().cloned().collect())
                .unwrap_or_default();
            entries.sort_by(|a, b| compare_code_points(&a.summary.name, &b.summary.name));
            entries
        };
        for skill in runtime_entries {
            candidates.push(IndexedCandidate {
                candidate: runtime_candidate(&skill),
                provider: Arc::new(RuntimeSkillProvider),
                provider_order: u64::MAX,
                local_order: runtime_order,
                layer: layer_id,
            });
            runtime_order += 1;
        }
        let providers: Vec<(String, Arc<dyn SkillProvider>, u64)> = {
            let state = self.state.lock().expect("registry poisoned");
            let layer = match layer_id {
                LayerId::Global => Some(&state.global),
                LayerId::Scoped(key) => state.scoped.get(&key),
            };
            layer
                .map(|layer| {
                    layer
                        .providers
                        .values()
                        .map(|registered| {
                            (
                                registered.provider.name().to_string(),
                                registered.provider.clone(),
                                registered.order,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        for (_name, provider, order) in providers {
            let mut local_order = 0u64;
            let output =
                wait_with_abort(provider.list(&options.lookup()), options.signal.as_ref()).await;
            let observation = match output {
                Ok(observation) => Some(observation),
                Err(error) => {
                    if options.signal.as_ref().is_some_and(AbortSignal::aborted) {
                        return Err(error);
                    }
                    cacheable = false;
                    self.logger.warn(&format!(
                        "skill provider \"{}\" skipped: {}",
                        provider.name(),
                        error.message
                    ));
                    None
                }
            };
            let Some(observation) = observation else {
                continue;
            };
            if !observation.complete {
                cacheable = false;
            }
            for candidate in observation.candidates {
                validate_candidate(&candidate, provider.name())?;
                candidates.push(IndexedCandidate {
                    candidate,
                    provider: provider.clone(),
                    provider_order: order,
                    local_order,
                    layer: layer_id,
                });
                local_order += 1;
            }
        }
        Ok(LayerCollectResult {
            entries: candidates,
            cacheable,
        })
    }

    fn notify_change(&self, state: &mut RegistryState) {
        let listeners = std::mem::take(&mut state.listeners);
        for listener in &listeners {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
            if result.is_err() {
                self.logger.warn("skills/change listener threw");
            }
        }
        state.listeners = listeners;
    }
}

fn invalidate_cache_locked(state: &mut RegistryState) {
    state.revision += 1;
    state.collect_cache.clear();
    state.collect_cache_order.clear();
}

/// The registry-owned provider backing runtime skills; `list` is unreachable
/// because runtime entries inject directly, only `get` owns loading.
struct RuntimeSkillProvider;

#[async_trait]
impl SkillProvider for RuntimeSkillProvider {
    fn name(&self) -> &str {
        RUNTIME_PROVIDER
    }

    async fn list(
        &self,
        _options: &SkillLookupOptions,
    ) -> Result<SkillProviderObservation, SkillError> {
        Ok(SkillProviderObservation {
            candidates: Vec::new(),
            complete: true,
        })
    }

    async fn get(
        &self,
        candidate: &SkillCandidate,
        _options: &SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillError> {
        // The runtime locator is the definition itself.
        let definition = candidate
            .locator
            .clone()
            .downcast::<SkillDefinition>()
            .ok()
            .map(|arc| (*arc).clone());
        Ok(definition)
    }
}

fn runtime_candidate(skill: &SkillDefinition) -> SkillCandidate {
    let mut summary = skill.summary.clone();
    summary.invocation = skill.summary.invocation;
    SkillCandidate {
        summary,
        rank: RUNTIME_RANK,
        locator: Arc::new(skill.clone()),
        metadata: skill.metadata.clone().map(Arc::new),
    }
}

fn validate_candidate(candidate: &SkillCandidate, provider_name: &str) -> Result<(), SkillError> {
    let name = &candidate.summary.name;
    let invalid = |message: String| {
        Err(SkillError::new(
            message,
            SkillErrorCode::SkillInvalidDefinition,
        ))
    };
    if !is_skill_name(name) {
        return invalid(format!(
            "skill provider \"{provider_name}\" returned invalid skill name \"{name}\""
        ));
    }
    if candidate.summary.description.is_empty() {
        return invalid(format!(
            "skill provider \"{provider_name}\" returned skill \"{name}\" without a description"
        ));
    }
    if candidate.summary.provider != provider_name {
        return invalid(format!(
            "skill provider \"{provider_name}\" returned skill \"{name}\" for provider \"{}\"",
            candidate.summary.provider
        ));
    }
    Ok(())
}

fn validate_runtime_skill(skill: &SkillRegistration) -> Result<(), SkillError> {
    if !is_skill_name(&skill.summary.name) {
        return Err(SkillError::new(
            format!("invalid skill name \"{}\"", skill.summary.name),
            SkillErrorCode::SkillInvalidDefinition,
        ));
    }
    if skill.summary.description.is_empty() {
        return Err(SkillError::new(
            format!("skill \"{}\" requires a description", skill.summary.name),
            SkillErrorCode::SkillInvalidDefinition,
        ));
    }
    Ok(())
}

/// Validate a definition loaded from a provider-controlled parser or remote
/// source.
fn validate_definition(skill: &SkillDefinition) -> Result<(), SkillError> {
    let name = &skill.summary.name;
    if !is_skill_name(name) {
        return Err(SkillError::new(
            format!("loaded skill has invalid name \"{name}\""),
            SkillErrorCode::SkillInvalidDefinition,
        ));
    }
    if skill.summary.description.is_empty() {
        return Err(SkillError::new(
            format!("loaded skill \"{name}\" requires a description"),
            SkillErrorCode::SkillInvalidDefinition,
        ));
    }
    Ok(())
}

fn compare_code_points(left: &str, right: &str) -> std::cmp::Ordering {
    left.cmp(right)
}

fn compare_indexed_candidates(
    left: &IndexedCandidate,
    right: &IndexedCandidate,
) -> std::cmp::Ordering {
    left.candidate
        .rank
        .cmp(&right.candidate.rank)
        .then(left.provider_order.cmp(&right.provider_order))
        .then(left.local_order.cmp(&right.local_order))
}

fn collect_cache_key(cwd: Option<&str>, chain: &[ScopeKey], revision: u64) -> String {
    dsh_prelude::serde_json::to_string(&dsh_prelude::serde_json::json!({
        "cwd": cwd,
        "scopes": chain.iter().map(|key| key.0).collect::<Vec<_>>(),
        "revision": revision,
    }))
    .expect("cache key serialization is total")
}

/// Race provider work against caller cancellation, mirroring the TypeScript
/// `waitWithAbort` helper: an uncooperative provider cannot hang the caller.
async fn wait_with_abort<F, T>(future: F, signal: Option<&AbortSignal>) -> Result<T, SkillError>
where
    F: std::future::Future<Output = Result<T, SkillError>>,
{
    let Some(signal) = signal else {
        return future.await;
    };
    throw_if_aborted(Some(signal))?;
    tokio::select! {
        result = future => result,
        _ = signal.wait() => Err(SkillError::new("skill operation aborted", SkillErrorCode::SkillReadFailed)),
    }
}

/// Throw for an already-aborted lookup.
fn throw_if_aborted(signal: Option<&AbortSignal>) -> Result<(), SkillError> {
    if signal.is_some_and(AbortSignal::aborted) {
        return Err(SkillError::new(
            "skill operation aborted",
            SkillErrorCode::SkillReadFailed,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(name: &str, provider: &str) -> SkillSummary {
        SkillSummary {
            path: None,
            name: name.to_string(),
            description: format!("{name} description"),
            when_to_use: None,
            invocation: SkillInvocationPolicy {
                model_invocable: true,
                user_invocable: true,
            },
            source: "custom".to_string(),
            provider: provider.to_string(),
            resource_base: None,
        }
    }

    fn registration(name: &str) -> SkillRegistration {
        SkillRegistration {
            summary: summary(name, RUNTIME_PROVIDER),
            content: format!("{name} body"),
            metadata: None,
        }
    }

    struct StaticProvider {
        provider_name: String,
        candidates: Vec<SkillCandidate>,
    }

    #[async_trait]
    impl SkillProvider for StaticProvider {
        fn name(&self) -> &str {
            &self.provider_name
        }

        async fn list(
            &self,
            _options: &SkillLookupOptions,
        ) -> Result<SkillProviderObservation, SkillError> {
            Ok(SkillProviderObservation {
                candidates: self.candidates.clone(),
                complete: true,
            })
        }

        async fn get(
            &self,
            candidate: &SkillCandidate,
            _options: &SkillLookupOptions,
        ) -> Result<Option<SkillDefinition>, SkillError> {
            Ok(Some(SkillDefinition {
                summary: candidate.summary.clone(),
                content: "provider body".to_string(),
                metadata: None,
            }))
        }
    }

    fn candidate(name: &str, provider: &str, rank: i64) -> SkillCandidate {
        SkillCandidate {
            summary: summary(name, provider),
            rank,
            locator: Arc::new(name.to_string()),
            metadata: None,
        }
    }

    fn registry() -> Arc<SkillRegistry> {
        SkillRegistry::new(SkillRegistryConfig::default(), Arc::new(NoopLogger))
    }

    #[test]
    fn skill_name_grammar() {
        assert!(is_skill_name("office"));
        assert!(is_skill_name("a-b-c1"));
        assert!(!is_skill_name("Office"));
        assert!(!is_skill_name("-leading"));
        assert!(!is_skill_name("double--dash"));
        assert!(!is_skill_name(""));
    }

    #[test]
    fn skill_content_rendering() {
        let rendered = render_skill_content(
            "office",
            "dsh-office",
            Some(&SkillResourceBase::Directory {
                path: "/assets/office".to_string(),
            }),
            "Do the thing.",
        );
        assert!(rendered.starts_with("<skill_content name=\"office\">"));
        assert!(rendered.contains("Base directory for this skill: /assets/office"));
        assert!(rendered.contains("<skill_instructions>\nDo the thing.\n</skill_instructions>"));
        assert!(rendered.ends_with("</skill_content>"));
        assert_eq!(escape_text("<a>&<b>"), "&lt;a&gt;&amp;&lt;b&gt;");
    }

    #[tokio::test]
    async fn runtime_register_list_get_dispose() {
        let registry = registry();
        let disposer = registry
            .register(None, registration("alpha"))
            .expect("register");
        let options = SkillViewOptions::default();
        let list = registry.list(&options).await.expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "alpha");
        let definition = registry
            .get("alpha", &options)
            .await
            .expect("get")
            .expect("some");
        assert_eq!(definition.content, "alpha body");
        disposer.dispose();
        assert!(registry.list(&options).await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn duplicate_runtime_first_wins() {
        let registry = registry();
        let _first = registry
            .register(None, registration("alpha"))
            .expect("first");
        let second = registry
            .register(None, registration("alpha"))
            .expect("second");
        second.dispose();
        let list = registry
            .list(&SkillViewOptions::default())
            .await
            .expect("list");
        assert_eq!(list.len(), 1);
    }

    #[tokio::test]
    async fn rank_orders_provider_duplicates() {
        let registry = registry();
        let low = Arc::new(StaticProvider {
            provider_name: "p-low".to_string(),
            candidates: vec![candidate("alpha", "p-low", 100)],
        });
        let high = Arc::new(StaticProvider {
            provider_name: "p-high".to_string(),
            candidates: vec![candidate("alpha", "p-high", 900)],
        });
        let _d1 = registry
            .register_provider(None, |_| low)
            .expect("register low");
        let _d2 = registry
            .register_provider(None, |_| high)
            .expect("register high");
        let list = registry
            .list(&SkillViewOptions::default())
            .await
            .expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].provider, "p-low");
    }

    #[tokio::test]
    async fn scoped_layer_shadows_global() {
        let registry = registry();
        let scope = ScopeKey(7);
        let _global = registry
            .register(None, registration("alpha"))
            .expect("global");
        let mut scoped = registration("alpha");
        scoped.content = "scoped body".to_string();
        let _scoped = registry.register(Some(scope), scoped).expect("scoped");
        let options = SkillViewOptions {
            scope_chain: vec![scope],
            ..Default::default()
        };
        let definition = registry
            .get("alpha", &options)
            .await
            .expect("get")
            .expect("some");
        assert_eq!(definition.content, "scoped body");
        let global_only = registry
            .get("alpha", &SkillViewOptions::default())
            .await
            .expect("get")
            .expect("some");
        assert_eq!(global_only.content, "alpha body");
    }

    #[tokio::test]
    async fn reserved_provider_name_rejected() {
        let registry = registry();
        let result = registry.register_provider(None, |_| {
            Arc::new(StaticProvider {
                provider_name: RUNTIME_PROVIDER.to_string(),
                candidates: Vec::new(),
            })
        });
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn provider_failure_is_contained() {
        struct Failing;
        #[async_trait]
        impl SkillProvider for Failing {
            fn name(&self) -> &str {
                "failing"
            }
            async fn list(
                &self,
                _options: &SkillLookupOptions,
            ) -> Result<SkillProviderObservation, SkillError> {
                Err(SkillError::new("boom", SkillErrorCode::SkillReadFailed))
            }
            async fn get(
                &self,
                _candidate: &SkillCandidate,
                _options: &SkillLookupOptions,
            ) -> Result<Option<SkillDefinition>, SkillError> {
                unreachable!()
            }
        }
        let registry = registry();
        let _d = registry
            .register_provider(None, |_| Arc::new(Failing))
            .expect("register");
        let snapshot = registry
            .snapshot(&SkillViewOptions::default())
            .await
            .expect("snapshot");
        assert!(snapshot.skills.is_empty());
        assert!(!snapshot.complete);
    }
}
