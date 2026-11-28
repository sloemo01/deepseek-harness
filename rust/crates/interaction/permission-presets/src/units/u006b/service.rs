//! User-facing permission presets over the independent sandbox-mode and
//! approval-policy knobs. A switch records the selected preset, then writes
//! changed knobs through their canonical setters. Execution, prompt narration,
//! and replay keep reading their knob folds. The preset event preserves user
//! intent when two presets share a bundle. The Auto review integration may
//! publish one fixed, current-session-only preset with a synchronous admission
//! check; settings defaults remain limited to the configured table. The read
//! side exposes a process catalog plus the current-value-only `permissions`
//! Session projection; the write side ships as the `/permission` command and
//! the `set` Remote, whose Session resource the session controller's resolver
//! names from `request.sessionId`.
//!
//! Port of `packages/interaction/permission-presets/src/index.ts`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use dsh_typert_protocol::units::u089b::GatewayErrorDetails;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, json};

use crate::units::u006b::projection::{EMPTY_KNOBS, KnobState, PermissionProjectionState};
use crate::units::u006b::session::{LiveSessions, PermissionSession};
use crate::units::u006b::types::{
    APPROVAL_POLICY_EVENT, AUTO_PRESET, AUTO_PRESET_SPEC, ApprovalPolicy, CUSTOM_PRESET,
    PERMISSION_PRESET_EVENT, PermissionCatalog, PermissionPresetSetRequest, PermissionSelection,
    PresetOption, PresetSpec, SANDBOX_MODE_EVENT, SandboxMode,
};

/// The Remote service key of this service in the Typert gateway.
pub const SERVICE_KEY: &str = "permissionPresets";
/// The gateway failure code every refused `set` call carries.
pub const BAD_REQUEST: &str = "gateway/bad-request";

/// Error of a same-process permission operation — the oracle's `Error` throws,
/// with the exact oracle messages.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PermissionError(pub String);

fn permission_error(message: String) -> PermissionError {
    PermissionError(message)
}

/// The oracle's `RemoteError` for this service: a coded gateway failure.
/// Cross-lane facade: the Typert protocol crate owns the wire shape
/// (`GatewayErrorDetails`); the integration pass may widen this alias.
pub type RemoteError = GatewayErrorDetails;

fn remote_error(message: String) -> RemoteError {
    RemoteError {
        code: BAD_REQUEST.to_owned(),
        message,
        details: Map::new(),
    }
}

/// A live, re-read configuration value — the oracle's schemastery `volatile`.
/// The settings integration supplies the backing read; absent a settings
/// provider the constant fallback reproduces the schema default.
pub type VolatileString = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// A volatile that never changes (no settings provider mounted).
pub fn volatile_constant(value: Option<String>) -> VolatileString {
    Arc::new(move || value.clone())
}

/// An order-preserving preset table: name → knob bundle. Declaration order is
/// user-visible (it is the catalog and command-listing order), and serde_json's
/// map ordering cannot be relied on, so deserialization collects pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetTable(Vec<(String, PresetSpec)>);

impl PresetTable {
    pub fn new(entries: Vec<(String, PresetSpec)>) -> Self {
        Self(entries)
    }

    pub fn get(&self, name: &str) -> Option<&PresetSpec> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, spec)| spec)
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.0.iter().any(|(key, _)| key == name)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(key, _)| key.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &PresetSpec)> {
        self.0.iter().map(|(key, spec)| (key.as_str(), spec))
    }

    /// The schema-defaulted table of the oracle's `static Config`, in its
    /// declaration order.
    pub fn schema_default() -> Self {
        Self::new(vec![
            (
                "workspace-write".to_owned(),
                PresetSpec {
                    sandbox: SandboxMode::WorkspaceWrite,
                    approval: ApprovalPolicy::Ask,
                    name: Some("workspace-write".to_owned()),
                    description: Some(
                        "Write inside the workspace and permitted temporary directories; wider retries require approval."
                            .to_owned(),
                    ),
                },
            ),
            (
                "danger-full-access".to_owned(),
                PresetSpec {
                    sandbox: SandboxMode::DangerFullAccess,
                    approval: ApprovalPolicy::Never,
                    name: Some("danger-full-access".to_owned()),
                    description: Some("Full file access without approval prompts.".to_owned()),
                },
            ),
        ])
    }
}

impl Serialize for PresetTable {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, spec) in &self.0 {
            serde::ser::SerializeMap::serialize_entry(&mut map, key, spec)?;
        }
        serde::ser::SerializeMap::end(map)
    }
}

impl<'de> Deserialize<'de> for PresetTable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TableVisitor;
        impl<'de> Visitor<'de> for TableVisitor {
            type Value = PresetTable;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a preset table object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<PresetTable, A::Error> {
                let mut entries = Vec::with_capacity(access.size_hint().unwrap_or(0));
                while let Some((key, spec)) = access.next_entry::<String, PresetSpec>()? {
                    entries.push((key, spec));
                }
                Ok(PresetTable::new(entries))
            }
        }
        deserializer.deserialize_map(TableVisitor)
    }
}

/// The file-facing shape of the service config: the preset table plus the
/// initial default. `defaultPreset` is volatile in the oracle — the wire value
/// seeds the volatile read; a live settings provider replaces it through
/// [`PermissionPresetsConfig::with_volatile_default`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionPresetsConfigFile {
    #[serde(default)]
    pub presets: Option<PresetTable>,
    #[serde(default)]
    pub default_preset: Option<String>,
}

/// The {@link PermissionPresetService} config: preset table and composition default.
pub struct PermissionPresetsConfig {
    /// The preset table: name → knob bundle. `None` applies the schema default
    /// (`workspace-write` then `danger-full-access`). The names `custom` and
    /// `auto` are reserved.
    pub presets: Option<PresetTable>,
    /// Default for new sessions, re-read at every use. When it yields `None`,
    /// the preset matching the composed sandbox and approval defaults is used.
    pub default_preset: VolatileString,
}

impl PermissionPresetsConfig {
    /// The schema-defaulted empty config.
    pub fn empty() -> Self {
        Self {
            presets: None,
            default_preset: volatile_constant(None),
        }
    }

    /// Adapt the file-facing config: a present `defaultPreset` becomes a
    /// constant volatile, as if the setting never changes.
    pub fn from_file(file: PermissionPresetsConfigFile) -> Self {
        Self {
            presets: file.presets,
            default_preset: volatile_constant(file.default_preset),
        }
    }

    /// Replace the default-preset backing read with a live settings value.
    pub fn with_volatile_default(mut self, volatile: VolatileString) -> Self {
        self.default_preset = volatile;
        self
    }
}

/// User setting resolved when a new session receives its initial permission.
pub struct PermissionSettings {
    /// Preset pinned into a newly created session.
    pub default_preset: String,
}

/// The result of a `/permission` command execution — the oracle's settlement
/// `{kind, text}` pair. Texts deliberately never label their value with the
/// command's own name: a surface rendering `name · text` would otherwise read
/// `permission · Permission preset: workspace-write.`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    Success(String),
    Error(String),
}

impl CommandOutcome {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Success(_) => "success",
            Self::Error(_) => "error",
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Success(text) | Self::Error(text) => text,
        }
    }
}

type AutoAdmit = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
type SyncCatalogListener = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
type AsyncCatalogListener =
    Arc<dyn Fn() -> futures::future::BoxFuture<'static, Result<(), String>> + Send + Sync>;

struct CatalogListeners {
    sync: Vec<SyncCatalogListener>,
    async_: Vec<AsyncCatalogListener>,
}

/// Owns the deployment's configured permission presets, the fixed Auto
/// integration hook, and their write path. Requires a confining shell executor
/// (a composition sandbox-mode default) and an approval default; unmatched
/// knob values are reported as {@link CUSTOM_PRESET}, not an error.
///
/// Construction mirrors the oracle's two phases: [`PermissionPresetService::new`]
/// runs the load-time validation (the oracle's constructor), and
/// [`PermissionPresetService::activate`] completes registration and pins the
/// sessions already live (the oracle's `Service.init`). Reads of per-session
/// state before activation fail with the oracle's not-ready error so a
/// publishing caller can roll back.
impl std::fmt::Debug for PermissionPresetService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PermissionPresetService")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for AutoRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutoRegistration").finish_non_exhaustive()
    }
}

pub struct PermissionPresetService {
    presets: PresetTable,
    /// The composed shell sandbox-mode default (`ctx.shell.sandboxMode`);
    /// construction refuses an unconfined executor, so this is always present.
    shell_sandbox_mode: SandboxMode,
    /// The approval service's configured policy default (`ctx.approval.config.policy`);
    /// `None` reads as `ask`.
    approval_default_policy: Option<ApprovalPolicy>,
    default_preset: VolatileString,
    /// The live-session registry backing the `set` Remote.
    sessions: Arc<dyn LiveSessions>,
    ready: AtomicBool,
    auto_admit: RwLock<Option<AutoAdmit>>,
    catalog_listeners: RwLock<CatalogListeners>,
}

impl PermissionPresetService {
    /// Validate the composition and compute the immutable pieces of the service.
    ///
    /// `shell_sandbox_mode` of `None` means the mounted executor does not
    /// confine — the oracle rejects that composition at load.
    pub fn new(
        config: PermissionPresetsConfig,
        shell_sandbox_mode: Option<SandboxMode>,
        approval_default_policy: Option<ApprovalPolicy>,
        sessions: Arc<dyn LiveSessions>,
    ) -> Result<Self, PermissionError> {
        let presets = config.presets.unwrap_or_else(PresetTable::schema_default);
        if presets.contains_key(CUSTOM_PRESET) {
            return Err(permission_error(format!(
                "permission: \"{CUSTOM_PRESET}\" is reserved for the derived not-a-preset state and cannot name a table entry"
            )));
        }
        if presets.contains_key(AUTO_PRESET) {
            return Err(permission_error(format!(
                "permission: \"{AUTO_PRESET}\" is reserved and cannot name a configured preset"
            )));
        }
        let Some(shell_sandbox_mode) = shell_sandbox_mode else {
            return Err(permission_error(
                "permission: the mounted bash executor does not confine (no sandboxMode) — presets bundle a sandbox mode, so composing this plugin over an unconfined executor is a misconfiguration".to_owned(),
            ));
        };
        let service = Self {
            presets,
            shell_sandbox_mode,
            approval_default_policy,
            default_preset: config.default_preset,
            sessions,
            ready: AtomicBool::new(false),
            auto_admit: RwLock::new(None),
            catalog_listeners: RwLock::new(CatalogListeners {
                sync: Vec::new(),
                async_: Vec::new(),
            }),
        };
        let inferred_default = service.derive(&EMPTY_KNOBS);
        let default_preset = service
            .volatile_default()
            .unwrap_or_else(|| inferred_default.clone());
        if default_preset == CUSTOM_PRESET {
            return Err(permission_error(
                "permission: composed sandbox and approval defaults match no preset; configure defaultPreset explicitly".to_owned(),
            ));
        }
        service.resolve(&default_preset)?;
        Ok(service)
    }

    /// Complete activation: the oracle's `Service.init` registers the
    /// `permissions` projection unit and then pins every already-live session.
    /// The projection registration itself is owned by the cross-lane
    /// session-projection registry; this unit exposes the fold in
    /// [`crate::units::u006b::projection`] for it.
    pub fn activate(
        &self,
        existing_sessions: &[Arc<dyn PermissionSession>],
    ) -> Result<(), PermissionError> {
        self.ready.store(true, Ordering::SeqCst);
        for session in existing_sessions {
            self.pin_initial_permission(session.as_ref())?;
        }
        Ok(())
    }

    /// Whether activation completed; per-session reads fail loud before it.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    fn volatile_default(&self) -> Option<String> {
        (self.default_preset)()
    }

    fn permission_state(
        &self,
        session: &dyn PermissionSession,
    ) -> Result<PermissionProjectionState, PermissionError> {
        if !self.is_ready() {
            return Err(permission_error(
                "permission: presets are not ready; await plugin activation before creating or restoring a session".to_owned(),
            ));
        }
        Ok(session.permission_state())
    }

    /// The advertised preset names: configured entries in declaration order,
    /// followed by Auto while its integration is live.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.presets.keys().map(str::to_owned).collect();
        if self
            .auto_admit
            .read()
            .expect("auto admit poisoned")
            .is_some()
        {
            names.push(AUTO_PRESET.to_owned());
        }
        names
    }

    /// Read the complete process-level catalog exposed to current-session UI —
    /// the `catalog` Remote.
    pub fn catalog(&self) -> Result<PermissionCatalog, PermissionError> {
        Ok(PermissionCatalog {
            options: self
                .names()
                .iter()
                .map(|name| self.option_of(name))
                .collect::<Result<Vec<_>, _>>()?,
            default_options: self
                .presets
                .keys()
                .map(|name| self.option_of(name))
                .collect::<Result<Vec<_>, _>>()?,
            default_preset: self.default_settings()?.default_preset,
        })
    }

    /// The preset currently selected as the default for future sessions.
    pub fn default_preset(&self) -> Result<String, PermissionError> {
        Ok(self.default_settings()?.default_preset)
    }

    fn default_settings(&self) -> Result<PermissionSettings, PermissionError> {
        let inferred_default = self.derive(&EMPTY_KNOBS);
        let default_preset = self.volatile_default().unwrap_or(inferred_default);
        if !self.presets.contains_key(&default_preset) {
            return Err(permission_error(format!(
                "permission: unknown default preset \"{default_preset}\""
            )));
        }
        Ok(PermissionSettings { default_preset })
    }

    /// Resolve the preset matching the effective knob values. A still-matching
    /// last selection wins shared-bundle ties, and a still-selected Auto also
    /// matches the `never` approval policy; otherwise the first configured
    /// match wins. Returns `custom` when no available preset matches.
    pub fn current(&self, session: &dyn PermissionSession) -> Result<String, PermissionError> {
        Ok(self.derive(&self.permission_state(session)?.knobs()))
    }

    /// Resolve the preset for one folded knob state (the shared mathematics of
    /// `current` and the projection unit).
    pub fn derive(&self, state: &KnobState) -> String {
        let sandbox = state.sandbox.unwrap_or(self.shell_sandbox_mode);
        let approval = state
            .approval
            .or(self.approval_default_policy)
            .unwrap_or(ApprovalPolicy::Ask);
        let matches = |spec: &PresetSpec| spec.sandbox == sandbox && spec.approval == approval;
        if let Some(preset) = &state.preset {
            let spec = self.spec_of(preset);
            if let Some(spec) = spec
                && matches(spec)
            {
                return preset.clone();
            }
            if preset == AUTO_PRESET
                && let Some(spec) = spec
                && spec.sandbox == sandbox
                && approval == ApprovalPolicy::Never
            {
                return AUTO_PRESET.to_owned();
            }
        }
        for (name, spec) in self.presets.iter() {
            if matches(spec) {
                return name.to_owned();
            }
        }
        CUSTOM_PRESET.to_owned()
    }

    /// Resolve an available preset's knob bundle.
    pub fn resolve(&self, name: &str) -> Result<PresetSpec, PermissionError> {
        self.spec_of(name).cloned().ok_or_else(|| {
            permission_error(format!(
                "permission: unknown preset \"{name}\" (known: {})",
                self.names().join(", ")
            ))
        })
    }

    /// Resolve one configured or currently live fixed preset without throwing.
    fn spec_of(&self, name: &str) -> Option<&PresetSpec> {
        if let Some(spec) = self.presets.get(name) {
            return Some(spec);
        }
        if name == AUTO_PRESET
            && self
                .auto_admit
                .read()
                .expect("auto admit poisoned")
                .is_some()
        {
            // AUTO_PRESET_SPEC is a const value; hand out a static reference.
            return Some(&AUTO_PRESET_SPEC);
        }
        None
    }

    /// Build the client option for an available preset or `custom`.
    /// A missing label falls back to the preset key.
    pub fn option_of(&self, name: &str) -> Result<PresetOption, PermissionError> {
        if name == CUSTOM_PRESET {
            return Ok(PresetOption {
                value: CUSTOM_PRESET.to_owned(),
                name: "Custom".to_owned(),
                description: Some(
                    "Current sandbox and approval settings do not match a preset.".to_owned(),
                ),
            });
        }
        let spec = self.resolve(name)?;
        Ok(PresetOption {
            value: name.to_owned(),
            name: spec.name.unwrap_or_else(|| name.to_owned()),
            description: spec.description,
        })
    }

    /// Publish the fixed current-session Auto preset for the calling
    /// integration's effect lifetime. The returned guard's drop removes Auto —
    /// the oracle's async effect disposer — and both transitions publish the
    /// payload-free catalog invalidation.
    pub fn register_auto(
        self: &Arc<Self>,
        admit: AutoAdmit,
    ) -> Result<AutoRegistration, PermissionError> {
        {
            let mut guard = self.auto_admit.write().expect("auto admit poisoned");
            if guard.is_some() {
                return Err(permission_error(format!(
                    "permission: preset \"{AUTO_PRESET}\" is already registered"
                )));
            }
            *guard = Some(admit);
        }
        self.emit_catalog_changed();
        Ok(AutoRegistration {
            service: Arc::downgrade(self),
        })
    }

    fn remove_auto(&self) {
        *self.auto_admit.write().expect("auto admit poisoned") = None;
        self.emit_catalog_changed();
    }

    /// Subscribe to the payload-free catalog invalidation. Listeners are
    /// non-vetoing: a failing listener is contained and logged, never
    /// propagated. The returned index pair is opaque; use
    /// [`PermissionPresetService::add_async_catalog_listener`] for thenable
    /// listeners.
    pub fn add_catalog_listener(
        &self,
        listener: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.catalog_listeners
            .write()
            .expect("catalog listeners poisoned")
            .sync
            .push(Arc::new(listener));
    }

    /// Subscribe an asynchronous listener. Its future is spawned on the
    /// current tokio runtime; a rejection is contained and logged exactly like
    /// a synchronous failure. Without a runtime the future cannot be driven,
    /// which is logged once per emission as the listener's failure.
    pub fn add_async_catalog_listener(
        &self,
        listener: impl Fn() -> futures::future::BoxFuture<'static, Result<(), String>>
        + Send
        + Sync
        + 'static,
    ) {
        self.catalog_listeners
            .write()
            .expect("catalog listeners poisoned")
            .async_
            .push(Arc::new(listener));
    }

    /// Publish a non-vetoing payload-free catalog invalidation.
    fn emit_catalog_changed(&self) {
        // Clone the listener arcs out so foreign code never runs under the
        // lock — a listener may itself re-register Auto and re-emit.
        let (sync_listeners, async_listeners) = {
            let listeners = self
                .catalog_listeners
                .read()
                .expect("catalog listeners poisoned");
            (listeners.sync.clone(), listeners.async_.clone())
        };
        for listener in sync_listeners {
            match catch_unwind(AssertUnwindSafe(|| (listener)())) {
                Ok(Ok(())) => {}
                Ok(Err(message)) => warn_catalog_listener(&message),
                Err(payload) => warn_catalog_listener(&panic_message(payload)),
            }
        }
        for listener in async_listeners {
            match catch_unwind(AssertUnwindSafe(|| (listener)())) {
                Ok(future) => match tokio::runtime::Handle::try_current() {
                    Ok(handle) => {
                        handle.spawn(async move {
                            if let Err(message) = future.await {
                                warn_catalog_listener(&message);
                            }
                        });
                    }
                    Err(_) => {
                        warn_catalog_listener(
                            "no tokio runtime available to drive the async listener",
                        );
                    }
                },
                Err(payload) => warn_catalog_listener(&panic_message(payload)),
            }
        }
    }

    /// Record a changed preset, then update each changed knob through its own
    /// setter — the oracle's `set`. Selecting the effective preset again
    /// appends nothing. The approval write is the direct log write, exactly
    /// like the `set` Remote.
    pub fn set(&self, session: &dyn PermissionSession, name: &str) -> Result<(), PermissionError> {
        self.apply(session, name, move |policy| {
            set_approval_policy(session, policy);
        })
    }

    /// The `/permission` command handler. `raw_input` is everything after the
    /// command name; the approval writer is caller-owned because the command
    /// path routes the knob through the approval service so its model-visible
    /// policy notice survives (a Remote parameter cannot carry an Agent).
    pub fn handle_permission_command(
        &self,
        session: &dyn PermissionSession,
        raw_input: &str,
        set_approval: impl FnMut(ApprovalPolicy),
    ) -> Result<CommandOutcome, PermissionError> {
        let name = raw_input.trim();
        let names = self.names();
        if name.is_empty() {
            return Ok(CommandOutcome::Success(format!(
                "current preset {} (available: {})",
                self.current(session)?,
                names.join(", ")
            )));
        }
        if !names.iter().any(|candidate| candidate == name) {
            return Ok(CommandOutcome::Error(format!(
                "unknown preset \"{name}\" (available: {})",
                names.join(", ")
            )));
        }
        self.apply(session, name, set_approval)?;
        Ok(CommandOutcome::Success(format!("preset {name}")))
    }

    /// Apply one preset switch, letting the caller own the approval write.
    fn apply(
        &self,
        session: &dyn PermissionSession,
        name: &str,
        mut set_approval: impl FnMut(ApprovalPolicy),
    ) -> Result<(), PermissionError> {
        let spec = self.resolve(name)?;
        if name == AUTO_PRESET {
            let admit = self.auto_admit.read().expect("auto admit poisoned").clone();
            if let Some(admit) = admit {
                // The oracle's admission gate is synchronous and its throw
                // refuses the selection before any write; the Result-returning
                // facade closure is the exact Rust analog.
                admit().map_err(permission_error)?;
            }
        }
        let current = self.current(session)?;
        let knobs = self.permission_state(session)?.knobs();
        if current != name {
            session.append(PERMISSION_PRESET_EVENT, json!({ "preset": name }));
        }
        if spec.sandbox != knobs.sandbox.unwrap_or(self.shell_sandbox_mode) {
            set_sandbox_mode(session, spec.sandbox);
        }
        let effective_approval = knobs
            .approval
            .or(self.approval_default_policy)
            .unwrap_or(ApprovalPolicy::Ask);
        if spec.approval != effective_approval {
            set_approval(spec.approval);
        }
        Ok(())
    }

    /// Switch one live Session to another preset — the `set` Remote. The
    /// call's `session` resource is the Session named by `request.sessionId`;
    /// access is decided before any preset is resolved or any knob written.
    /// Persisted-only Sessions are refused: they have no live log to append to.
    pub fn set_preset(
        &self,
        request: &PermissionPresetSetRequest,
    ) -> Result<PermissionSelection, RemoteError> {
        let session = self.sessions.get(&request.session_id).ok_or_else(|| {
            remote_error(format!(
                "permission: no live session \"{}\"",
                request.session_id
            ))
        })?;
        let writer_target = session.clone();
        self.apply(session.as_ref(), &request.preset, move |policy| {
            set_approval_policy(writer_target.as_ref(), policy);
        })
        .map_err(|error| remote_error(error.0))?;
        let current = self
            .current(session.as_ref())
            .map_err(|error| remote_error(error.0))?;
        Ok(PermissionSelection {
            current_value: current,
        })
    }

    /// Fill every missing permission fact during Agent creation. A genuinely
    /// fresh session uses the current user default; seeded or partially
    /// initialized sessions preserve their effective knob values and only gain
    /// the missing durable facts. A stored Auto identity requires its live
    /// integration and passes its admission check before creation completes.
    /// Creation while the permission reader is still registering fails so the
    /// publishing caller can roll back.
    ///
    /// Cross-lane integration note: the oracle subscribes this to the
    /// `agent/created` lifecycle with `prepend` semantics; the host integration
    /// must invoke it before Agent creation completes.
    pub fn pin_initial_permission(
        &self,
        session: &dyn PermissionSession,
    ) -> Result<(), PermissionError> {
        let state = self.permission_state(session)?;
        let KnobState {
            ref preset,
            sandbox,
            approval,
        } = state.knobs();
        if preset.as_deref() == Some(AUTO_PRESET) {
            let admit = self.auto_admit.read().expect("auto admit poisoned").clone();
            match admit {
                None => {
                    return Err(permission_error(format!(
                        "permission: cannot restore preset \"{AUTO_PRESET}\" without its active integration"
                    )));
                }
                Some(admit) => admit().map_err(permission_error)?,
            }
        }
        if preset.is_none() && sandbox.is_none() && approval.is_none() && !state.seeded {
            let name = self.default_preset()?;
            let spec = self.resolve(&name)?;
            session.append(PERMISSION_PRESET_EVENT, json!({ "preset": name }));
            set_sandbox_mode(session, spec.sandbox);
            set_approval_policy(session, spec.approval);
            return Ok(());
        }

        let effective = self.derive(&state.knobs());
        if preset.is_none() && effective != CUSTOM_PRESET {
            session.append(PERMISSION_PRESET_EVENT, json!({ "preset": effective }));
        }
        if sandbox.is_none() {
            set_sandbox_mode(session, self.shell_sandbox_mode);
        }
        if approval.is_none() {
            set_approval_policy(
                session,
                self.approval_default_policy.unwrap_or(ApprovalPolicy::Ask),
            );
        }
        Ok(())
    }
}

/// The effect-scoped Auto registration. Dropping removes the preset and
/// publishes the catalog invalidation — the oracle's async effect disposer,
/// folded into RAII because the removal itself is synchronous.
pub struct AutoRegistration {
    service: std::sync::Weak<PermissionPresetService>,
}

impl Drop for AutoRegistration {
    fn drop(&mut self) {
        if let Some(service) = self.service.upgrade() {
            service.remove_auto();
        }
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown listener panic".to_owned()
    }
}

fn warn_catalog_listener(message: &str) {
    // Cross-lane facade: the oracle writes to `ctx.logger.warn`; tracing is the
    // workspace-wide log sink the host wires to the same output.
    tracing::warn!("permission: catalog-changed listener failed: {message}");
}

/// THE write path for a session's sandbox-mode override: appends exactly one
/// `sandbox/mode` event — the switch IS its event; nothing mutates mode state
/// out of band.
///
/// Cross-lane facade: owned by `dsh-sandbox-policy`'s `session-mode` unit in
/// the oracle; until that lane lands, this is the identical append.
pub fn set_sandbox_mode(session: &dyn PermissionSession, mode: SandboxMode) {
    session.append(SANDBOX_MODE_EVENT, json!({ "mode": mode.as_str() }));
}

/// THE write path for a session's approval-policy override: validates the
/// policy and appends exactly one `approval/policy` event.
///
/// Cross-lane facade: owned by `dsh-user-approval` in the oracle; the typed
/// `ApprovalPolicy` enum makes its runtime validation unrepresentable here.
pub fn set_approval_policy(session: &dyn PermissionSession, policy: ApprovalPolicy) {
    session.append(APPROVAL_POLICY_EVENT, json!({ "policy": policy.as_str() }));
}

#[cfg(test)]
mod tests;
