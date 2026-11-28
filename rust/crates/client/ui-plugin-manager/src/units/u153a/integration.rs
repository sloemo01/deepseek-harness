//! Registration and Host-event lifecycle shared by Plugins, Settings, and the shell overlay.

use std::{cell::RefCell, rc::Rc};

use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::Locale;

pub use super::super::u159a::NS;
pub const PANEL_ID: &str = "plugins";
pub const ACCESS_ENDPOINT: &str = "pluginManager/listBundles";
pub const INSTALLED_TAB: &str = "installed";
pub const REFRESH_TOAST_ID: &str = "plugin-manager.refresh-toast";
pub const SETTINGS_ORDER: i32 = 15;
pub const SIDEBAR_ORDER: i32 = 0;

pub const CLIENT_INJECT: &[&str] = &[
    "slots",
    "locale",
    "remote",
    "remote.pluginManager",
    "remote.pluginInventory",
    "remote.pluginRegistryProbe",
    "configForms",
    "layout",
    "remoteAccess",
    "modules",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    List,
    Keyed,
}

/// Child registrations of the keyed main panel. Every child is root-scoped.
pub const ROOT_SLOTS: &[(&str, SlotKind)] = &[
    ("plugins.add.actions", SlotKind::List),
    ("plugins.tab", SlotKind::List),
    ("plugins.item", SlotKind::List),
    ("plugins.bundle.activation", SlotKind::Keyed),
    ("plugins.bundle.config", SlotKind::Keyed),
    ("plugins.row.config", SlotKind::Keyed),
    ("plugins.detail.actions", SlotKind::List),
    ("plugins.detail.badge", SlotKind::List),
    ("plugins.detail.section", SlotKind::List),
];

/// An effect that is removed when its scope ends.
pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    pub fn new(dispose: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(dispose)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

/// Navigation state shared by the main panel and the pluginNavigation service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginsView {
    List,
    More,
    Package {
        name: String,
        from_more: bool,
        return_tab: Option<String>,
    },
    Item {
        id: String,
    },
    Row {
        name: String,
        row_id: String,
        from_more: bool,
        return_tab: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationState {
    pub view: PluginsView,
    pub tab: String,
}

impl Default for NavigationState {
    fn default() -> Self {
        Self {
            view: PluginsView::List,
            tab: INSTALLED_TAB.into(),
        }
    }
}

/// Names retain their original payload contracts. Typed remotes can decode the JSON before forwarding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginEvent {
    Changed,
    InstallLog,
    InstallState,
    UpdateState,
    ConnectionReset,
}

impl PluginEvent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Changed => "plugin-manager/changed",
            Self::InstallLog => "plugin-manager/install-log",
            Self::InstallState => "plugin-manager/install-state",
            Self::UpdateState => "plugin-manager/update-state",
            Self::ConnectionReset => "connection/reset",
        }
    }
}

pub const HOST_EVENTS: [PluginEvent; 5] = [
    PluginEvent::Changed,
    PluginEvent::InstallLog,
    PluginEvent::InstallState,
    PluginEvent::UpdateState,
    PluginEvent::ConnectionReset,
];

/// Operations supplied by the sibling manager controller and native client-module owner.
pub trait PluginManager {
    fn reset_details(&self);
    fn is_idle(&self) -> bool;
    fn load(&self);
    fn on_install_log(&self, payload: Value);
    fn on_install_state(&self, payload: Value);
    fn on_update_state(&self, payload: Value);
    fn bundle_changing(&self, package: &str) -> bool;
    fn observe_bundle(&self, package: &str, listener: Rc<dyn Fn()>) -> Subscription;
    fn retry_client_entries(&self);
    fn dispose(&self);
}

/// Native shell methods for registration and navigation. Observers run on the UI thread.
pub trait PluginsRuntime {
    /// Register all eight dictionaries for the namespace using the supplied lookup.
    fn register_locale(
        &self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Subscription;
    fn provide_plugin_changes(&self, manager: Rc<dyn PluginManager>) -> Subscription;
    /// Subscribe and deliver the current permission immediately.
    fn observe_access(&self, endpoint: &'static str, listener: Rc<dyn Fn(bool)>) -> Subscription;
    fn observe_host(&self, event: PluginEvent, listener: Rc<dyn Fn(Value)>) -> Subscription;
    fn observe_panel(&self, listener: Rc<dyn Fn(Option<&str>)>) -> Subscription;
    fn select_panel(&self, id: &'static str);
    fn close_settings(&self);
    fn navigation_changed(&self);
    fn register_shell_overlay(
        &self,
        id: &'static str,
        manager: Rc<dyn PluginManager>,
    ) -> Subscription;
    fn register_main(
        &self,
        id: &'static str,
        slots: &'static [(&'static str, SlotKind)],
        navigation: Rc<PluginNavigation>,
        manager: Rc<dyn PluginManager>,
    ) -> Subscription;
    fn provide_plugin_navigation(&self, navigation: Rc<PluginNavigation>) -> Subscription;
    fn register_settings(&self, id: &'static str, order: i32, select: Rc<dyn Fn()>)
    -> Subscription;
    fn register_sidebar(&self, id: &'static str, order: i32) -> Subscription;
}

/// Registration-owned tab and view. Selecting this panel leaves the active Session untouched.
pub struct PluginNavigation {
    runtime: Rc<dyn PluginsRuntime>,
    state: RefCell<NavigationState>,
}

impl PluginNavigation {
    pub fn snapshot(&self) -> NavigationState {
        self.state.borrow().clone()
    }

    pub fn set_view(&self, view: PluginsView) {
        let changed = {
            let mut state = self.state.borrow_mut();
            if state.view == view {
                false
            } else {
                state.view = view;
                true
            }
        };
        if changed {
            self.runtime.navigation_changed();
        }
    }

    pub fn set_tab(&self, tab: String) {
        let changed = {
            let mut state = self.state.borrow_mut();
            if state.tab == tab {
                false
            } else {
                state.tab = tab;
                true
            }
        };
        if changed {
            self.runtime.navigation_changed();
        }
    }

    pub fn open_list(&self) {
        self.open_installed(PluginsView::List);
    }

    pub fn open_bundle(&self, package: String) {
        self.open_installed(PluginsView::Package {
            name: package,
            from_more: false,
            return_tab: None,
        });
    }

    pub fn select_settings_link(&self) {
        self.runtime.close_settings();
        self.open_list();
    }

    fn open_installed(&self, view: PluginsView) {
        self.runtime.select_panel(PANEL_ID);
        self.set_tab(INSTALLED_TAB.into());
        self.set_view(view);
    }
}

fn refresh(manager: &dyn PluginManager) {
    manager.reset_details();
    if !manager.is_idle() {
        manager.load();
    }
}

/// Access-scoped effects and a token that blocks callbacks queued before access was revoked.
struct AccessScope {
    _gate: Rc<()>,
    _subscriptions: Vec<Subscription>,
}

impl AccessScope {
    fn open(
        runtime: &Rc<dyn PluginsRuntime>,
        manager: &Rc<dyn PluginManager>,
        gate: Rc<()>,
    ) -> Self {
        refresh(manager.as_ref());
        let mut subscriptions = Vec::new();
        for event in HOST_EVENTS {
            let manager = manager.clone();
            let gate = Rc::downgrade(&gate);
            subscriptions.push(runtime.observe_host(
                event,
                Rc::new(move |payload| {
                    if gate.upgrade().is_none() {
                        return;
                    }
                    match event {
                        PluginEvent::Changed | PluginEvent::ConnectionReset => {
                            refresh(manager.as_ref())
                        }
                        PluginEvent::InstallLog => manager.on_install_log(payload),
                        PluginEvent::InstallState => manager.on_install_state(payload),
                        PluginEvent::UpdateState => manager.on_update_state(payload),
                    }
                }),
            ));
        }
        subscriptions.push(runtime.register_shell_overlay(REFRESH_TOAST_ID, manager.clone()));
        let navigation = Rc::new(PluginNavigation {
            runtime: runtime.clone(),
            state: RefCell::default(),
        });
        subscriptions.push(runtime.register_main(
            PANEL_ID,
            ROOT_SLOTS,
            navigation.clone(),
            manager.clone(),
        ));
        let observed_navigation = navigation.clone();
        let panel_gate = Rc::downgrade(&gate);
        subscriptions.push(runtime.observe_panel(Rc::new(move |active| {
            if panel_gate.strong_count() != 0 && active != Some(PANEL_ID) {
                observed_navigation.set_view(PluginsView::List);
            }
        })));
        subscriptions.push(runtime.provide_plugin_navigation(navigation.clone()));
        let settings_gate = Rc::downgrade(&gate);
        subscriptions.push(runtime.register_settings(
            PANEL_ID,
            SETTINGS_ORDER,
            Rc::new(move || {
                if settings_gate.strong_count() != 0 {
                    navigation.select_settings_link();
                }
            }),
        ));
        subscriptions.push(runtime.register_sidebar(PANEL_ID, SIDEBAR_ORDER));
        Self {
            _gate: gate,
            _subscriptions: subscriptions,
        }
    }
}

/// Owns the locale, pluginChanges, and access observer for the lifetime of the client plugin.
pub struct PluginsIntegration {
    access: Option<Subscription>,
    scope: Rc<RefCell<Option<AccessScope>>>,
    lifetime: Vec<Subscription>,
    manager: Rc<dyn PluginManager>,
}

impl PluginsIntegration {
    pub fn mount(runtime: Rc<dyn PluginsRuntime>, manager: Rc<dyn PluginManager>) -> Self {
        let lifetime = vec![
            runtime.register_locale(NS, super::locale::lookup),
            runtime.provide_plugin_changes(manager.clone()),
        ];
        let scope: Rc<RefCell<Option<AccessScope>>> = Rc::default();
        let subscriber = Rc::downgrade(&scope);
        let observed_manager = manager.clone();
        let observed_runtime = runtime.clone();
        let access = runtime.observe_access(
            ACCESS_ENDPOINT,
            Rc::new(move |allowed| {
                let Some(scope) = subscriber.upgrade() else {
                    return;
                };
                if allowed && scope.borrow().is_none() {
                    let gate = Rc::new(());
                    scope.replace(Some(AccessScope::open(
                        &observed_runtime,
                        &observed_manager,
                        gate,
                    )));
                } else if !allowed {
                    let revoked = scope.take();
                    drop(revoked);
                }
            }),
        );
        Self {
            access: Some(access),
            scope,
            lifetime,
            manager,
        }
    }
}

impl Drop for PluginsIntegration {
    fn drop(&mut self) {
        self.access.take();
        let revoked = self.scope.take();
        drop(revoked);
        self.lifetime.clear();
        self.manager.dispose();
    }
}
