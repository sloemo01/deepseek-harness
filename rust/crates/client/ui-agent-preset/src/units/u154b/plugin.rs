//! Plugin body (`index.ts` `apply`): mounts the hero chip, session-header
//! label, Add-plugin menu action, and the Settings › Agent presets section over
//! one roster, keeps them converged on settings and connection changes, and
//! corrects a hidden built-in default when Coding Tools turn off.
//!
//! Host services cross this boundary through the narrow traits below; the
//! integrator implements them over the Rust client services (see `README.md`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dsh_ui_prelude::futures::future::{FutureExt, LocalBoxFuture, Shared};

use super::analytics::{AnalyticsMode, analytics_mode};
use super::locale::{LOCALE_NAMESPACE, PresetCopy};
use super::remote::{AgentPresetsRemote, SettingsRemote};
use super::seat_store::{
    AgentPresetApplyOutcome, AgentPresetSeatController, AgentPresetSeatState, AgentPresetStage,
    SeatError, SeatSession, SharedStage,
};
use super::section_store::{
    AgentPresetSectionController, AgentPresetSectionState, BlankSessionSync,
};
use super::settings_store::{
    AGENT_PRESET_SETTINGS_NS, AgentPresetSettingsController, AgentPresetSettingsState,
};
use super::store::{Observable, SnapshotStore, Subscription};
use super::types::{PresetFormSnapshot, SessionId};

/// Required services (`inject`), in declaration order.
pub const INJECT: [&str; 7] = [
    "slots",
    "sessions",
    "locale",
    "remote",
    "remote.agentPresets",
    "remote.settings",
    "configForms",
];

/// Services the conversation scope adds (`ctx.inject([...], scope => ...)`).
pub const CONVERSATION_SCOPE_INJECT: [&str; 4] =
    ["slots", "conversation", "sessions", "uiWorkspace"];

/// Slot names and registration metadata.
pub mod slots {
    /// New-session hero chip.
    pub const HERO_CHIP: &str = "conversation.hero.agentPreset";
    /// Session header actions; this plugin contributes `agent-preset` at order -10.
    pub const HEADER_ACTIONS: &str = "conversation.session.header.actions";
    /// Header label id.
    pub const HEADER_LABEL_ID: &str = "agent-preset";
    /// Static session context occupies the header's leading negative-order band.
    pub const HEADER_LABEL_ORDER: i32 = -10;
    /// Add-plugin menu actions.
    pub const ADD_PLUGIN_ACTIONS: &str = "plugins.add.actions";
    /// Add-plugin action id.
    pub const CREATE_PLUGIN_ID: &str = "create-plugin";
    /// Settings shell sections.
    pub const SETTINGS_SECTION: &str = "settings.section";
    /// Settings section id.
    pub const SETTINGS_SECTION_ID: &str = "agent-presets";
    /// Ordered after Models (choosing a model is routine; composing an agent shapes the deployment).
    pub const SETTINGS_SECTION_ORDER: i32 = 20;
    /// The self-referential Creator preset.
    pub const CREATOR_PRESET: &str = "cordis";
}

/// Async callback with no result.
pub type AsyncAction = Rc<dyn Fn() -> LocalBoxFuture<'static, ()>>;

/// Detached task spawner (GPUI foreground executor).
pub trait LocalSpawner {
    /// Run `task` to completion without awaiting it (`void promise`).
    fn spawn(&self, task: LocalBoxFuture<'static, ()>);
}

/// One `ctx.sessions.list` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub blank: bool,
    /// `retainedBy.mainView ?? 0`.
    pub retained_by_main_view: u32,
    /// `projectionValues.agentPreset` when it is a string.
    pub agent_preset: Option<String>,
}

impl SessionSummary {
    fn seat_session(&self) -> SeatSession {
        SeatSession {
            id: self.id.clone(),
            blank: self.blank,
            agent_preset: self.agent_preset.clone(),
        }
    }
}

/// One Provider binding of a Session (`SessionBinding`); identity is the `Rc`.
pub trait SessionBinding {
    /// Bound Session.
    fn session_id(&self) -> SessionId;
    /// Run `cleanup` when this binding's context disposes (`binding.ctx.effect`);
    /// the returned disposer runs it early and unregisters it.
    fn on_dispose(&self, cleanup: Box<dyn FnOnce()>) -> Subscription;
}

/// `ctx.sessions`.
pub trait SessionsService {
    /// `list.getSnapshot().byId` values in insertion order.
    fn list(&self) -> Vec<SessionSummary>;
    /// `list.getSnapshot().byId[id]`.
    fn summary(&self, id: &SessionId) -> Option<SessionSummary> {
        self.list().into_iter().find(|s| &s.id == id)
    }
    /// `list.subscribe`.
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
    /// `binding(id)`: the live Provider binding, if any.
    fn binding(&self, id: &SessionId) -> Option<Rc<dyn SessionBinding>>;
    /// `retainInfo(id).getSnapshot().retainedBy.mainView ?? 0`.
    fn retained_by_main_view(&self, id: &SessionId) -> u32;
}

/// `ctx.remote.$on('settings/document-updated')` and `ctx.on('connection/reset')`.
pub trait RemoteEvents {
    fn on_settings_document_updated(&self, listener: Rc<dyn Fn(&str)>) -> Subscription;
    fn on_connection_reset(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

/// `ctx.locale.register('settings.agentPreset', { zh, en, ja, es, fr, de, ru, pt })`.
pub trait LocaleRegistry {
    /// Register the namespace's dictionaries ([`super::locale::MESSAGES`]).
    fn register(&self, namespace: &'static str) -> Subscription;
}

/// `scope.uiWorkspace.startSession(undefined, { clearPreviousDraft, agentPreset })`.
pub trait WorkspaceNavigation {
    fn start_session(&self, clear_previous_draft: bool, agent_preset: &str);
}

/// Optional `productAnalytics` service.
pub trait ProductAnalytics {
    /// `track('agent_preset_switch', { switch_from, switch_to, code_work_view_enabled })`.
    fn track_agent_preset_switch(
        &self,
        from: AnalyticsMode,
        to: AnalyticsMode,
        code_work_view_enabled: bool,
    );
}

/// Injected face of the hero chip (`AgentPresetSeatInjected`).
#[derive(Clone)]
pub struct SeatInjected {
    /// `hooks.agentPresetSeat`.
    pub store: SnapshotStore<AgentPresetSeatState>,
    /// `hooks.developerTools`.
    pub developer_tools: Rc<dyn Observable<bool>>,
    pub load: AsyncAction,
    /// Resolves to the refusal text, or `None`.
    pub select: Rc<dyn Fn(String) -> LocalBoxFuture<'static, Option<String>>>,
    pub dismiss_refusal: Rc<dyn Fn(&SeatError)>,
    pub introduced: Rc<dyn Fn()>,
}

/// Injected face of the header label and the Add-plugin action.
#[derive(Clone)]
pub struct RosterInjected {
    /// `hooks.agentPresets`.
    pub store: SnapshotStore<AgentPresetSettingsState>,
    pub load: AsyncAction,
    /// Present for the Add-plugin action only.
    pub start_creator_draft: Option<Rc<dyn Fn()>>,
}

/// Injected face of the Settings section (`AgentPresetSectionInjected`).
#[derive(Clone)]
pub struct SectionInjected {
    /// `hooks.agentPresetSection`.
    pub store: SnapshotStore<AgentPresetSectionState>,
    /// `hooks.developerTools`.
    pub developer_tools: Rc<dyn Observable<bool>>,
    pub load: AsyncAction,
    pub view: Rc<dyn Fn(String) -> LocalBoxFuture<'static, ()>>,
    pub close_view: Rc<dyn Fn()>,
    /// Absent while no conversation flow exists: the section hides the button.
    pub start_creator_draft: Option<Rc<dyn Fn()>>,
    pub make_default: Rc<dyn Fn(String) -> LocalBoxFuture<'static, ()>>,
}

/// What one slot registration renders; `u154a` maps each to its GPUI view.
#[derive(Clone)]
pub enum AgentPresetSurface {
    /// `AgentPresetSeat`; inject is evaluated per rendering Session (`None` = unbound).
    HeroChip(Rc<dyn Fn(Option<SessionId>) -> SeatInjected>),
    /// `AgentPresetLabel`.
    HeaderLabel(Rc<dyn Fn() -> RosterInjected>),
    /// `CreatePluginMenuItem`.
    CreatePlugin(Rc<dyn Fn() -> RosterInjected>),
    /// `AgentPresetSection`; `label` resolves the `nav` copy per render.
    SettingsSection {
        label: Rc<dyn Fn() -> String>,
        inject: Rc<dyn Fn() -> SectionInjected>,
    },
}

/// One `slots.register` call.
#[derive(Clone)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub id: Option<&'static str>,
    pub order: Option<i32>,
    /// Always [`LOCALE_NAMESPACE`].
    pub locale: &'static str,
    pub surface: AgentPresetSurface,
}

/// `ctx.slots` / `scope.slots`.
pub trait SlotRegistry {
    /// Register now; the disposer removes the contribution.
    fn register(&self, registration: SlotRegistration) -> Subscription;
    /// `slots.inject(name, factory)`: register whenever `name` is declared
    /// (possibly after apply), re-running the factory per declaration.
    fn inject(&self, name: &'static str, factory: Rc<dyn Fn() -> SlotRegistration>)
    -> Subscription;
}

/// Everything `apply` receives from the root context.
#[derive(Clone)]
pub struct AgentPresetPluginDeps {
    pub slots: Rc<dyn SlotRegistry>,
    pub sessions: Rc<dyn SessionsService>,
    pub locale: Rc<dyn LocaleRegistry>,
    /// `ctx.locale.bind('settings.agentPreset')` for the active language.
    pub copy: Rc<dyn PresetCopy>,
    pub events: Rc<dyn RemoteEvents>,
    pub agent_presets: Rc<dyn AgentPresetsRemote>,
    pub settings: Rc<dyn SettingsRemote>,
    /// `configForms.get('ui-settings')` → `value?.enabled` (Coding Tools).
    pub coding_tools: Rc<dyn Observable<Option<bool>>>,
    /// `configForms.get('agent-preset-registry')`.
    pub preset_form: Rc<dyn Observable<PresetFormSnapshot>>,
    /// `configForms.developerTools.enabled`.
    pub developer_tools: Rc<dyn Observable<bool>>,
    /// `ctx.get('productAnalytics')`, resolved at track time.
    pub analytics: Rc<dyn Fn() -> Option<Rc<dyn ProductAnalytics>>>,
    pub spawner: Rc<dyn LocalSpawner>,
}

/// Services of the conversation scope.
#[derive(Clone)]
pub struct ConversationScope {
    pub slots: Rc<dyn SlotRegistry>,
    pub workspace: Rc<dyn WorkspaceNavigation>,
}

struct BoundSeat {
    binding: Rc<dyn SessionBinding>,
    seat: AgentPresetSeatController,
    dispose: Option<Subscription>,
}

struct Inner {
    deps: AgentPresetPluginDeps,
    active: Cell<bool>,
    controller: AgentPresetSettingsController,
    section: AgentPresetSectionController,
    staged: SharedStage,
    unbound_seat: AgentPresetSeatController,
    seats: RefCell<Vec<BoundSeat>>,
    creator_draft: RefCell<Option<Rc<dyn Fn()>>>,
    reconcile_requested: Cell<u64>,
    reconcile_pending: RefCell<Option<Shared<LocalBoxFuture<'static, ()>>>>,
    disposers: RefCell<Vec<Subscription>>,
}

/// The mounted plugin; [`AgentPresetPlugin::dispose`] reverses every effect.
#[derive(Clone)]
pub struct AgentPresetPlugin {
    inner: Rc<Inner>,
}

fn same_binding(a: &Rc<dyn SessionBinding>, b: &Rc<dyn SessionBinding>) -> bool {
    std::ptr::eq(Rc::as_ptr(a) as *const (), Rc::as_ptr(b) as *const ())
}

impl AgentPresetPlugin {
    /// Mount the roster surfaces (`apply(ctx)`).
    pub fn apply(deps: AgentPresetPluginDeps) -> Self {
        let staged: SharedStage = Rc::new(RefCell::new(AgentPresetStage::default()));
        let unbound_seat = AgentPresetSeatController::new(
            deps.agent_presets.clone(),
            Rc::new(|| None),
            staged.clone(),
        );
        let plugin = Self {
            inner: Rc::new(Inner {
                controller: AgentPresetSettingsController::new(deps.agent_presets.clone()),
                section: AgentPresetSectionController::new(
                    deps.agent_presets.clone(),
                    deps.settings.clone(),
                    deps.preset_form.clone(),
                    deps.copy.clone(),
                ),
                staged,
                unbound_seat,
                seats: RefCell::new(Vec::new()),
                creator_draft: RefCell::new(None),
                active: Cell::new(true),
                reconcile_requested: Cell::new(0),
                reconcile_pending: RefCell::new(None),
                disposers: RefCell::new(Vec::new()),
                deps,
            }),
        };
        plugin.mount_developer_tools_gate();
        let locale = plugin.inner.deps.locale.register(LOCALE_NAMESPACE);
        plugin.inner.disposers.borrow_mut().push(locale);
        plugin.mount_settings_refresh();
        plugin.mount_settings_section();
        plugin
    }

    /// The display roster controller (label, Add-plugin action).
    pub fn roster(&self) -> &AgentPresetSettingsController {
        &self.inner.controller
    }

    /// The Settings section controller.
    pub fn section(&self) -> &AgentPresetSectionController {
        &self.inner.section
    }

    /// The seat used while no Session is bound.
    pub fn unbound_seat(&self) -> &AgentPresetSeatController {
        &self.inner.unbound_seat
    }

    fn spawn(&self, task: impl std::future::Future<Output = ()> + 'static) {
        self.inner.deps.spawner.spawn(task.boxed_local());
    }

    fn live_seats(&self) -> Vec<AgentPresetSeatController> {
        self.inner
            .seats
            .borrow()
            .iter()
            .map(|b| b.seat.clone())
            .collect()
    }

    fn coding_tools_disabled(&self) -> bool {
        // Host preferences start unknown before their first accepted document.
        self.inner.active.get() && self.inner.deps.coding_tools.get() == Some(false)
    }

    /// The seat for one Provider binding, created on first use and dropped
    /// with the binding.
    pub fn seat_for(&self, binding: Rc<dyn SessionBinding>) -> AgentPresetSeatController {
        if let Some(existing) = self
            .inner
            .seats
            .borrow()
            .iter()
            .find(|b| same_binding(&b.binding, &binding))
        {
            return existing.seat.clone();
        }
        let weak = Rc::downgrade(&self.inner);
        let session_id = binding.session_id();
        let bound = binding.clone();
        let current: Rc<dyn Fn() -> Option<SeatSession>> = Rc::new(move || {
            let inner = weak.upgrade()?;
            let sessions = &inner.deps.sessions;
            let live = sessions.binding(&session_id)?;
            if !same_binding(&live, &bound) {
                return None;
            }
            let summary = sessions.summary(&session_id)?;
            (sessions.retained_by_main_view(&session_id) > 0).then(|| summary.seat_session())
        });
        let seat = AgentPresetSeatController::new(
            self.inner.deps.agent_presets.clone(),
            current,
            self.inner.staged.clone(),
        );
        let this = self.clone();
        let applied = seat.clone();
        let stop = self.inner.deps.sessions.subscribe(Rc::new(move || {
            let seat = applied.clone();
            this.spawn(async move {
                seat.apply().await;
            });
        }));
        let weak = Rc::downgrade(&self.inner);
        let key = binding.clone();
        let cleanup: Box<dyn FnOnce()> = Box::new(move || {
            stop();
            if let Some(inner) = weak.upgrade() {
                inner
                    .seats
                    .borrow_mut()
                    .retain(|b| !same_binding(&b.binding, &key));
            }
        });
        let dispose = binding.on_dispose(cleanup);
        self.inner.seats.borrow_mut().push(BoundSeat {
            binding,
            seat: seat.clone(),
            dispose: Some(dispose),
        });
        seat
    }

    fn main_blank(&self) -> Option<SessionSummary> {
        self.inner
            .deps
            .sessions
            .list()
            .into_iter()
            .find(|s| s.blank && s.retained_by_main_view > 0)
    }

    fn main_blank_seat(&self) -> Option<AgentPresetSeatController> {
        let summary = self.main_blank()?;
        let binding = self.inner.deps.sessions.binding(&summary.id)?;
        Some(self.seat_for(binding))
    }

    fn mount_developer_tools_gate(&self) {
        // Turning Developer tools off clears the shared stage before any apply can compose it.
        let this = self.clone();
        let stop = self.inner.deps.developer_tools.subscribe(Rc::new(move || {
            if this.inner.deps.developer_tools.get() {
                return;
            }
            *this.inner.staged.borrow_mut() = AgentPresetStage::default();
            for seat in std::iter::once(this.inner.unbound_seat.clone()).chain(this.live_seats()) {
                this.spawn(async move {
                    seat.apply().await;
                });
            }
        }));
        self.inner.disposers.borrow_mut().push(stop);
    }

    /// Recheck the Coding Tools correction once in-flight work settles, using
    /// the latest values; overlapping requests coalesce into one loop.
    fn reconcile(&self) {
        self.inner
            .reconcile_requested
            .set(self.inner.reconcile_requested.get() + 1);
        if self.inner.reconcile_pending.borrow().is_some() {
            return;
        }
        let this = self.clone();
        let task = async move {
            loop {
                let revision = this.inner.reconcile_requested.get();
                let probe = this.clone();
                this.inner
                    .section
                    .reconcile_coding_tools(&move || probe.coding_tools_disabled())
                    .await;
                if !this.inner.active.get() || this.inner.reconcile_requested.get() == revision {
                    break;
                }
            }
            *this.inner.reconcile_pending.borrow_mut() = None;
        }
        .boxed_local()
        .shared();
        *self.inner.reconcile_pending.borrow_mut() = Some(task.clone());
        self.spawn(task);
    }

    /// Re-read every showing surface: the roster reflects live declarations and
    /// the default is a settings field, so settings edits and reconnects move it.
    fn refresh(&self) {
        let controller = self.inner.controller.clone();
        self.spawn(async move { controller.load().await });
        if self.inner.section.store().snapshot().status != super::section_store::SectionStatus::Idle
        {
            self.spawn(self.inner.section.load());
        }
        for seat in std::iter::once(self.inner.unbound_seat.clone()).chain(self.live_seats()) {
            self.spawn(async move { seat.load().await });
        }
        self.reconcile();
    }

    fn mount_settings_refresh(&self) {
        let deps = &self.inner.deps;
        let mut disposers = Vec::new();
        let this = self.clone();
        disposers.push(
            deps.coding_tools
                .subscribe(Rc::new(move || this.reconcile())),
        );
        let this = self.clone();
        disposers.push(
            deps.preset_form
                .subscribe(Rc::new(move || this.reconcile())),
        );
        let this = self.clone();
        disposers.push(
            deps.events
                .on_settings_document_updated(Rc::new(move |ns: &str| {
                    if ns == AGENT_PRESET_SETTINGS_NS {
                        this.refresh();
                    }
                })),
        );
        let this = self.clone();
        disposers.push(
            deps.events
                .on_connection_reset(Rc::new(move || this.refresh())),
        );
        self.inner.disposers.borrow_mut().extend(disposers);
        self.reconcile();
    }

    fn seat_injected(&self, session_id: Option<SessionId>) -> SeatInjected {
        let seat = session_id
            .as_ref()
            .and_then(|id| self.inner.deps.sessions.binding(id))
            .map_or_else(
                || self.inner.unbound_seat.clone(),
                |binding| self.seat_for(binding),
            );
        let load_seat = seat.clone();
        let select_seat = seat.clone();
        let dismiss_seat = seat.clone();
        let introduced_seat = seat.clone();
        let this = self.clone();
        let unbound = session_id.is_none();
        SeatInjected {
            store: seat.store().clone(),
            developer_tools: self.inner.deps.developer_tools.clone(),
            load: Rc::new(move || {
                let seat = load_seat.clone();
                async move { seat.load().await }.boxed_local()
            }),
            select: Rc::new(move |id: String| {
                let seat = select_seat.clone();
                let this = this.clone();
                async move {
                    let from = analytics_mode(&seat.store().snapshot().current);
                    let to = analytics_mode(&id);
                    let enabled = this.inner.deps.coding_tools.get();
                    let outcome = seat.select(&id).await;
                    // A bound pick counts once the Host applies it; an unbound
                    // pick counts when staged for the next Session.
                    let accepted = outcome == AgentPresetApplyOutcome::Applied
                        || (outcome == AgentPresetApplyOutcome::Staged && unbound);
                    if let (true, Some(from), Some(to), Some(enabled)) =
                        (accepted, from, to, enabled)
                        && to != AnalyticsMode::Other
                        && from != to
                        && let Some(analytics) = (this.inner.deps.analytics)()
                    {
                        analytics.track_agent_preset_switch(from, to, enabled);
                    }
                    match outcome {
                        AgentPresetApplyOutcome::Refused(reason) => Some(reason),
                        _ => None,
                    }
                }
                .boxed_local()
            }),
            dismiss_refusal: Rc::new(move |error: &SeatError| dismiss_seat.dismiss_refusal(error)),
            introduced: Rc::new(move || introduced_seat.introduced()),
        }
    }

    fn roster_injected(&self, start_creator_draft: Option<Rc<dyn Fn()>>) -> RosterInjected {
        let controller = self.inner.controller.clone();
        RosterInjected {
            store: controller.store.clone(),
            load: Rc::new(move || {
                let controller = controller.clone();
                async move { controller.load().await }.boxed_local()
            }),
            start_creator_draft,
        }
    }

    /// Bind the conversation-scope surfaces (hero chip, header label,
    /// Add-plugin action) and the Creator entry; the disposer unbinds them and
    /// hides the section's Creator button.
    pub fn mount_conversation_scope(&self, scope: ConversationScope) -> Subscription {
        let this = self.clone();
        let workspace = scope.workspace.clone();
        let start_creator_draft: Rc<dyn Fn()> = Rc::new(move || {
            // Navigation opens another blank when the main blank lists a
            // different preset, so that blank is not staged.
            let listed = this.main_blank().and_then(|s| s.agent_preset);
            if listed.as_deref().is_none_or(|p| p == slots::CREATOR_PRESET) {
                this.main_blank_seat()
                    .unwrap_or_else(|| this.inner.unbound_seat.clone())
                    .stage(slots::CREATOR_PRESET, true);
            }
            workspace.start_session(false, slots::CREATOR_PRESET);
        });
        *self.inner.creator_draft.borrow_mut() = Some(start_creator_draft.clone());
        let this = self.clone();
        let chip = scope.slots.register(SlotRegistration {
            name: slots::HERO_CHIP,
            id: None,
            order: None,
            locale: LOCALE_NAMESPACE,
            surface: AgentPresetSurface::HeroChip(Rc::new(move |id| this.seat_injected(id))),
        });
        let this = self.clone();
        let label = scope.slots.register(SlotRegistration {
            name: slots::HEADER_ACTIONS,
            id: Some(slots::HEADER_LABEL_ID),
            order: Some(slots::HEADER_LABEL_ORDER),
            locale: LOCALE_NAMESPACE,
            surface: AgentPresetSurface::HeaderLabel(Rc::new(move || this.roster_injected(None))),
        });
        let this = self.clone();
        let create = scope.slots.inject(
            slots::ADD_PLUGIN_ACTIONS,
            Rc::new(move || {
                let this = this.clone();
                let start = start_creator_draft.clone();
                SlotRegistration {
                    name: slots::ADD_PLUGIN_ACTIONS,
                    id: Some(slots::CREATE_PLUGIN_ID),
                    order: None,
                    locale: LOCALE_NAMESPACE,
                    surface: AgentPresetSurface::CreatePlugin(Rc::new(move || {
                        this.roster_injected(Some(start.clone()))
                    })),
                }
            }),
        );
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || {
            create();
            if let Some(inner) = weak.upgrade() {
                *inner.creator_draft.borrow_mut() = None;
            }
            chip();
            label();
        })
    }

    /// Capture the exact blank Session one Settings action may update.
    fn capture_blank_session_sync(&self) -> BlankSessionSync {
        let summary = self.main_blank();
        let binding = summary
            .as_ref()
            .and_then(|s| self.inner.deps.sessions.binding(&s.id));
        let seat = binding.clone().map(|b| self.seat_for(b));
        let session_id = seat.as_ref().and_then(|s| s.blank_session_id());
        let weak = Rc::downgrade(&self.inner);
        Rc::new(move |id: String| {
            let (seat, session_id, binding) = (seat.clone(), session_id.clone(), binding.clone());
            let weak = weak.clone();
            async move {
                let (Some(seat), Some(session_id), Some(binding)) = (seat, session_id, binding)
                else {
                    return None;
                };
                let current = weak.upgrade().and_then(|inner| {
                    inner
                        .seats
                        .borrow()
                        .iter()
                        .find(|b| same_binding(&b.binding, &binding))
                        .map(|b| b.seat.clone())
                });
                if !current.is_some_and(|current| current.ptr_eq(&seat)) {
                    return None;
                }
                seat.sync_blank_session(&session_id, &id).await
            }
            .boxed_local()
        })
    }

    fn section_injected(&self) -> SectionInjected {
        let section = self.inner.section.clone();
        let (load, view, close) = (section.clone(), section.clone(), section.clone());
        let this = self.clone();
        SectionInjected {
            store: section.store().clone(),
            developer_tools: self.inner.deps.developer_tools.clone(),
            load: Rc::new(move || load.load()),
            view: Rc::new(move |id: String| {
                let section = view.clone();
                async move { section.view(&id).await }.boxed_local()
            }),
            close_view: Rc::new(move || close.close_view()),
            start_creator_draft: self.inner.creator_draft.borrow().clone(),
            make_default: Rc::new(move |id: String| {
                let section = this.inner.section.clone();
                let sync = this.capture_blank_session_sync();
                async move { section.make_default(&id, Some(sync)).await }.boxed_local()
            }),
        }
    }

    fn mount_settings_section(&self) {
        let this = self.clone();
        let stop = self.inner.deps.slots.inject(
            slots::SETTINGS_SECTION,
            Rc::new(move || {
                let label_copy = this.inner.deps.copy.clone();
                let this = this.clone();
                SlotRegistration {
                    name: slots::SETTINGS_SECTION,
                    id: Some(slots::SETTINGS_SECTION_ID),
                    order: Some(slots::SETTINGS_SECTION_ORDER),
                    locale: LOCALE_NAMESPACE,
                    surface: AgentPresetSurface::SettingsSection {
                        label: Rc::new(move || label_copy.t("nav")),
                        inject: Rc::new(move || this.section_injected()),
                    },
                }
            }),
        );
        self.inner.disposers.borrow_mut().push(stop);
    }

    /// Dispose every effect in reverse order: the section registration, the
    /// refresh subscriptions (awaiting a running correction), the locale, the
    /// Developer tools gate, then every Provider-bound seat.
    pub async fn dispose(&self) {
        self.inner.active.set(false);
        let disposers: Vec<Subscription> = self.inner.disposers.borrow_mut().drain(..).collect();
        for dispose in disposers.into_iter().rev() {
            dispose();
        }
        let pending = self.inner.reconcile_pending.borrow().clone();
        if let Some(pending) = pending {
            pending.await;
        }
        let bound: Vec<Subscription> = self
            .inner
            .seats
            .borrow_mut()
            .iter_mut()
            .filter_map(|b| b.dispose.take())
            .collect();
        for dispose in bound {
            dispose();
        }
        self.inner.seats.borrow_mut().clear();
    }
}
