//! Abstract subprocess runtime service and cordis registration adapter.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{anyhow, async_trait};
use tokio_util::sync::CancellationToken;

use super::types::{
    SubprocessHandle, SubprocessResult, SubprocessSpawnSpec, SubprocessTerminalEnvironment,
    SubprocessTerminalHandle, SubprocessTerminalSpawnSpec,
};

/// Service key occupied by the one subprocess implementation in a context.
pub const SUBPROCESS_SERVICE_KEY: &str = "subprocess";

/// Abstract subprocess service.
///
/// Implementations must honor the oracle seam contract:
/// executable paths belong to one execution world shared with the mounted
/// filesystem provider; collect-mode readers are offset-based and
/// non-consuming; termination and exit waiting observe the same managed range;
/// service disposal terminates and awaits all still-running managed processes;
/// terminal allocation owns byte I/O, foreground groups, signalling, and
/// whole-session quiescence. Command defaulting, shell semantics, deadlines,
/// protocol framing, terminal readiness, and presentation belong to consumers.
#[async_trait]
pub trait SubprocessRuntime: Send + Sync {
    /// Resolve one configured executable in this provider's execution world.
    ///
    /// Absolute paths are verified; bare names use the provider's scrubbed
    /// PATH plus explicit environment overrides. Relative paths containing
    /// separators are rejected because their resolution base is undefined.
    async fn resolve_executable(
        &self,
        command: &str,
        env: Option<&BTreeMap<String, String>>,
        signal: Option<&CancellationToken>,
    ) -> SubprocessResult<String>;

    /// Inspect shell-selection facts in the provider's execution environment.
    async fn terminal_environment(
        &self,
        signal: Option<&CancellationToken>,
    ) -> SubprocessResult<SubprocessTerminalEnvironment>;

    /// Start one managed child process from a fully-specified spec.
    ///
    /// Rust represents the oracle's synchronous pre-handle throw as `Err` and
    /// the live handle as `Ok`.
    fn spawn(&self, spec: SubprocessSpawnSpec) -> SubprocessResult<Arc<dyn SubprocessHandle>>;

    /// Allocate a real terminal and start one owned process session.
    async fn spawn_terminal(
        &self,
        spec: SubprocessTerminalSpawnSpec,
    ) -> SubprocessResult<Arc<dyn SubprocessTerminalHandle>>;
}

/// Type-erased subprocess service value registered in cordis.
#[derive(Clone)]
pub struct SubprocessRuntimeService {
    runtime: Arc<dyn SubprocessRuntime>,
}

impl SubprocessRuntimeService {
    pub fn new(runtime: Arc<dyn SubprocessRuntime>) -> Self {
        Self { runtime }
    }

    pub fn runtime(&self) -> Arc<dyn SubprocessRuntime> {
        self.runtime.clone()
    }
}

impl Deref for SubprocessRuntimeService {
    type Target = dyn SubprocessRuntime;

    fn deref(&self) -> &Self::Target {
        self.runtime.as_ref()
    }
}

/// Plugin adapter for a concrete Rust subprocess runtime.
///
/// The TypeScript oracle's abstract class registers itself as the
/// `subprocess` service through cordis' service constructor. Rust plugin
/// activation is object-based, so providers wrap their runtime in this
/// adapter; cordis still enforces the one-service-per-context rule.
pub struct SubprocessRuntimePlugin {
    service: SubprocessRuntimeService,
}

impl SubprocessRuntimePlugin {
    pub fn new(runtime: Arc<dyn SubprocessRuntime>) -> Self {
        Self {
            service: SubprocessRuntimeService::new(runtime),
        }
    }
}

#[async_trait]
impl Plugin for SubprocessRuntimePlugin {
    fn name(&self) -> &'static str {
        SUBPROCESS_SERVICE_KEY
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        ctx.provide(SUBPROCESS_SERVICE_KEY, Arc::new(self.service.clone()))?;
        Ok(())
    }
}
