//! Narrow cross-lane service seams consumed by the two tool-cordis plugin rows.
//!
//! The concrete Host inspect registry and scoped Tool registry are owned by
//! other migration units. These facades expose exactly the operations the
//! TypeScript package uses; adapters must preserve object identity for Agent
//! handles and cancellation signals.

use super::errors::InspectQueryFailure;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Opaque Agent object forwarded without interpretation.
///
/// The Tool provider passes this same handle to `tools.schemas(agent)`, and the
/// inspect registry forwards it to Host provider query contexts or uses its
/// owning Session for Client routing.
pub type AgentHandle = Arc<dyn Any + Send + Sync>;

/// Cooperative tool-call cancellation signal.
///
/// This local signal is intentionally minimal. Integration adapters may replace
/// it with the core Agent cancellation lane as long as identity and abort state
/// are preserved across the inspect query boundary.
#[derive(Clone, Default)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
}

impl AbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

impl std::fmt::Debug for AbortSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortSignal")
            .field("aborted", &self.is_aborted())
            .finish()
    }
}

/// Platform plane understood by the inspection router.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InspectPlatform {
    Host,
    Client,
}

impl InspectPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Client => "client",
        }
    }
}

/// One inspect method's machine-readable contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectMethodManifest {
    /// Method name, unique within its provider.
    pub name: String,
    /// What the query returns and when to use it.
    pub description: String,
    /// JSON Schema accepted by the query.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// JSON Schema produced by the query.
    #[serde(rename = "outputSchema")]
    pub output_schema: Value,
}

/// Serializable directory entry for one inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectProviderManifest {
    /// Provider identity, unique within one platform.
    pub id: String,
    /// Capability described by this provider.
    pub description: String,
    /// Explicit read-only queries.
    pub methods: Vec<CordisInspectMethodManifest>,
}

/// Complete provider directory row: platform first in the TypeScript object,
/// then the manifest fields flattened into the same row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectProviderView {
    pub platform: InspectPlatform,
    #[serde(flatten)]
    pub manifest: CordisInspectProviderManifest,
}

/// RAII-style registration disposal. Implementations must be idempotent where
/// administrative removal can race plugin unload.
pub trait RegistrationDisposer: Send {
    fn dispose(self: Box<Self>);
}

/// Host inspect registry seam used by both plugin rows.
#[async_trait]
pub trait CordisInspectFacade: Send + Sync {
    /// Register one process-global Host provider and return its exact disposer.
    /// Duplicate or malformed manifests fail loudly.
    fn register(
        &self,
        registration: super::providers::HostCordisInspectProviderRegistration,
    ) -> Result<Box<dyn RegistrationDisposer>, String>;

    /// Host providers followed by the mirrored Client providers.
    fn list(&self) -> Vec<CordisInspectProviderView>;

    /// Execute one provider method on its owning platform, forwarding Agent and
    /// cancellation identity exactly.
    async fn query(
        &self,
        platform: InspectPlatform,
        provider: &str,
        method: &str,
        input: Option<Value>,
        agent: AgentHandle,
        signal: AbortSignal,
    ) -> Result<Value, InspectQueryFailure>;
}

/// Scoped Tool registry seam used by this package.
pub trait CordisToolsFacade: Send + Sync {
    /// Register the single model-facing tool and return its exact removal effect.
    fn register_cordis_inspect(
        &self,
        tool: super::tool::CordisInspectTool,
    ) -> Result<Box<dyn RegistrationDisposer>, String>;

    /// Project every Tool schema currently callable by this Agent, including
    /// scoped and dynamic registrations.
    fn schemas(&self, agent: &AgentHandle) -> Value;
}

/// Service handle stored under Cordis key `cordisInspect`.
#[derive(Clone)]
pub struct CordisInspectHandle(pub Arc<dyn CordisInspectFacade>);

impl CordisInspectHandle {
    pub fn new(registry: Arc<dyn CordisInspectFacade>) -> Self {
        Self(registry)
    }
}

impl std::ops::Deref for CordisInspectHandle {
    type Target = dyn CordisInspectFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// Service handle stored under Cordis key `tools`.
#[derive(Clone)]
pub struct CordisToolsHandle(pub Arc<dyn CordisToolsFacade>);

impl CordisToolsHandle {
    pub fn new(registry: Arc<dyn CordisToolsFacade>) -> Self {
        Self(registry)
    }
}

impl std::ops::Deref for CordisToolsHandle {
    type Target = dyn CordisToolsFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}
