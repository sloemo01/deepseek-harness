//! Browser-compatible native module and slot composition.
//!
//! The TypeScript client resolves JavaScript modules through a Loader. The
//! native shell cannot evaluate those bundles (including in WASM, where the
//! browser realm is absent), so module identity, dependency declarations,
//! activation order, diagnostics, and slot ownership are represented here as a
//! small explicit composition plane. Feature crates contribute plain data and
//! callbacks; GPUI/render adapters consume the committed slot entries.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

/// A value published by one module and consumed by later modules or render adapters.
pub type BrowserValue = Arc<dyn Any + Send + Sync>;

/// Scope in which a slot accepts entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BrowserSlotScope {
    Root,
    Session,
    SessionMaybe,
    Workspace,
}

/// Consumption shape of one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserSlotKind {
    Single,
    Ordered,
    Chain,
}

/// Declared extension position. Ownership is the composition path rule from
/// the browser slot system: only the entry that declares a child may authorize
/// rendering through it, and no second entry may redeclare it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserSlotDeclaration {
    pub name: String,
    pub owner: String,
    pub kind: BrowserSlotKind,
    pub scope: BrowserSlotScope,
}

/// One committed contribution. `value` intentionally stays type-erased at the
/// composition boundary; feature crates and render adapters agree on concrete
/// types without making this registry depend on either side.
#[derive(Clone)]
pub struct BrowserSlotEntry {
    pub slot: String,
    pub id: String,
    pub registrant: String,
    pub order: i32,
    pub priority: i32,
    pub sequence: u64,
    pub value: BrowserValue,
}

/// Errors are load-time composition failures and must be visible in activation
/// diagnostics rather than silently dropping a contribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompositionError {
    UndeclaredSlot(String),
    DuplicateSlotDeclaration(String),
    DuplicateEntry(String),
    UnknownModule(String),
    MissingRequiredService { module: String, service: String },
    Activation { module: String, message: String },
    DisposedModule(String),
    BudgetExceeded(&'static str),
}

impl fmt::Display for CompositionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndeclaredSlot(slot) => write!(f, "slot '{slot}' is not declared"),
            Self::DuplicateSlotDeclaration(slot) => {
                write!(f, "slot '{slot}' is already declared")
            }
            Self::DuplicateEntry(id) => write!(f, "slot entry '{id}' is already registered"),
            Self::UnknownModule(module) => write!(f, "browser module '{module}' is unknown"),
            Self::MissingRequiredService { module, service } => write!(
                f,
                "browser module '{module}' is waiting for service '{service}'"
            ),
            Self::Activation { module, message } => {
                write!(f, "browser module '{module}' failed to activate: {message}")
            }
            Self::DisposedModule(module) => {
                write!(f, "browser module '{module}' is disposed")
            }
            Self::BudgetExceeded(resource) => {
                write!(
                    f,
                    "browser composition memory budget exceeded for {resource}"
                )
            }
        }
    }
}

impl std::error::Error for CompositionError {}

/// Slot and service registry owned by one browser-client composition.
#[derive(Default)]
pub struct BrowserSlotRegistry {
    declarations: BTreeMap<String, BrowserSlotDeclaration>,
    entries: BTreeMap<String, Vec<BrowserSlotEntry>>,
    services: HashMap<String, BrowserValue>,
    service_owners: HashMap<String, String>,
    sequence: u64,
}

impl BrowserSlotRegistry {
    pub fn declare(
        &mut self,
        owner: &str,
        name: impl Into<String>,
        kind: BrowserSlotKind,
        scope: BrowserSlotScope,
    ) -> Result<(), CompositionError> {
        let name = name.into();
        if self.declarations.contains_key(&name) {
            return Err(CompositionError::DuplicateSlotDeclaration(name));
        }
        self.declarations.insert(
            name.clone(),
            BrowserSlotDeclaration {
                name,
                owner: owner.to_owned(),
                kind,
                scope,
            },
        );
        Ok(())
    }

    pub fn declaration(&self, name: &str) -> Option<&BrowserSlotDeclaration> {
        self.declarations.get(name)
    }

    pub fn provide(&mut self, owner: &str, service: impl Into<String>, value: BrowserValue) {
        let service = service.into();
        self.service_owners
            .insert(service.clone(), owner.to_owned());
        self.services.insert(service, value);
    }

    pub fn service(&self, name: &str) -> Option<&BrowserValue> {
        self.services.get(name)
    }

    pub fn service_owner(&self, name: &str) -> Option<&str> {
        self.service_owners.get(name).map(String::as_str)
    }

    pub fn service_names(&self) -> BTreeSet<&str> {
        self.services.keys().map(String::as_str).collect()
    }

    /// Commit one entry after validating the target declaration. Ordering is
    /// deterministic: explicit order, then registration sequence.
    pub fn register(
        &mut self,
        registrant: &str,
        slot: &str,
        id: impl Into<String>,
        order: i32,
        priority: i32,
        value: BrowserValue,
    ) -> Result<(), CompositionError> {
        if !self.declarations.contains_key(slot) {
            return Err(CompositionError::UndeclaredSlot(slot.to_owned()));
        }
        let id = id.into();
        let entries = self.entries.entry(slot.to_owned()).or_default();
        if entries.iter().any(|entry| entry.id == id) {
            return Err(CompositionError::DuplicateEntry(id));
        }
        if entries.len() >= 256 {
            return Err(CompositionError::BudgetExceeded("slot entries"));
        }
        self.sequence += 1;
        entries.push(BrowserSlotEntry {
            slot: slot.to_owned(),
            id,
            registrant: registrant.to_owned(),
            order,
            priority,
            sequence: self.sequence,
            value,
        });
        entries.sort_by_key(|entry| (entry.order, entry.sequence));
        Ok(())
    }

    /// Remove every entry and service owned by one module. Declarations remain
    /// tombstoned for the composition lifetime, mirroring browser slot global
    /// ownership and preventing a replacement module from stealing a path.
    pub fn withdraw(&mut self, registrant: &str) {
        for entries in self.entries.values_mut() {
            entries.retain(|entry| entry.registrant != registrant);
        }
        let owned: Vec<_> = self
            .service_owners
            .iter()
            .filter(|(_, owner)| owner.as_str() == registrant)
            .map(|(name, _)| name.clone())
            .collect();
        for name in owned {
            self.service_owners.remove(&name);
            self.services.remove(&name);
        }
    }

    /// Ordered entries committed to one declared slot.
    pub fn entries(&self, slot: &str) -> Result<&[BrowserSlotEntry], CompositionError> {
        if !self.declarations.contains_key(slot) {
            return Err(CompositionError::UndeclaredSlot(slot.to_owned()));
        }
        Ok(self.entries.get(slot).map_or(&[], Vec::as_slice))
    }

    /// Select the shadowing winner of a single slot, if one is committed.
    pub fn single(&self, slot: &str) -> Result<Option<&BrowserSlotEntry>, CompositionError> {
        let declaration = self
            .declarations
            .get(slot)
            .ok_or_else(|| CompositionError::UndeclaredSlot(slot.to_owned()))?;
        if declaration.kind != BrowserSlotKind::Single {
            return Err(CompositionError::UndeclaredSlot(format!(
                "{slot} (not a single slot)"
            )));
        }
        Ok(self.entries(slot)?.last())
    }
}

/// A native browser feature module. Implementations are wasm-compatible: they
/// receive no DOM, window object, JavaScript evaluator, or host-only executor;
/// all behavior crosses as data, callbacks, and explicit services.
pub trait BrowserModule {
    fn id(&self) -> &str;
    /// Service names that must exist before activation.
    fn inject(&self) -> &[String];
    /// Service names this module publishes during activation.
    fn provides(&self) -> &[String];
    /// Activate synchronously against the composition plane. Asynchronous work
    /// belongs behind service callbacks owned by the implementation.
    fn activate(&mut self, registry: &mut BrowserSlotRegistry) -> Result<(), String>;
    /// Withdraw live contributions. The default is exact registry owner-based
    /// disposal and is correct for ordinary feature modules.
    fn deactivate(&mut self, registry: &mut BrowserSlotRegistry) {
        registry.withdraw(self.id());
    }
}

/// Factory registered in a static or Host-projected manifest.
pub type BrowserModuleFactory =
    Arc<dyn Fn() -> Result<Box<dyn BrowserModule>, String> + Send + Sync>;

/// Static manifest row. `immediately` preserves the browser boot transport
/// hint even though native construction is synchronous.
#[derive(Clone)]
pub struct BrowserManifestRow {
    pub id: String,
    pub inject: Vec<String>,
    pub immediately: bool,
    pub required: bool,
    pub factory: BrowserModuleFactory,
}

/// Activation state projected for boot and diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserEntryState {
    Loading,
    Active,
    Pending,
    Failed,
    Disposed,
}

impl BrowserEntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Active => "active",
            Self::Pending => "pending",
            Self::Failed => "failed",
            Self::Disposed => "disposed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserActivationDiagnostic {
    pub id: String,
    pub state: BrowserEntryState,
    pub required: bool,
    pub reason: Option<String>,
}

impl BrowserActivationDiagnostic {
    pub fn report_line(&self) -> String {
        let required = if self.required { " (required)" } else { "" };
        match &self.reason {
            Some(reason) => format!("{}{required}: {reason}", self.id),
            None => format!("{}{required}: {}", self.id, self.state.as_str()),
        }
    }
}

/// Result of one composition pass. Optional failures are diagnostics; required
/// failures additionally set `fatal`.
pub struct BrowserActivationReport {
    pub registry: BrowserSlotRegistry,
    pub diagnostics: Vec<BrowserActivationDiagnostic>,
    pub fatal: Option<String>,
}

impl BrowserActivationReport {
    pub fn active(&self) -> bool {
        self.fatal.is_none()
    }

    pub fn warning(&self) -> Option<String> {
        let failures: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|row| row.state != BrowserEntryState::Active)
            .collect();
        if failures.is_empty() || self.fatal.is_some() {
            return None;
        }
        let noun = if failures.len() == 1 {
            "entry"
        } else {
            "entries"
        };
        Some(format!(
            "web boot: warning: {} {noun} did not activate\n{}",
            failures.len(),
            failures
                .iter()
                .map(|row| row.report_line())
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

fn entry_noun(count: usize) -> &'static str {
    if count == 1 { "entry" } else { "entries" }
}

/// Activate the static rows in dependency order. A row whose injected services
/// are absent stays pending after the fixed-point pass; activation failures are
/// isolated so siblings remain usable. This is the Loader lifecycle contract,
/// independent of whether the host runs native or WASM bytecode.
pub fn activate_browser_modules(rows: &[BrowserManifestRow]) -> BrowserActivationReport {
    let mut registry = BrowserSlotRegistry::default();
    let mut modules: Vec<Box<dyn BrowserModule>> = Vec::new();
    let mut diagnostics = Vec::new();
    for row in rows {
        match (row.factory)() {
            Ok(module) => modules.push(module),
            Err(error) => diagnostics.push(BrowserActivationDiagnostic {
                id: row.id.clone(),
                state: BrowserEntryState::Failed,
                required: row.required,
                reason: Some(format!("import failed: {error}")),
            }),
        }
    }
    let mut pending: Vec<_> = modules.into_iter().map(Some).collect();
    loop {
        let mut progressed = false;
        for index in 0..pending.len() {
            let Some(module) = pending[index].as_mut() else {
                continue;
            };
            let missing: Vec<_> = module
                .inject()
                .iter()
                .filter(|service| registry.service(service).is_none())
                .cloned()
                .collect();
            if !missing.is_empty() {
                continue;
            }
            let id = module.id().to_owned();
            let required = rows
                .iter()
                .find(|row| row.id == id)
                .is_some_and(|row| row.required);
            match module.activate(&mut registry) {
                Ok(()) => {
                    diagnostics.push(BrowserActivationDiagnostic {
                        id,
                        state: BrowserEntryState::Active,
                        required,
                        reason: None,
                    });
                }
                Err(message) => {
                    diagnostics.push(BrowserActivationDiagnostic {
                        id: id.clone(),
                        state: BrowserEntryState::Failed,
                        required,
                        reason: Some(format!("failed: {message}")),
                    });
                    registry.withdraw(&id);
                }
            }
            pending[index] = None;
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    for module in pending.into_iter().flatten() {
        let id = module.id().to_owned();
        let required = rows
            .iter()
            .find(|row| row.id == id)
            .is_some_and(|row| row.required);
        let missing: Vec<_> = module
            .inject()
            .iter()
            .filter(|service| registry.service(service).is_none())
            .cloned()
            .collect();
        let noun = if missing.len() == 1 {
            "service"
        } else {
            "services"
        };
        diagnostics.push(BrowserActivationDiagnostic {
            id,
            state: BrowserEntryState::Pending,
            required,
            reason: Some(format!(
                "pending (waiting for {noun}: {})",
                if missing.is_empty() {
                    "unknown".to_owned()
                } else {
                    missing.join(", ")
                }
            )),
        });
    }
    diagnostics.sort_by_key(|row| {
        rows.iter()
            .position(|candidate| candidate.id == row.id)
            .unwrap_or(usize::MAX)
    });
    let failures: Vec<_> = diagnostics
        .iter()
        .filter(|row| row.state != BrowserEntryState::Active)
        .collect();
    let required_count = failures.iter().filter(|row| row.required).count();
    let fatal = (required_count > 0).then(|| {
        format!(
            "web boot: {required_count} required {} did not activate\n{}",
            entry_noun(required_count),
            failures
                .iter()
                .map(|row| row.report_line())
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    BrowserActivationReport {
        registry,
        diagnostics,
        fatal,
    }
}

/// Settings contribution data shared by the native shell and any browser/WASM
/// renderer adapter. The panel implementation remains behind this value; the
/// composition layer owns ordering and activation, not pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSectionContribution {
    pub id: String,
    pub order: i32,
    pub panel_slot: String,
}

/// Static settings-composition slot names. They mirror the browser composition
/// path instead of exposing implementation structs across feature crates.
pub const SETTINGS_SECTIONS_SLOT: &str = "settings.sections";
pub const SETTINGS_ACCOUNT_PANEL_SLOT: &str = "settings.section.account";
pub const SETTINGS_GENERAL_PANEL_SLOT: &str = "settings.section.general";
pub const SETTINGS_MODELS_PANEL_SLOT: &str = "settings.section.models";
pub const SETTINGS_MODELS_PROVIDER_CARD_SLOT: &str = "settings.models.provider-card";
pub const SETTINGS_MODELS_FOOTER_SLOT: &str = "settings.models.footer";
pub const SETTINGS_AGENT_PRESETS_PANEL_SLOT: &str = "settings.section.agent-presets";
pub const SETTINGS_PLUGINS_PANEL_SLOT: &str = "settings.section.plugins";
pub const SETTINGS_LAUNCHER_SLOT: &str = "settings.launcher";

/// Static shell feature ids in boot order.
pub const SETTINGS_SHELL_MODULE: &str = "@deepseek-ai/dsh-client-ui-settings";
pub const GENERAL_SETTINGS_MODULE: &str = "@deepseek-ai/dsh-client-ui-settings-general";
pub const ACCOUNT_SETTINGS_MODULE: &str = "@deepseek-ai/dsh-client-ui-settings-account";
pub const MODELS_SETTINGS_MODULE: &str = "@deepseek-ai/dsh-client-ui-settings-models";
pub const AGENT_PRESET_MODULE: &str = "@deepseek-ai/dsh-client-ui-agent-preset";
pub const PLUGIN_SETTINGS_MODULE: &str = "@deepseek-ai/dsh-client-ui-plugin-manager";

/// The static browser settings manifest. Rows carry only composition metadata;
/// concrete feature factories are supplied by the native product assembly,
/// exactly as browser package factories arrive from the module graph.
pub fn browser_settings_manifest_rows() -> Vec<(&'static str, i32, &'static str, bool)> {
    vec![
        ("account", -10, SETTINGS_ACCOUNT_PANEL_SLOT, true),
        ("general", 0, SETTINGS_GENERAL_PANEL_SLOT, true),
        ("models", 10, SETTINGS_MODELS_PANEL_SLOT, true),
        ("plugins", 15, SETTINGS_PLUGINS_PANEL_SLOT, false),
        (
            "agent-presets",
            20,
            SETTINGS_AGENT_PRESETS_PANEL_SLOT,
            false,
        ),
    ]
}

/// Declare the settings shell's owned holes. This function is the shell-side
/// migration of features behind slots: feature modules no longer know the
/// modal's concrete layout, and the modal no longer hard-codes module ordering.
pub fn declare_settings_slots(registry: &mut BrowserSlotRegistry) -> Result<(), CompositionError> {
    registry.declare(
        SETTINGS_SHELL_MODULE,
        SETTINGS_SECTIONS_SLOT,
        BrowserSlotKind::Ordered,
        BrowserSlotScope::Root,
    )?;
    for (_, _, panel, _) in browser_settings_manifest_rows() {
        registry.declare(
            SETTINGS_SHELL_MODULE,
            panel,
            BrowserSlotKind::Single,
            BrowserSlotScope::Root,
        )?;
    }
    registry.declare(
        MODELS_SETTINGS_MODULE,
        SETTINGS_MODELS_PROVIDER_CARD_SLOT,
        BrowserSlotKind::Ordered,
        BrowserSlotScope::Root,
    )?;
    registry.declare(
        MODELS_SETTINGS_MODULE,
        SETTINGS_MODELS_FOOTER_SLOT,
        BrowserSlotKind::Ordered,
        BrowserSlotScope::Root,
    )?;
    registry.declare(
        ACCOUNT_SETTINGS_MODULE,
        SETTINGS_LAUNCHER_SLOT,
        BrowserSlotKind::Single,
        BrowserSlotScope::Root,
    )?;
    Ok(())
}

/// Root settings shell module. It owns declaration of the section/panel holes;
/// feature entries then occupy those holes without knowing modal layout.
pub struct SettingsShellModule;

static NO_SERVICES: [String; 0] = [];

impl BrowserModule for SettingsShellModule {
    fn id(&self) -> &str {
        SETTINGS_SHELL_MODULE
    }
    fn inject(&self) -> &[String] {
        &NO_SERVICES
    }
    fn provides(&self) -> &[String] {
        &NO_SERVICES
    }
    fn activate(&mut self, registry: &mut BrowserSlotRegistry) -> Result<(), String> {
        declare_settings_slots(registry).map_err(|error| error.to_string())
    }
}

/// A module that publishes one settings-section contribution.
pub struct SettingsSectionModule {
    id: String,
    section: SettingsSectionContribution,
    provides: Vec<String>,
}

impl SettingsSectionModule {
    pub fn new(
        id: impl Into<String>,
        section_id: impl Into<String>,
        order: i32,
        panel_slot: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            section: SettingsSectionContribution {
                id: section_id.into(),
                order,
                panel_slot: panel_slot.into(),
            },
            provides: Vec::new(),
        }
    }

    pub fn provides(mut self, services: Vec<String>) -> Self {
        self.provides = services;
        self
    }

    pub fn section(&self) -> &SettingsSectionContribution {
        &self.section
    }
}

static NO_INJECT: [String; 0] = [];

impl BrowserModule for SettingsSectionModule {
    fn id(&self) -> &str {
        &self.id
    }
    fn inject(&self) -> &[String] {
        &NO_INJECT
    }
    fn provides(&self) -> &[String] {
        &self.provides
    }
    fn activate(&mut self, registry: &mut BrowserSlotRegistry) -> Result<(), String> {
        let section = self.section.clone();
        registry
            .register(
                &self.id,
                SETTINGS_SECTIONS_SLOT,
                format!("settings-section:{}", section.id),
                section.order,
                0,
                Arc::new(section),
            )
            .map_err(|error| error.to_string())?;
        for service in self.provides.clone() {
            registry.provide(&self.id, service, Arc::new(()));
        }
        Ok(())
    }
}

/// Activate the static settings feature manifest. Native renderers consume
/// the resulting slot entries rather than hard-coding feature order or module
/// activation state.
pub fn activate_static_settings_manifest() -> BrowserActivationReport {
    let mut rows = vec![BrowserManifestRow {
        id: SETTINGS_SHELL_MODULE.into(),
        inject: Vec::new(),
        immediately: true,
        required: true,
        factory: Arc::new(|| Ok(Box::new(SettingsShellModule))),
    }];
    for (section, order, panel_slot, required) in browser_settings_manifest_rows() {
        let module = match section {
            "account" => ACCOUNT_SETTINGS_MODULE,
            "general" => GENERAL_SETTINGS_MODULE,
            "models" => MODELS_SETTINGS_MODULE,
            "agent-presets" => AGENT_PRESET_MODULE,
            "plugins" => PLUGIN_SETTINGS_MODULE,
            _ => continue,
        };
        rows.push(BrowserManifestRow {
            id: module.into(),
            inject: Vec::new(),
            immediately: true,
            required,
            factory: Arc::new(move || {
                Ok(Box::new(SettingsSectionModule::new(
                    module, section, order, panel_slot,
                )))
            }),
        });
    }
    activate_browser_modules(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        id: &str,
        factory: impl Fn() -> Result<Box<dyn BrowserModule>, String> + Send + Sync + 'static,
    ) -> BrowserManifestRow {
        BrowserManifestRow {
            id: id.into(),
            inject: Vec::new(),
            immediately: false,
            required: false,
            factory: Arc::new(factory),
        }
    }

    struct Failing;
    static NO_SERVICES: [String; 0] = [];
    impl BrowserModule for Failing {
        fn id(&self) -> &str {
            "bad"
        }
        fn inject(&self) -> &[String] {
            &NO_SERVICES
        }
        fn provides(&self) -> &[String] {
            &NO_SERVICES
        }
        fn activate(&mut self, _: &mut BrowserSlotRegistry) -> Result<(), String> {
            Err("boom".into())
        }
    }

    struct NeedsService(Vec<String>);
    impl BrowserModule for NeedsService {
        fn id(&self) -> &str {
            "consumer"
        }
        fn inject(&self) -> &[String] {
            &self.0
        }
        fn provides(&self) -> &[String] {
            &NO_SERVICES
        }
        fn activate(&mut self, _: &mut BrowserSlotRegistry) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn slot_registry_rejects_undeclared_duplicate_and_orders_entries() {
        let mut registry = BrowserSlotRegistry::default();
        assert!(matches!(
            registry.register("a", "missing", "x", 0, 0, Arc::new(())),
            Err(CompositionError::UndeclaredSlot(_))
        ));
        registry
            .declare(
                "shell",
                "panel",
                BrowserSlotKind::Ordered,
                BrowserSlotScope::Root,
            )
            .unwrap();
        registry
            .register("b", "panel", "later", 10, 0, Arc::new(()))
            .unwrap();
        registry
            .register("a", "panel", "first", -1, 0, Arc::new(()))
            .unwrap();
        assert!(matches!(
            registry.register("a", "panel", "first", 0, 0, Arc::new(())),
            Err(CompositionError::DuplicateEntry(_))
        ));
        let ids: Vec<_> = registry
            .entries("panel")
            .unwrap()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, ["first", "later"]);
    }

    #[test]
    fn static_settings_manifest_uses_oracle_section_order() {
        let rows = browser_settings_manifest_rows();
        let projection: Vec<_> = rows.iter().map(|(id, order, _, _)| (*id, *order)).collect();
        assert_eq!(
            projection,
            [
                ("account", -10),
                ("general", 0),
                ("models", 10),
                ("plugins", 15),
                ("agent-presets", 20),
            ]
        );
    }

    #[test]
    fn static_settings_declaration_exposes_the_feature_panel_slots() {
        let mut registry = BrowserSlotRegistry::default();
        declare_settings_slots(&mut registry).unwrap();
        assert_eq!(
            registry.declaration(SETTINGS_SECTIONS_SLOT).unwrap().kind,
            BrowserSlotKind::Ordered
        );
        for (_, _, panel, _) in browser_settings_manifest_rows() {
            assert!(registry.declaration(panel).is_some());
        }
        assert!(
            registry
                .declaration(SETTINGS_MODELS_PROVIDER_CARD_SLOT)
                .is_some()
        );
    }

    #[test]
    fn activation_isolates_optional_failure_and_reports_pending_dependencies() {
        declare_settings_slots(&mut BrowserSlotRegistry::default()).unwrap();
        let rows = vec![
            row(SETTINGS_SHELL_MODULE, || Ok(Box::new(SettingsShellModule))),
            row("bad", || Ok(Box::new(Failing))),
            row("consumer", || {
                Ok(Box::new(NeedsService(vec!["settings".into()])))
            }),
            row(MODELS_SETTINGS_MODULE, || {
                Ok(Box::new(SettingsSectionModule::new(
                    MODELS_SETTINGS_MODULE,
                    "models",
                    10,
                    SETTINGS_MODELS_PANEL_SLOT,
                )))
            }),
        ];
        let report = activate_browser_modules(&rows);
        assert!(report.active());
        assert!(report.warning().is_some());
        let states: Vec<_> = report
            .diagnostics
            .iter()
            .map(|row| (row.id.as_str(), row.state))
            .collect();
        assert_eq!(
            states,
            [
                (SETTINGS_SHELL_MODULE, BrowserEntryState::Active),
                ("bad", BrowserEntryState::Failed),
                ("consumer", BrowserEntryState::Pending),
                (MODELS_SETTINGS_MODULE, BrowserEntryState::Active),
            ]
        );
        let entries = report.registry.entries(SETTINGS_SECTIONS_SLOT).unwrap();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn required_failure_is_fatal_and_preserves_exact_report_shape() {
        let mut rows = vec![row("bad", || Ok(Box::new(Failing)))];
        rows[0].required = true;
        let report = activate_browser_modules(&rows);
        assert_eq!(
            report.fatal.as_deref(),
            Some("web boot: 1 required entry did not activate\nbad (required): failed: boom")
        );
        assert!(report.warning().is_none());
    }
}
