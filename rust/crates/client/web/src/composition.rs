//! WASM-compatible browser module/plugin composition.
//!
//! This module is the native replacement for the browser's implicit JavaScript
//! import side effects: static module factories live in an explicit registry,
//! the boot manifest is validated and ordered as data, plugin activation owns
//! service and slot effects, and every entry projects into the same activation
//! diagnostics used by web boot. The implementation uses no filesystem,
//! network, DOM, or host-thread assumptions; WASM and native shells supply
//! those capabilities outside this composition kernel.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::{self, Value};

use crate::navigation::{
    NavigationAction, NavigationController, NavigationEffect, NavigationStreamEvent, SessionRow,
    SidebarProjection, WorkspaceRow,
};
use crate::webclient::settings::{render_settings_modal, snapshot_from_slot_data};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "kebab-case")]
pub enum BrowserSlotKind {
    Single,
    Keyed,
    List,
    Chain,
    Hoc,
}
use std::rc::Rc;

use async_trait::async_trait;
use serde_json::Value;

use crate::slots::BrowserSlotComposition;
use crate::units::u143c::{
    EntriesAudit, FiberProjection, LoaderEntryProjection, LoaderEntryState, audit_entries,
};

/// Maximum services simultaneously published through one composition.
pub const MAX_BROWSER_SERVICES: usize = 256;

/// Maximum rows accepted in one static composition manifest.
pub const MAX_STATIC_PLUGIN_ROWS: usize = 512;

/// Maximum lifecycle listeners retained by one composition. Boot normally
/// installs exactly one; the cap keeps repeated host adapter construction from
/// becoming unbounded listener memory.
pub const MAX_ENTRY_STATE_LISTENERS: usize = 32;

/// Service token proving ownership of one published service generation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrowserServiceToken {
    pub name: String,
    pub generation: u64,
}

/// Explicit service table shared by plugin activation and host integration.
///
/// Values are type-erased at the boundary; consumers downcast through their
/// narrow service contract. Replacement is explicit and token-checked rather
/// than implicit global mutation.
#[derive(Default)]
pub struct BrowserServiceTable {
    next_generation: u64,
    values: BTreeMap<String, (u64, Rc<dyn Any>)>,
}

impl BrowserServiceTable {
    fn provide(&mut self, name: &str, value: Rc<dyn Any>) -> Result<BrowserServiceToken, String> {
        if self.values.contains_key(name) {
            return Err(format!(
                "browser composition: service \"{name}\" is already provided"
            ));
        }
        if self.values.len() >= MAX_BROWSER_SERVICES {
            return Err(format!(
                "browser composition: service budget of {MAX_BROWSER_SERVICES} is exhausted"
            ));
        }
        self.next_generation += 1;
        let generation = self.next_generation;
        self.values.insert(name.to_owned(), (generation, value));
        Ok(BrowserServiceToken {
            name: name.to_owned(),
            generation,
        })
    }

    fn withdraw(&mut self, token: &BrowserServiceToken) -> bool {
        if self
            .values
            .get(&token.name)
            .is_some_and(|(generation, _)| *generation == token.generation)
        {
            self.values.remove(&token.name);
            true
        } else {
            false
        }
    }

    fn get(&self, name: &str) -> Option<Rc<dyn Any>> {
        self.values.get(name).map(|(_, value)| value.clone())
    }

    fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }
}

/// Activation context visible to a browser plugin module.
///
/// The context is intentionally small and platform-neutral: plugins publish or
/// consume named services and install slot contributions. GPUI, network,
/// persistence, and OS behavior belong to adapters behind those services.
#[derive(Clone)]
pub struct PluginActivationContext {
    services: Rc<RefCell<BrowserServiceTable>>,
    provided: Rc<RefCell<Vec<BrowserServiceToken>>>,
    slots: BrowserSlotComposition,
}

impl PluginActivationContext {
    fn new(services: Rc<RefCell<BrowserServiceTable>>, slots: BrowserSlotComposition) -> Self {
        Self {
            services,
            provided: Rc::new(RefCell::new(Vec::new())),
            slots,
        }
    }

    /// Publish one owned service value. The token is tracked and withdrawn if
    /// activation fails or the plugin is disposed.
    pub fn provide_service<T: Any>(
        &self,
        name: &str,
        value: T,
    ) -> Result<BrowserServiceToken, String> {
        self.provide_shared_service(name, Rc::new(value))
    }

    /// Publish one already shared service value.
    pub fn provide_shared_service(
        &self,
        name: &str,
        value: Rc<dyn Any>,
    ) -> Result<BrowserServiceToken, String> {
        let token = self.services.borrow_mut().provide(name, value)?;
        self.provided.borrow_mut().push(token.clone());
        Ok(token)
    }

    /// Read one service as its narrow concrete contract.
    pub fn service<T: Any>(&self, name: &str) -> Option<Rc<T>> {
        self.services
            .borrow()
            .get(name)
            .and_then(|value| value.downcast::<T>().ok())
    }

    pub fn has_service(&self, name: &str) -> bool {
        self.services.borrow().contains(name)
    }

    pub fn slots(&self) -> BrowserSlotComposition {
        self.slots.clone()
    }

    fn take_provided(&self) -> Vec<BrowserServiceToken> {
        std::mem::take(&mut *self.provided.borrow_mut())
    }
}

/// Effects installed by one successful plugin activation.
pub struct BrowserPluginActivation {
    effects: Vec<Box<dyn FnOnce()>>,
}

impl Default for BrowserPluginActivation {
    fn default() -> Self {
        Self::new()
    }
}

impl BrowserPluginActivation {
    pub fn new() -> Self {
        Self {
            effects: Vec::new(),
        }
    }

    /// Add one synchronous cleanup effect. Effects run in reverse installation order.
    pub fn effect(&mut self, effect: impl FnOnce() + 'static) {
        self.effects.push(Box::new(effect));
    }

    pub fn effect_len(&self) -> usize {
        self.effects.len()
    }

    fn run_effects(&mut self) {
        while let Some(effect) = self.effects.pop() {
            effect();
        }
    }
}

/// Browser plugin module contract. Implementations are compiled into the
/// native/WASM artifact or produced by a host adapter after a bundle arrives.
#[async_trait(?Send)]
pub trait BrowserPluginModule {
    /// Service keys required before this module can activate.
    fn injected_services(&self) -> Vec<String> {
        Vec::new()
    }

    /// Install this plugin's services, slot contributions, and lifecycle effects.
    async fn activate(
        &self,
        ctx: &PluginActivationContext,
        config: Option<Value>,
    ) -> Result<BrowserPluginActivation, String>;
}

/// Factory producing one module implementation. Static native modules register
/// factories rather than relying on JavaScript import side effects.
pub type BrowserModuleFactory = Rc<dyn Fn() -> Result<Rc<dyn BrowserPluginModule>, String>>;

/// Explicit module-factory registry. Ownership stays with shell boot; no
/// process-global module singleton is required.
#[derive(Default)]
pub struct BrowserModuleRegistry {
    pub slots: BrowserSlotRegistry,
    /// Continuous workspace/session navigation projection owned by the
    /// composition rather than recreated per sidebar render. Transport adapters
    /// feed follow frames into this object; render passes read its revisioned
    /// projection.
    pub navigation: NavigationController,
    modules: BTreeMap<String, BrowserModuleRecord>,
    registration_order: Vec<String>,
    activation_order: Vec<String>,
    diagnostics: Vec<ActivationDiagnostic>,
    factories: BTreeMap<String, BrowserModuleFactory>,
}

impl BrowserModuleRegistry {
    /// Ingest one continuous workspace/session stream frame. Duplicate frames
    /// are invalidation-neutral inside the navigation controller.
    pub fn apply_navigation_stream_event(&mut self, event: NavigationStreamEvent) -> bool {
        self.navigation.apply_stream_event(event)
    }

    /// Dispatch a user navigation gesture and return backend effects for the
    /// transport/object-layer adapter to execute.
    pub fn dispatch_navigation_action(
        &mut self,
        action: NavigationAction,
    ) -> Vec<NavigationEffect> {
        self.navigation.dispatch(action)
    }

    /// Render the sidebar from the live controller projection. The host does
    /// not need to reconstruct or cache Workspace/Session lists independently.
    pub fn render_navigation_sidebar_slot(&self) -> Result<Vec<String>, String> {
        self.slots.render_slot(
            "shell.sidebar",
            None,
            serde_json::to_value(self.navigation.projection())
                .map_err(|error| format!("navigation projection is not serializable: {error}"))?,
        )
    }

    pub fn register_module(
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one module factory. Duplicate registration is a composition error;
    /// code replacement must use [`replace`](Self::replace).
    pub fn register(
        &mut self,
        name: impl Into<String>,
        factory: BrowserModuleFactory,
    ) -> Result<(), String> {
        let name = name.into();
        if self.factories.contains_key(&name) {
            return Err(format!(
                "browser composition: module \"{name}\" is already registered"
            ));
        }
        self.factories.insert(name, factory);
        Ok(())
    }

    /// Replace one live factory generation and return the previous one when present.
    pub fn replace(
        &mut self,
        name: impl Into<String>,
        factory: BrowserModuleFactory,
    ) -> Option<BrowserModuleFactory> {
        self.factories.insert(name.into(), factory)
    }

    pub fn remove(&mut self, name: &str) -> Option<BrowserModuleFactory> {
        self.factories.remove(name)
    }

    pub fn factory(&self, name: &str) -> Option<BrowserModuleFactory> {
        self.factories.get(name).cloned()
    }

    pub fn len(&self) -> usize {
        self.factories.len()
    }
}

/// One statically linked plugin row in the native boot manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticPluginRow {
    pub id: String,
    pub inject: Vec<String>,
    pub immediately: bool,
    pub config: Option<Value>,
    /// Module-registry key. It normally equals `id`; aliases exist for host
    /// adapters that materialize one implementation under several entry names.
    pub module: String,
}

impl StaticPluginRow {
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            module: id.clone(),
            id,
            inject: Vec::new(),
            immediately: false,
            config: None,
        }
    }

    pub fn injected(mut self, inject: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.inject = inject.into_iter().map(Into::into).collect();
        self
    }

    pub fn immediately(mut self) -> Self {
        self.immediately = true;
        self
    }

/// Static shell module and slot manifest. Names mirror the browser composition
/// path, and parent declarations authorize the exact child slots rendered here.
pub fn static_browser_manifest() -> BrowserStaticManifest {
    let slots = vec![
        BrowserSlotDeclaration {
            name: "root".into(),
            spec: BrowserSlotSpec::single(BrowserSlotScope::Root),
            parent: None,
            owner_module: "client.web.shell".into(),
        },
        BrowserSlotDeclaration {
            name: "shell.header".into(),
            spec: BrowserSlotSpec::list(BrowserSlotScope::Root),
            parent: Some("root".into()),
            owner_module: "client.web.shell".into(),
        },
        BrowserSlotDeclaration {
            name: "shell.sidebar".into(),
            spec: BrowserSlotSpec::single(BrowserSlotScope::Root),
            parent: Some("root".into()),
            owner_module: "client.web.shell".into(),
        },
        BrowserSlotDeclaration {
            name: "shell.main".into(),
            spec: BrowserSlotSpec::single(BrowserSlotScope::SessionMaybe),
            parent: Some("root".into()),
            owner_module: "client.web.shell".into(),
        },
        BrowserSlotDeclaration {
            name: "shell.overlay".into(),
            spec: BrowserSlotSpec::keyed(BrowserSlotScope::Root),
            parent: Some("root".into()),
            owner_module: "client.web.shell".into(),
        },
        BrowserSlotDeclaration {
            name: "conversation.transcript".into(),
            spec: BrowserSlotSpec::single(BrowserSlotScope::Session),
            parent: Some("shell.main".into()),
            owner_module: "client.web.conversation".into(),
        },
        BrowserSlotDeclaration {
            name: "conversation.tool-call.card".into(),
            spec: BrowserSlotSpec::keyed(BrowserSlotScope::Session),
            parent: Some("conversation.transcript".into()),
            owner_module: "client.web.conversation".into(),
        },
        BrowserSlotDeclaration {
            name: "navigation.sidebar-row.actions".into(),
            spec: BrowserSlotSpec::list(BrowserSlotScope::Root),
            parent: Some("shell.sidebar".into()),
            owner_module: "client.web.navigation".into(),
        },
        BrowserSlotDeclaration {
            name: "settings.section".into(),
            spec: BrowserSlotSpec::list(BrowserSlotScope::Root),
            parent: Some("shell.overlay".into()),
            owner_module: "client.web.settings".into(),
        },
        BrowserSlotDeclaration {
            name: "settings.action".into(),
            spec: BrowserSlotSpec::list(BrowserSlotScope::Root),
            parent: Some("settings.section".into()),
            owner_module: "client.web.settings".into(),
        },
    ];
    BrowserStaticManifest {
        schema: 1,
        modules: vec![
            BrowserStaticModuleSpec {
                id: "client.web.shell".into(),
                dependencies: vec![],
                provides_slots: vec!["root".into()],
            },
            BrowserStaticModuleSpec {
                id: "client.web.navigation".into(),
                dependencies: vec!["client.web.shell".into()],
                provides_slots: vec![
                    "shell.sidebar".into(),
                    "navigation.sidebar-row.actions".into(),
                ],
            },
            BrowserStaticModuleSpec {
                id: "client.web.conversation".into(),
                dependencies: vec!["client.web.shell".into()],
                provides_slots: vec!["shell.main".into(), "conversation.transcript".into()],
            },
            BrowserStaticModuleSpec {
                id: "client.web.status".into(),
                dependencies: vec!["client.web.shell".into()],
                provides_slots: vec!["shell.header".into()],
            },
            BrowserStaticModuleSpec {
                id: "client.web.settings".into(),
                dependencies: vec!["client.web.shell".into()],
                provides_slots: vec!["shell.overlay".into(), "settings.section".into()],
            },
        ],
        slots,
    pub fn module(mut self, module: impl Into<String>) -> Self {
        self.module = module.into();
        self
    }

    pub fn config(mut self, config: Value) -> Self {
        self.config = Some(config);
        self
    }
}

/// Static native composition manifest. Unlike the Host wire graph, this
/// manifest contains no URLs or JavaScript revision behavior; transport and
/// revision concerns remain in `dsh-client-modules`.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticCompositionManifest {
    pub rev: String,
    pub rows: Vec<StaticPluginRow>,
}

impl StaticCompositionManifest {
    pub fn new(rev: impl Into<String>, rows: Vec<StaticPluginRow>) -> Result<Self, String> {
        let manifest = Self {
            rev: rev.into(),
            rows,
        };
        validate_static_manifest(&manifest)?;
        Ok(manifest)
    }
}

/// Validate rows and return stable dependency activation order.
pub fn static_manifest_activation_order(
    manifest: &StaticCompositionManifest,
) -> Result<Vec<String>, String> {
    validate_static_manifest(manifest)?;
    let rows: BTreeMap<_, _> = manifest
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    let mut permanent = BTreeSet::new();
    let mut temporary = BTreeSet::new();
    let mut order = Vec::new();

    fn visit(
        id: &str,
        rows: &BTreeMap<&str, &StaticPluginRow>,
        permanent: &mut BTreeSet<String>,
        temporary: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) -> Result<(), String> {
        if permanent.contains(id) {
            return Ok(());
        }
        if !temporary.insert(id.to_owned()) {
            return Err(format!(
                "browser composition: cyclic plugin inject edge at \"{id}\""
            ));
        }
        let row = rows
            .get(id)
            .expect("validate_static_manifest rejects missing rows");
        for dependency in &row.inject {
            // Inject names are service keys in the Cordis row contract. When a
            // service key is also a row in this static graph it is additionally
            // a plugin-ordering edge; otherwise an outer service may provide it.
            if rows.contains_key(dependency.as_str()) {
                visit(dependency, rows, permanent, temporary, order)?;
            }
        }
        temporary.remove(id);
        permanent.insert(id.to_owned());
        order.push(id.to_owned());
        Ok(())
    }

    for row in &manifest.rows {
        visit(&row.id, &rows, &mut permanent, &mut temporary, &mut order)?;
    }
    Ok(order)
}

/// Conversation shell renderer. Transcript row markup is produced by the Chat
/// transcript renderer and supplied as trusted SSR in `data.transcriptHtml`.
/// Hosts that only have object state may instead supply a serialized
/// `transcript` snapshot or contiguous `events` window; both are projected by
/// the same lossless assembler before markup reaches this shell contribution.
pub fn render_conversation_main(input: &BrowserRendererInput) -> Result<String, String> {
    let transcript = if let Some(html) = input.data.get("transcriptHtml").and_then(Value::as_str) {
        html.to_owned()
    } else if let Some(snapshot) = input.data.get("transcript") {
        let snapshot: dsh_client_ui_chat::browser::BrowserTranscriptSnapshot =
            serde_json::from_value(snapshot.clone())
                .map_err(|error| format!("conversation transcript snapshot is invalid: {error}"))?;
        dsh_client_ui_chat::leptos::transcript_html(&snapshot)
    } else if let Some(events) = input.data.get("events") {
        let events: Vec<dsh_client_ui_chat::browser::BrowserEvent> =
            serde_json::from_value(events.clone())
                .map_err(|error| format!("conversation event window is invalid: {error}"))?;
        let assembler = dsh_client_ui_chat::browser::BrowserTranscriptAssembler::load(events);
        dsh_client_ui_chat::leptos::transcript_html(&assembler.snapshot())
    } else {
        return Err("conversation input requires transcriptHtml, transcript, or events".to_owned());
    };
    let session = input
        .session_id
        .as_deref()
        .or_else(|| input.data.get("sessionId").and_then(Value::as_str))
        .unwrap_or_default();
    Ok(format!(
        "<section class=\"dsh-browser-conversation\" data-session-id=\"{}\" data-slot=\"conversation.transcript\">{}</section>",
        escape_html(session),
        transcript
    ))
/// Validate static manifest shape before any module factory runs.
pub fn validate_static_manifest(manifest: &StaticCompositionManifest) -> Result<(), String> {
    if manifest.rows.len() > MAX_STATIC_PLUGIN_ROWS {
        return Err(format!(
            "browser composition: static manifest exceeds row budget of {MAX_STATIC_PLUGIN_ROWS}"
        ));
    }
    let mut seen = BTreeSet::new();
    for row in &manifest.rows {
        if row.id.is_empty() {
            return Err("browser composition: plugin row id must not be empty".to_owned());
        }
        if row.module.is_empty() {
            return Err(format!(
                "browser composition: plugin row \"{}\" has an empty module key",
                row.id
            ));
        }
        if !seen.insert(row.id.clone()) {
            return Err(format!(
                "browser composition: duplicate plugin row \"{}\"",
                row.id
            ));
        }
    }
    Ok(())
}

/// Fiber state retained for an imported plugin module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserPluginFiber {
    pub state: LoaderEntryState,
    pub inject: Vec<String>,
    pub activation_error: Option<String>,
}

/// Public lifecycle projection of one composition entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserPluginEntry {
    pub name: String,
    pub fiber: Option<BrowserPluginFiber>,
    pub import_error: Option<String>,
}

struct ManagedPluginEntry {
    row: StaticPluginRow,
    fiber: Option<BrowserPluginFiber>,
    module: Option<Rc<dyn BrowserPluginModule>>,
    active: Option<ActivePlugin>,
    import_error: Option<String>,
}

struct ActivePlugin {
    activation: Option<BrowserPluginActivation>,
    service_tokens: Vec<BrowserServiceToken>,
    services: Rc<RefCell<BrowserServiceTable>>,
}

/// Settings modal SSR contribution. The input is the bounded settings snapshot;
/// dynamic interaction is supplied by the WASM settings adapter using the same
/// platform-neutral projection and endpoint payload owner.
pub fn render_settings_overlay(input: &BrowserRendererInput) -> Result<String, String> {
    let snapshot = snapshot_from_slot_data(&input.data).map_err(|error| error.to_string())?;
    Ok(render_settings_modal(&snapshot))
}

fn declare_static_slots(
    registry: &mut BrowserModuleRegistry,
    manifest: &BrowserStaticManifest,
) -> Result<(), String> {
    for declaration in &manifest.slots {
        registry.slots.declare(declaration.clone())?;
impl Drop for ActivePlugin {
    fn drop(&mut self) {
        if let Some(activation) = self.activation.as_mut() {
            activation.run_effects();
        }
        for token in self.service_tokens.drain(..).rev() {
            self.services.borrow_mut().withdraw(&token);
        }
    }
}

/// Entry-state listener used by native boot progress adapters.
pub type BrowserEntryStateCallback = Rc<dyn Fn(String, LoaderEntryState)>;

/// Report produced after a manifest activation pass.
#[derive(Clone, Debug)]
pub struct BrowserCompositionReport {
    pub activated: Vec<String>,
    pub pending: Vec<String>,
    pub failed: Vec<String>,
    pub audit: EntriesAudit,
}

fn module_injected_services(
    row: &StaticPluginRow,
    module: &dyn BrowserPluginModule,
) -> Vec<String> {
    let mut inject = row.inject.clone();
    for service in module.injected_services() {
        if !inject.iter().any(|existing| existing == &service) {
            inject.push(service);
        }
    }
    inject
}

/// Explicit browser composition kernel owned by shell boot.
pub struct BrowserPluginComposition {
    services: Rc<RefCell<BrowserServiceTable>>,
    slots: BrowserSlotComposition,
    entries: BTreeMap<String, ManagedPluginEntry>,
    activation_order: Vec<String>,
    listeners: Vec<BrowserEntryStateCallback>,
}

impl Default for BrowserPluginComposition {
    fn default() -> Self {
        Self::new()
    }
}

fn apply_settings(registry: &mut BrowserModuleRegistry) -> Result<(), String> {
    registry.slots.register(contribution(
        "client.web.settings",
        "shell.overlay",
        "settings-modal",
        0,
        Some("settings"),
        render_settings_overlay,
    ))
}

/// Install the statically linked browser shell feature modules. Activation is
/// intentionally explicit; constructing the registry does not execute plugins.
pub fn install_static_browser_shell(
    manifest: &BrowserStaticManifest,
) -> Result<BrowserModuleRegistry, String> {
    let mut registry = BrowserModuleRegistry::default();
    declare_static_slots(&mut registry, manifest)?;
    for spec in &manifest.modules {
        let apply = match spec.id.as_str() {
            "client.web.shell" => {
                apply_shell as fn(&mut BrowserModuleRegistry) -> Result<(), String>
            }
            "client.web.navigation" => {
                apply_navigation as fn(&mut BrowserModuleRegistry) -> Result<(), String>
impl BrowserPluginComposition {
    pub fn new() -> Self {
        let services = Rc::new(RefCell::new(BrowserServiceTable::default()));
        let slots = BrowserSlotComposition::new();
        services
            .borrow_mut()
            .provide("slots", Rc::new(slots.clone()))
            .expect("fresh service table accepts slots");
        Self {
            services,
            slots,
            entries: BTreeMap::new(),
            activation_order: Vec::new(),
            listeners: Vec::new(),
        }
    }

    pub fn slots(&self) -> BrowserSlotComposition {
        self.slots.clone()
    }

    /// Publish a host-owned service such as sessions, workspace state, or renderer access.
    pub fn provide_host_service<T: Any>(
        &self,
        name: &str,
        value: T,
    ) -> Result<BrowserServiceToken, String> {
        self.services.borrow_mut().provide(name, Rc::new(value))
    }

    /// Publish an already shared host service value.
    pub fn provide_shared_host_service(
        &self,
        name: &str,
        value: Rc<dyn Any>,
    ) -> Result<BrowserServiceToken, String> {
        self.services.borrow_mut().provide(name, value)
    }

    /// Withdraw one exact host service generation.
    pub fn withdraw_service(&self, token: &BrowserServiceToken) -> Result<(), String> {
        if self.services.borrow_mut().withdraw(token) {
            Ok(())
        } else {
            Err(format!(
                "browser composition: service \"{}\" generation {} is not live",
                token.name, token.generation
            ))
        }
    }

    /// Replace one exact host service generation atomically from the caller's
    /// perspective: withdrawal is token-checked before the new value publishes.
    pub fn replace_service<T: Any>(
        &self,
        token: &BrowserServiceToken,
        value: T,
    ) -> Result<BrowserServiceToken, String> {
        self.withdraw_service(token)?;
        self.provide_host_service(&token.name, value)
    }

    pub fn has_service(&self, name: &str) -> bool {
        self.services.borrow().contains(name)
    }

    pub fn service<T: Any>(&self, name: &str) -> Option<Rc<T>> {
        self.services
            .borrow()
            .get(name)
            .and_then(|value| value.downcast::<T>().ok())
    }

    /// Subscribe to lifecycle transitions in activation order.
    pub fn subscribe_entry_states(
        &mut self,
        listener: BrowserEntryStateCallback,
    ) -> Result<(), String> {
        if self.listeners.len() >= MAX_ENTRY_STATE_LISTENERS {
            return Err(format!(
                "browser composition: entry-state listener budget of {MAX_ENTRY_STATE_LISTENERS} is exhausted"
            ));
        }
        self.listeners.push(listener);
        Ok(())
    }

    fn emit(&self, name: &str, state: LoaderEntryState) {
        for listener in &self.listeners {
            listener(name.to_owned(), state);
        }
    }

    fn set_fiber(&mut self, name: &str, fiber: Option<BrowserPluginFiber>) -> LoaderEntryState {
        let entry = self
            .entries
            .get_mut(name)
            .expect("entry exists while activating");
        entry.fiber = fiber;
        entry
            .fiber
            .as_ref()
            .map(|fiber| fiber.state)
            .unwrap_or(LoaderEntryState::Failed)
    }

    /// Activate all rows in validated dependency order. Import and activation
    /// failures are retained per entry and reported through the audit rather
    /// than stopping independent siblings.
    pub async fn activate_static_manifest(
        &mut self,
        manifest: &StaticCompositionManifest,
        registry: &BrowserModuleRegistry,
    ) -> Result<BrowserCompositionReport, String> {
        let order = static_manifest_activation_order(manifest)?;
        let rows: BTreeMap<_, _> = manifest
            .rows
            .iter()
            .map(|row| (row.id.clone(), row.clone()))
            .collect();
        for id in order {
            if self.entries.len() >= MAX_STATIC_PLUGIN_ROWS {
                return Err(format!(
                    "browser composition: composed plugin budget of {MAX_STATIC_PLUGIN_ROWS} is exhausted"
                ));
            }
            if self.entries.contains_key(&id) {
                return Err(format!(
                    "browser composition: plugin \"{id}\" is already composed"
                ));
            }
            let row = rows
                .get(&id)
                .expect("activation order only contains manifest rows")
                .clone();
            self.activate_row(row, registry).await;
            // Service injection is data, not a static ordering edge. Rows that
            // were waiting become ready as soon as a sibling publishes their
            // service, matching Loader quiescence without a hidden global hook.
            self.retry_pending().await;
        }
        Ok(self.report())
    }

    async fn activate_row(&mut self, row: StaticPluginRow, registry: &BrowserModuleRegistry) {
        let name = row.id.clone();
        self.entries.insert(
            name.clone(),
            ManagedPluginEntry {
                row: row.clone(),
                fiber: Some(BrowserPluginFiber {
                    state: LoaderEntryState::Loading,
                    inject: Vec::new(),
                    activation_error: None,
                }),
                module: None,
                active: None,
                import_error: None,
            },
        );
        self.emit(&name, LoaderEntryState::Loading);

        let Some(factory) = registry.factory(&row.module) else {
            let error = format!(
                "browser composition: no static module registered for \"{}\"",
                row.module
            );
            let entry = self.entries.get_mut(&name).expect("entry inserted above");
            entry.fiber = None;
            entry.import_error = Some(error);
            self.emit(&name, LoaderEntryState::Failed);
            return;
        };
        let module = match factory() {
            Ok(module) => module,
            Err(error) => {
                let entry = self.entries.get_mut(&name).expect("entry inserted above");
                entry.fiber = None;
                entry.import_error = Some(error);
                self.emit(&name, LoaderEntryState::Failed);
                return;
            }
            "client.web.settings" => {
                apply_settings as fn(&mut BrowserModuleRegistry) -> Result<(), String>
            }
            other => return Err(format!("unknown static browser module: {other}")),
        };
        self.entries
            .get_mut(&name)
            .expect("entry inserted above")
            .module = Some(module.clone());
        self.activate_module(&name, module).await;
    }

    async fn activate_module(&mut self, name: &str, module: Rc<dyn BrowserPluginModule>) {
        let (row, inject) = {
            let entry = self
                .entries
                .get(name)
                .expect("entry exists while activating");
            (
                entry.row.clone(),
                module_injected_services(&entry.row, module.as_ref()),
            )
        };
        let missing: Vec<_> = inject
            .iter()
            .filter(|service| !self.has_service(service))
            .cloned()
            .collect();
        if !missing.is_empty() {
            let state = self.set_fiber(
                name,
                Some(BrowserPluginFiber {
                    state: LoaderEntryState::Pending,
                    inject,
                    activation_error: None,
                }),
            );
            self.emit(name, state);
            return;
        }

        let ctx = PluginActivationContext::new(self.services.clone(), self.slots.clone());
        let result = module.activate(&ctx, row.config.clone()).await;
        let provided = ctx.take_provided();
        match result {
            Ok(activation) => {
                let entry = self
                    .entries
                    .get_mut(name)
                    .expect("entry exists while activating");
                entry.active = Some(ActivePlugin {
                    activation: Some(activation),
                    service_tokens: provided,
                    services: self.services.clone(),
                });
                entry.fiber = Some(BrowserPluginFiber {
                    state: LoaderEntryState::Active,
                    inject,
                    activation_error: None,
                });
                if !self.activation_order.iter().any(|active| active == name) {
                    self.activation_order.push(name.to_owned());
                }
                self.emit(name, LoaderEntryState::Active);
            }
            Err(error) => {
                for token in provided.into_iter().rev() {
                    self.services.borrow_mut().withdraw(&token);
                }
                let state = self.set_fiber(
                    name,
                    Some(BrowserPluginFiber {
                        state: LoaderEntryState::Failed,
                        inject,
                        activation_error: Some(error),
                    }),
                );
                self.emit(name, state);
            }
        }
    }

    /// Retry pending entries whose missing services have since been published.
    /// Returns the number of entries retried, whether they activated or failed.
    pub async fn retry_pending(&mut self) -> usize {
        let pending: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry
                    .fiber
                    .as_ref()
                    .is_some_and(|fiber| fiber.state == LoaderEntryState::Pending)
            })
            .filter_map(|(name, entry)| entry.module.clone().map(|module| (name.clone(), module)))
            .collect();
        let mut retried = 0;
        for (name, module) in pending {
            let missing = self
                .entries
                .get(&name)
                .map(|entry| module_injected_services(&entry.row, module.as_ref()))
                .unwrap_or_default()
                .into_iter()
                .any(|service| !self.has_service(&service));
            if !missing {
                retried += 1;
                self.activate_module(&name, module).await;
            }
        }
        retried
    }

    /// Names of entries whose module import/create path never produced a fiber.
    pub fn fiberless_entry_names(&self) -> Vec<String> {
        self.entries
            .values()
            .filter(|entry| entry.fiber.is_none())
            .map(|entry| entry.row.id.clone())
            .collect()
    }

    /// Recorded import/module-construction error for one entry.
    pub fn import_error(&self, name: &str) -> Option<String> {
        self.entries
            .get(name)
            .and_then(|entry| entry.import_error.clone())
    }

    /// Project entries into the exact boot audit contract.
    pub fn loader_projections(&self) -> Vec<LoaderEntryProjection> {
        self.entries
            .values()
            .map(|entry| LoaderEntryProjection {
                name: entry.row.id.clone(),
                fiber: entry.fiber.as_ref().map(|fiber| FiberProjection {
                    state: fiber.state,
                    inject: fiber.inject.clone(),
                    activation_error: fiber.activation_error.clone(),
                }),
            })
            .collect()
    }

    /// Audit the current entry states using the source web-boot diagnostics.
    pub fn activation_audit(&self) -> EntriesAudit {
        let entries = self.loader_projections();
        audit_entries(
            &entries,
            |name| {
                self.entries
                    .get(name)
                    .and_then(|entry| entry.import_error.clone())
            },
            |service| self.has_service(service),
        )
    }

    pub fn entries(&self) -> Vec<BrowserPluginEntry> {
        self.entries
            .values()
            .map(|entry| BrowserPluginEntry {
                name: entry.row.id.clone(),
                fiber: entry.fiber.clone(),
                import_error: entry.import_error.clone(),
            })
            .collect()
    }

    pub fn report(&self) -> BrowserCompositionReport {
        let entries = self.entries();
        BrowserCompositionReport {
            activated: entries
                .iter()
                .filter(|entry| {
                    entry
                        .fiber
                        .as_ref()
                        .is_some_and(|fiber| fiber.state == LoaderEntryState::Active)
                })
                .map(|entry| entry.name.clone())
                .collect(),
            pending: entries
                .iter()
                .filter(|entry| {
                    entry
                        .fiber
                        .as_ref()
                        .is_some_and(|fiber| fiber.state == LoaderEntryState::Pending)
                })
                .map(|entry| entry.name.clone())
                .collect(),
            failed: entries
                .iter()
                .filter(|entry| {
                    entry.fiber.is_none()
                        || entry
                            .fiber
                            .as_ref()
                            .is_some_and(|fiber| fiber.state == LoaderEntryState::Failed)
                })
                .map(|entry| entry.name.clone())
                .collect(),
            audit: self.activation_audit(),
        }
    }

    /// Dispose active plugins in reverse activation order and remove the entry
    /// ledger. Cleanup effects run before the services they published withdraw.
    pub fn dispose_all(&mut self) {
        let order = std::mem::take(&mut self.activation_order);
        for name in order.into_iter().rev() {
            if !self.entries.contains_key(&name) {
                continue;
            }
            if let Some(fiber) = self
                .entries
                .get_mut(&name)
                .and_then(|entry| entry.fiber.as_mut())
            {
                fiber.state = LoaderEntryState::Unloading;
            }
            self.emit(&name, LoaderEntryState::Unloading);
            if let Some(entry) = self.entries.get_mut(&name) {
                entry.active = None;
                if let Some(fiber) = entry.fiber.as_mut() {
                    fiber.state = LoaderEntryState::Disposed;
                }
            }
            self.emit(&name, LoaderEntryState::Disposed);
        }
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        futures::executor::block_on(future)
    }

    struct ServicePlugin {
        service_name: &'static str,
        inject: Vec<String>,
        events: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait(?Send)]
    impl BrowserPluginModule for ServicePlugin {
        fn injected_services(&self) -> Vec<String> {
            self.inject.clone()
        }

        async fn activate(
            &self,
            ctx: &PluginActivationContext,
            _config: Option<Value>,
        ) -> Result<BrowserPluginActivation, String> {
            ctx.provide_service(self.service_name, self.service_name.to_owned())?;
            let events = self.events.clone();
            let service_name = self.service_name;
            let mut activation = BrowserPluginActivation::new();
            activation.effect(move || {
                events
                    .lock()
                    .unwrap()
                    .push(format!("dispose:{service_name}"));
            });
            Ok(activation)
        }
    }

    #[test]
    fn manifest_orders_dependencies_and_rejects_cycles() {
        let manifest = StaticCompositionManifest::new(
            "test",
            vec![
                "client.web.shell".to_owned(),
                "client.web.navigation".to_owned(),
                "client.web.conversation".to_owned(),
                "client.web.status".to_owned(),
                "client.web.settings".to_owned(),
            ]
                StaticPluginRow::new("feature").injected(["base"]),
                StaticPluginRow::new("base"),
            ],
        )
        .unwrap();
        assert_eq!(
            static_manifest_activation_order(&manifest).unwrap(),
            vec!["base".to_owned(), "feature".to_owned()]
        );
        let cyclic = vec![
            StaticPluginRow::new("a").injected(["b"]),
            StaticPluginRow::new("b").injected(["a"]),
        ];
        let cyclic = StaticCompositionManifest::new("test", cyclic).unwrap();
        assert!(
            static_manifest_activation_order(&cyclic)
                .expect_err("cycle must fail")
                .contains("cyclic plugin inject edge")
        );
    }

    #[test]
    fn static_manifest_row_budget_fails_loudly() {
        let rows = (0..=MAX_STATIC_PLUGIN_ROWS)
            .map(|index| StaticPluginRow::new(format!("plugin-{index}")))
            .collect();
        let error = StaticCompositionManifest::new("test", rows).expect_err("over-budget manifest");
        assert!(error.contains("row budget"));
    }

    #[test]
    fn activation_provides_services_and_disposes_reverse_order() {
        block_on(async {
            let events = Arc::new(Mutex::new(Vec::new()));
            let mut registry = BrowserModuleRegistry::new();
            for name in ["base", "feature"] {
                let events_for_factory = events.clone();
                registry
                    .register(
                        name,
                        Rc::new(move || {
                            Ok(Rc::new(ServicePlugin {
                                service_name: if name == "base" {
                                    "base"
                                } else {
                                    "feature-service"
                                },
                                inject: if name == "feature" {
                                    vec!["base".to_owned()]
                                } else {
                                    Vec::new()
                                },
                                events: events_for_factory.clone(),
                            })
                                as Rc<dyn BrowserPluginModule>)
                        }),
                    )
                    .unwrap();
            }
            let manifest = StaticCompositionManifest::new(
                "test",
                vec![
                    StaticPluginRow::new("feature").injected(["base"]),
                    StaticPluginRow::new("base"),
                ],
            )
            .unwrap();
            let mut composition = BrowserPluginComposition::new();
            let report = composition
                .activate_static_manifest(&manifest, &registry)
                .await
                .unwrap();
            assert_eq!(report.activated, vec!["base", "feature"]);
            assert!(composition.has_service("base"));
            assert!(composition.has_service("feature-service"));
            composition.dispose_all();
            assert!(!composition.has_service("base"));
            assert!(!composition.has_service("feature-service"));
            assert_eq!(
                events.lock().unwrap().as_slice(),
                ["dispose:feature-service", "dispose:base"]
            );
        });
    }

    #[test]
    fn conversation_renderer_projects_event_windows_losslessly() {
        let mut user = dsh_client_ui_chat::browser::BrowserEvent::durable(
            "user/message",
            1.0,
            1_000.0,
            serde_json::json!({"id":"u","content":[{"type":"text","text":"hello"}],"source":{}}),
        );
        user.surface_op = Some(Value::String("append".into()));
        let input = BrowserRendererInput {
            slot: "shell.main".into(),
            contribution: "conversation".into(),
            session_id: Some("s".into()),
            data: serde_json::json!({"events":[user]}),
        };
        let html = render_conversation_main(&input).unwrap();
        assert!(html.contains("dsh-chat-surface-user"));
        assert!(html.contains("hello"));
        assert!(html.contains("data-session-id=\"s\""));
    }

    #[test]
    fn settings_overlay_is_a_composable_panel_with_exact_endpoint_metadata() {
        let input = BrowserRendererInput {
            slot: "shell.overlay".into(),
            contribution: "settings-modal".into(),
            session_id: Some("session".into()),
            data: serde_json::to_value(
                crate::webclient::settings::BrowserSettingsSnapshot::default(),
            )
            .unwrap(),
        };
        let html = render_settings_overlay(&input).unwrap();
        for endpoint in [
            "settings/describe",
            "session/modelCatalog",
            "session/selectModel",
            "credentials/describe",
            "agentPresets/list",
        ] {
            assert!(html.contains(endpoint), "missing {endpoint}");
        }
        assert!(html.contains("data-panel=\"settings-document\""));
        assert!(html.contains("data-panel=\"model-catalog\""));
        assert!(html.contains("data-panel=\"credentials-account\""));
        assert!(html.contains("data-panel=\"agent-presets\""));
    }

    #[test]
    fn sidebar_renderer_escapes_titles_and_preserves_rows() {
        let mut controller = NavigationController::new();
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![WorkspaceRecord {
                id: "w".into(),
                title: "<bad>".into(),
                path: None,
                session_ids: vec!["s".into()],
                created_at: 1,
                updated_at: 1,
            }],
            workspace_order: vec!["w".into()],
            sessions: vec![SessionRecord {
                id: "s".into(),
                title: "Session".into(),
                workspace_id: Some("w".into()),
                cwd: None,
                created_at: 1,
                updated_at: 1,
                activity_at: 1,
                archived: false,
                pinned: false,
                unread: false,
                running: false,
                continuation_of: None,
            }],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
    fn listener_and_cumulative_entry_budgets_fail_loudly() {
        let mut composition = BrowserPluginComposition::new();
        for _ in 0..MAX_ENTRY_STATE_LISTENERS {
            composition
                .subscribe_entry_states(Rc::new(|_, _| {}))
                .unwrap();
        }
        assert!(
            composition
                .subscribe_entry_states(Rc::new(|_, _| {}))
                .expect_err("listener budget must fail")
                .contains("listener budget")
        );

        let rows = (0..MAX_STATIC_PLUGIN_ROWS)
            .map(|index| StaticPluginRow::new(format!("plugin-{index}")))
            .collect();
        let manifest = StaticCompositionManifest::new("budget", rows).unwrap();
        let registry = BrowserModuleRegistry::new();
        block_on(async {
            composition
                .activate_static_manifest(&manifest, &registry)
                .await
                .unwrap();
            let one =
                StaticCompositionManifest::new("one-more", vec![StaticPluginRow::new("one-more")])
                    .unwrap();
            assert!(
                composition
                    .activate_static_manifest(&one, &registry)
                    .await
                    .expect_err("cumulative plugin budget must fail")
                    .contains("composed plugin budget")
            );
        });
    }

    #[test]
    fn missing_module_projects_import_failure_into_audit() {
        block_on(async {
            let manifest =
                StaticCompositionManifest::new("test", vec![StaticPluginRow::new("ghost")])
                    .unwrap();
            let registry = BrowserModuleRegistry::new();
            let mut composition = BrowserPluginComposition::new();
            let report = composition
                .activate_static_manifest(&manifest, &registry)
                .await
                .unwrap();
            assert_eq!(report.failed, vec!["ghost"]);
            let message = report.audit.message().expect("optional failure warning");
            assert!(message.contains(
                "ghost: import failed: browser composition: no static module registered"
            ));
        });
    }
}
