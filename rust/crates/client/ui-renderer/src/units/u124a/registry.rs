//! Native slot registry (`ui-renderer/src/client/registry.ts`).
//!
//! GPUI views compose through named slots exactly like the Web renderer:
//! a registration declares the child slots it renders, each child slot has a
//! single declaring owner, `root` is rendered only by the shell, and
//! rendering an undeclared slot fails loudly.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SlotError {
    #[error("slot '{slot}' is already declared by '{owner}'")]
    DuplicateChild { slot: String, owner: String },
    #[error("'{entry}' renders slot '{slot}' it did not declare")]
    Undeclared { entry: String, slot: String },
    #[error(
        "'root' has no registration — a layout entry must register into 'root' before the shell renders it"
    )]
    NoRoot,
    #[error(
        "ctx-level renderSlot only renders 'root' (got \"{0}\"); child slots render through the component props face"
    )]
    NotRoot(String),
    #[error("slot scope '{0}' already has an adapter")]
    DuplicateScope(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub id: u64,
    pub slot: String,
    pub entry: String,
    pub children: BTreeSet<String>,
}

#[derive(Default)]
pub struct SlotRegistry {
    registrations: BTreeMap<u64, Registration>,
    owners: BTreeMap<String, u64>,
    scopes: BTreeSet<String>,
    next: u64,
    revision: u64,
}

impl SlotRegistry {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Register `entry` into `slot`, declaring the child slots it renders.
    pub fn register(
        &mut self,
        slot: &str,
        entry: &str,
        children: &[&str],
    ) -> Result<u64, SlotError> {
        for c in children {
            if let Some(owner) = self.owners.get(*c) {
                return Err(SlotError::DuplicateChild {
                    slot: c.to_string(),
                    owner: self.registrations[owner].entry.clone(),
                });
            }
        }
        self.next += 1;
        let id = self.next;
        for c in children {
            self.owners.insert(c.to_string(), id);
        }
        self.registrations.insert(
            id,
            Registration {
                id,
                slot: slot.into(),
                entry: entry.into(),
                children: children.iter().map(|c| c.to_string()).collect(),
            },
        );
        self.revision += 1;
        Ok(id)
    }

    /// Disposer: removes the registration and frees its child declarations.
    pub fn unregister(&mut self, id: u64) -> bool {
        let Some(r) = self.registrations.remove(&id) else {
            return false;
        };
        for c in r.children {
            self.owners.remove(&c);
        }
        self.revision += 1;
        true
    }

    pub fn install_scope(&mut self, scope: &str) -> Result<(), SlotError> {
        if !self.scopes.insert(scope.to_string()) {
            return Err(SlotError::DuplicateScope(scope.into()));
        }
        Ok(())
    }

    /// Entries filling `slot`, in registration order.
    pub fn entries(&self, slot: &str) -> Vec<&Registration> {
        self.registrations
            .values()
            .filter(|r| r.slot == slot)
            .collect()
    }

    /// Shell-level render: only `root`, which must be registered.
    pub fn render_root(&self, key: &str) -> Result<Vec<&Registration>, SlotError> {
        if key != "root" {
            return Err(SlotError::NotRoot(key.into()));
        }
        let e = self.entries("root");
        if e.is_empty() {
            Err(SlotError::NoRoot)
        } else {
            Ok(e)
        }
    }

    /// Component-level render of a child slot, authorized by its declaration.
    pub fn render_child(&self, parent: u64, slot: &str) -> Result<Vec<&Registration>, SlotError> {
        let p = &self.registrations[&parent];
        if !p.children.contains(slot) {
            return Err(SlotError::Undeclared {
                entry: p.entry.clone(),
                slot: slot.into(),
            });
        }
        Ok(self.entries(slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_and_authorization() {
        let mut r = SlotRegistry::default();
        assert_eq!(r.render_root("root"), Err(SlotError::NoRoot));
        let shell = r
            .register("root", "layout", &["conversation.body"])
            .unwrap();
        assert!(matches!(
            r.register("root", "other", &["conversation.body"]),
            Err(SlotError::DuplicateChild { .. })
        ));
        let chat = r.register("conversation.body", "chat", &[]).unwrap();
        assert_eq!(
            r.render_child(shell, "conversation.body").unwrap()[0].entry,
            "chat"
        );
        assert!(r.render_child(chat, "conversation.body").is_err());
        assert!(r.unregister(shell));
        assert!(r.register("root", "other", &["conversation.body"]).is_ok());
        assert_eq!(r.render_root("x"), Err(SlotError::NotRoot("x".into())));
    }
}
