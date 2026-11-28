//! Read-only activation-scoped configuration, projected by client modules.

use std::{collections::BTreeMap, rc::Rc};

use dsh_prelude::serde_json::Value;

mod live;
pub use live::{ConfigEntry, ConfigField, FieldSubscription, LiveConfig};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_distinguishes_unsent_fields_from_explicit_null() {
        let snapshot = ConfigSnapshot {
            activation: ActivationId::new(1),
            values: BTreeMap::from([("nullable".into(), Value::Null)]),
        };
        assert_eq!(snapshot.get("nullable"), Some(&Value::Null));
        assert_eq!(snapshot.get("unsent"), None);
    }

    #[test]
    fn retained_snapshot_keeps_its_activation_across_replacement() {
        let mut current = Rc::new(ConfigSnapshot {
            activation: ActivationId::new(1),
            values: BTreeMap::from([("enabled".into(), Value::Bool(false))]),
        });
        let retained = current.clone();
        let next = Rc::make_mut(&mut current);
        next.activation = ActivationId::new(2);
        next.values.insert("enabled".into(), Value::Bool(true));

        assert_ne!(retained.activation, current.activation);
        assert_eq!(retained.get("enabled"), Some(&Value::Bool(false)));
        assert_eq!(current.get("enabled"), Some(&Value::Bool(true)));
    }
}
