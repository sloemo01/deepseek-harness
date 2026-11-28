//! Spill storage service vocabulary ported from `packages/spill/spill`.
//!
//! The TypeScript package is the Service Definition half of the spill
//! capability seam: it defines the branded vocabulary and the abstract
//! `ctx.spillStore` service, while concrete backends decide how artifacts are
//! stored. In Rust the service is an object-safe async trait plus narrow
//! registration helpers for the native Cordis runtime.
//!
//! CROSS-LANE FACADES: `SessionId` and `ToolCallId` are transparent local
//! brands because the canonical session and LLM identity types are owned by
//! other migration lanes. They preserve the exact stringly wire semantics; an
//! integration pass may replace them with the canonical brands without changing
//! serialization or behavior.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Cordis service key declared by the TypeScript `Service` base constructor.
pub const SERVICE_KEY: &str = "spillStore";

macro_rules! transparent_brand {
    ($name:ident, $oracle:literal) => {
        #[doc = concat!("Validation-free branded string facade for TypeScript `", $oracle, "`.")]
        ///
        /// Branding preserves the exact string supplied by its producer. It is
        /// deliberately not a generated identifier, a path validator, or a
        /// parseable locator format.
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Brand an implementation-produced string without changing it.
            pub fn new_unchecked(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self::new_unchecked(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self::new_unchecked(value)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl std::ops::Deref for $name {
            type Target = str;

            fn deref(&self) -> &Self::Target {
                self.as_str()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

transparent_brand!(SpillLocator, "SpillLocator");
transparent_brand!(SessionId, "SessionId");
transparent_brand!(ToolCallId, "ToolCallId");

/// Brand a backend-produced locator string, exactly like the TypeScript
/// value function exported beside the `SpillLocator` type.
pub fn spill_locator(locator: String) -> SpillLocator {
    SpillLocator::new_unchecked(locator)
}

/// Save-time storage namespace for one artifact.
///
/// Forked sessions inherit locators already present in their seeded logs;
/// artifacts are not copied or re-owned, and post-fork spills use the child
/// session id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpillOwner {
    pub session_id: SessionId,
}

/// Producer of a spilled artifact. This is descriptive provenance only,
/// never access control.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SpillSource {
    /// A result produced by one model-issued tool call.
    Tool {
        /// The tool whose result was spilled (for example `web_fetch`).
        #[serde(rename = "toolName")]
        tool_name: String,
        /// The model-issued call id the result belongs to.
        #[serde(rename = "callId")]
        call_id: ToolCallId,
        /// A short human label for the artifact (for example `result`).
        label: String,
    },
    /// A projection captured from another session.
    SessionReference {
        /// Session whose projected conversation was captured.
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        /// Host-provided label for the referenced session.
        label: String,
    },
}

/// One request to persist text to a spill artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTextSpill {
    pub owner: SpillOwner,
    pub source: SpillSource,
    /// Caller-supplied base-name hint. Backends sanitize it to one safe path
    /// segment before use; it is a hint, never a path.
    pub suggested_name: String,
    /// Full UTF-8 text to persist verbatim.
    pub content: String,
}

/// Saved artifact location, exact byte length, and backend-specific retrieval guidance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpillRef {
    pub locator: SpillLocator,
    pub bytes: usize,
    pub retrieval_hint: String,
}

/// Abstract spill backend contract.
///
/// Implementations must persist the complete content verbatim beneath a
/// private session-scoped location, choose a collision-free name derived from
/// (never equal by construction to) `suggested_name`, and reject real storage
/// failures rather than truncating or silently dropping content. The contract
/// intentionally owns no retention policy, tool-result replacement, retrieval,
/// or search API.
#[async_trait]
pub trait SpillStore: Send + Sync {
    /// Persist the complete content verbatim and return its model-facing
    /// locator, exact byte length, and retrieval guidance.
    async fn save_text(&self, input: SaveTextSpill) -> std::io::Result<SpillRef>;
}

/// Sized service cell for the trait-object provider. The native Cordis service
/// map stores typed `Arc` values, so the trait object is published behind this
/// newtype to keep lookup type inference exact.
pub struct SpillStoreProvider(pub Arc<dyn SpillStore>);

/// Register a backend under the `spillStore` service key, mirroring the
/// TypeScript `Service` constructor. Cordis rejects a second provider and
/// removes this one when the registering activation is disposed.
pub fn provide(
    ctx: &dsh_cordis::Context,
    service: Arc<dyn SpillStore>,
) -> Result<(), dsh_cordis::ContextError> {
    ctx.provide(SERVICE_KEY, Arc::new(SpillStoreProvider(service)))
}

/// Read the registered backend, mirroring `ctx.spillStore` for declared consumers.
pub fn locate(ctx: &dsh_cordis::Context) -> Option<Arc<dyn SpillStore>> {
    ctx.get::<SpillStoreProvider>(SERVICE_KEY)
        .map(|cell| cell.0.clone())
}

/// Plugin adapter for backends whose Rust implementation is already a trait object.
///
/// This preserves the oracle's load-one-service behavior without requiring
/// every backend crate to duplicate the service-key registration boilerplate.
pub struct SpillStorePlugin {
    service: Arc<dyn SpillStore>,
}

impl SpillStorePlugin {
    pub fn new(service: Arc<dyn SpillStore>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl dsh_cordis::Plugin for SpillStorePlugin {
    fn name(&self) -> &'static str {
        SERVICE_KEY
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
        provide(ctx, self.service.clone())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use serde_json::json;
    use std::sync::Mutex;

    struct StubStore {
        last: Mutex<Option<SaveTextSpill>>,
    }

    #[async_trait]
    impl SpillStore for StubStore {
        async fn save_text(&self, input: SaveTextSpill) -> std::io::Result<SpillRef> {
            let bytes = input.content.len();
            let locator = format!("/stub/{}", input.suggested_name);
            *self.last.lock().expect("stub poisoned") = Some(input);
            Ok(SpillRef {
                locator: SpillLocator::new_unchecked(locator),
                bytes,
                retrieval_hint: "Use the stub reader.".into(),
            })
        }
    }

    fn request(content: &str) -> SaveTextSpill {
        SaveTextSpill {
            owner: SpillOwner {
                session_id: SessionId::from("s1"),
            },
            source: SpillSource::Tool {
                tool_name: "web_fetch".into(),
                call_id: ToolCallId::from("c1"),
                label: "result".into(),
            },
            suggested_name: "web_fetch.txt".into(),
            content: content.into(),
        }
    }

    struct StubPlugin {
        service: Arc<StubStore>,
        context: Arc<Mutex<Option<dsh_cordis::Context>>>,
    }

    #[async_trait]
    impl dsh_cordis::Plugin for StubPlugin {
        fn name(&self) -> &'static str {
            "stub-spill-store"
        }

        async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
            provide(ctx, self.service.clone())?;
            *self.context.lock().expect("context slot poisoned") = Some(ctx.clone());
            Ok(())
        }
    }

    #[test]
    fn branding_preserves_the_exact_string() {
        assert_eq!(
            spill_locator("/tmp/a spill.txt".into()).as_str(),
            "/tmp/a spill.txt"
        );
        assert_eq!(SpillLocator::from("").as_str(), "");
        assert_eq!(
            serde_json::to_value(SpillLocator::from("x")).unwrap(),
            json!("x")
        );
    }

    #[test]
    fn vocabulary_uses_exact_typescript_wire_names() {
        let input = request("hello");
        assert_eq!(
            serde_json::to_value(&input).unwrap(),
            json!({
                "owner": { "sessionId": "s1" },
                "source": {
                    "kind": "tool",
                    "toolName": "web_fetch",
                    "callId": "c1",
                    "label": "result"
                },
                "suggestedName": "web_fetch.txt",
                "content": "hello"
            })
        );

        let reference = SpillRef {
            locator: SpillLocator::from("/stub/web_fetch.txt"),
            bytes: 5,
            retrieval_hint: "Use the stub reader.".into(),
        };
        assert_eq!(
            serde_json::to_value(&reference).unwrap(),
            json!({
                "locator": "/stub/web_fetch.txt",
                "bytes": 5,
                "retrievalHint": "Use the stub reader."
            })
        );
    }

    #[test]
    fn session_reference_discriminator_is_exact() {
        let source = SpillSource::SessionReference {
            session_id: SessionId::from("source-session"),
            label: "prior session".into(),
        };
        assert_eq!(
            serde_json::to_value(&source).unwrap(),
            json!({
                "kind": "session-reference",
                "sessionId": "source-session",
                "label": "prior session"
            })
        );
    }

    #[test]
    fn registered_backend_saves_verbatim_utf8() {
        futures::executor::block_on(async {
            let service = Arc::new(StubStore {
                last: Mutex::new(None),
            });
            let context_slot = Arc::new(Mutex::new(None));
            let mut runtime = dsh_cordis::Runtime::new();
            runtime
                .mount(&StubPlugin {
                    service: service.clone(),
                    context: context_slot.clone(),
                })
                .await
                .unwrap();

            let ctx = context_slot
                .lock()
                .expect("context slot poisoned")
                .clone()
                .expect("activation context captured");
            let store = locate(&ctx).expect("spillStore registered");
            let reference = store.save_text(request("hé😀")).await.unwrap();
            assert_eq!(reference.locator.as_str(), "/stub/web_fetch.txt");
            assert_eq!(reference.bytes, "hé😀".len());
            assert_eq!(reference.retrieval_hint, "Use the stub reader.");
            assert_eq!(
                service
                    .last
                    .lock()
                    .expect("stub poisoned")
                    .as_ref()
                    .expect("request recorded")
                    .content,
                "hé😀"
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn duplicate_provider_is_rejected_and_first_provider_survives() {
        futures::executor::block_on(async {
            let service = Arc::new(StubStore {
                last: Mutex::new(None),
            });
            let first_context = Arc::new(Mutex::new(None));
            let second_context = Arc::new(Mutex::new(None));
            let mut runtime = dsh_cordis::Runtime::new();
            runtime
                .mount(&StubPlugin {
                    service: service.clone(),
                    context: first_context.clone(),
                })
                .await
                .unwrap();
            let error = runtime
                .mount(&StubPlugin {
                    service,
                    context: second_context,
                })
                .await
                .expect_err("duplicate spillStore must reject");
            assert!(error.to_string().contains("stub-spill-store"));
            let ctx = first_context
                .lock()
                .expect("context slot poisoned")
                .clone()
                .expect("first context captured");
            assert!(locate(&ctx).is_some());
            runtime.shutdown().await;
        });
    }

    #[test]
    fn disposal_releases_the_service() {
        futures::executor::block_on(async {
            let service = Arc::new(StubStore {
                last: Mutex::new(None),
            });
            let context_slot = Arc::new(Mutex::new(None));
            let mut runtime = dsh_cordis::Runtime::new();
            runtime
                .mount(&StubPlugin {
                    service,
                    context: context_slot.clone(),
                })
                .await
                .unwrap();
            let ctx = context_slot
                .lock()
                .expect("context slot poisoned")
                .clone()
                .expect("activation context captured");
            assert!(locate(&ctx).is_some());
            runtime.shutdown().await;
            assert!(locate(&ctx).is_none());
        });
    }
}
