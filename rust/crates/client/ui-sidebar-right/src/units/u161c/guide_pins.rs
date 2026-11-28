//! In-memory pin choices for the guide's tool cards.

use crate::units::u161b::registry::SidebarRightGuideBox;
use crate::units::u161b::snapshot::{Listener, SnapshotStore, create_snapshot_store};

/// Tab kind whose card always shows and never enters the customization list.
pub const FIXED_GUIDE_KIND: &str = "files";

/// Pin identity of one guide card; the kind survives an extension taking over that kind.
pub fn guide_entry_id(entry: &SidebarRightGuideBox) -> String {
    format!("{}:{}", entry.kind, entry.id)
}

/// Unpinned guide card ids and their only mutation. Ids of cards that are not
/// registered stay listed, exactly as the in-memory browser store does.
#[derive(Clone)]
pub struct GuidePins {
    unpinned: SnapshotStore<Vec<String>>,
}

impl GuidePins {
    pub fn new() -> Self {
        Self {
            unpinned: create_snapshot_store(Vec::new()),
        }
    }

    /// Unpinned `kind:id` card ids; the vector identity changes only with the list.
    pub fn unpinned_source(&self) -> SnapshotStore<Vec<String>> {
        self.unpinned.clone()
    }

    pub fn unpinned(&self) -> Vec<String> {
        self.unpinned.get_snapshot()
    }

    /// Pin or unpin one guide card; cards of the fixed kind are ignored.
    pub fn set_pinned(&self, id: &str, pinned: bool) {
        let current = self.unpinned.get_snapshot();
        if id.starts_with(&format!("{FIXED_GUIDE_KIND}:"))
            || pinned != current.iter().any(|entry| entry == id)
        {
            return;
        }
        let next = if pinned {
            current.into_iter().filter(|entry| entry != id).collect()
        } else {
            let mut next = current;
            next.push(id.into());
            next
        };
        self.unpinned.set(next);
    }

    /// Compatibility spelling used by adapters that model the action as an unpin boolean.
    pub fn set_unpinned(&self, id: &str, unpinned: bool) {
        self.set_pinned(id, !unpinned);
    }

    /// Idempotent undo for one entry.
    pub fn revoke(&self, id: &str) {
        self.set_pinned(id, true);
    }

    pub fn subscribe(&self, listener: Listener) -> impl Fn() {
        self.unpinned.subscribe(listener)
    }
}

impl Default for GuidePins {
    fn default() -> Self {
        Self::new()
    }
}

/// Constructor matching the browser factory.
pub fn create_guide_pins() -> GuidePins {
    GuidePins::new()
}
