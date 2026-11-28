//! Plugin body (`src/client/index.ts`) expressed against narrow host-service traits.
//!
//! The Rust client shell supplies implementations of these traits over its locale,
//! slot, Plugins-navigation, Workspace, and optional analytics services. Keeping the
//! adaptation here preserves the browser plugin's registration lifetime, dynamic
//! service presence, event ordering, and Creator-draft request without coupling this
//! unit to a particular shell assembly.

use std::cell::RefCell;
use std::rc::Rc;

use dsh_ui_prelude::Locale;
use dsh_ui_prelude::serde_json::{Value, json};

use super::store::{Disposer, SnapshotStore};
use super::{Region, copy};

/// Required browser services (`inject`), in declaration order.
pub const INJECT: [&str; 3] = ["slots", "locale", "uiWorkspace"];
/// Locale namespace registered by the plugin.
pub const LOCALE_NAMESPACE: &str = "entryCustomization";
/// Registration id shared by all three region contributions.
pub const REGISTRATION_ID: &str = "entry-customization";
/// Product analytics event emitted by the two footer rows.
pub const MORE_MENU_ITEM_CLICK: &str = "more_menu_item_click";
/// Creator preset used for the unsent draft.
pub const CREATOR_PRESET: &str = "cordis";

/// Exact region slot order used by `apply`.
pub const REGIONS: [Region; 3] = [Region::Sidebar, Region::Conversation, Region::Rightbar];

/// The Host companion (`src/index.ts`) is intentionally inert.
pub fn host_apply() {}

/// Locale service boundary. The adapter registers every dictionary exposed by
/// [`copy::lookup`] under `entryCustomization` for the plugin lifetime.
pub trait LocaleRegistry {
    fn register(
        &self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Disposer;
}

/// The bound `t` function. It resolves the prompt in the active locale when the
/// row is activated, matching the locale service's late-binding behavior.
pub trait EntryCopy {
    fn translate(&self, key: &str) -> String;
}

/// Fixed-locale copy implementation useful to adapters and tests.
pub struct FixedEntryCopy(pub Locale);

impl EntryCopy for FixedEntryCopy {
    fn translate(&self, key: &str) -> String {
        copy::message(self.0, key).to_owned()
    }
}

/// Plugins-page navigation service (`pluginNavigation`).
pub trait PluginNavigation {
    fn open_list(&self);
}

/// Injection scope for the optional Plugins-navigation service.
///
/// An adapter invokes `effect` whenever `pluginNavigation` becomes available. The
/// returned cleanup runs when that service scope is withdrawn; disposing the
/// returned subscription removes the injection hook and runs any live cleanup.
pub trait PluginNavigationScopes {
    fn on_scope(&self, effect: Rc<dyn Fn() -> Disposer>) -> Disposer;
}

/// Workspace service boundary (`uiWorkspace`).
pub trait WorkspaceNavigation {
    /// `startSession(session, options)`; the entry-customization action always
    /// passes `None` for the JavaScript `undefined` first argument.
    fn start_session(&self, session: Option<&str>, options: StartSessionOptions);
}

/// `whenDraftExists` values understood by Workspace draft preparation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftExists {
    Append,
}

impl DraftExists {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
        }
    }
}

/// Exact options object sent to Workspace for the Creator draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartSessionOptions {
    pub agent_preset: String,
    pub prompt: String,
    pub when_draft_exists: DraftExists,
}

/// Optional product analytics service boundary.
pub trait ProductAnalytics {
    fn track(&self, event: &str, properties: Value);
}

/// Reactive facts exposed through the injected `hooks` compartment.
#[derive(Clone)]
pub struct EntryMenuHooks {
    pub plugin_navigation: SnapshotStore<bool>,
}

/// Injected face of one region registration (`EntryMenuInjected`).
#[derive(Clone)]
pub struct EntryMenuInjected {
    pub region: Region,
    pub hooks: EntryMenuHooks,
    pub browse_plugins: Rc<dyn Fn()>,
    pub create_plugin: Rc<dyn Fn()>,
}

/// Component identity carried by the registration. There is one source component,
/// but keeping it explicit prevents the shell adapter from confusing these rows
/// with another contribution to the same list slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryMenuSurface {
    EntryMenuContent,
}

/// One slot registration.
#[derive(Clone)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub id: &'static str,
    pub locale: &'static str,
    pub surface: EntryMenuSurface,
    pub inject: Rc<dyn Fn() -> EntryMenuInjected>,
}

/// Slot service boundary. Implementations reproduce `slots.inject`: whenever the
/// named slot is declared, evaluate the factory, register the returned contribution,
/// and withdraw it when that declaration or this injection ends.
pub trait SlotRegistry {
    fn inject(&self, name: &'static str, factory: Rc<dyn Fn() -> SlotRegistration>) -> Disposer;
}

/// Root services consumed by the browser plugin.
#[derive(Clone)]
pub struct EntryCustomizationDeps {
    pub slots: Rc<dyn SlotRegistry>,
    pub locale_registry: Rc<dyn LocaleRegistry>,
    pub copy: Rc<dyn EntryCopy>,
    pub plugin_navigation_scopes: Rc<dyn PluginNavigationScopes>,
    /// `ctx.get('pluginNavigation')`, resolved only when the row is activated.
    pub plugin_navigation: Rc<dyn Fn() -> Option<Rc<dyn PluginNavigation>>>,
    pub workspace: Rc<dyn WorkspaceNavigation>,
    /// `ctx.get('productAnalytics')`, resolved only when the row is activated.
    pub analytics: Rc<dyn Fn() -> Option<Rc<dyn ProductAnalytics>>>,
}

/// Mounted browser plugin. [`EntryCustomizationPlugin::dispose`] withdraws the
/// registrations and the locale namespace, and turns off navigation presence.
pub struct EntryCustomizationPlugin {
    disposers: RefCell<Vec<Disposer>>,
    navigation_presence: SnapshotStore<bool>,
    active: std::cell::Cell<bool>,
}

impl EntryCustomizationPlugin {
    /// Mount the client plugin (`apply(ctx)`).
    pub fn apply(deps: EntryCustomizationDeps) -> Self {
        let navigation_presence = SnapshotStore::new(false);
        let mut disposers = vec![
            deps.locale_registry
                .register(LOCALE_NAMESPACE, copy::lookup),
        ];

        let presence = navigation_presence.clone();
        let effect = Rc::new(move || {
            presence.set(true);
            let cleanup_presence = presence.clone();
            Box::new(move || cleanup_presence.set(false)) as Disposer
        });
        disposers.push(deps.plugin_navigation_scopes.on_scope(effect));

        for region in REGIONS {
            let navigation_presence = navigation_presence.clone();
            let copy = deps.copy.clone();
            let workspace = deps.workspace.clone();
            let plugin_navigation = deps.plugin_navigation.clone();
            let analytics = deps.analytics.clone();
            let factory = Rc::new(move || {
                let injected = injected_face(
                    region,
                    navigation_presence.clone(),
                    copy.clone(),
                    workspace.clone(),
                    plugin_navigation.clone(),
                    analytics.clone(),
                );
                SlotRegistration {
                    name: region.slot(),
                    id: REGISTRATION_ID,
                    locale: LOCALE_NAMESPACE,
                    surface: EntryMenuSurface::EntryMenuContent,
                    inject: Rc::new(move || injected.clone()),
                }
            });
            disposers.push(deps.slots.inject(region.slot(), factory));
        }

        Self {
            disposers: RefCell::new(disposers),
            navigation_presence,
            active: std::cell::Cell::new(true),
        }
    }

    /// Presence fact exposed to every registration's `hooks.pluginNavigation`.
    pub fn navigation_presence(&self) -> SnapshotStore<bool> {
        self.navigation_presence.clone()
    }

    /// Reverse every effect owned by the plugin. Repeated disposal is inert.
    pub fn dispose(&self) {
        if !self.active.replace(false) {
            return;
        }
        let mut disposers = self.disposers.borrow_mut();
        while let Some(dispose) = disposers.pop() {
            dispose();
        }
    }
}

impl Drop for EntryCustomizationPlugin {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn injected_face(
    region: Region,
    presence: SnapshotStore<bool>,
    copy: Rc<dyn EntryCopy>,
    workspace: Rc<dyn WorkspaceNavigation>,
    plugin_navigation: Rc<dyn Fn() -> Option<Rc<dyn PluginNavigation>>>,
    analytics: Rc<dyn Fn() -> Option<Rc<dyn ProductAnalytics>>>,
) -> EntryMenuInjected {
    let browse_analytics = analytics.clone();
    let browse_navigation = plugin_navigation.clone();
    let browse_plugins = Rc::new(move || {
        if let Some(service) = browse_analytics() {
            service.track(
                MORE_MENU_ITEM_CLICK,
                json!({ "region": region.analytics(), "action": "browse_plugins" }),
            );
        }
        if let Some(service) = browse_navigation() {
            service.open_list();
        }
    });

    let create_plugins = Rc::new(move || {
        if let Some(service) = analytics() {
            service.track(
                MORE_MENU_ITEM_CLICK,
                json!({ "region": region.analytics(), "action": "create_plugin" }),
            );
        }
        workspace.start_session(
            None,
            StartSessionOptions {
                agent_preset: CREATOR_PRESET.to_owned(),
                prompt: copy.translate(region.prompt_key()),
                when_draft_exists: DraftExists::Append,
            },
        );
    });

    EntryMenuInjected {
        region,
        hooks: EntryMenuHooks {
            plugin_navigation: presence,
        },
        browse_plugins,
        create_plugin: create_plugins,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Locales {
        registrations: Rc<RefCell<Vec<&'static str>>>,
    }

    impl LocaleRegistry for Locales {
        fn register(
            &self,
            namespace: &'static str,
            lookup: fn(Locale, &str) -> Option<&'static str>,
        ) -> Disposer {
            assert_eq!(lookup(Locale::En, "create"), Some("Create your plugin"));
            self.registrations.borrow_mut().push(namespace);
            let registrations = self.registrations.clone();
            Box::new(move || {
                registrations
                    .borrow_mut()
                    .retain(|registered| *registered != namespace);
            })
        }
    }

    struct Slots {
        registrations: Rc<RefCell<Vec<SlotRegistration>>>,
    }

    impl SlotRegistry for Slots {
        fn inject(
            &self,
            name: &'static str,
            factory: Rc<dyn Fn() -> SlotRegistration>,
        ) -> Disposer {
            let registration = factory();
            assert_eq!(registration.name, name);
            self.registrations.borrow_mut().push(registration);
            let registrations = self.registrations.clone();
            Box::new(move || {
                registrations
                    .borrow_mut()
                    .retain(|registered| registered.name != name);
            })
        }
    }

    struct NavigationScopes {
        effect: Rc<RefCell<Option<Rc<dyn Fn() -> Disposer>>>>,
        cleanup: Rc<RefCell<Option<Disposer>>>,
    }

    impl NavigationScopes {
        fn present(&self) {
            let effect = self.effect.borrow().clone().unwrap();
            let cleanup = effect();
            *self.cleanup.borrow_mut() = Some(cleanup);
        }

        fn withdraw(&self) {
            if let Some(cleanup) = self.cleanup.borrow_mut().take() {
                cleanup();
            }
        }
    }

    impl PluginNavigationScopes for NavigationScopes {
        fn on_scope(&self, effect: Rc<dyn Fn() -> Disposer>) -> Disposer {
            *self.effect.borrow_mut() = Some(effect);
            let effect = self.effect.clone();
            let cleanup = self.cleanup.clone();
            Box::new(move || {
                if let Some(dispose) = cleanup.borrow_mut().take() {
                    dispose();
                }
                effect.borrow_mut().take();
            })
        }
    }

    struct Navigation {
        calls: Rc<RefCell<Vec<&'static str>>>,
    }

    impl PluginNavigation for Navigation {
        fn open_list(&self) {
            self.calls.borrow_mut().push("openList");
        }
    }

    struct Workspace {
        calls: Rc<RefCell<Vec<(Option<String>, StartSessionOptions)>>>,
    }

    impl WorkspaceNavigation for Workspace {
        fn start_session(&self, session: Option<&str>, options: StartSessionOptions) {
            self.calls
                .borrow_mut()
                .push((session.map(str::to_owned), options));
        }
    }

    struct Analytics {
        calls: Rc<RefCell<Vec<(String, Value)>>>,
    }

    impl ProductAnalytics for Analytics {
        fn track(&self, event: &str, properties: Value) {
            self.calls.borrow_mut().push((event.to_owned(), properties));
        }
    }

    struct Harness {
        slots: Rc<Slots>,
        locales: Rc<RefCell<Vec<&'static str>>>,
        scopes: Rc<NavigationScopes>,
        navigation_calls: Rc<RefCell<Vec<&'static str>>>,
        workspace_calls: Rc<RefCell<Vec<(Option<String>, StartSessionOptions)>>>,
        analytics_calls: Rc<RefCell<Vec<(String, Value)>>>,
        analytics_present: Rc<Cell<bool>>,
        navigation_present: Rc<Cell<bool>>,
        plugin: EntryCustomizationPlugin,
    }

    fn mount(language: Locale) -> Harness {
        let slots = Rc::new(Slots {
            registrations: Rc::new(RefCell::new(Vec::new())),
        });
        let locale_registrations = Rc::new(RefCell::new(Vec::new()));
        let scopes = Rc::new(NavigationScopes {
            effect: Rc::new(RefCell::new(None)),
            cleanup: Rc::new(RefCell::new(None)),
        });
        let navigation_calls = Rc::new(RefCell::new(Vec::new()));
        let workspace_calls = Rc::new(RefCell::new(Vec::new()));
        let analytics_calls = Rc::new(RefCell::new(Vec::new()));
        let analytics_present = Rc::new(Cell::new(true));
        let navigation_present = Rc::new(Cell::new(true));
        let navigation = Navigation {
            calls: navigation_calls.clone(),
        };
        let navigation: Rc<dyn PluginNavigation> = Rc::new(navigation);
        let workspace = Workspace {
            calls: workspace_calls.clone(),
        };
        let analytics = Analytics {
            calls: analytics_calls.clone(),
        };
        let analytics: Rc<dyn ProductAnalytics> = Rc::new(analytics);
        let analytics_presence = analytics_present.clone();
        let navigation_presence = navigation_present.clone();
        let plugin = EntryCustomizationPlugin::apply(EntryCustomizationDeps {
            slots: slots.clone(),
            locale_registry: Rc::new(Locales {
                registrations: locale_registrations.clone(),
            }),
            copy: Rc::new(FixedEntryCopy(language)),
            plugin_navigation_scopes: scopes.clone(),
            plugin_navigation: Rc::new(move || {
                navigation_presence.get().then(|| navigation.clone())
            }),
            workspace: Rc::new(workspace),
            analytics: Rc::new(move || analytics_presence.get().then(|| analytics.clone())),
        });
        Harness {
            slots,
            locales: locale_registrations,
            scopes,
            navigation_calls,
            workspace_calls,
            analytics_calls,
            analytics_present,
            navigation_present,
            plugin,
        }
    }

    fn registration(harness: &Harness, region: Region) -> SlotRegistration {
        harness
            .slots
            .registrations
            .borrow()
            .iter()
            .find(|registration| registration.name == region.slot())
            .cloned()
            .unwrap()
    }

    #[test]
    fn apply_registers_locale_and_one_row_set_for_each_region_in_order() {
        let harness = mount(Locale::En);
        assert_eq!(*harness.locales.borrow(), vec![LOCALE_NAMESPACE]);
        let names: Vec<_> = harness
            .slots
            .registrations
            .borrow()
            .iter()
            .map(|registration| {
                assert_eq!(registration.id, REGISTRATION_ID);
                assert_eq!(registration.locale, LOCALE_NAMESPACE);
                registration.name
            })
            .collect();
        assert_eq!(
            names,
            REGIONS.map(|region| region.slot()),
            "registrations retain the source region order"
        );
    }

    #[test]
    fn navigation_presence_follows_service_scope_mount_and_withdrawal() {
        let harness = mount(Locale::En);
        assert!(!*harness.plugin.navigation_presence().snapshot());
        harness.scopes.present();
        assert!(*harness.plugin.navigation_presence().snapshot());
        let injected = (registration(&harness, Region::Sidebar).inject)();
        assert!(Rc::ptr_eq(
            &injected.hooks.plugin_navigation.snapshot(),
            &harness.plugin.navigation_presence().snapshot()
        ));
        harness.scopes.withdraw();
        assert!(!*injected.hooks.plugin_navigation.snapshot());
    }

    #[test]
    fn browse_tracks_before_opening_the_plugin_list() {
        let harness = mount(Locale::En);
        harness.scopes.present();
        let injected = (registration(&harness, Region::Conversation).inject)();
        (injected.browse_plugins)();
        assert_eq!(
            harness.analytics_calls.borrow().as_slice(),
            [(
                MORE_MENU_ITEM_CLICK.to_owned(),
                json!({ "region": "conversation", "action": "browse_plugins" })
            )]
        );
        assert_eq!(harness.navigation_calls.borrow().as_slice(), ["openList"]);
    }

    #[test]
    fn create_tracks_then_starts_an_unsent_region_specific_creator_draft() {
        let harness = mount(Locale::Zh);
        for region in [Region::Sidebar, Region::Conversation, Region::Rightbar] {
            let injected = (registration(&harness, region).inject)();
            (injected.create_plugin)();
        }
        let calls = harness.workspace_calls.borrow();
        assert_eq!(calls.len(), 3);
        for (index, (region, prompt)) in [
            (Region::Sidebar, "创建一个带左侧栏入口的 DSH 插件。"),
            (Region::Conversation, "创建一个 DSH 会话视图插件。"),
            (Region::Rightbar, "创建一个带右侧栏入口的 DSH 插件。"),
        ]
        .into_iter()
        .enumerate()
        {
            let (session, options) = &calls[index];
            assert_eq!(*session, None);
            assert_eq!(options.agent_preset, CREATOR_PRESET);
            assert_eq!(options.prompt, prompt);
            assert_eq!(options.when_draft_exists.as_str(), "append");
            assert_eq!(
                harness.analytics_calls.borrow()[index].1,
                json!({ "region": region.analytics(), "action": "create_plugin" })
            );
        }
    }

    #[test]
    fn footer_actions_still_work_without_optional_analytics_or_navigation_services() {
        let harness = mount(Locale::En);
        harness.analytics_present.set(false);
        harness.navigation_present.set(false);
        let injected = (registration(&harness, Region::Rightbar).inject)();
        (injected.browse_plugins)();
        (injected.create_plugin)();
        assert!(harness.analytics_calls.borrow().is_empty());
        assert!(harness.navigation_calls.borrow().is_empty());
        assert_eq!(harness.workspace_calls.borrow().len(), 1);
    }

    #[test]
    fn dispose_withdraws_all_registrations_locale_and_presence_scope() {
        let harness = mount(Locale::En);
        harness.scopes.present();
        assert!(*harness.plugin.navigation_presence().snapshot());
        harness.plugin.dispose();
        assert!(harness.slots.registrations.borrow().is_empty());
        assert!(harness.locales.borrow().is_empty());
        assert!(!*harness.plugin.navigation_presence().snapshot());
        harness.plugin.dispose();
    }
}
