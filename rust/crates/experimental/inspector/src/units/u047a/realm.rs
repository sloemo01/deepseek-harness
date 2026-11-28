//! Stable Client source identity with a fresh descriptor for each WebSocket generation.
//!
//! Port of `client/inspection/realm.ts`. Browser `sessionStorage`, Web Locks,
//! `performance.timeOrigin`, and `location.origin` sit behind narrow facades so the
//! identity claiming algorithm — persisted-tab reuse, copied-tab lock rejection,
//! fresh-id regeneration — stays exact and testable.

use dsh_prelude::async_trait;

use crate::units::u046a::cordis::CordisRuntimeSourceKind;
use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};
use crate::units::u046a::protocol::{InspectorSourceCapability, InspectorSourceDescriptor};

const CLIENT_SOURCE_STORAGE_KEY: &str = "dsh.experimental-inspector.client-source-id.v0";
const CLIENT_SOURCE_LOCK_PREFIX: &str = "dsh.experimental-inspector.client-source:";

/// Narrow page-lifetime storage seam mirroring `sessionStorage`.
pub trait ClientSessionStorage: Send + Sync {
    fn get_item(&self, key: &str) -> Option<String>;
    fn set_item(&self, key: &str, value: &str);
}

/// Narrow Web Locks seam: claiming a tab identity while its original tab is live fails.
#[async_trait]
pub trait ClientLockManager: Send + Sync {
    /// Request the named lock if immediately available. Returns a release closure
    /// when the lock was acquired, or `None` when another tab holds it.
    async fn request_if_available(&self, name: &str) -> Option<Box<dyn FnOnce() + Send>>;
}

/// Narrow realm environment seam for time origin and location.
pub trait ClientRealmEnvironment: Send + Sync {
    /// `performance.timeOrigin` of the realm.
    fn time_origin_ms(&self) -> f64;

    /// `location.origin`, or the empty string outside navigable documents.
    fn origin(&self) -> String;
}

/// Cryptographically random v4 UUID of one regenerated identity.
pub trait ClientUuidSource: Send + Sync {
    fn random_uuid(&self) -> String;
}

fn generated_client_source_id(uuids: &dyn ClientUuidSource) -> InspectorSourceId {
    InspectorSourceId::new(format!("client-{}", uuids.random_uuid()))
        .expect("uuid-derived identities satisfy the opaque-id shape")
}

fn session_client_source_id(
    storage: &dyn ClientSessionStorage,
    uuids: &dyn ClientUuidSource,
) -> InspectorSourceId {
    let generated = generated_client_source_id(uuids);
    if let Some(stored) = storage.get_item(CLIENT_SOURCE_STORAGE_KEY) {
        if let Ok(valid) = InspectorSourceId::new(stored.clone()) {
            return valid;
        }
        // Invalid page-owned storage is replaced with a fresh protocol identity below.
    }
    persist_client_source_id(storage, &generated);
    generated
}

fn persist_client_source_id(storage: &dyn ClientSessionStorage, source_id: &InspectorSourceId) {
    // Disabled or unavailable session storage limits identity to this page lifetime.
    storage.set_item(CLIENT_SOURCE_STORAGE_KEY, source_id.as_str());
}

/// Capabilities advertised by a browser Client source.
///
/// Cross-lane facade: `bridgeCapabilities` belongs to u066b
/// (`client/cdp/index.ts`). The exact capability composition is: synthetic Runtime
/// execution contexts with the page origin, Console forwarding, and — when the built
/// Client bundle is present — source reads.
pub fn bridge_capabilities(origin: &str, has_sources: bool) -> Vec<InspectorSourceCapability> {
    let mut capabilities = vec![
        InspectorSourceCapability::ClientRuntime {
            origin: origin.to_owned(),
        },
        InspectorSourceCapability::ClientConsole,
    ];
    if has_sources {
        capabilities.push(InspectorSourceCapability::ClientSources);
    }
    capabilities
}

/// Owns one browser realm's stable source id across transport reconnects.
pub struct ClientRealmSource {
    /// Logical source id retained across reconnecting transport generations.
    pub source_id: InspectorSourceId,
    label: String,
    release_claim: Option<Box<dyn FnOnce() + Send>>,
    environment: std::sync::Arc<dyn ClientRealmEnvironment>,
}

impl ClientRealmSource {
    pub fn new(
        label: impl Into<String>,
        source_id: InspectorSourceId,
        environment: std::sync::Arc<dyn ClientRealmEnvironment>,
    ) -> Self {
        Self {
            source_id,
            label: label.into(),
            release_claim: None,
            environment,
        }
    }

    /// Claim the tab identity before opening its source transport. Environments with
    /// Web Locks reject a copied `sessionStorage` identity while its original tab
    /// remains live; a fresh id is persisted and claimed instead.
    pub async fn claim(
        label: impl Into<String>,
        storage: &dyn ClientSessionStorage,
        uuids: &dyn ClientUuidSource,
        locks: Option<&dyn ClientLockManager>,
        environment: std::sync::Arc<dyn ClientRealmEnvironment>,
    ) -> Self {
        let mut source_id = session_client_source_id(storage, uuids);
        let Some(locks) = locks else {
            return Self::new(label, source_id, environment);
        };
        loop {
            let release = locks
                .request_if_available(&format!("{CLIENT_SOURCE_LOCK_PREFIX}{source_id}"))
                .await;
            if let Some(release) = release {
                persist_client_source_id(storage, &source_id);
                let mut source = Self::new(label, source_id, environment);
                source.release_claim = Some(release);
                return source;
            }
            source_id = generated_client_source_id(uuids);
        }
    }

    /// Create the descriptor for one newly admitted transport generation.
    pub fn connect(
        &self,
        has_sources: bool,
        uuids: &dyn ClientUuidSource,
    ) -> InspectorSourceDescriptor {
        InspectorSourceDescriptor {
            source_id: self.source_id.clone(),
            generation: InspectorSourceGeneration::new(uuids.random_uuid())
                .expect("uuid generations satisfy the opaque-id shape"),
            kind: CordisRuntimeSourceKind::Client,
            label: self.label.clone(),
            time_origin_ms: self.environment.time_origin_ms(),
            capabilities: bridge_capabilities(&self.environment.origin(), has_sources),
        }
    }

    /// Release this page's identity claim.
    pub fn close(&mut self) {
        if let Some(release) = self.release_claim.take() {
            release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MemoryStorage {
        entries: Mutex<HashMap<String, String>>,
    }

    impl ClientSessionStorage for MemoryStorage {
        fn get_item(&self, key: &str) -> Option<String> {
            self.entries.lock().unwrap().get(key).cloned()
        }

        fn set_item(&self, key: &str, value: &str) {
            self.entries
                .lock()
                .unwrap()
                .insert(key.to_owned(), value.to_owned());
        }
    }

    struct SequenceUuids {
        next: Mutex<u64>,
    }

    impl ClientUuidSource for SequenceUuids {
        fn random_uuid(&self) -> String {
            let mut guard = self.next.lock().unwrap();
            *guard += 1;
            format!("00000000-0000-4000-8000-{:012}", *guard)
        }
    }

    struct TestLocks {
        held: Mutex<std::collections::HashSet<String>>,
    }

    #[async_trait]
    impl ClientLockManager for TestLocks {
        async fn request_if_available(&self, name: &str) -> Option<Box<dyn FnOnce() + Send>> {
            let mut held = self.held.lock().unwrap();
            if held.contains(name) {
                return None;
            }
            held.insert(name.to_owned());
            let name = name.to_owned();
            // Note: the release closure in this test double does not re-enter the
            // lock set; it only proves the claim callback reached the source.
            Some(Box::new(move || {
                let _ = &name;
            }))
        }
    }

    struct TestEnvironment;

    impl ClientRealmEnvironment for TestEnvironment {
        fn time_origin_ms(&self) -> f64 {
            1234.5
        }

        fn origin(&self) -> String {
            "https://app.test".to_owned()
        }
    }

    #[tokio::test]
    async fn persisted_identity_is_reused_when_unlocked() {
        let storage = MemoryStorage {
            entries: Mutex::new(HashMap::new()),
        };
        storage.set_item(CLIENT_SOURCE_STORAGE_KEY, "client-persisted");
        let uuids = SequenceUuids {
            next: Mutex::new(0),
        };
        let source = ClientRealmSource::claim(
            "Tab",
            &storage,
            &uuids,
            None,
            std::sync::Arc::new(TestEnvironment),
        )
        .await;
        assert_eq!(source.source_id.as_str(), "client-persisted");
    }

    #[tokio::test]
    async fn held_lock_forces_a_fresh_persisted_identity() {
        let storage = MemoryStorage {
            entries: Mutex::new(HashMap::new()),
        };
        storage.set_item(CLIENT_SOURCE_STORAGE_KEY, "client-original");
        let locks = TestLocks {
            held: Mutex::new(std::collections::HashSet::from([format!(
                "{CLIENT_SOURCE_LOCK_PREFIX}client-original"
            )])),
        };
        let uuids = SequenceUuids {
            next: Mutex::new(0),
        };
        let source = ClientRealmSource::claim(
            "Tab",
            &storage,
            &uuids,
            Some(&locks),
            std::sync::Arc::new(TestEnvironment),
        )
        .await;
        assert_ne!(source.source_id.as_str(), "client-original");
        assert!(source.source_id.as_str().starts_with("client-"));
        // The replacement identity is persisted for the next generation.
        assert_eq!(
            storage.get_item(CLIENT_SOURCE_STORAGE_KEY).as_deref(),
            Some(source.source_id.as_str())
        );
    }

    #[tokio::test]
    async fn connect_mints_fresh_generations_with_capabilities() {
        let storage = MemoryStorage {
            entries: Mutex::new(HashMap::new()),
        };
        let uuids = SequenceUuids {
            next: Mutex::new(0),
        };
        let source = ClientRealmSource::claim(
            "Tab",
            &storage,
            &uuids,
            None,
            std::sync::Arc::new(TestEnvironment),
        )
        .await;
        let first = source.connect(true, &uuids);
        let second = source.connect(false, &uuids);
        assert_ne!(first.generation, second.generation);
        assert_eq!(first.time_origin_ms, 1234.5);
        assert_eq!(
            first.capabilities,
            vec![
                InspectorSourceCapability::ClientRuntime {
                    origin: "https://app.test".to_owned()
                },
                InspectorSourceCapability::ClientConsole,
                InspectorSourceCapability::ClientSources,
            ]
        );
        // Without the built Client bundle, source reads are not advertised.
        assert_eq!(
            second.capabilities,
            vec![
                InspectorSourceCapability::ClientRuntime {
                    origin: "https://app.test".to_owned()
                },
                InspectorSourceCapability::ClientConsole,
            ]
        );
    }
}
