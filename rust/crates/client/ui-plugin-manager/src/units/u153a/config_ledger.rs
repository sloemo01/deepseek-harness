//! Versioned projection of the four configuration slots in registry order.

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use super::integration::Subscription;

pub const CONFIG_SLOTS: [&str; 4] = [
    "plugins.item",
    "plugins.bundle.config",
    "plugins.row.config",
    "settings.section",
];

/// One entry as seen through the native slot registry, with its active locale label resolved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotEntry {
    pub id: Option<String>,
    pub key: Option<String>,
    pub label: Option<String>,
    pub module: Option<String>,
}

/// The slot/locale reads and change subscriptions used by the configuration projection.
pub trait ConfigSlots {
    fn version(&self, slot: &'static str) -> u64;
    fn locale_revision(&self) -> u64;
    fn entries(&self, slot: &'static str) -> Vec<SlotEntry>;
    fn observe_slot(&self, slot: &'static str, listener: Rc<dyn Fn()>) -> Subscription;
    fn observe_locale(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficialItem {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSectionItem {
    pub id: String,
    pub label: String,
    pub module: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ConfigLedger {
    pub items: Vec<OfficialItem>,
    pub bundles: HashSet<String>,
    pub rows: HashSet<String>,
    pub sections: Vec<SettingsSectionItem>,
}

/// The keyed configuration slot for a row of a bundle's patch.
pub fn row_config_key(bundle: &str, row_id: &str) -> String {
    format!("{bundle}#{row_id}")
}

type Revision = ([u64; 4], u64);

/// A shared snapshot changes identity when any source revision changes.
pub struct ConfigLedgerSource {
    slots: Rc<dyn ConfigSlots>,
    cached: RefCell<Option<(Revision, Rc<ConfigLedger>)>>,
}

impl ConfigLedgerSource {
    pub fn new(slots: Rc<dyn ConfigSlots>) -> Self {
        Self {
            slots,
            cached: RefCell::new(None),
        }
    }

    pub fn snapshot(&self) -> Rc<ConfigLedger> {
        let revision = (
            CONFIG_SLOTS.map(|slot| self.slots.version(slot)),
            self.slots.locale_revision(),
        );
        if let Some((seen, ledger)) = self.cached.borrow().as_ref()
            && *seen == revision
        {
            return ledger.clone();
        }
        let [items, bundles, rows, sections] = CONFIG_SLOTS.map(|slot| self.slots.entries(slot));
        let keys =
            |entries: Vec<SlotEntry>| entries.into_iter().filter_map(|entry| entry.key).collect();
        let ledger = Rc::new(ConfigLedger {
            items: items
                .into_iter()
                .map(|entry| OfficialItem {
                    id: entry.id.unwrap_or_default(),
                    label: entry.label.unwrap_or_default(),
                })
                .collect(),
            bundles: keys(bundles),
            rows: keys(rows),
            sections: sections
                .into_iter()
                .map(|entry| {
                    let id = entry.id.unwrap_or_default();
                    SettingsSectionItem {
                        label: entry.label.unwrap_or_else(|| id.clone()),
                        id,
                        module: entry.module,
                    }
                })
                .collect(),
        });
        self.cached.replace(Some((revision, ledger.clone())));
        ledger
    }

    /// Subscribe the same listener to all four ledgers and the active locale.
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        let mut subscriptions: Vec<_> = CONFIG_SLOTS
            .into_iter()
            .map(|slot| self.slots.observe_slot(slot, listener.clone()))
            .collect();
        subscriptions.push(self.slots.observe_locale(listener));
        Subscription::new(move || drop(subscriptions))
    }
}
