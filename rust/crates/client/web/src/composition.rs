//! WASM-compatible browser client composition.
//!
//! The composition lane separates three concerns: a static manifest that can be
//! inspected before boot, an object-safe native module/plugin registry with an
//! explicit lifecycle, and browser slot/renderer contracts. Shell features are
//! installed as slot contributions; no feature renders outside a declared slot.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::{self, Value};

use crate::navigation::{
    NavigationAction, NavigationController, NavigationEffect, NavigationStreamEvent, SessionRow,
    SidebarProjection, WorkspaceRow,
};
use crate::navigation::{SessionRow, SidebarProjection, WorkspaceRow};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "kebab-case")]
pub enum BrowserSlotScope {
    Root,
    SessionMaybe,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct BrowserSlotSpec {
    pub kind: BrowserSlotKind,
    pub scope: BrowserSlotScope,
}

impl BrowserSlotSpec {
    pub const fn single(scope: BrowserSlotScope) -> Self {
        Self {
            kind: BrowserSlotKind::Single,
            scope,
        }
    }

    pub const fn list(scope: BrowserSlotScope) -> Self {
        Self {
            kind: BrowserSlotKind::List,
            scope,
        }
    }

    pub const fn keyed(scope: BrowserSlotScope) -> Self {
        Self {
            kind: BrowserSlotKind::Keyed,
            scope,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct BrowserSlotDeclaration {
    pub name: String,
    pub spec: BrowserSlotSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub owner_module: String,
}

/// Serializable manifest row for one statically linked browser module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct BrowserStaticModuleSpec {
    pub id: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub provides_slots: Vec<String>,
}

/// Static browser client manifest. It is data-only so the WASM bootstrap can
/// validate it before executing any module factory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct BrowserStaticManifest {
    pub schema: u32,
    pub modules: Vec<BrowserStaticModuleSpec>,
    pub slots: Vec<BrowserSlotDeclaration>,
}

/// Input passed to a browser renderer. `data` is JSON-compatible object-layer
/// state selected by the slot owner; renderers never receive ctx or services.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserRendererInput {
    pub slot: String,
    pub contribution: String,
    pub session_id: Option<String>,
    pub data: Value,
}

/// Synchronous render factory. Browser hosts may lower the returned SSR markup
/// into their framework; interactive callbacks stay in input-selection code.
pub type BrowserRendererFactory =
    Arc<dyn Fn(&BrowserRendererInput) -> Result<String, String> + Send + Sync>;

#[derive(Clone)]
pub struct BrowserSlotContribution {
    pub slot: String,
    pub contribution: String,
    pub module: String,
    pub key: Option<String>,
    pub priority: i32,
    pub factory: BrowserRendererFactory,
}

impl fmt::Debug for BrowserSlotContribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserSlotContribution")
            .field("slot", &self.slot)
            .field("contribution", &self.contribution)
            .field("module", &self.module)
            .field("key", &self.key)
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default)]
pub struct BrowserSlotRegistry {
    declarations: BTreeMap<String, BrowserSlotDeclaration>,
    contributions: BTreeMap<String, Vec<BrowserSlotContribution>>,
}

impl BrowserSlotRegistry {
    pub fn declare(&mut self, declaration: BrowserSlotDeclaration) -> Result<(), String> {
        if self.declarations.contains_key(&declaration.name) {
            return Err(format!(
                "duplicate browser slot declaration: {}",
                declaration.name
            ));
        }
        if let Some(parent) = &declaration.parent
            && !self.declarations.contains_key(parent)
        {
            return Err(format!(
                "browser slot {} declares missing parent {}",
                declaration.name, parent
            ));
        }
        self.declarations
            .insert(declaration.name.clone(), declaration);
        Ok(())
    }

    pub fn declaration(&self, name: &str) -> Option<&BrowserSlotDeclaration> {
        self.declarations.get(name)
    }

    pub fn declarations(&self) -> impl Iterator<Item = &BrowserSlotDeclaration> {
        self.declarations.values()
    }

    pub fn register(&mut self, contribution: BrowserSlotContribution) -> Result<(), String> {
        let declaration = self
            .declarations
            .get(&contribution.slot)
            .ok_or_else(|| format!("browser slot is not declared: {}", contribution.slot))?;
        match declaration.spec.kind {
            BrowserSlotKind::Single | BrowserSlotKind::Hoc => {
                if contribution.key.is_some() {
                    return Err(format!(
                        "browser slot {} does not accept keyed contribution {}",
                        contribution.slot, contribution.contribution
                    ));
                }
                if self
                    .contributions
                    .get(&contribution.slot)
                    .is_some_and(|rows| !rows.is_empty())
                {
                    return Err(format!(
                        "browser slot {} accepts one contribution",
                        contribution.slot
                    ));
                }
            }
            BrowserSlotKind::Keyed => {
                if contribution.key.is_none() {
                    return Err(format!(
                        "browser keyed slot {} requires a key for {}",
                        contribution.slot, contribution.contribution
                    ));
                }
                if self
                    .contributions
                    .get(&contribution.slot)
                    .is_some_and(|rows| {
                        rows.iter().any(|row| {
                            row.key == contribution.key
                                || row.contribution == contribution.contribution
                        })
                    })
                {
                    return Err(format!(
                        "duplicate keyed browser contribution {} in {}",
                        contribution.contribution, contribution.slot
                    ));
                }
            }
            BrowserSlotKind::List | BrowserSlotKind::Chain => {
                if self
                    .contributions
                    .get(&contribution.slot)
                    .is_some_and(|rows| {
                        rows.iter()
                            .any(|row| row.contribution == contribution.contribution)
                    })
                {
                    return Err(format!(
                        "duplicate browser contribution {} in {}",
                        contribution.contribution, contribution.slot
                    ));
                }
            }
        }
        let rows = self
            .contributions
            .entry(contribution.slot.clone())
            .or_default();
        rows.push(contribution);
        rows.sort_by(|left, right| {
            left.priority
                .cmp(&right.priority)
                .then_with(|| left.contribution.cmp(&right.contribution))
        });
        Ok(())
    }

    pub fn contributions(&self, slot: &str) -> &[BrowserSlotContribution] {
        self.contributions
            .get(slot)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn remove_module_contributions(&mut self, module: &str) -> usize {
        let mut removed = 0;
        self.contributions.retain(|_, rows| {
            let before = rows.len();
            rows.retain(|row| row.module != module);
            removed += before - rows.len();
            !rows.is_empty()
        });
        removed
    }

    /// Render one slot. Single/list ordering is declaration-independent and
    /// stable; keyed slots are returned in key order after priority order.
    pub fn render_slot(
        &self,
        slot: &str,
        session_id: Option<&str>,
        data: Value,
    ) -> Result<Vec<String>, String> {
        if !self.declarations.contains_key(slot) {
            return Err(format!("browser slot is not declared: {slot}"));
        }
        let mut rows = self.contributions(slot).to_vec();
        if self
            .declarations
            .get(slot)
            .is_some_and(|declaration| declaration.spec.kind == BrowserSlotKind::Keyed)
        {
            rows.sort_by(|left, right| {
                left.priority
                    .cmp(&right.priority)
                    .then_with(|| left.key.cmp(&right.key))
            });
        }
        rows.iter()
            .map(|row| {
                (row.factory)(&BrowserRendererInput {
                    slot: slot.to_owned(),
                    contribution: row.contribution.clone(),
                    session_id: session_id.map(str::to_owned),
                    data: data.clone(),
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_ui_prelude::serde",
    tag = "state",
    rename_all = "kebab-case"
)]
pub enum BrowserModuleLifecycle {
    Pending,
    Activating,
    Active,
    Failed { reason: String },
    Disposed,
}

/// Object-safe browser module lifecycle. `apply` owns registrations; `dispose`
/// owns their teardown. Implementations must be WASM-compatible: no threads,
/// process handles, filesystem globals, or JavaScript host assumptions.
pub trait BrowserClientModule: Send + Sync {
    fn apply(&self, registry: &mut BrowserModuleRegistry) -> Result<(), String>;
    fn dispose(&self) -> Result<(), String> {
        Ok(())
    }
}

pub struct BrowserModuleRecord {
    pub id: String,
    pub dependencies: Vec<String>,
    pub plugin: Arc<dyn BrowserClientModule>,
    pub lifecycle: BrowserModuleLifecycle,
}

impl fmt::Debug for BrowserModuleRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserModuleRecord")
            .field("id", &self.id)
            .field("dependencies", &self.dependencies)
            .field("lifecycle", &self.lifecycle)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct ActivationDiagnostic {
    pub module: String,
    pub lifecycle: BrowserModuleLifecycle,
    pub message: String,
}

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
        &mut self,
        id: impl Into<String>,
        dependencies: Vec<String>,
        plugin: Arc<dyn BrowserClientModule>,
    ) -> Result<(), String> {
        let id = id.into();
        if self.modules.contains_key(&id) {
            return Err(format!("duplicate browser module registration: {id}"));
        }
        self.registration_order.push(id.clone());
        self.modules.insert(
            id.clone(),
            BrowserModuleRecord {
                id,
                dependencies,
                plugin,
                lifecycle: BrowserModuleLifecycle::Pending,
            },
        );
        Ok(())
    }

    pub fn module(&self, id: &str) -> Option<&BrowserModuleRecord> {
        self.modules.get(id)
    }

    pub fn diagnostics(&self) -> &[ActivationDiagnostic] {
        &self.diagnostics
    }

    fn diagnostic(&mut self, module: &str, lifecycle: BrowserModuleLifecycle, message: String) {
        self.diagnostics.push(ActivationDiagnostic {
            module: module.to_owned(),
            lifecycle,
            message,
        });
    }

    fn activation_order(&self) -> Result<Vec<String>, String> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Visiting,
            Done,
        }
        fn visit(
            id: &str,
            modules: &BTreeMap<String, BrowserModuleRecord>,
            marks: &mut BTreeMap<String, Mark>,
            output: &mut Vec<String>,
        ) -> Result<(), String> {
            match marks.get(id) {
                Some(Mark::Done) => return Ok(()),
                Some(Mark::Visiting) => {
                    return Err(format!("browser module dependency cycle at {id}"));
                }
                None => {}
            }
            let module = modules
                .get(id)
                .ok_or_else(|| format!("browser module dependency missing: {id}"))?;
            marks.insert(id.to_owned(), Mark::Visiting);
            for dependency in &module.dependencies {
                if !modules.contains_key(dependency) {
                    return Err(format!(
                        "browser module {id} depends on missing module {dependency}"
                    ));
                }
                visit(dependency, modules, marks, output)?;
            }
            marks.insert(id.to_owned(), Mark::Done);
            output.push(id.to_owned());
            Ok(())
        }
        let mut marks = BTreeMap::new();
        let mut output = Vec::new();
        for id in &self.registration_order {
            visit(id, &self.modules, &mut marks, &mut output)?;
        }
        Ok(output)
    }

    /// Activate all modules in dependency order. A failure is loud, recorded,
    /// and stops dependent activation while leaving already active modules in
    /// their committed state.
    pub fn activate_all(&mut self) -> Result<(), String> {
        let order = self.activation_order()?;
        for id in order {
            self.activate_module(&id)?;
        }
        Ok(())
    }

    pub fn activate_module(&mut self, id: &str) -> Result<(), String> {
        if self
            .modules
            .get(id)
            .is_some_and(|module| module.lifecycle == BrowserModuleLifecycle::Active)
        {
            return Ok(());
        }
        let Some(module) = self.modules.get_mut(id) else {
            return Err(format!("browser module is not registered: {id}"));
        };
        module.lifecycle = BrowserModuleLifecycle::Activating;
        let plugin = module.plugin.clone();
        self.diagnostic(
            id,
            BrowserModuleLifecycle::Activating,
            "activation started".into(),
        );
        match plugin.apply(self) {
            Ok(()) => {
                if let Some(module) = self.modules.get_mut(id) {
                    module.lifecycle = BrowserModuleLifecycle::Active;
                }
                self.activation_order.push(id.to_owned());
                self.diagnostic(
                    id,
                    BrowserModuleLifecycle::Active,
                    "activation committed".into(),
                );
                Ok(())
            }
            Err(reason) => {
                self.slots.remove_module_contributions(id);
                if let Some(module) = self.modules.get_mut(id) {
                    module.lifecycle = BrowserModuleLifecycle::Failed {
                        reason: reason.clone(),
                    };
                }
                self.diagnostic(
                    id,
                    BrowserModuleLifecycle::Failed {
                        reason: reason.clone(),
                    },
                    "activation failed".into(),
                );
                Err(reason)
            }
        }
    }

    pub fn deactivate_module(&mut self, id: &str) -> Result<(), String> {
        let Some(module) = self.modules.get(id) else {
            return Err(format!("browser module is not registered: {id}"));
        };
        let plugin = module.plugin.clone();
        plugin.dispose()?;
        self.slots.remove_module_contributions(id);
        self.activation_order.retain(|row| row != id);
        if let Some(module) = self.modules.get_mut(id) {
            module.lifecycle = BrowserModuleLifecycle::Disposed;
        }
        self.diagnostic(
            id,
            BrowserModuleLifecycle::Disposed,
            "module disposed".into(),
        );
        Ok(())
    }

    pub fn active_modules(&self) -> Vec<String> {
        self.activation_order.clone()
    }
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
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn session_row_html(row: &SessionRow) -> String {
    format!(
        "<li class=\"dsh-browser-session{}{}{}\" data-session-id=\"{}\"><span>{}</span></li>",
        if row.pinned { " is-pinned" } else { "" },
        if row.archived { " is-archived" } else { "" },
        if row.unread { " is-unread" } else { "" },
        escape_html(&row.id),
        escape_html(&row.title)
    )
}

fn workspace_row_html(row: &WorkspaceRow) -> String {
    let sessions = row
        .sessions
        .iter()
        .map(session_row_html)
        .collect::<String>();
    format!(
        "<section class=\"dsh-browser-workspace\" data-workspace-id=\"{}\"><h2>{}</h2><ul>{}</ul></section>",
        escape_html(&row.id),
        escape_html(&row.title),
        sessions
    )
}

/// Native sidebar slot renderer. It consumes the serializable navigation
/// projection and emits escaped semantic markup with stable entity keys.
pub fn render_navigation_sidebar(input: &BrowserRendererInput) -> Result<String, String> {
    let projection: SidebarProjection = serde_json::from_value(input.data.clone())
        .map_err(|error| format!("navigation sidebar input is not a SidebarProjection: {error}"))?;
    let workspaces = projection
        .rows
        .iter()
        .map(workspace_row_html)
        .collect::<String>();
    let ungrouped = projection
        .ungrouped
        .iter()
        .map(session_row_html)
        .collect::<String>();
    Ok(format!(
        "<nav class=\"dsh-browser-sidebar\" data-revision=\"{}\" data-searching=\"{}\" aria-label=\"Workspaces and sessions\">{}<section class=\"dsh-browser-ungrouped\"><ul>{}</ul></section></nav>",
        projection.revision, projection.searching, workspaces, ungrouped
    ))
}

/// Root shell renderer. It supplies the landmark regions into which child slot
/// output is inserted by the host composition adapter.
pub fn render_browser_shell(input: &BrowserRendererInput) -> Result<String, String> {
    let title = input
        .data
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("DeepSeek Harness");
    Ok(format!(
        "<main class=\"dsh-browser-shell\" aria-label=\"{}\"><header data-slot=\"shell.header\"></header><aside data-slot=\"shell.sidebar\"></aside><section data-slot=\"shell.main\"></section><div data-slot=\"shell.overlay\"></div></main>",
        escape_html(title)
    ))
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
}

pub fn render_status_header(input: &BrowserRendererInput) -> Result<String, String> {
    let state = input
        .data
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("ready");
    Ok(format!(
        "<div class=\"dsh-browser-status\" role=\"status\" data-state=\"{}\">{}</div>",
        escape_html(state),
        escape_html(state)
    ))
}

struct StaticModule {
    apply: fn(&mut BrowserModuleRegistry) -> Result<(), String>,
}

impl BrowserClientModule for StaticModule {
    fn apply(&self, registry: &mut BrowserModuleRegistry) -> Result<(), String> {
        (self.apply)(registry)
    }
}

fn contribution(
    module: &str,
    slot: &str,
    contribution: &str,
    priority: i32,
    key: Option<&str>,
    factory: fn(&BrowserRendererInput) -> Result<String, String>,
) -> BrowserSlotContribution {
    BrowserSlotContribution {
        slot: slot.into(),
        contribution: contribution.into(),
        module: module.into(),
        key: key.map(str::to_owned),
        priority,
        factory: Arc::new(factory),
    }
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
    }
    Ok(())
}

fn apply_shell(registry: &mut BrowserModuleRegistry) -> Result<(), String> {
    registry.slots.register(contribution(
        "client.web.shell",
        "root",
        "browser-shell",
        0,
        None,
        render_browser_shell,
    ))
}

fn apply_navigation(registry: &mut BrowserModuleRegistry) -> Result<(), String> {
    registry.slots.register(contribution(
        "client.web.navigation",
        "shell.sidebar",
        "workspace-navigation",
        0,
        None,
        render_navigation_sidebar,
    ))
}

fn apply_conversation(registry: &mut BrowserModuleRegistry) -> Result<(), String> {
    registry.slots.register(contribution(
        "client.web.conversation",
        "shell.main",
        "conversation",
        0,
        None,
        render_conversation_main,
    ))
}

fn apply_status(registry: &mut BrowserModuleRegistry) -> Result<(), String> {
    registry.slots.register(contribution(
        "client.web.status",
        "shell.header",
        "connection-status",
        0,
        None,
        render_status_header,
    ))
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
            }
            "client.web.conversation" => {
                apply_conversation as fn(&mut BrowserModuleRegistry) -> Result<(), String>
            }
            "client.web.status" => {
                apply_status as fn(&mut BrowserModuleRegistry) -> Result<(), String>
            }
            "client.web.settings" => {
                apply_settings as fn(&mut BrowserModuleRegistry) -> Result<(), String>
            }
            other => return Err(format!("unknown static browser module: {other}")),
        };
        registry.register_module(
            spec.id.clone(),
            spec.dependencies.clone(),
            Arc::new(StaticModule { apply }),
        )?;
    }
    Ok(registry)
}

/// Validate manifest internal consistency before boot.
pub fn validate_static_manifest(manifest: &BrowserStaticManifest) -> Result<(), String> {
    let module_ids: BTreeSet<_> = manifest
        .modules
        .iter()
        .map(|module| module.id.as_str())
        .collect();
    if module_ids.len() != manifest.modules.len() {
        return Err("duplicate static browser module id".into());
    }
    for module in &manifest.modules {
        for dependency in &module.dependencies {
            if !module_ids.contains(dependency.as_str()) {
                return Err(format!(
                    "static browser module {} depends on missing {}",
                    module.id, dependency
                ));
            }
        }
    }
    let slot_names: BTreeSet<_> = manifest
        .slots
        .iter()
        .map(|slot| slot.name.as_str())
        .collect();
    if slot_names.len() != manifest.slots.len() {
        return Err("duplicate static browser slot declaration".into());
    }
    for slot in &manifest.slots {
        if !module_ids.contains(slot.owner_module.as_str()) {
            return Err(format!(
                "static browser slot {} has missing owner {}",
                slot.name, slot.owner_module
            ));
        }
        if let Some(parent) = &slot.parent
            && !slot_names.contains(parent.as_str())
        {
            return Err(format!(
                "static browser slot {} has missing parent {}",
                slot.name, parent
            ));
        }
    }
    Ok(())
}

/// Validate, install, and activate the complete static browser shell. Boot
/// diagnostics remain available on the returned registry after success.
pub fn activate_static_browser_shell() -> Result<BrowserModuleRegistry, String> {
    let manifest = static_browser_manifest();
    validate_static_manifest(&manifest)?;
    let mut registry = install_static_browser_shell(&manifest)?;
    registry.activate_all()?;
    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::{
        NavigationController, SessionRecord, SidebarBaseline, WorkspaceRecord,
    };

    #[test]
    fn static_manifest_is_valid_and_shell_features_activate_in_dependency_order() {
        let manifest = static_browser_manifest();
        validate_static_manifest(&manifest).unwrap();
        let mut registry = install_static_browser_shell(&manifest).unwrap();
        registry.activate_all().unwrap();
        assert_eq!(
            registry.active_modules(),
            vec![
                "client.web.shell".to_owned(),
                "client.web.navigation".to_owned(),
                "client.web.conversation".to_owned(),
                "client.web.status".to_owned(),
                "client.web.settings".to_owned(),
            ]
        );
        assert!(
            registry
                .diagnostics()
                .iter()
                .any(|row| row.message == "activation committed")
        );
        assert_eq!(registry.slots.contributions("shell.sidebar").len(), 1);
        assert_eq!(registry.slots.contributions("shell.main").len(), 1);
    }

    #[test]
    fn single_slot_rejects_second_contribution_loudly() {
        let manifest = static_browser_manifest();
        let mut registry = install_static_browser_shell(&manifest).unwrap();
        registry.activate_all().unwrap();
        let error = registry
            .slots
            .register(contribution(
                "test",
                "shell.sidebar",
                "second",
                1,
                None,
                render_navigation_sidebar,
            ))
            .unwrap_err();
        assert!(error.contains("accepts one contribution"));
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
        });
        let input = BrowserRendererInput {
            slot: "shell.sidebar".into(),
            contribution: "workspace-navigation".into(),
            session_id: None,
            data: serde_json::to_value(controller.projection()).unwrap(),
        };
        let html = render_navigation_sidebar(&input).unwrap();
        assert!(html.contains("&lt;bad&gt;"));
        assert!(html.contains("data-session-id=\"s\""));
    }
}
