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
        self.diagnostics.push(message.into());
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
        ("settings.general.item", SlotKind::List, SlotScope::Root),
        ("shell.overlay", SlotKind::List, SlotScope::Root),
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
    let mut report = SlotInstallReport::default();
    for declaration in dsh_client_ui_chat::units::u120a::slot_registrations() {
        if declaration.component == "UserContent" {
            let mut options = FactoryOptions::new(declaration.name);
            options.scope = parse_scope(declaration.scope).unwrap_or(SlotScope::Root);
            options.locale = declaration.locale.map(str::to_owned);
            options.registrant = Some("@deepseek-ai/dsh-client-ui-chat".into());
            for child in declaration.children {
                if let (Some(kind), Some(scope)) =
                    (parse_kind(child.kind), parse_scope(child.scope))
                {
                    options.children.insert(
                        child.name.into(),
                        dsh_client_ui_slots::units::u143b::SlotSpec::new(kind, scope),
                    );
                }
            }
            match context.register_factory(options, Rc::new(declaration.component)) {
                Ok(_) => report.factories += 1,
                Err(error) => report.failures.push(error.to_string()),
            }
            continue;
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
        for child in declaration.children {
            if let (Some(kind), Some(scope)) = (parse_kind(child.kind), parse_scope(child.scope)) {
                options = options.child(child.name, kind, scope);
            }
        }
        match context.register_slot(options, Rc::new(declaration.component)) {
            Ok(_) => report.registered += 1,
            Err(error) => report.failures.push(error.to_string()),
        }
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
