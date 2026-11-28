//! Narrow cross-lane facades owned by neighboring migration units.
//!
//! The TypeScript oracle injects cordis services (`fs`, `sessionProjections`,
//! `systemPrompt`) and operates on core `Agent`/`Session` objects. Those
//! domains migrate in other units; this unit defines exactly the surface it
//! consumes, no more. Integration agents must adapt these exact traits:
//!
//! - [`FsFacade`]: `@deepseek-ai/dsh-fs` — `resolve` produces an opaque
//!   branded target, `stat` inspects it, `process_path` renders the canonical
//!   execution-world path. The backend may be remote; do not assume host paths.
//! - [`SessionFacade`]: core `@deepseek-ai/dsh-session` — immutable header,
//!   the durable ordered event log, and `append` committing one event.
//! - [`AgentFacade`]: core `@deepseek-ai/dsh-agent` — the owning fiber's
//!   liveness and model-visible user-message injection.
//!
//! The `working-directory` projection fold itself is *not* a facade: this unit
//! owns it (see `projection.rs`), because the projection registration in the
//! oracle is part of this package's own contribution.

use std::fmt::{Debug, Formatter};
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;

use super::cancel::CancellationToken;
use super::error::HarnessError;

/// A path resolved by a backend into a stable identity, mirroring the branded
/// `FsTarget` of `@deepseek-ai/dsh-fs`. Only [`FsFacade::resolve`] manufactures
/// one; consumers treat it as opaque.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FsTarget(String);

impl FsTarget {
    /// Branded construction is restricted to filesystem backends.
    pub fn brand(identity: String) -> Self {
        Self(identity)
    }

    /// The opaque backend identity, for backends that need their own key back.
    pub fn identity(&self) -> &str {
        &self.0
    }
}

impl Debug for FsTarget {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FsTarget").field(&self.0).finish()
    }
}

/// Entry kind reported by [`FsFacade::stat`], mirroring `FsInfo['type']`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsFileType {
    /// A directory; the only kind a working directory may commit.
    Directory,
    /// A regular file.
    File,
    /// A symbolic link that was not followed to a directory.
    Symlink,
    /// Anything else (fifo, socket, device).
    Other,
}

impl FsFileType {
    /// Type tag exactly as the TypeScript `FsInfo` discriminant.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::File => "file",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }
}

/// Stat result for one resolved target, mirroring `FsInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsInfo {
    /// Entry kind; only `directory` satisfies working-directory validation.
    pub file_type: FsFileType,
}

/// The consumed surface of `@deepseek-ai/dsh-fs`.
#[async_trait]
pub trait FsFacade: Send + Sync {
    /// Resolve `path` (relative to `cwd` when given) into a stable branded
    /// target. Mirrors `fs.resolve(path, { cwd, signal })`: resolution is
    /// lexical plus backend canonicalization; it does not require existence.
    async fn resolve(
        &self,
        path: &str,
        cwd: Option<&str>,
        signal: &CancellationToken,
    ) -> Result<FsTarget, HarnessError>;

    /// Inspect a resolved target; `None` when it does not exist.
    /// Mirrors `fs.stat(target, signal)`.
    async fn stat(
        &self,
        target: &FsTarget,
        signal: &CancellationToken,
    ) -> Result<Option<FsInfo>, HarnessError>;

    /// The canonical execution-world path of a resolved target, committed to
    /// the durable log. Mirrors `fs.processPath(target)`.
    fn process_path(&self, target: &FsTarget) -> String;
}

/// One durable event of a Session log in replay order, reduced to what the
/// projection fold consumes: the discriminant type and the JSON payload.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionEventSnapshot {
    /// Event type discriminant, e.g. `workspace-root/change`.
    pub type_: String,
    /// Event payload; for `workspace-root/change` an object with `cwd`.
    pub data: Value,
}

/// The consumed surface of core `@deepseek-ai/dsh-session`.
pub trait SessionFacade: Send + Sync {
    /// Stable identity key for per-session serialization. Mirrors object
    /// identity of the TypeScript `Session` in the pending-operation map.
    fn id(&self) -> String;

    /// Immutable Session-header original project directory, if recorded.
    /// Mirrors `session.header.cwd`.
    fn header_cwd(&self) -> Option<String>;

    /// The durable event log in append order. Mirrors `snapshotEvents()` for
    /// the projection fold; only `type`/`data` are consumed.
    fn snapshot_events(&self) -> Vec<SessionEventSnapshot>;

    /// Commit one durable event. Mirrors `session.append(type, data)`:
    /// publication happens here, never before validation succeeded. The
    /// oracle append is fallible even though its TypeScript return type is the
    /// committed event; validation, detached-store, and reentrancy failures
    /// throw at the append site, so the native facade exposes them instead of
    /// swallowing them.
    fn append(&self, event_type: &str, data: Value) -> Result<(), HarnessError>;
}

/// The consumed surface of core `@deepseek-ai/dsh-agent`.
pub trait AgentFacade: Send + Sync {
    /// The owned Session. Mirrors `agent.session`.
    fn session(&self) -> Arc<dyn SessionFacade>;

    /// `agent.ctx.fiber.assertActive()`: rejects directory validation and
    /// commit when the owning fiber was disposed mid-operation. The error is
    /// the cordis fiber inactivity failure (`inactive context`).
    fn assert_active(&self) -> Result<(), HarnessError>;

    /// Queue a model-visible user message with the given source kind, mirroring
    /// `agent.inject(createUserMessage({ content, source: { kind } }))`.
    /// A failure here must not revert committed state — the caller warns.
    fn inject_user_message(&self, text: &str, source_kind: &str) -> Result<(), HarnessError>;
}

/// Waterfall request of `working-directory/access`, exactly as the oracle:
/// owner, requested path (`None` validates the current directory), and the
/// access's cancellation.
#[derive(Clone)]
pub struct AccessRequest {
    /// Owner Agent of the access.
    pub agent: Arc<dyn AgentFacade>,
    /// Requested path; `None` validates the current directory.
    pub path: Option<String>,
    /// The access's combined cancellation.
    pub signal: CancellationToken,
}
