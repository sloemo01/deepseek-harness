//! File-system independent implementation of the `Group` plugin facade.
//!
//! In upstream Cordis the default export is `Group` from the loader package. The
//! Rust split keeps the same narrow contract here: a group receives nested entry
//! options, reconciles them below its parent entry, and unmounts entries that are
//! removed from the desired list.

use dsh_vendor_loader::units::u101b::{ConfigEdit, ConfigTree, EntryOptions, EntryOptionsError};
use std::sync::{Arc, RwLock};

/// Reconciling group runtime used by loader integration. It intentionally does
/// not activate plugins; activation belongs to the host/plugin registry. This
/// type is the exact mount/unmount decision engine that those integrations use.
pub struct Group {
    tree: Arc<RwLock<ConfigTree>>,
    parent: Option<String>,
}

impl Group {
    pub fn new(tree: Arc<RwLock<ConfigTree>>, parent: Option<String>) -> Self {
        Self { tree, parent }
    }

    /// Mount or update nested entries, then unmount entries absent from `entries`.
    pub async fn apply(
        &self,
        entries: Vec<EntryOptions>,
    ) -> Result<Vec<ConfigEdit>, EntryOptionsError> {
        self.tree
            .write()
            .expect("group config poisoned")
            .reconcile_children(self.parent.as_deref(), entries)
    }

    /// Stop the group by removing every direct child. Nested descendants are
    /// detached recursively by `ConfigTree`.
    pub async fn stop(&self) -> Result<Vec<ConfigEdit>, EntryOptionsError> {
        self.apply(Vec::new()).await
    }

    pub fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }
}

impl Default for Group {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(ConfigTree::default())), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> EntryOptions {
        EntryOptions {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn group_mounts_and_unmounts_children() {
        let group = Group::default();
        let edits = group.apply(vec![entry("a"), entry("b")]).await.unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!(group.tree.read().unwrap().entries().count(), 2);
        group.stop().await.unwrap();
        assert_eq!(group.tree.read().unwrap().entries().count(), 0);
    }
}
