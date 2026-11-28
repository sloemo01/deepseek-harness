//! Read-only activation-scoped configuration, projected by client modules.

use std::{collections::BTreeMap, rc::Rc};

use dsh_prelude::serde_json::Value;

pub type SyncedConfigValues = BTreeMap<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActivationId(u64);

impl ActivationId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

#[derive(Clone, Debug)]
pub struct ConfigSnapshot {
    pub activation: ActivationId,
    pub values: SyncedConfigValues,
}

impl ConfigSnapshot {
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.values.get(field)
    }
}

pub trait SyncedConfigService {
    /// Return the current plugin activation snapshot, or no snapshot while inactive.
    fn resolve(&self, package: &str) -> Option<Rc<ConfigSnapshot>>;
}
