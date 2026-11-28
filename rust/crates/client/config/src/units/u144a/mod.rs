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

/// Read-only access to one field of a plugin activation's synced configuration.
///
/// This is the Rust representation of the source package's `SyncedConfigRef<T>`
/// interface. The wire values are JSON, so reads expose `Value`; shared `Rc`
/// snapshots retain their identity while the field is unchanged.
pub trait SyncedConfigRef {
    /// Read the current value, or `None` when the Host sent no value.
    fn get(&self) -> Option<Rc<Value>>;

    /// Read the same observable snapshot as [`SyncedConfigRef::get`].
    fn get_snapshot(&self) -> Option<Rc<Value>>;

    /// Observe value changes until the returned subscription is dropped.
    fn subscribe(&self, observer: Rc<dyn Fn()>) -> FieldSubscription;
}

impl SyncedConfigRef for ConfigField {
    fn get(&self) -> Option<Rc<Value>> {
        ConfigField::get(self)
    }

    fn get_snapshot(&self) -> Option<Rc<Value>> {
        ConfigField::get_snapshot(self)
    }

    fn subscribe(&self, observer: Rc<dyn Fn()>) -> FieldSubscription {
        ConfigField::subscribe(self, move || observer())
    }
}

/// Dynamic Rust view of a plugin activation's synced Config object.
///
/// TypeScript's conditional `SyncedConfig<C>` mapped type has no direct Rust
/// equivalent because the projected fields are data-dependent. Field access is
/// therefore by name, as it is through the browser object's dynamic properties.
pub trait SyncedConfig {
    /// Snapshot the activation identity and complete current values.
    fn snapshot(&self) -> Rc<ConfigSnapshot>;

    /// Read one top-level volatile field, creating its reference on first access.
    fn field(&self, name: &str) -> Rc<ConfigField>;
}

impl SyncedConfig for LiveConfig {
    fn snapshot(&self) -> Rc<ConfigSnapshot> {
        LiveConfig::snapshot(self)
    }

    fn field(&self, name: &str) -> Rc<ConfigField> {
        LiveConfig::field(self, name)
    }
}

pub trait SyncedConfigService {
    /// Return the current plugin activation object, or `None` while inactive.
    ///
    /// Each activation receives a new object, so the result changes when the
    /// plugin is replaced. This mirrors `resolveConfigByPackage` in the source
    /// contract.
    fn resolve_config_by_package(&self, package: &str) -> Option<Rc<dyn SyncedConfig>>;

    /// Return the current plugin activation snapshot, or no snapshot while inactive.
    fn resolve(&self, package: &str) -> Option<Rc<ConfigSnapshot>> {
        self.resolve_config_by_package(package)
            .map(|config| config.snapshot())
    }
}

/// Host plugin body (`src/index.ts`): the types package registers nothing.
pub fn apply() {}

/// Browser plugin face (`src/client/index.ts`).
pub mod client {
    /// The types package registers nothing in the browser.
    pub fn apply() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_plugin_faces_register_nothing() {
        apply();
        client::apply();
    }

    #[test]
    fn field_exposes_the_synced_config_ref_contract() {
        let mut entry = ConfigEntry::new(BTreeMap::from([("size".into(), Value::from(1))]));
        let config = entry.activate(ActivationId::new(1));
        let field = config.field("size");
        let snapshot = SyncedConfigRef::get_snapshot(field.as_ref());
        assert_eq!(snapshot.as_deref(), Some(&Value::from(1)));
        assert!(Rc::ptr_eq(
            &snapshot.unwrap(),
            &SyncedConfigRef::get(field.as_ref()).unwrap()
        ));
    }

    #[test]
    fn service_resolves_the_current_activation_object() {
        struct Service(Option<Rc<LiveConfig>>);

        impl SyncedConfigService for Service {
            fn resolve_config_by_package(&self, package: &str) -> Option<Rc<dyn SyncedConfig>> {
                assert_eq!(package, "@fixture/pkg");
                self.0.clone().map(|config| config as Rc<dyn SyncedConfig>)
            }
        }

        let mut entry = ConfigEntry::new(BTreeMap::new());
        let first = entry.activate(ActivationId::new(1));
        let service = Service(Some(first.clone()));
        let resolved = service.resolve_config_by_package("@fixture/pkg").unwrap();
        assert_eq!(resolved.snapshot().activation, first.snapshot().activation);
        assert!(Rc::ptr_eq(&resolved.field("size"), &first.field("size")));

        let second = entry.activate(ActivationId::new(2));
        assert_ne!(first.snapshot().activation, second.snapshot().activation);
    }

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
