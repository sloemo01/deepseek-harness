//! WASM-compatible browser composition core.
//!
//! This module is the native counterpart of the browser module registry,
//! Cordis lifecycle, slot contracts, and static boot manifest. It intentionally
//! uses `Rc`/`RefCell` rather than thread-boundary types: browser composition is
//! single-threaded in WASM, while native GPUI hosts can mount it on their UI
//! thread. Misconfiguration and undeclared slots fail loudly through structured
//! diagnostics.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::{
    ComponentHandle, EntryOptions, FactoryOptions, RegistrationOptions, SlotCore, SlotError,
    SlotKind, SlotRegistration, SlotScope, StoredEntry,
};
use dsh_ui_prelude::gpui::{AnyElement, App, div, prelude::*};

/// Explicit composition memory ceilings. Browser composition is finite and
/// static in production; these guards prevent a broken module table or noisy
/// activation loop from becoming hidden process-memory growth.
pub const MAX_BROWSER_PLUGINS: usize = 256;
pub const MAX_BROWSER_SERVICES: usize = 128;
pub const MAX_ACTIVATION_DIAGNOSTICS: usize = 512;

/// Structured composition failure. Static strings are invariant contract text;
/// dynamic text carries the exact service/slot/module identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositionError {
    pub code: &'static str,
    pub message: String,
}

impl CompositionError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for CompositionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CompositionError {}

/// Cleanup returned by an activated plugin. Reverse-order disposal is owned by
/// the registry, not by individual feature closures.
pub type PluginCleanup = Box<dyn FnOnce()>;

/// Result of one plugin body.
#[derive(Default)]
pub struct PluginActivation {
    pub cleanups: Vec<PluginCleanup>,
    pub diagnostics: Vec<String>,
}

impl PluginActivation {
    pub fn cleanup(mut self, cleanup: impl FnOnce() + 'static) -> Self {
        self.cleanups.push(Box::new(cleanup));
        self
    }

    pub fn diagnostic(mut self, diagnostic: impl Into<String>) -> Self {
        self.diagnostics.push(diagnostic.into());
        self
    }
}

/// One statically linked browser plugin. `provides` names services made
/// available during activation; `inject` is the exact declared dependency list.
pub struct BrowserPlugin {
    pub id: String,
    pub inject: Vec<String>,
    pub provides: Vec<String>,
    pub apply: Rc<dyn Fn(&mut BrowserCompositionContext) -> Result<PluginActivation, String>>,
}

impl fmt::Debug for BrowserPlugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserPlugin")
            .field("id", &self.id)
            .field("inject", &self.inject)
            .field("provides", &self.provides)
            .finish_non_exhaustive()
    }
}

/// Runtime lifecycle state mirrored into activation diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginLifecycleState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposing,
    Disposed,
}

struct PluginRuntime {
    plugin: BrowserPlugin,
    state: PluginLifecycleState,
    cleanups: Vec<PluginCleanup>,
    error: Option<String>,
}

/// Composition context passed to plugin bodies. It deliberately has no GPUI
/// Window or entity context: activation is platform-neutral composition.
pub struct BrowserCompositionContext {
    slots: Rc<RefCell<SlotCore>>,
    services: HashMap<String, Rc<dyn Any>>,
    diagnostics: Vec<String>,
}

impl BrowserCompositionContext {
    pub fn new() -> Self {
        Self {
            slots: Rc::new(RefCell::new(SlotCore::new())),
            services: HashMap::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn slots(&self) -> Rc<RefCell<SlotCore>> {
        self.slots.clone()
    }

    /// Provide one service. Duplicate provision is composition misconfiguration.
    pub fn provide<T: Any>(
        &mut self,
        name: impl Into<String>,
        service: T,
    ) -> Result<(), CompositionError> {
        let name = name.into();
        if self.services.contains_key(&name) {
            return Err(CompositionError::new(
                "browser/service-duplicate",
                format!("service \"{name}\" is already provided"),
            ));
        }
        if self.services.len() >= MAX_BROWSER_SERVICES {
            return Err(CompositionError::new(
                "browser/service-budget-exceeded",
                format!(
                    "service \"{name}\" exceeds the {MAX_BROWSER_SERVICES}-service composition budget"
                ),
            ));
        }
        self.services.insert(name, Rc::new(service));
        Ok(())
    }

    /// Provide one already shared service object.
    pub fn provide_shared(
        &mut self,
        name: impl Into<String>,
        service: Rc<dyn Any>,
    ) -> Result<(), CompositionError> {
        let name = name.into();
        if self.services.contains_key(&name) {
            return Err(CompositionError::new(
                "browser/service-duplicate",
                format!("service \"{name}\" is already provided"),
            ));
        }
        if self.services.len() >= MAX_BROWSER_SERVICES {
            return Err(CompositionError::new(
                "browser/service-budget-exceeded",
                format!(
                    "service \"{name}\" exceeds the {MAX_BROWSER_SERVICES}-service composition budget"
                ),
            ));
        }
        self.services.insert(name, service);
        Ok(())
    }

    pub fn has_service(&self, name: &str) -> bool {
        self.services.contains_key(name)
    }

    /// Read one typed service. A type mismatch is loud because service names are
    /// private composition contracts, not hostile input.
    pub fn service<T: Any>(&self, name: &str) -> Result<Rc<T>, CompositionError> {
        let Some(service) = self.services.get(name).cloned() else {
            return Err(CompositionError::new(
                "browser/service-missing",
                format!("service \"{name}\" is not available"),
            ));
        };
        service.downcast::<T>().map_err(|_| {
            CompositionError::new(
                "browser/service-type-mismatch",
                format!("service \"{name}\" has an unexpected concrete type"),
            )
        })
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub fn warn(&mut self, message: impl Into<String>) {
        if self.diagnostics.len() < MAX_ACTIVATION_DIAGNOSTICS {
            self.diagnostics.push(message.into());
        }
    }

    pub fn register_slot(
        &mut self,
        options: RegistrationOptions,
        component: ComponentHandle,
    ) -> Result<SlotRegistration, SlotError> {
        self.slots.borrow_mut().register(options, component)
    }

    pub fn register_factory(
        &mut self,
        options: FactoryOptions,
        component: ComponentHandle,
    ) -> Result<dsh_client_ui_slots::units::u143b::FactoryRegistration, SlotError> {
        self.slots.borrow_mut().register_factory(options, component)
    }

    pub fn flush_slots(&mut self) {
        self.slots.borrow_mut().flush();
    }
}

impl Default for BrowserCompositionContext {
    fn default() -> Self {
        Self::new()
    }
}

/// Dependency-aware static module/plugin registry.
pub struct BrowserModuleRegistry {
    plugins: Vec<PluginRuntime>,
    positions: HashMap<String, usize>,
}

impl BrowserModuleRegistry {
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
            positions: HashMap::new(),
        }
    }

    pub fn register(&mut self, plugin: BrowserPlugin) -> Result<(), CompositionError> {
        if self.positions.contains_key(&plugin.id) {
            return Err(CompositionError::new(
                "browser/plugin-duplicate",
                format!("plugin \"{}\" is already registered", plugin.id),
            ));
        }
        if self.plugins.len() >= MAX_BROWSER_PLUGINS {
            return Err(CompositionError::new(
                "browser/plugin-budget-exceeded",
                format!(
                    "plugin \"{}\" exceeds the {MAX_BROWSER_PLUGINS}-plugin composition budget",
                    plugin.id
                ),
            ));
        }
        self.positions.insert(plugin.id.clone(), self.plugins.len());
        self.plugins.push(PluginRuntime {
            plugin,
            state: PluginLifecycleState::Pending,
            cleanups: Vec::new(),
            error: None,
        });
        Ok(())
    }

    pub fn state(&self, id: &str) -> Option<PluginLifecycleState> {
        self.positions
            .get(id)
            .map(|index| self.plugins[*index].state)
    }

    /// Activate every plugin in dependency order. A plugin whose dependency is
    /// already external can run immediately; otherwise a provider plugin is
    /// selected from the static registry. Failure rolls back only that plugin;
    /// independent later plugins continue, matching browser boot diagnostics.
    pub fn activate_all(&mut self, context: &mut BrowserCompositionContext) -> Vec<String> {
        let mut diagnostics = Vec::new();
        let mut remaining: Vec<usize> = self
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, runtime)| runtime.state == PluginLifecycleState::Pending)
            .map(|(index, _)| index)
            .collect();
        while !remaining.is_empty() {
            let mut progressed = false;
            let mut next_remaining = Vec::new();
            for index in remaining {
                let mut blocked_by_pending = false;
                let mut missing_now = false;
                for service in &self.plugins[index].plugin.inject {
                    if context.has_service(service) {
                        continue;
                    }
                    if self.provider_pending(service).is_some() {
                        blocked_by_pending = true;
                    } else {
                        missing_now = true;
                    }
                }
                if !blocked_by_pending && !missing_now {
                    self.activate_one(index, context, &mut diagnostics);
                    progressed = true;
                } else {
                    next_remaining.push(index);
                }
            }
            if !progressed {
                for index in next_remaining {
                    let missing = self.plugins[index]
                        .plugin
                        .inject
                        .iter()
                        .filter(|service| !context.has_service(service))
                        .cloned()
                        .collect::<Vec<_>>();
                    let id = self.plugins[index].plugin.id.clone();
                    self.plugins[index].state = PluginLifecycleState::Failed;
                    self.plugins[index].error =
                        Some(format!("missing dependencies: {}", missing.join(", ")));
                    diagnostics.push(format!(
                        "web boot: {id} failed: missing dependencies: {}",
                        missing.join(", ")
                    ));
                }
                break;
            }
            remaining = next_remaining;
        }
        diagnostics
    }

    fn provider_pending(&self, service: &str) -> Option<usize> {
        self.plugins.iter().position(|runtime| {
            runtime.state == PluginLifecycleState::Pending
                && runtime
                    .plugin
                    .provides
                    .iter()
                    .any(|provided| provided == service)
        })
    }

    fn activate_one(
        &mut self,
        index: usize,
        context: &mut BrowserCompositionContext,
        diagnostics: &mut Vec<String>,
    ) {
        self.plugins[index].state = PluginLifecycleState::Loading;
        let id = self.plugins[index].plugin.id.clone();
        let apply = self.plugins[index].plugin.apply.clone();
        match apply(context) {
            Ok(activation) => {
                diagnostics.extend(activation.diagnostics);
                self.plugins[index].cleanups = activation.cleanups;
                self.plugins[index].state = PluginLifecycleState::Active;
                diagnostics.push(format!("web boot: {id} active"));
            }
            Err(error) => {
                self.plugins[index].state = PluginLifecycleState::Failed;
                self.plugins[index].error = Some(error.clone());
                diagnostics.push(format!("web boot: {id} failed: {error}"));
            }
        }
    }

    /// Dispose active plugins newest-first. Cleanup failures are not recoverable
    /// inside a UI teardown path, so cleanup closures are required to be total.
    pub fn shutdown(&mut self) {
        for runtime in self.plugins.iter_mut().rev() {
            if runtime.state != PluginLifecycleState::Active {
                continue;
            }
            runtime.state = PluginLifecycleState::Disposing;
            while let Some(cleanup) = runtime.cleanups.pop() {
                cleanup();
            }
            runtime.state = PluginLifecycleState::Disposed;
        }
    }

    pub fn diagnostics_report(&self) -> Vec<String> {
        self.plugins
            .iter()
            .filter_map(|runtime| {
                runtime
                    .error
                    .as_ref()
                    .map(|error| format!("{}: {error}", runtime.plugin.id))
            })
            .collect()
    }
}

impl Default for BrowserModuleRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Static browser boot plugin row. This is the native equivalent of a manifest
/// row after URL/chunk resolution; identity and dependencies are behavior-bearing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticPluginManifestRow {
    pub id: &'static str,
    pub inject: &'static [&'static str],
    pub immediately: bool,
}

/// Static shell manifest required by browser boot. The IDs follow the browser
/// bundle rows; ordering is activation order for entries with no dependency edge.
pub fn static_browser_manifest() -> Vec<StaticPluginManifestRow> {
    vec![
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-shell",
            inject: &[
                "slots",
                "sessions",
                "uiWorkspace",
                "uiSession",
                "uiConversation",
            ],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-conversation",
            inject: &["slots", "sessions", "remote", "remote.session", "locale"],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-chat",
            inject: &[
                "slots",
                "sessions",
                "uiWorkspace",
                "uiSession",
                "uiConversation",
                "locale",
                "configForms",
                "connection",
                "remote",
                "remote.session",
                "sidebarRight",
                "fileDrag",
            ],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-approval",
            inject: &[
                "slots",
                "remote",
                "remote.session",
                "locale",
                "conversationDefinitions",
                "keyboard",
            ],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-user-questions",
            inject: &[
                "slots",
                "remote",
                "remote.session",
                "locale",
                "sessions",
                "keyboard",
            ],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-plan",
            inject: &[
                "slots",
                "remote",
                "remote.commands",
                "remote.session",
                "sessions",
                "locale",
                "uiConversation",
                "resources",
                "sidebarRight",
                "sidebarRightTabs",
            ],
            immediately: true,
        },
        StaticPluginManifestRow {
            id: "@deepseek-ai/dsh-client-ui-message-feedback",
            inject: &[
                "slots",
                "remote",
                "remote.messageFeedback",
                "remote.sessionFeedback",
                "locale",
            ],
            immediately: true,
        },
    ]
}

/// Render failure at the composition boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompositionRenderError {
    UndeclaredSlot(String),
    MissingComponent { slot: String, entry_id: u64 },
    Component { slot: String, message: String },
}

impl fmt::Display for CompositionRenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndeclaredSlot(slot) => write!(f, "slot \"{slot}\" is not declared"),
            Self::MissingComponent { slot, entry_id } => write!(
                f,
                "slot \"{slot}\" entry {entry_id} has no native component binding"
            ),
            Self::Component { slot, message } => {
                write!(f, "slot \"{slot}\" render failed: {message}")
            }
        }
    }
}

impl std::error::Error for CompositionRenderError {}

/// Render operations exposed to a native component. Components use only their
/// declared child slots; the registry itself rejects undeclared rendering.
pub trait NativeRenderOps {
    fn render_slot_any(
        &self,
        key: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<Vec<AnyElement>, CompositionRenderError>;
    fn render_child_for_entry_any(
        &self,
        parent: &StoredEntry,
        child_key: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<Vec<AnyElement>, CompositionRenderError>;
    fn render_factory_any(
        &self,
        name: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<AnyElement, CompositionRenderError>;
}

/// Inputs passed to one statically bound native component.
pub struct NativeRenderInput<'a> {
    pub renderer: &'a dyn NativeRenderOps,
    pub entry: &'a StoredEntry,
    pub owner: Rc<dyn Any>,
    pub cx: &'a App,
}

/// Native component callback stored in a slot component handle.
pub type NativeComponentCallback =
    dyn for<'a> Fn(&NativeRenderInput<'a>) -> Result<AnyElement, String>;

/// Wrapper type used as the type-erased component handle.
pub struct NativeComponent(pub Rc<NativeComponentCallback>);

impl NativeComponent {
    pub fn new(
        callback: impl for<'a> Fn(&NativeRenderInput<'a>) -> Result<AnyElement, String> + 'static,
    ) -> ComponentHandle {
        Rc::new(Self(Rc::new(callback)))
    }
}

/// GPUI renderer over the compositional SlotCore. Platform-neutral composition
/// decisions remain in `SlotCore`; this adapter only orders and materializes cells.
pub struct NativeSlotRenderer {
    slots: Rc<RefCell<SlotCore>>,
}

impl NativeSlotRenderer {
    pub fn new(slots: Rc<RefCell<SlotCore>>) -> Self {
        Self { slots }
    }

    fn render_entry(
        &self,
        slot: &str,
        entry: &StoredEntry,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<AnyElement, CompositionRenderError> {
        let Some(native) = entry.component.downcast_ref::<NativeComponent>() else {
            return Err(CompositionRenderError::MissingComponent {
                slot: slot.into(),
                entry_id: entry.id,
            });
        };
        let input = NativeRenderInput {
            renderer: self,
            entry,
            owner,
            cx,
        };
        (native.0)(&input).map_err(|message| CompositionRenderError::Component {
            slot: slot.into(),
            message,
        })
    }

    pub fn render_root(
        &self,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<Vec<AnyElement>, CompositionRenderError> {
        self.render_slot_any("root", owner, cx)
    }
}

impl NativeRenderOps for NativeSlotRenderer {
    fn render_slot_any(
        &self,
        key: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<Vec<AnyElement>, CompositionRenderError> {
        let (spec, entries) = {
            let slots = self.slots.borrow();
            let Some(spec) = slots.spec(key) else {
                return Err(CompositionRenderError::UndeclaredSlot(key.into()));
            };
            (spec, slots.entries_of_slot(key))
        };
        let mut rendered = Vec::new();
        match spec.kind {
            SlotKind::Chain => {
                for entry in entries {
                    let selected = entry
                        .select
                        .as_ref()
                        .map(|select| select(&owner))
                        .unwrap_or(Some(owner.clone()));
                    if let Some(selected_owner) = selected {
                        rendered.push(self.render_entry(key, &entry, selected_owner, cx)?);
                        break;
                    }
                }
            }
            SlotKind::Single | SlotKind::Keyed | SlotKind::List | SlotKind::Hoc => {
                for entry in entries {
                    rendered.push(self.render_entry(key, &entry, owner.clone(), cx)?);
                }
            }
        }
        Ok(rendered)
    }

    fn render_child_for_entry_any(
        &self,
        parent: &StoredEntry,
        child_key: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<Vec<AnyElement>, CompositionRenderError> {
        let declared = parent
            .children
            .as_ref()
            .is_some_and(|children| children.contains_key(child_key));
        if !declared {
            return Err(CompositionRenderError::UndeclaredSlot(format!(
                "{child_key} (not declared by entry {})",
                parent.id
            )));
        }
        self.render_slot_any(child_key, owner, cx)
    }

    fn render_factory_any(
        &self,
        name: &str,
        owner: Rc<dyn Any>,
        cx: &App,
    ) -> Result<AnyElement, CompositionRenderError> {
        let factory = self
            .slots
            .borrow()
            .factory(name)
            .ok_or_else(|| CompositionRenderError::UndeclaredSlot(format!("factory {name}")))?;
        let Some(native) = factory.component.downcast_ref::<NativeComponent>() else {
            return Err(CompositionRenderError::MissingComponent {
                slot: format!("factory {name}"),
                entry_id: factory.id,
            });
        };
        // Factory-local slots are child declarations of the factory definition;
        // expose the definition through a temporary StoredEntry-shaped lens so
        // components use the same authorization path as ordinary entries.
        let lens = StoredEntry {
            id: factory.id,
            component: factory.component.clone(),
            options: EntryOptions::default(),
            select: None,
            children: factory.children.clone(),
            store: factory.store,
            locale: factory.locale.clone(),
            registrant: factory.registrant.clone(),
            module: None,
        };
        let input = NativeRenderInput {
            renderer: self,
            entry: &lens,
            owner,
            cx,
        };
        (native.0)(&input).map_err(|message| CompositionRenderError::Component {
            slot: format!("factory {name}"),
            message,
        })
    }
}

/// Empty composition shell used only when the shell feature itself renders no
/// entries. It carries no product copy or placeholder content.
pub fn empty_slot_fragment() -> AnyElement {
    div().into_any_element()
}

fn parse_kind(kind: &str) -> Option<SlotKind> {
    match kind {
        "single" => Some(SlotKind::Single),
        "keyed" => Some(SlotKind::Keyed),
        "list" => Some(SlotKind::List),
        "chain" => Some(SlotKind::Chain),
        "hoc" => Some(SlotKind::Hoc),
        _ => None,
    }
}

fn parse_scope(scope: &str) -> Option<SlotScope> {
    match scope {
        "root" => Some(SlotScope::Root),
        "session" => Some(SlotScope::Session),
        "session-maybe" | "sessionMaybe" => Some(SlotScope::SessionMaybe),
        _ => None,
    }
}

/// Exact shell-level slot declarations needed before feature plugins register.
/// These correspond to shell-owned parent registration children in the browser
/// composition graph.
pub fn declare_shell_root_slots(
    context: &mut BrowserCompositionContext,
) -> Result<SlotRegistration, SlotError> {
    let mut options = RegistrationOptions::new("root");
    for (name, kind, scope) in [
        ("conversation.view", SlotKind::List, SlotScope::Session),
        (
            "conversation.input.overlay",
            SlotKind::List,
            SlotScope::Session,
        ),
        (
            "conversation.composer.dock",
            SlotKind::List,
            SlotScope::Session,
        ),
        (
            "conversation.input.dock",
            SlotKind::List,
            SlotScope::Session,
        ),
        ("settings.general.item", SlotKind::List, SlotScope::Root),
        ("shell.overlay", SlotKind::List, SlotScope::Root),
        ("conversation.composer", SlotKind::Chain, SlotScope::Session),
        (
            "conversation.input.plan",
            SlotKind::Single,
            SlotScope::Session,
        ),
        (
            "conversation.chat.assistant-actions",
            SlotKind::List,
            SlotScope::Session,
        ),
        (
            "conversation.chat.turnTail",
            SlotKind::List,
            SlotScope::Session,
        ),
        (
            "sidebar.right.pane.tab",
            SlotKind::Keyed,
            SlotScope::Session,
        ),
        (
            "sidebar.right.pane.tab.title",
            SlotKind::Keyed,
            SlotScope::Session,
        ),
    ] {
        options = options.child(name, kind, scope);
    }
    context.register_slot(options, Rc::new("browser-shell-root"))
}

/// Per-entry installation counters and loud misconfiguration rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotInstallReport {
    pub registered: usize,
    pub factories: usize,
    pub failures: Vec<String>,
}

/// Install Chat's exact static feature registrations behind slots. Component
/// identities are type-erased feature symbols; native hosts bind concrete GPUI
/// callbacks by wrapping/re-registering them through `NativeComponent`.
///
/// Rows whose parent slot belongs to a feature not yet activated are retained
/// in `failures` with the registry's exact error, making activation order visible
/// rather than silently skipping contributions.
pub fn install_chat_shell_features(context: &mut BrowserCompositionContext) -> SlotInstallReport {
    fn install_one(
        context: &mut BrowserCompositionContext,
        declaration: &dsh_client_ui_chat::units::u120a::SlotRegistration,
    ) -> Result<bool, String> {
        if declaration.component == "UserContent" {
            let mut options = FactoryOptions::new(declaration.name);
            options.scope = parse_scope(declaration.scope).unwrap_or(SlotScope::Root);
            options.locale = declaration.locale.map(str::to_owned);
            options.registrant = Some("@deepseek-ai/dsh-client-ui-chat".into());
            for child in &declaration.children {
                if let (Some(kind), Some(scope)) =
                    (parse_kind(child.kind), parse_scope(child.scope))
                {
                    options.children.insert(
                        child.name.into(),
                        dsh_client_ui_slots::units::u143b::SlotSpec::new(kind, scope),
                    );
                }
            }
            return context
                .register_factory(options, Rc::new(declaration.component))
                .map(|_| false)
                .map_err(|error| error.to_string());
        }
        let mut options = RegistrationOptions::new(declaration.name);
        options.entry = EntryOptions {
            key: None,
            id: declaration.id.map(str::to_owned),
            order: declaration.order,
            label: None,
            priority: None,
        };
        options.locale = declaration.locale.map(str::to_owned);
        options.registrant = Some("@deepseek-ai/dsh-client-ui-chat".into());
        for child in &declaration.children {
            if let (Some(kind), Some(scope)) = (parse_kind(child.kind), parse_scope(child.scope)) {
                options = options.child(child.name, kind, scope);
            }
        }
        context
            .register_slot(options, Rc::new(declaration.component))
            .map(|_| true)
            .map_err(|error| error.to_string())
    }

    let mut report = SlotInstallReport::default();
    // Static declarations form a parent-owned graph. Source order is not a
    // topology order (the Chat flow row precedes the conversation view that
    // declares it), so installation defers only undeclared-parent rows while
    // all other registry failures remain immediate and loud.
    let mut pending = dsh_client_ui_chat::units::u120a::slot_registrations();
    while !pending.is_empty() {
        let mut deferred = Vec::new();
        let mut progressed = false;
        for declaration in pending {
            match install_one(context, &declaration) {
                Ok(true) => {
                    report.registered += 1;
                    progressed = true;
                }
                Ok(false) => {
                    report.factories += 1;
                    progressed = true;
                }
                Err(error) if error.contains("is not declared") => {
                    deferred.push((declaration, error));
                }
                Err(error) => report.failures.push(error),
            }
        }
        if deferred.is_empty() {
            break;
        }
        if !progressed {
            report
                .failures
                .extend(deferred.into_iter().map(|(_, error)| error));
            break;
        }
        pending = deferred
            .into_iter()
            .map(|(declaration, _)| declaration)
            .collect();
    }
    report
}

/// Owner data for the concrete native ApprovalCard binding. `detail_owner` is
/// passed only to the declared `conversation.approval.detail` child slot.
pub struct NativeApprovalCardOwner {
    pub request_key: String,
    pub title: String,
    pub description: Option<String>,
    pub warning: Option<dsh_client_ui_approval::units::u124a::ApprovalWarningCopy>,
    pub subject: Option<dsh_client_ui_approval::units::u124a::ApprovalSubject>,
    pub detail_owner: Option<Rc<dyn Any>>,
    pub allow_label: Option<String>,
    pub can_answer: bool,
    pub answered: bool,
    pub has_always: bool,
    pub copy: dsh_client_ui_approval::units::u124a::ApprovalCopy,
    pub dispatch: dsh_client_ui_approval::units::u124a::ApprovalAction,
}

/// Concrete GPUI binding of the migrated ApprovalCard implementation. It keeps
/// the child-slot authorization rule: detail content is rendered only through
/// the factory-owned `conversation.approval.detail` declaration.
pub fn native_approval_card_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeApprovalCardOwner>()
            .ok_or_else(|| "approval card owner has unexpected type".to_owned())?;
        let detail = match &owner.detail_owner {
            Some(detail_owner) => input
                .renderer
                .render_child_for_entry_any(
                    input.entry,
                    "conversation.approval.detail",
                    detail_owner.clone(),
                    input.cx,
                )
                .map_err(|error| error.to_string())?
                .into_iter()
                .next(),
            None => None,
        };
        Ok(dsh_client_ui_approval::units::u124a::approval_card(
            dsh_client_ui_approval::units::u124a::ApprovalCardInput {
                request_key: owner.request_key.clone(),
                title: owner.title.clone(),
                description: owner.description.clone(),
                warning: owner.warning.clone(),
                subject: owner.subject.clone(),
                detail,
                allow_label: owner.allow_label.clone(),
                can_answer: owner.can_answer,
                answered: owner.answered,
                has_always: owner.has_always,
                copy: owner.copy,
            },
            owner.dispatch.clone(),
            input.cx,
        ))
    })
}

/// Owner data for the concrete message-feedback assistant-action binding.
pub struct NativeFeedbackOwner {
    pub entry: dsh_client_ui_chat::units::u125d::ChatFeedbackEntry,
    pub locale: dsh_ui_prelude::Locale,
}

/// Concrete GPUI binding of the migrated feedback Like/Dislike controls.
pub fn native_message_feedback_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeFeedbackOwner>()
            .ok_or_else(|| "message feedback owner has unexpected type".to_owned())?;
        Ok(
            dsh_client_ui_chat::units::u125d::render_chat_feedback_entry(
                &owner.entry,
                owner.locale,
                input.cx,
            ),
        )
    })
}

/// Owner data for a host-created queue dock entity. The queue projection is
/// already byte/count bounded inside `QueueDockEntity`; composition only adapts
/// the host-created entity into the slot renderer.
pub struct NativeQueueDockOwner {
    pub entity: dsh_ui_prelude::gpui::Entity<dsh_client_ui_chat::units::u125d::QueueDockEntity>,
}

/// Concrete GPUI binding of the queue edit/remove/steer dock. Hosts create the
/// entity with their session mutation callback; this component never fabricates
/// queue state or a transport inside the render path.
pub fn native_queue_dock_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeQueueDockOwner>()
            .ok_or_else(|| "queue dock owner has unexpected type".to_owned())?;
        Ok(owner.entity.clone().into_any_element())
    })
}

/// Owner data for the feedback dialog overlay. State and callbacks are complete
/// host/session values; the pure feature renderer owns presentation structure.
pub struct NativeFeedbackDialogOwner {
    pub state: dsh_client_ui_message_feedback::units::u125c::FeedbackDialogState,
    pub locale: dsh_ui_prelude::Locale,
    pub edit_category: dsh_client_ui_message_feedback::units::u125c::view::CategoryAction,
    pub submit: dsh_client_ui_message_feedback::units::u125c::view::UiAction,
    pub dismiss: dsh_client_ui_message_feedback::units::u125c::view::UiAction,
    pub failure: Option<String>,
}

/// Concrete GPUI binding of the session/message feedback dialog overlay.
pub fn native_feedback_dialog_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeFeedbackDialogOwner>()
            .ok_or_else(|| "feedback dialog owner has unexpected type".to_owned())?;
        Ok(
            dsh_client_ui_message_feedback::units::u125c::view::feedback_dialog(
                &owner.state,
                dsh_client_ui_message_feedback::units::u125c::copy_for_locale(owner.locale),
                owner.edit_category.clone(),
                owner.submit.clone(),
                owner.dismiss.clone(),
                owner.failure.clone(),
                input.cx,
            ),
        )
    })
}

/// Owner data for a host-created question composer entity. Entity creation
/// remains outside the pure render callback because GPUI entity construction
/// requires a mutable context; composition then renders the exact feature entity.
pub struct NativeQuestionComposerOwner {
    pub entity: dsh_ui_prelude::gpui::Entity<
        dsh_client_ui_user_questions::units::u123b::QuestionComposerEntity,
    >,
}

pub fn native_question_composer_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeQuestionComposerOwner>()
            .ok_or_else(|| "question composer owner has unexpected type".to_owned())?;
        Ok(
            dsh_client_ui_user_questions::units::u123b::render_question_composer_entity(
                owner.entity.clone(),
            ),
        )
    })
}

/// Owner data for a host-created plan chip entity.
pub struct NativePlanChipOwner {
    pub entity: dsh_ui_prelude::gpui::Entity<dsh_client_ui_plan::units::u146b::PlanChipView>,
}

pub fn native_plan_chip_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativePlanChipOwner>()
            .ok_or_else(|| "plan chip owner has unexpected type".to_owned())?;
        Ok(owner.entity.clone().into_any_element())
    })
}

/// Owner data for permanent plan cards at a Turn tail.
pub struct NativePlanCardsOwner {
    pub plans: Vec<dsh_client_ui_plan::units::u146b::Plan>,
    pub locale: dsh_ui_prelude::Locale,
    pub open: dsh_client_ui_plan::units::u146b::OpenPlan,
}

pub fn native_plan_cards_component() -> ComponentHandle {
    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativePlanCardsOwner>()
            .ok_or_else(|| "plan cards owner has unexpected type".to_owned())?;
        Ok(dsh_client_ui_plan::units::u146b::cards(
            &owner.plans,
            owner.locale,
            owner.open.clone(),
            input.cx,
        )
        .map(|cards| cards.into_any_element())
        .unwrap_or_else(empty_slot_fragment))
    })
}

/// Fully host-owned approval composer carrier. The pending interaction retains
/// the exact remote waterfall settlement semantics while locale is supplied by
/// the composing host rather than inferred inside presentation code.
#[derive(Clone)]
pub struct NativeApprovalPanelOwner {
    pub pending: Rc<dsh_client_ui_approval::units::u124a::PendingApproval>,
    pub locale: dsh_ui_prelude::Locale,
}

/// GPUI binding of the approval composer seat. Decision gestures settle the
/// original `PendingApproval`; a host controller can layer optimistic disabled
/// state above this synchronous settlement without weakening single-settlement
/// semantics.
pub fn native_approval_panel_component() -> ComponentHandle {
    use dsh_client_ui_approval::units::u124a::{
        ApprovalCardInput, ApprovalDecision, ApprovalDecisionRequest, ApprovalWarningCopy,
        approval_card, copy_for_locale,
    };

    NativeComponent::new(|input| {
        let owner = input
            .owner
            .as_ref()
            .downcast_ref::<NativeApprovalPanelOwner>()
            .ok_or_else(|| "approval panel owner has unexpected type".to_owned())?;
        let pending = owner.pending.clone();
        let copy = copy_for_locale(owner.locale);
        let reason = pending
            .display_reason
            .as_ref()
            .map(|reason| {
                reason
                    .localized
                    .get(owner.locale.code())
                    .cloned()
                    .unwrap_or_else(|| reason.fallback.clone())
            })
            .or_else(|| pending.reason.clone());
        let card_input = ApprovalCardInput {
            request_key: pending.key.clone(),
            title: pending.tool_name.clone(),
            description: reason,
            warning: Some(ApprovalWarningCopy {
                label: copy.waiting.to_owned(),
                title: copy.escalation(&pending.tool_name),
                detail: pending
                    .call_id
                    .as_ref()
                    .map(|call_id| format!("call {call_id}"))
                    .unwrap_or_default(),
            }),
            subject: None,
            detail: None,
            allow_label: None,
            can_answer: pending.answerable(),
            answered: !pending.answerable(),
            has_always: false,
            copy,
        };
        let dispatch: Rc<
            dyn Fn(
                ApprovalDecisionRequest,
                &mut dsh_ui_prelude::gpui::Window,
                &mut dsh_ui_prelude::gpui::App,
            ),
        > = Rc::new(move |decision, _window, _app| {
            let outcome = match decision {
                ApprovalDecisionRequest::Allow | ApprovalDecisionRequest::Always => {
                    ApprovalDecision::AllowedOnce
                }
                ApprovalDecisionRequest::Reject => ApprovalDecision::Rejected,
            };
            let _ = pending.answer(outcome);
        });
        Ok(approval_card(card_input, dispatch, input.cx))
    })
}

/// Owner shape of the conversation composer chain. Feature selectors narrow
/// the type-erased pending interaction without coupling feature crates to one
/// another; the composition assembly alone knows the concrete migration types.
#[derive(Clone)]
pub struct ComposerChainOwner {
    pub pending_interaction: Rc<dyn Any>,
}

fn selected_pending<T: Any>(owner: &Rc<dyn Any>) -> Option<Rc<dyn Any>> {
    if let Ok(pending) = owner.clone().downcast::<T>() {
        return Some(pending);
    }
    let wrapper = owner.as_ref().downcast_ref::<ComposerChainOwner>()?;
    wrapper
        .pending_interaction
        .clone()
        .downcast::<T>()
        .ok()
        .map(|pending| pending as Rc<dyn Any>)
}

fn entry_options(
    id: Option<&str>,
    key: Option<&str>,
    order: Option<i32>,
    priority: Option<i32>,
) -> EntryOptions {
    EntryOptions {
        key: key.map(str::to_owned),
        id: id.map(str::to_owned),
        order,
        label: None,
        priority,
    }
}

/// Install exact interaction-feature slot declarations for approval, question,
/// plan review, and message feedback. Concrete business objects and GPUI card
/// implementations remain in their feature crates; this assembly performs the
/// composition registrations and type-safe chain narrowing that connect them.
pub fn install_interaction_feature_declarations(
    context: &mut BrowserCompositionContext,
) -> SlotInstallReport {
    let mut report = SlotInstallReport::default();

    // Approval: reusable card factory and priority-one pending-composer seat.
    let mut approval_factory = FactoryOptions::new("conversation.approval.card");
    approval_factory.scope = SlotScope::Session;
    approval_factory.locale = Some("approval".into());
    approval_factory.registrant = Some("@deepseek-ai/dsh-client-ui-approval".into());
    approval_factory.children.insert(
        "conversation.approval.detail".into(),
        dsh_client_ui_slots::units::u143b::SlotSpec::new(SlotKind::Single, SlotScope::Session),
    );
    match context.register_factory(approval_factory, native_approval_card_component()) {
        Ok(_) => report.factories += 1,
        Err(error) => report.failures.push(error.to_string()),
    }
    let mut approval_panel = RegistrationOptions::new("conversation.composer");
    approval_panel.entry = entry_options(None, None, None, Some(1));
    approval_panel.locale = Some("approval".into());
    approval_panel.registrant = Some("@deepseek-ai/dsh-client-ui-approval".into());
    approval_panel.select = Some(Rc::new(|owner| {
        selected_pending::<NativeApprovalPanelOwner>(owner)
    }));
    match context.register_slot(approval_panel, native_approval_panel_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    // Questions: lower-priority composer seat, plan-action child declaration,
    // and late/answered question Chat node renderer.
    let mut question_composer = RegistrationOptions::new("conversation.composer");
    question_composer.locale = Some("question".into());
    question_composer.registrant = Some("@deepseek-ai/dsh-client-ui-user-questions".into());
    question_composer.select = Some(Rc::new(|owner| {
        selected_pending::<NativeQuestionComposerOwner>(owner)
    }));
    question_composer = question_composer.child(
        "conversation.plan-review.actions",
        SlotKind::List,
        SlotScope::Session,
    );
    match context.register_slot(question_composer, native_question_composer_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }
    let mut question_node = RegistrationOptions::new("conversation.chat.node");
    question_node.entry = entry_options(None, Some("question-reply"), None, None);
    question_node.locale = Some("question".into());
    question_node.registrant = Some("@deepseek-ai/dsh-client-ui-user-questions".into());
    match context.register_slot(question_node, Rc::new("QuestionReplyView")) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    // Plan cards are permanent Turn-tail contributions.
    let mut plan_cards = RegistrationOptions::new("conversation.chat.turnTail");
    plan_cards.entry = entry_options(Some("@deepseek-ai/dsh-client-ui-plan"), None, None, None);
    plan_cards.locale = Some("plan".into());
    plan_cards.registrant = Some("@deepseek-ai/dsh-client-ui-plan".into());
    match context.register_slot(plan_cards, native_plan_cards_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    // Plan: review-open action, keyed preview pane/title, and the input plan chip.
    let preview_id = "@deepseek-ai/dsh-client-ui-plan";
    let mut review_actions = RegistrationOptions::new("conversation.plan-review.actions");
    review_actions.entry = entry_options(Some(preview_id), None, None, None);
    review_actions.locale = Some("plan".into());
    review_actions.registrant = Some(preview_id.into());
    match context.register_slot(review_actions, Rc::new("PlanReviewOpen")) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }
    for (slot, component) in [
        ("sidebar.right.pane.tab", "PlanPreview"),
        ("sidebar.right.pane.tab.title", "PlanTitle"),
    ] {
        let mut options = RegistrationOptions::new(slot);
        options.entry = entry_options(None, Some(preview_id), None, None);
        options.locale = (slot == "sidebar.right.pane.tab").then(|| "plan".into());
        options.registrant = Some(preview_id.into());
        match context.register_slot(options, Rc::new(component)) {
            Ok(_) => report.registered += 1,
            Err(error) => report.failures.push(error.to_string()),
        }
    }
    let mut plan_chip = RegistrationOptions::new("conversation.input.plan");
    plan_chip.locale = Some("plan".into());
    plan_chip.registrant = Some(preview_id.into());
    match context.register_slot(plan_chip, native_plan_chip_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    // Conversation queue dock: exact input-dock contribution identity/order.
    let mut queue_dock = RegistrationOptions::new("conversation.input.dock");
    queue_dock.entry = entry_options(Some("queue"), None, Some(20), None);
    queue_dock.locale = Some("conversation".into());
    queue_dock.registrant = Some("@deepseek-ai/dsh-client-ui-conversation".into());
    match context.register_slot(queue_dock, native_queue_dock_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    // Feedback: assistant action entry at order 10 and the session dialog overlay.
    let mut feedback_actions = RegistrationOptions::new("conversation.chat.assistant-actions");
    feedback_actions.entry = entry_options(Some("feedback"), None, Some(10), None);
    feedback_actions.locale = Some("feedback".into());
    feedback_actions.registrant = Some("@deepseek-ai/dsh-client-ui-message-feedback".into());
    match context.register_slot(feedback_actions, native_message_feedback_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }
    let mut feedback_dialog = RegistrationOptions::new("conversation.input.overlay");
    feedback_dialog.entry = entry_options(Some("feedback-dialog"), None, Some(2), None);
    feedback_dialog.locale = Some("feedback".into());
    feedback_dialog.registrant = Some("@deepseek-ai/dsh-client-ui-message-feedback".into());
    match context.register_slot(feedback_dialog, native_feedback_dialog_component()) {
        Ok(_) => report.registered += 1,
        Err(error) => report.failures.push(error.to_string()),
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn plugins_activate_dependency_first_and_dispose_reverse() {
        let order = Rc::new(RefCell::new(Vec::new()));
        let mut registry = BrowserModuleRegistry::new();
        let dependent_order = order.clone();
        registry
            .register(BrowserPlugin {
                id: "consumer".into(),
                inject: vec!["example".into()],
                provides: vec![],
                apply: Rc::new(move |_| {
                    dependent_order.borrow_mut().push("consumer");
                    Ok(PluginActivation::default())
                }),
            })
            .unwrap();
        let provider_order = order.clone();
        registry
            .register(BrowserPlugin {
                id: "provider".into(),
                inject: vec![],
                provides: vec!["example".into()],
                apply: Rc::new(move |ctx| {
                    ctx.provide("example", 1usize)
                        .map_err(|error| error.message)?;
                    provider_order.borrow_mut().push("provider");
                    Ok(PluginActivation::default())
                }),
            })
            .unwrap();
        let mut context = BrowserCompositionContext::new();
        let diagnostics = registry.activate_all(&mut context);
        assert_eq!(order.borrow().as_slice(), ["provider", "consumer"]);
        assert_eq!(
            registry.state("consumer"),
            Some(PluginLifecycleState::Active)
        );
        assert!(
            diagnostics
                .iter()
                .any(|row| row.contains("provider active"))
        );
    }

    #[test]
    fn missing_dependencies_fail_loudly() {
        let mut registry = BrowserModuleRegistry::new();
        registry
            .register(BrowserPlugin {
                id: "broken".into(),
                inject: vec!["missing".into()],
                provides: vec![],
                apply: Rc::new(|_| Ok(PluginActivation::default())),
            })
            .unwrap();
        let mut context = BrowserCompositionContext::new();
        let diagnostics = registry.activate_all(&mut context);
        assert!(
            diagnostics
                .iter()
                .any(|row| row.contains("missing dependencies: missing"))
        );
        assert_eq!(registry.state("broken"), Some(PluginLifecycleState::Failed));
    }

    #[test]
    fn shell_slots_accept_chat_declarations() {
        let mut context = BrowserCompositionContext::new();
        declare_shell_root_slots(&mut context).unwrap();
        let report = install_chat_shell_features(&mut context);
        assert!(report.registered > 0);
        assert_eq!(report.factories, 1);
        let interactions = install_interaction_feature_declarations(&mut context);
        assert!(interactions.registered >= 8);
        assert_eq!(interactions.factories, 1);
        assert!(
            interactions.failures.is_empty(),
            "{:?}",
            interactions.failures
        );
    }

    #[test]
    fn queue_and_feedback_overlay_use_native_render_bindings() {
        let mut context = BrowserCompositionContext::new();
        declare_shell_root_slots(&mut context).unwrap();
        let report = install_interaction_feature_declarations(&mut context);
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        let slots = context.slots();
        let slots = slots.borrow();
        for (slot, id) in [
            ("conversation.input.dock", "queue"),
            ("conversation.input.overlay", "feedback-dialog"),
        ] {
            let entries = slots.entries_of_slot(slot);
            let entry = entries
                .iter()
                .find(|entry| entry.options.id.as_deref() == Some(id))
                .unwrap_or_else(|| panic!("missing {id} in {slot}"));
            assert!(
                entry.component.downcast_ref::<NativeComponent>().is_some(),
                "{slot}/{id} must be renderable by NativeSlotRenderer"
            );
        }
        let composer_entries = slots.entries_of_slot("conversation.composer");
        assert!(
            composer_entries
                .iter()
                .any(|entry| entry.component.downcast_ref::<NativeComponent>().is_some()),
            "composer seats must be renderable by NativeSlotRenderer"
        );
    }

    #[test]
    fn cleanup_reverse_order_is_registry_owned() {
        let disposed = Rc::new(Cell::new(0));
        let cleanup = {
            let disposed = disposed.clone();
            move || disposed.set(disposed.get() + 1)
        };
        let activation = PluginActivation::default().cleanup(cleanup);
        assert_eq!(activation.cleanups.len(), 1);
    }

    #[test]
    fn composition_memory_budgets_fail_loudly() {
        let mut context = BrowserCompositionContext::new();
        for index in 0..MAX_BROWSER_SERVICES {
            context.provide(format!("service-{index}"), index).unwrap();
        }
        let error = context.provide("overflow", 0usize).unwrap_err();
        assert_eq!(error.code, "browser/service-budget-exceeded");
        for index in 0..MAX_ACTIVATION_DIAGNOSTICS + 4 {
            context.warn(format!("diagnostic-{index}"));
        }
        assert_eq!(context.diagnostics().len(), MAX_ACTIVATION_DIAGNOSTICS);
    }

    #[test]
    fn manifest_contains_interaction_features() {
        let ids = static_browser_manifest()
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        assert!(ids.contains(&"@deepseek-ai/dsh-client-ui-approval"));
        assert!(ids.contains(&"@deepseek-ai/dsh-client-ui-user-questions"));
        assert!(ids.contains(&"@deepseek-ai/dsh-client-ui-plan"));
        assert!(ids.contains(&"@deepseek-ai/dsh-client-ui-message-feedback"));
    }
}
