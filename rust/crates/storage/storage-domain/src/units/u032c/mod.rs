//! Typed storage domain specifications, change events, and in-memory/pluggable domain store.
//!
//! Ported from `packages/storage/storage-domain/src/{domain,error,events,spec,index}.ts`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Storage layout mode for JSON-backed domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum DomainLayout {
    #[default]
    Single,
    PerRecord,
}

/// Invalid-record handling policy for per-record domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum InvalidRecordsPolicy {
    #[default]
    Reject,
    Skip,
    BackupAndSkip,
}

/// Declarative domain specification (`DomainSpec`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DomainSpec {
    pub name: String,
    pub version: u32,
    #[serde(default)]
    pub compatible_versions: Vec<u32>,
    #[serde(default)]
    pub tables: Vec<String>,
    #[serde(default)]
    pub layout: DomainLayout,
    #[serde(default)]
    pub invalid_records: InvalidRecordsPolicy,
}

impl DomainSpec {
    pub fn accepts_version(&self, found: u32) -> bool {
        found == self.version || self.compatible_versions.contains(&found)
    }
}

/// Event emitted on `domain/changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DomainChangedEvent {
    pub domain: String,
    pub table: Option<String>,
    pub key: Option<String>,
}

type ChangeListener = Arc<dyn Fn(&DomainChangedEvent) + Send + Sync>;

/// In-memory domain instance with change notifications (usable standalone or backed by persistence).
#[derive(Clone)]
pub struct StorageDomain {
    spec: DomainSpec,
    global: Arc<RwLock<Option<Value>>>,
    tables: Arc<RwLock<HashMap<String, HashMap<String, Value>>>>,
    listeners: Arc<RwLock<Vec<ChangeListener>>>,
}

impl StorageDomain {
    pub fn new(spec: DomainSpec) -> Self {
        let mut tables = HashMap::new();
        for t in &spec.tables {
            tables.insert(t.clone(), HashMap::new());
        }
        Self {
            spec,
            global: Arc::new(RwLock::new(None)),
            tables: Arc::new(RwLock::new(tables)),
            listeners: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn spec(&self) -> &DomainSpec {
        &self.spec
    }

    pub fn on_change(&self, listener: ChangeListener) {
        self.listeners
            .write()
            .expect("listeners lock poisoned")
            .push(listener);
    }

    fn emit(&self, table: Option<String>, key: Option<String>) {
        let ev = DomainChangedEvent {
            domain: self.spec.name.clone(),
            table,
            key,
        };
        let ls = self
            .listeners
            .read()
            .expect("listeners lock poisoned")
            .clone();
        for l in ls {
            l(&ev);
        }
    }

    pub fn get_global(&self) -> Option<Value> {
        self.global.read().expect("global lock poisoned").clone()
    }

    pub fn set_global(&self, value: Value) {
        *self.global.write().expect("global lock poisoned") = Some(value);
        self.emit(None, None);
    }

    pub fn get(&self, table: &str, key: &str) -> Option<Value> {
        self.tables
            .read()
            .expect("tables lock poisoned")
            .get(table)
            .and_then(|t| t.get(key))
            .cloned()
    }

    pub fn set(&self, table: &str, key: impl Into<String>, value: Value) {
        let key = key.into();
        self.tables
            .write()
            .expect("tables lock poisoned")
            .entry(table.to_owned())
            .or_default()
            .insert(key.clone(), value);
        self.emit(Some(table.to_owned()), Some(key));
    }

    pub fn delete(&self, table: &str, key: &str) -> bool {
        let removed = self
            .tables
            .write()
            .expect("tables lock poisoned")
            .get_mut(table)
            .and_then(|t| t.remove(key))
            .is_some();
        if removed {
            self.emit(Some(table.to_owned()), Some(key.to_owned()));
        }
        removed
    }

    pub fn list(&self, table: &str) -> Vec<(String, Value)> {
        let guard = self.tables.read().expect("tables lock poisoned");
        let mut out: Vec<(String, Value)> = guard
            .get(table)
            .map(|t| t.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn domain_crud_and_change_events() {
        let spec = DomainSpec {
            name: "workspace".into(),
            version: 2,
            compatible_versions: vec![1],
            tables: vec!["workspaces".into()],
            layout: DomainLayout::Single,
            invalid_records: InvalidRecordsPolicy::Reject,
        };
        assert!(spec.accepts_version(2));
        assert!(spec.accepts_version(1));
        assert!(!spec.accepts_version(3));

        let domain = StorageDomain::new(spec);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits2 = hits.clone();
        domain.on_change(Arc::new(move |_| {
            hits2.fetch_add(1, Ordering::SeqCst);
        }));

        domain.set("workspaces", "w1", json!({ "title": "Main" }));
        assert_eq!(domain.get("workspaces", "w1").unwrap()["title"], "Main");
        assert!(domain.delete("workspaces", "w1"));
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }
}
