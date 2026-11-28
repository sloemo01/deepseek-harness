//! GPUI entity state shared by the Plugins panel and its Settings and More links.

use dsh_ui_prelude::gpui::Context;

use super::{
    effects::{Action, Effect, Event},
    manager::Manager,
    navigation::{Navigation, View},
    state::Snapshot,
};

/// Owned by the Plugins registration rather than a disposable dialog or page.
pub struct PluginManagerModel {
    manager: Manager,
    navigation: Navigation,
}

impl PluginManagerModel {
    /// Create the model passed to GPUI's entity constructor.
    pub fn new(manager: Manager) -> Self {
        Self {
            manager,
            navigation: Navigation::default(),
        }
    }

    /// Current view and contributed-tab selection.
    pub fn navigation(&self) -> &Navigation {
        &self.navigation
    }

    /// Current manager snapshot.
    pub fn snapshot(&self) -> &Snapshot {
        self.manager.snapshot()
    }

    /// Whether bundle changes or row changes are pending.
    pub fn observe_changes(&self, name: &str) -> bool {
        self.manager.observe_changes(name)
    }

    /// Set the profile's live product-analytics consent.
    pub fn set_analytics_enabled(&mut self, enabled: bool) {
        self.manager.set_analytics_enabled(enabled);
    }

    /// Change view without resetting a contributed tab.
    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.navigation.set_view(view);
        cx.notify();
    }

    /// Change tab without resetting the installed view.
    pub fn set_tab(&mut self, tab: String, cx: &mut Context<Self>) {
        self.navigation.set_tab(tab);
        cx.notify();
    }

    /// Apply a gesture and return the work for the adapter to dispatch.
    pub fn act(&mut self, action: Action, now: u64, cx: &mut Context<Self>) -> Vec<Effect> {
        let effects = self.manager.act(action, now);
        cx.notify();
        effects
    }

    /// Apply a Host reply, early/late stream notification, or refresh timer.
    pub fn receive(&mut self, event: Event, now: u64, cx: &mut Context<Self>) -> Vec<Effect> {
        let effects = self.manager.receive(event, now);
        cx.notify();
        effects
    }

    /// Apply a Host composition change or renewed access after a reconnect.
    pub fn host_changed(&mut self, cx: &mut Context<Self>) -> Vec<Effect> {
        let effects = self.manager.host_changed();
        cx.notify();
        effects
    }
}
