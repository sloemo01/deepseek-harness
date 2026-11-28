//! Derived open-tab membership shared with content providers.

use dsh_client_ui_dockkit::units::u128a::{TabId, TabRecord};
use indexmap::IndexMap;

use super::persistence::{KeyValueStorage, persisted_sessions, read_sidebar_layout};
use super::snapshot::{SnapshotStore, create_snapshot_store};

/// One open occurrence; resource recovery belongs to its kind's provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRightOpenTab {
    pub session_id: String,
    pub tab_id: TabId,
    pub kind: String,
    pub content_id: String,
}

impl SidebarRightOpenTab {
    pub fn from_record(session_id: &str, tab: &TabRecord) -> Self {
        Self {
            session_id: session_id.into(),
            tab_id: tab.id.clone(),
            kind: tab.kind.clone(),
            content_id: tab.content_id.clone(),
        }
    }
}

/// Derived membership only; layout stores remain the persisted authority.
pub struct SidebarTabInventory {
    sessions: IndexMap<String, Vec<SidebarRightOpenTab>>,
    snapshot: SnapshotStore<Vec<SidebarRightOpenTab>>,
}

impl SidebarTabInventory {
    /// Read saved layouts once before the root service is published.
    pub fn restore(storage: &dyn KeyValueStorage) -> Self {
        let mut inventory = Self::new();
        for session_id in persisted_sessions(storage) {
            if let Some(saved) = read_sidebar_layout(storage, &session_id) {
                let tabs = saved
                    .layout
                    .tabs
                    .values()
                    .map(|tab| SidebarRightOpenTab::from_record(&session_id, tab))
                    .collect();
                inventory.sessions.insert(session_id, tabs);
            }
        }
        inventory.publish();
        inventory
    }

    pub fn new() -> Self {
        Self {
            sessions: IndexMap::new(),
            snapshot: create_snapshot_store(Vec::new()),
        }
    }

    /// Read-only metadata observable shared with content providers.
    pub fn source(&self) -> SnapshotStore<Vec<SidebarRightOpenTab>> {
        self.snapshot.clone()
    }

    /// Replace membership from the authoritative in-window store.
    pub fn update(&mut self, session_id: &str, tabs: &[TabRecord]) {
        self.sessions.insert(
            session_id.into(),
            tabs.iter()
                .map(|tab| SidebarRightOpenTab::from_record(session_id, tab))
                .collect(),
        );
        self.publish();
    }

    /// Forget a permanently cleared scope.
    pub fn remove(&mut self, session_id: &str) {
        self.sessions.shift_remove(session_id);
        self.publish();
    }

    fn publish(&mut self) {
        let next: Vec<_> = self.sessions.values().flatten().cloned().collect();
        if next != self.snapshot.get_snapshot() {
            self.snapshot.set(next);
        }
    }
}

impl Default for SidebarTabInventory {
    fn default() -> Self {
        Self::new()
    }
}
