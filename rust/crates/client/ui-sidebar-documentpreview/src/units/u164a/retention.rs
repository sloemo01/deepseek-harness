//! Tab-lifetime retention keyed by an owner cancellation token.
//!
//! Rust does not have `AbortSignal`; this module models the same ownership as
//! explicit token ids. Repeating a hold for one object is idempotent, and
//! closing the owner releases all retained objects exactly once.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

#[derive(Default)]
pub struct TabRetention<O, T>
where
    O: Hash + Eq + Clone,
    T: Hash + Eq + Clone,
{
    owners: HashMap<O, HashSet<T>>,
    inverse: HashMap<T, HashSet<O>>,
}

impl<O, T> TabRetention<O, T>
where
    O: Hash + Eq + Clone,
    T: Hash + Eq + Clone,
{
    /// Hold `item` until `owner` closes. Repeated calls are idempotent.
    pub fn hold(&mut self, owner: O, item: T) -> bool {
        let inserted = self
            .owners
            .entry(owner.clone())
            .or_default()
            .insert(item.clone());
        if inserted {
            self.inverse.entry(item).or_default().insert(owner);
        }
        inserted
    }

    pub fn holds(&self, owner: &O, item: &T) -> bool {
        self.owners
            .get(owner)
            .is_some_and(|items| items.contains(item))
    }

    /// Close an owner and return items whose last owner disappeared.
    pub fn close_owner(&mut self, owner: &O) -> Vec<T> {
        let mut released = Vec::new();
        if let Some(items) = self.owners.remove(owner) {
            for item in items {
                let last = if let Some(owners) = self.inverse.get_mut(&item) {
                    owners.remove(owner);
                    owners.is_empty()
                } else {
                    false
                };
                if last {
                    self.inverse.remove(&item);
                    released.push(item);
                }
            }
        }
        released
    }

    pub fn owner_count(&self) -> usize {
        self.owners.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_holds_are_idempotent_and_release_waits_for_last_owner() {
        let mut retention = TabRetention::default();
        assert!(retention.hold("tab1", "cache"));
        assert!(!retention.hold("tab1", "cache"));
        retention.hold("tab2", "cache");
        assert!(retention.close_owner(&"tab1").is_empty());
        assert!(retention.holds(&"tab2", &"cache"));
        assert_eq!(retention.close_owner(&"tab2"), vec!["cache"]);
    }
}
