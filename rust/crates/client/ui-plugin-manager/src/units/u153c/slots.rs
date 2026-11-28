//! Root-scoped extension positions of the Plugins page.

use std::sync::Arc;

/// Root slot cardinality, in page ownership order.
pub const SLOTS: [(&str, SlotKind); 9] = [
    ("plugins.add.actions", SlotKind::List),
    ("plugins.tab", SlotKind::List),
    ("plugins.bundle.activation", SlotKind::Keyed),
    ("plugins.item", SlotKind::List),
    ("plugins.bundle.config", SlotKind::Keyed),
    ("plugins.row.config", SlotKind::Keyed),
    ("plugins.detail.actions", SlotKind::List),
    ("plugins.detail.badge", SlotKind::List),
    ("plugins.detail.section", SlotKind::List),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind {
    List,
    Keyed,
}

/// Configuration rendered either as a one-liner or as a form with its own save.
pub enum ConfigView<F> {
    Summary(Option<F>),
    Page(Option<F>),
}

/// The accepted Host snapshot and revision-aware mutation supplied by the page.
pub struct ConfigPageForm<S, M> {
    pub state: S,
    pub mutate: M,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRow {
    pub row_id: String,
    pub module_name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Installation,
    Profile,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPackage {
    pub name: String,
    pub version: Option<String>,
    pub installed: bool,
    pub availability: Availability,
    pub official: bool,
    pub enabled: bool,
    pub rows: Vec<PluginRow>,
}

/// Subject shared by actions, badges and detail sections.
pub enum Subject<'a> {
    Bundle(&'a PluginPackage),
    Row(&'a PluginPackage, &'a PluginRow),
    Item(&'a str),
}

pub struct Activation<'a> {
    pub package_name: &'a str,
    pub dismiss: &'a dyn Fn(),
    pub open_details: &'a dyn Fn(),
}

pub struct AddActions<'a> {
    pub dismiss: &'a dyn Fn(),
}

pub struct InstallTarget {
    pub spec: String,
    pub registry: Option<String>,
    pub title: String,
    pub version: String,
}

pub struct GitUpdateTarget {
    pub package_name: String,
    pub version: String,
    pub spec: String,
}

pub struct TabActions<'a> {
    pub install: &'a dyn Fn(InstallTarget),
    pub update: &'a dyn Fn(GitUpdateTarget),
    pub open_package: &'a dyn Fn(&str),
}

/// Configuration entries for bundle rows are keyed by the declared (not normalized) id.
pub fn row_config_key(package_name: &str, row_id: &str) -> String {
    format!("{package_name}#{row_id}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub label: String,
}

/// Host adapter for the ordered slot ledger and the active locale revision.
pub trait TabSource {
    type Subscription;

    fn slot_version(&self) -> u64;
    fn locale_revision(&self) -> u64;
    fn localized_tabs(&self) -> Vec<Tab>;
    fn subscribe_slots(&self, listener: Arc<dyn Fn()>) -> Self::Subscription;
    fn subscribe_locale(&self, listener: Arc<dyn Fn()>) -> Self::Subscription;
}

/// Preserves snapshot identity until either source revision changes.
#[derive(Default)]
pub struct TabLedger {
    revision: Option<(u64, u64)>,
    tabs: Arc<[Tab]>,
}

impl TabLedger {
    pub fn snapshot(&mut self, source: &impl TabSource) -> Arc<[Tab]> {
        let revision = (source.slot_version(), source.locale_revision());
        if self.revision != Some(revision) {
            self.tabs = source.localized_tabs().into();
            self.revision = Some(revision);
        }
        self.tabs.clone()
    }

    /// Keep both subscriptions alive; dropping the handles detaches the observers.
    pub fn subscribe<S: TabSource>(source: &S, listener: Arc<dyn Fn()>) -> [S::Subscription; 2] {
        [
            source.subscribe_slots(listener.clone()),
            source.subscribe_locale(listener),
        ]
    }
}
