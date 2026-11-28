//! Stable Host and Client observation-source identity construction.

use std::sync::Arc;

use dsh_prelude::async_trait;

use crate::units::u046a::cordis::CordisRuntimeSourceKind;
use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};
use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::cdp::{UNTITLED_CLIENT_LABEL, client_bridge_capabilities, host_bridge_capabilities};

pub const CLIENT_SOURCE_STORAGE_KEY: &str = "dsh.experimental-inspector.client-source-id.v0";
pub const CLIENT_SOURCE_LOCK_PREFIX: &str = "dsh.experimental-inspector.client-source:";

/// Time source supplied by the Host/Client realm adapter (`performance.timeOrigin` in JS).
pub type TimeOriginMs = Arc<dyn Fn() -> f64 + Send + Sync>;

/// Create the descriptor for one Host-to-Worker MessagePort generation.
pub fn create_host_realm_source(label: &str, time_origin_ms: f64) -> InspectorSourceDescriptor {
    InspectorSourceDescriptor {
        source_id: InspectorSourceId::new(format!("host-{}", dsh_prelude::uuid::Uuid::new_v4()))
            .expect("uuid source id is valid"),
        generation: InspectorSourceGeneration::new(dsh_prelude::uuid::Uuid::new_v4().to_string())
            .expect("uuid generation is valid"),
        kind: CordisRuntimeSourceKind::Host,
        label: label.to_owned(),
        time_origin_ms,
        capabilities: host_bridge_capabilities("", false),
    }
}

/// Session storage facade owned by the browser/native application adapter.
pub trait ClientSourceStorage: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str);
}

/// Web-Locks-like exclusive identity claim.
#[async_trait]
pub trait ClientSourceLockManager: Send + Sync {
    /// Returns a release closure when the lock is immediately available.
    async fn try_claim(&self, name: &str) -> Result<Option<Box<dyn FnOnce() + Send>>, String>;
}

/// Owns one browser realm's stable source id across transport reconnects.
pub struct ClientRealmSource {
    pub source_id: InspectorSourceId,
    label: String,
    release_claim: Option<Box<dyn FnOnce() + Send>>,
    time_origin_ms: f64,
}

impl ClientRealmSource {
    pub fn new(
        label: impl Into<String>,
        source_id: InspectorSourceId,
        release_claim: Option<Box<dyn FnOnce() + Send>>,
        time_origin_ms: f64,
    ) -> Self {
        Self {
            source_id,
            label: label.into(),
            release_claim,
            time_origin_ms,
        }
    }

    /// Claim the tab identity before opening its source transport.
    pub async fn claim(
        label: &str,
        storage: &dyn ClientSourceStorage,
        locks: Option<&dyn ClientSourceLockManager>,
        time_origin_ms: f64,
    ) -> Result<Self, String> {
        let mut source_id = session_client_source_id(storage);
        let Some(locks) = locks else {
            return Ok(Self::new(label, source_id, None, time_origin_ms));
        };
        loop {
            let release = locks
                .try_claim(&format!(
                    "{CLIENT_SOURCE_LOCK_PREFIX}{}",
                    source_id.as_str()
                ))
                .await?;
            if let Some(release) = release {
                persist_client_source_id(storage, &source_id);
                return Ok(Self::new(label, source_id, Some(release), time_origin_ms));
            }
            source_id = generated_client_source_id();
        }
    }

    /// Create the descriptor for one newly admitted transport generation.
    pub fn connect(&self, has_sources: bool, client_origin: &str) -> InspectorSourceDescriptor {
        InspectorSourceDescriptor {
            source_id: self.source_id.clone(),
            generation: InspectorSourceGeneration::new(
                dsh_prelude::uuid::Uuid::new_v4().to_string(),
            )
            .expect("uuid generation is valid"),
            kind: CordisRuntimeSourceKind::Client,
            label: self.label.clone(),
            time_origin_ms: self.time_origin_ms,
            capabilities: client_bridge_capabilities(client_origin, has_sources),
        }
    }

    /// Release this page's identity claim.
    pub fn close(&mut self) {
        if let Some(release) = self.release_claim.take() {
            release();
        }
    }
}

impl Drop for ClientRealmSource {
    fn drop(&mut self) {
        self.close();
    }
}

/// Browser controller label fallback exactly matches the TypeScript source.
pub fn client_label(document_title: &str) -> String {
    if document_title.is_empty() {
        UNTITLED_CLIENT_LABEL.to_owned()
    } else {
        document_title.to_owned()
    }
}

fn session_client_source_id(storage: &dyn ClientSourceStorage) -> InspectorSourceId {
    if let Some(stored) = storage.get(CLIENT_SOURCE_STORAGE_KEY) {
        if let Ok(id) = InspectorSourceId::new(stored) {
            return id;
        }
    }
    let generated = generated_client_source_id();
    persist_client_source_id(storage, &generated);
    generated
}

fn generated_client_source_id() -> InspectorSourceId {
    InspectorSourceId::new(format!("client-{}", dsh_prelude::uuid::Uuid::new_v4()))
        .expect("uuid client source id is valid")
}

fn persist_client_source_id(storage: &dyn ClientSourceStorage, source_id: &InspectorSourceId) {
    storage.set(CLIENT_SOURCE_STORAGE_KEY, source_id.as_str());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MemoryStorage(Mutex<HashMap<String, String>>);
    impl ClientSourceStorage for MemoryStorage {
        fn get(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).cloned()
        }
        fn set(&self, key: &str, value: &str) {
            self.0
                .lock()
                .unwrap()
                .insert(key.to_owned(), value.to_owned());
        }
    }

    #[test]
    fn host_source_uses_host_kind_and_no_capabilities() {
        let source = create_host_realm_source("Host", 10.0);
        assert_eq!(source.kind, CordisRuntimeSourceKind::Host);
        assert!(source.capabilities.is_empty());
        assert!(source.source_id.as_str().starts_with("host-"));
    }

    #[test]
    fn client_source_reuses_valid_stored_identity() {
        dsh_prelude::tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async {
                let storage = MemoryStorage(Mutex::new(HashMap::new()));
                storage.set(CLIENT_SOURCE_STORAGE_KEY, "client-stable");
                let source = ClientRealmSource::claim("Tab", &storage, None, 5.0)
                    .await
                    .unwrap();
                assert_eq!(source.source_id.as_str(), "client-stable");
                let descriptor = source.connect(true, "https://client.test");
                assert_eq!(descriptor.capabilities.len(), 3);
            });
    }
}
