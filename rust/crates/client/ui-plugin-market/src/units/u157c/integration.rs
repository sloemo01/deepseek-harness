//! Browser plugin mounting contract (`client/index.ts`).
//!
//! The Rust locale registry, slot registry, and Remote event services are
//! owned by other migration lanes, so this module defines narrow facades with
//! the exact registration names, effect ordering, and withdrawal behavior of
//! the TypeScript plugin's `apply`:
//!
//! 1. `ctx.locale.register(NS, { zh, en, ja, es, fr, de, ru, pt })` — the
//!    dictionaries register first, in the oracle's language order.
//! 2. The `DiscoverController` is constructed beside the registration and
//!    disposed with the fiber.
//! 3. Host invalidations subscribe in the oracle's order:
//!    `plugin-market/changed` re-reads the sources, `plugin-manager/changed`
//!    recomputes installation states, and `connection/reset` re-reads the
//!    sources and forgets every detail read.
//! 4. `ctx.slots.register({ name: 'plugins.tab', id: 'discover', label, locale,
//!    inject }, DiscoverSection)` contributes the tab; its label is the
//!    active language's `title` copy, resolved when the shell renders it.
//!
//! Disposal withdraws the tab, the event subscriptions, and the dictionaries,
//! then stops the controller's late settlements — the oracle's fiber
//! teardown.

use std::rc::Rc;

use super::super::u157a::{
    keys, locales,
    store::{DiscoverController, PluginMarketRemote, RegistryProbe},
};

/// Required browser services:
/// `export const inject = ['slots', 'locale', 'remote', 'remote.pluginMarket', 'remote.pluginRegistryProbe']`.
pub const INJECT: [&str; 5] = [
    "slots",
    "locale",
    "remote",
    "remote.pluginMarket",
    "remote.pluginRegistryProbe",
];

/// Dictionary namespace owned by this plugin.
pub const LOCALE_NAMESPACE: &str = "pluginMarket";

/// Slot and registration metadata exactly as `apply` declares them.
pub mod slots {
    /// The Plugins page's tab list.
    pub const PLUGINS_TAB: &str = "plugins.tab";
    /// This contribution's registration id.
    pub const DISCOVER_ID: &str = "discover";
}

/// Host invalidation events the controller follows.
pub mod events {
    /// `ctx.remote.$on('plugin-market/changed')` — the index configuration changed.
    pub const PLUGIN_MARKET_CHANGED: &str = "plugin-market/changed";
    /// `ctx.remote.$on('plugin-manager/changed')` — the profile's bundles changed.
    pub const PLUGIN_MANAGER_CHANGED: &str = "plugin-manager/changed";
    /// `ctx.on('connection/reset')` — the connection restarted.
    pub const CONNECTION_RESET: &str = "connection/reset";
}

/// The languages of the dictionary registration, in the oracle's order:
/// `{ zh, en, ja, es, fr, de, ru, pt }`.
pub const DICTIONARY_LANGUAGES: [&str; 8] = ["zh", "en", "ja", "es", "fr", "de", "ru", "pt"];

/// A registration's disposal handle (the oracle's disposer).
pub type Disposer = Box<dyn FnOnce()>;

/// `ctx.locale`, narrowed to dictionary registration.
///
/// Cross-lane facade: the client locale lane owns the real service. Rows are
/// `(language, key, message)` triples; the oracle passes nested dictionaries,
/// which the registration flattens in language order.
pub trait LocaleRegistry {
    /// Register one namespace's dictionaries; the disposer unregisters them.
    fn register(
        &self,
        namespace: &'static str,
        rows: Vec<(&'static str, &'static str, &'static str)>,
    ) -> Disposer;
}

/// `ctx.slots`, narrowed to the Plugins page tab contribution.
///
/// Cross-lane facade: the slots/renderer lanes own the real registry. The
/// `label` closure resolves the tab title in the active language each time
/// the shell renders it — the oracle's `label: () => t('title')` — and
/// `locale` names the dictionary namespace the shell binds for the section.
pub trait TabRegistry {
    /// Register the tab; the disposer withdraws it.
    fn register_tab(
        &self,
        slot: &'static str,
        id: &'static str,
        label: Rc<dyn Fn() -> String>,
        locale: &'static str,
    ) -> Disposer;
}

/// `ctx.remote.$on` and `ctx.on`, narrowed to invalidation subscriptions.
///
/// Cross-lane facade: the remote/connection lanes own the real event
/// surfaces; both share the subscribe-and-dispose shape the oracle uses.
pub trait HostEvents {
    /// Subscribe to one event; the disposer unsubscribes.
    fn on(&self, event: &'static str, handler: Box<dyn Fn()>) -> Disposer;
}

/**
 * The rows of the dictionary registration: every copy key of every language,
 * in the oracle's language order. Messages resolve through the unit's tables
 * with their English fallback, exactly what the oracle's dictionaries carry.
 */
pub fn dictionary_rows() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut rows = Vec::new();
    for language in DICTIONARY_LANGUAGES {
        for &key in keys::KEYS {
            if let Some(message) = locales::template(language, key) {
                rows.push((language, key, message));
            }
        }
    }
    rows
}

/// The Discover tab's contribution, its controller, and every registration
/// the fiber withdraws.
pub struct PluginMarketMount<R, P> {
    /// The shared reads the tab and its detail sections drive.
    pub controller: Rc<DiscoverController<R, P>>,
    /// The dictionary registration, disposed after the controller.
    dictionaries: Option<Disposer>,
    /// Tab and event registrations, disposed before the controller.
    disposers: Vec<Disposer>,
}

impl<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static> PluginMarketMount<R, P> {
    /**
     * Contribute Discover to the Plugins page and keep it current on Host
     * changes.
     *
     * Oracle: `apply` of `client/index.ts`; `language` is the active-language
     * seam of the client locale lane (`useLocale(snapshot => snapshot.active)`
     * in the oracle), used by the tab label closure.
     */
    pub fn mount(
        controller: Rc<DiscoverController<R, P>>,
        language: Rc<dyn Fn() -> String>,
        locale: &dyn LocaleRegistry,
        tabs: &dyn TabRegistry,
        events: &dyn HostEvents,
    ) -> Self {
        // Effect one: the dictionaries.
        let dictionaries = locale.register(LOCALE_NAMESPACE, dictionary_rows());
        let mut disposers = Vec::new();
        // Effect three: Host invalidations, in the oracle's subscription order.
        let sources = controller.clone();
        disposers.push(events.on(
            events::PLUGIN_MARKET_CHANGED,
            Box::new(move || {
                sources.sources_changed();
            }),
        ));
        let bundles = controller.clone();
        disposers.push(events.on(
            events::PLUGIN_MANAGER_CHANGED,
            Box::new(move || {
                bundles.bundles_changed();
            }),
        ));
        let reset = controller.clone();
        disposers.push(events.on(
            events::CONNECTION_RESET,
            Box::new(move || {
                reset.sources_changed();
                reset.details_reset();
            }),
        ));
        // Effect four: the tab registration. `label: () => t('title')`
        // resolves in the active language at each render.
        let label = Rc::new(move || locales::message(&language(), "title", &[]));
        disposers.push(tabs.register_tab(
            slots::PLUGINS_TAB,
            slots::DISCOVER_ID,
            label,
            LOCALE_NAMESPACE,
        ));
        Self {
            controller,
            dictionaries: Some(dictionaries),
            disposers,
        }
    }

    /**
     * Withdraw the contribution with its fiber: the tab registration, the
     * event subscriptions, and the dictionaries unregister, and the
     * controller stops publishing late settlements.
     *
     * Oracle: fiber disposal — effects clean up in reverse order of their
     * registration, and the controller's own effect disposes it.
     */
    pub fn dispose(mut self) {
        // Effects clean up in reverse order of their registration: the tab,
        // the invalidation subscriptions, the controller itself, then the
        // dictionaries.
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
        self.controller.dispose();
        if let Some(dictionaries) = self.dictionaries.take() {
            dictionaries();
        }
    }
}
