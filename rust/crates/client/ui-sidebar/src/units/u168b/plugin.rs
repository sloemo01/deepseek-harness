//! Platform-neutral plugin-composition logic from `client/index.ts`.
//!
//! Rust does not have the web client's Cordis slot implementation inside this
//! crate. This module therefore keeps the exact projection, ordering,
//! equality-guard, and callback semantics here while exposing narrow host
//! facades. The GPUI/render-lane integration supplies implementations of those
//! facades; no feature-plugin APIs are imported across package boundaries.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use super::pins::PanelPins;
use crate::units::u168c::{
    INJECT, ObservableSnapshot, SidebarAnalyticsPosition, SidebarMenuClick, SidebarPanelMetadata,
    SidebarRootHooks, SidebarRootInjected, SidebarShortcutCatalogEntry,
};

use super::{panel_metadata_equal, sort_panel_metadata};

/// Type-erased options retained from a `sidebar.panellist` slot entry.
#[derive(Clone, Debug)]
pub struct PanelListRegistration {
    /// Stable main-panel identifier. Registration without an id is invalid and
    /// is filtered out before synchronization.
    pub id: Option<String>,
    /// Ordering hint; absent order is exactly zero.
    pub order: Option<i32>,
    /// Label resolved by the host at synchronization time. A thunked web label
    /// is represented by the host invoking its thunk before constructing this
    /// row, preserving locale-dependent read timing.
    pub label: Option<String>,
}

/// Snapshot-observable panel metadata store used by the composition layer.
///
/// Snapshot identity is stable between changes, matching `createSnapshotStore`.
#[derive(Clone)]
pub struct PanelMetadataStore {
    state: Arc<RwLock<PanelMetadataState>>,
}

struct PanelMetadataState {
    snapshot: Arc<Vec<SidebarPanelMetadata>>,
    listeners: HashMap<usize, Arc<dyn Fn() + Send + Sync>>,
    next_listener: usize,
}

impl PanelMetadataStore {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(PanelMetadataState {
                snapshot: Arc::new(Vec::new()),
                listeners: HashMap::new(),
                next_listener: 1,
            })),
        }
    }

    pub fn snapshot(&self) -> Arc<Vec<SidebarPanelMetadata>> {
        Arc::clone(&self.state.read().expect("panel store poisoned").snapshot)
    }

    /// Adapt this store to the slot contract's generic observable facade.
    pub fn observable(&self) -> ObservableSnapshot<Arc<Vec<SidebarPanelMetadata>>> {
        let get_source = self.clone();
        let subscribe_source = self.clone();
        ObservableSnapshot::new(
            Arc::new(move || get_source.snapshot()),
            Arc::new(move |listener| subscribe_source.subscribe(listener)),
        )
    }

    pub fn subscribe(
        &self,
        listener: Arc<dyn Fn() + Send + Sync>,
    ) -> crate::units::u168c::Subscription {
        let id = {
            let mut state = self.state.write().expect("panel store poisoned");
            let id = state.next_listener;
            state.next_listener += 1;
            state.listeners.insert(id, listener);
            id
        };
        let state = Arc::downgrade(&self.state);
        Box::new(move || {
            if let Some(state) = state.upgrade() {
                state
                    .write()
                    .expect("panel store poisoned")
                    .listeners
                    .remove(&id);
            }
        })
    }

    fn set(&self, next: Vec<SidebarPanelMetadata>) {
        let listeners = {
            let mut state = self.state.write().expect("panel store poisoned");
            state.snapshot = Arc::new(next);
            state.listeners.values().cloned().collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }
}

impl Default for PanelMetadataStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Project raw panel-list registrations into sorted sidebar metadata.
///
/// This is the exact `syncPanels` projection: `order ?? 0`, resolved label
/// falling back to the id, ascending numeric order, stable for ties.
pub fn project_panel_metadata(
    entries: impl IntoIterator<Item = PanelListRegistration>,
) -> Vec<SidebarPanelMetadata> {
    let rows = entries
        .into_iter()
        .filter_map(|entry| {
            let PanelListRegistration { id, order, label } = entry;
            id.map(|id| SidebarPanelMetadata {
                label: label.unwrap_or_else(|| id.clone()),
                id,
                order: order.unwrap_or(0),
            })
        })
        .collect();
    sort_panel_metadata(rows)
}

/// Synchronize the store and suppress publication when the projected rows are
/// unchanged. Returns whether a new snapshot was published.
pub fn sync_panel_metadata(
    store: &PanelMetadataStore,
    entries: impl IntoIterator<Item = PanelListRegistration>,
) -> bool {
    let next = project_panel_metadata(entries);
    let previous = store.snapshot();
    if panel_metadata_equal(previous.as_slice(), &next) {
        return false;
    }
    store.set(next);
    true
}

/// Layout service facade consumed by the sidebar plugin.
pub trait LayoutControls {
    fn toggle_sidebar(&self);
    fn select_panel(&self, id: &str);
}

/// Workspace navigation facade consumed by the sidebar plugin.
pub trait WorkspaceNavigation {
    fn start_session(&self, workspace_id: Option<&str>);
}

/// Optional product-analytics facade. The web plugin resolves this service
/// through `ctx.get`, so absence is valid and silently suppresses tracking.
pub trait ProductAnalytics {
    fn track_sidebar_menu_click(&self, click: &SidebarMenuClick);
}

/// Injected callback bundle equivalent to `injectProps()` in `apply`.
pub struct SidebarInjectedCallbacks<L, W, A>
where
    L: LayoutControls,
    W: WorkspaceNavigation,
    A: ProductAnalytics,
{
    pub layout: Arc<L>,
    pub workspace: Arc<W>,
    pub analytics: Option<Arc<A>>,
}

impl<L, W, A> SidebarInjectedCallbacks<L, W, A>
where
    L: LayoutControls,
    W: WorkspaceNavigation,
    A: ProductAnalytics,
{
    /// Starts a session through the workspace navigator without catching or
    /// remapping failures, exactly like the injected TypeScript closure.
    pub fn start_session(&self, workspace_id: Option<&str>) {
        self.workspace.start_session(workspace_id);
    }

    pub fn toggle_sidebar(&self) {
        self.layout.toggle_sidebar();
    }

    pub fn select_panel(&self, id: &str) {
        self.layout.select_panel(id);
    }

    /// Product analytics are deliberately optional and fire synchronously in
    /// the click handler before selection at the call sites that use the
    /// reducer action.
    pub fn track_entry_click(&self, click: &SidebarMenuClick) {
        if let Some(analytics) = &self.analytics {
            analytics.track_sidebar_menu_click(click);
        }
    }
}

impl<L, W, A> SidebarInjectedCallbacks<L, W, A>
where
    L: LayoutControls + 'static,
    W: WorkspaceNavigation + 'static,
    A: ProductAnalytics + 'static,
{
    /// Assemble the exact injected callback share handed to both `sidebar` and
    /// `shell.leading`. The same service closure identities back every value.
    pub fn root_injected(
        &self,
        panel_pins: &PanelPins,
        hooks: SidebarRootHooks,
    ) -> SidebarRootInjected {
        let workspace = Arc::clone(&self.workspace);
        let layout_toggle = Arc::clone(&self.layout);
        let layout_select = Arc::clone(&self.layout);
        let analytics = self.analytics.clone();
        let pins = panel_pins.clone();
        SidebarRootInjected {
            start_session: std::rc::Rc::new(move |workspace_id| {
                workspace.start_session(workspace_id.as_deref());
            }),
            toggle_sidebar: std::rc::Rc::new(move || {
                layout_toggle.toggle_sidebar();
            }),
            select_panel: std::rc::Rc::new(move |id| {
                layout_select.select_panel(&id);
            }),
            set_pinned: std::rc::Rc::new(move |id, pinned| {
                pins.set_pinned(&id, pinned);
            }),
            track_entry_click: std::rc::Rc::new(move |click| {
                if let Some(analytics) = &analytics {
                    analytics.track_sidebar_menu_click(&click);
                }
            }),
            hooks,
        }
    }
}

/// Assemble the private observable hook compartment in the exact source shape.
pub fn root_hooks(
    panels: &PanelMetadataStore,
    shortcuts: ObservableSnapshot<Arc<Vec<SidebarShortcutCatalogEntry>>>,
    entry_pins: &super::pins::PanelPinSnapshot,
    entry_actions: ObservableSnapshot<bool>,
) -> SidebarRootHooks {
    SidebarRootHooks {
        panels: panels.observable(),
        shortcuts,
        entry_pins: entry_pins.observable(),
        entry_actions,
    }
}

/// Static registration plan consumed by a GPUI slot host. The order of rows is
/// part of the oracle because factory registration order is iteration order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRegistrationPlan {
    pub locale_namespace: &'static str,
    pub inject: [&'static str; 5],
    pub factory_names: [&'static str; 2],
    pub sidebar_child_slots: Vec<&'static str>,
    /// Effect labels in their exact registration order before slot injection.
    pub effect_order: [&'static str; 3],
    pub registers_shell_leading: bool,
}

/// Registration facts that can be asserted by host integration tests before
/// real slot machinery is attached.
pub fn registration_plan() -> SidebarRegistrationPlan {
    use crate::units::u168c::{
        BRAND_MARK_SLOT, BRAND_NAME_SLOT, FOOTER_ACTION_SLOT, PANEL_ACTIONS_SLOT,
        PANEL_ICON_FACTORY, PANEL_TRAILING_FACTORY, SESSION_ACTION_SLOT, SETTINGS_SLOT,
        TOGGLE_BADGE_SLOT, WORKSPACES_SLOT,
    };
    SidebarRegistrationPlan {
        locale_namespace: crate::units::u168c::LOCALE_NAMESPACE,
        inject: INJECT,
        factory_names: [PANEL_ICON_FACTORY, PANEL_TRAILING_FACTORY],
        effect_order: [
            "ui-sidebar: dictionaries",
            "ui-sidebar: panel entries",
            "ui-sidebar: panel labels",
        ],
        sidebar_child_slots: vec![
            BRAND_MARK_SLOT,
            BRAND_NAME_SLOT,
            TOGGLE_BADGE_SLOT,
            PANEL_ACTIONS_SLOT,
            WORKSPACES_SLOT,
            SETTINGS_SLOT,
            FOOTER_ACTION_SLOT,
            SESSION_ACTION_SLOT,
        ],
        registers_shell_leading: true,
    }
}

/// Construct a click descriptor with the exact attribute shape emitted by the
/// shell. `entry` is omitted unless the panel is an official entry.
pub fn menu_click(id: &str, position: SidebarAnalyticsPosition) -> Option<SidebarMenuClick> {
    super::official_entry(id).map(|menu_name| SidebarMenuClick {
        menu_name,
        position: Some(position),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, order: Option<i32>, label: Option<&str>) -> PanelListRegistration {
        PanelListRegistration {
            id: Some(id.to_string()),
            order,
            label: label.map(str::to_string),
        }
    }

    #[test]
    fn projects_defaults_labels_fallback_and_stable_order() {
        let projected = project_panel_metadata(vec![
            row("later", Some(2), None),
            row("first", None, Some("First")),
            row("tie-b", Some(1), None),
            row("tie-a", Some(1), None),
        ]);
        assert_eq!(
            projected
                .iter()
                .map(|panel| (panel.id.as_str(), panel.order, panel.label.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("first", 0, "First"),
                ("tie-b", 1, "tie-b"),
                ("tie-a", 1, "tie-a"),
                ("later", 2, "later"),
            ]
        );
    }

    #[test]
    fn sync_suppresses_equal_snapshots_and_notifies_real_changes() {
        let store = PanelMetadataStore::new();
        let notifications = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&notifications);
        let _subscription = store.subscribe(Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        assert!(sync_panel_metadata(
            &store,
            vec![row("plugins", None, None)]
        ));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 1);
        let snapshot = store.snapshot();
        assert!(!sync_panel_metadata(
            &store,
            vec![row("plugins", Some(0), Some("plugins"))]
        ));
        assert!(Arc::ptr_eq(&snapshot, &store.snapshot()));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(sync_panel_metadata(
            &store,
            vec![row("schedules", None, None)]
        ));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn panel_store_subscription_disposer_removes_listener() {
        let store = PanelMetadataStore::new();
        let notifications = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&notifications);
        let subscription = store.subscribe(Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        assert!(sync_panel_metadata(
            &store,
            vec![row("plugins", None, None)]
        ));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 1);
        subscription();
        assert!(sync_panel_metadata(
            &store,
            vec![row("schedules", None, None)]
        ));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn injected_callbacks_forward_without_rewriting() {
        use std::sync::Mutex as SyncMutex;

        struct Layout(SyncMutex<Vec<String>>);
        impl LayoutControls for Layout {
            fn toggle_sidebar(&self) {
                self.0.lock().unwrap().push("toggle".into());
            }
            fn select_panel(&self, id: &str) {
                self.0.lock().unwrap().push(format!("select:{id}"));
            }
        }
        struct Workspace(SyncMutex<Vec<Option<String>>>);
        impl WorkspaceNavigation for Workspace {
            fn start_session(&self, workspace_id: Option<&str>) {
                self.0
                    .lock()
                    .unwrap()
                    .push(workspace_id.map(str::to_string));
            }
        }
        struct Analytics(SyncMutex<Vec<SidebarMenuClick>>);
        impl ProductAnalytics for Analytics {
            fn track_sidebar_menu_click(&self, click: &SidebarMenuClick) {
                self.0.lock().unwrap().push(*click);
            }
        }

        let layout = Arc::new(Layout(SyncMutex::new(Vec::new())));
        let workspace = Arc::new(Workspace(SyncMutex::new(Vec::new())));
        let analytics = Arc::new(Analytics(SyncMutex::new(Vec::new())));
        let callbacks = SidebarInjectedCallbacks {
            layout: Arc::clone(&layout),
            workspace: Arc::clone(&workspace),
            analytics: Some(Arc::clone(&analytics)),
        };
        let panels = PanelMetadataStore::new();
        let pins = super::super::pins::create_panel_pins();
        let hooks = root_hooks(
            &panels,
            ObservableSnapshot::new(
                Arc::new(|| Arc::new(Vec::new())),
                Arc::new(|_| Box::new(|| {})),
            ),
            &pins.unpinned,
            ObservableSnapshot::new(Arc::new(|| false), Arc::new(|_| Box::new(|| {}))),
        );
        let injected = callbacks.root_injected(&pins, hooks);
        (injected.start_session)(Some("workspace-1".to_string()));
        (injected.toggle_sidebar)();
        (injected.select_panel)("plugins".to_string());
        (injected.set_pinned)("notes".to_string(), false);
        (injected.track_entry_click)(SidebarMenuClick {
            menu_name: crate::units::u168c::SidebarAnalyticsEntry::Plugin,
            position: Some(SidebarAnalyticsPosition::Sidebar),
        });
        assert_eq!(
            workspace.0.lock().unwrap().as_slice(),
            [Some("workspace-1".to_string())]
        );
        assert_eq!(
            layout.0.lock().unwrap().as_slice(),
            ["toggle", "select:plugins"]
        );
        assert_eq!(pins.unpinned.get_snapshot().as_slice(), ["notes"]);
        assert_eq!(analytics.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn registration_plan_matches_source_order() {
        let plan = registration_plan();
        assert_eq!(plan.locale_namespace, "sidebar");
        assert_eq!(
            plan.inject,
            ["slots", "layout", "uiWorkspace", "locale", "shortcuts"]
        );
        assert_eq!(
            plan.factory_names,
            ["sidebar.panel.icon", "sidebar.panel.trailing"]
        );
        assert_eq!(
            plan.sidebar_child_slots,
            vec![
                "sidebar.brand.mark",
                "sidebar.brand.name",
                "sidebar.toggle.badge",
                "sidebar.panellist.actions",
                "sidebar.workspaces",
                "sidebar.settings",
                "sidebar.footer.action",
                "sidebar.session.action",
            ]
        );
        assert_eq!(
            plan.effect_order,
            [
                "ui-sidebar: dictionaries",
                "ui-sidebar: panel entries",
                "ui-sidebar: panel labels",
            ]
        );
        assert!(plan.registers_shell_leading);
    }

    #[test]
    fn analytics_click_omits_unofficial_entries() {
        assert_eq!(
            menu_click("plugins", SidebarAnalyticsPosition::Sidebar),
            Some(SidebarMenuClick {
                menu_name: crate::units::u168c::SidebarAnalyticsEntry::Plugin,
                position: Some(SidebarAnalyticsPosition::Sidebar),
            })
        );
        assert_eq!(
            menu_click("third-party", SidebarAnalyticsPosition::SidebarMore),
            None
        );
    }
}
