//! File-reference discovery seam shared by host-backed user interfaces.
//!
//! Rust port of `packages/context/file-reference/src/index.ts` plus its
//! `grammar.ts` and `types.ts` modules.

pub mod grammar;
pub mod types;

pub use grammar::{active_at_token, format_file_mention};
pub use types::{ActiveAtToken, FileReferenceCandidate, FileReferenceKind};

use dsh_prelude::async_trait;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Model guidance for path-only references selected by a user interface.
pub const FILE_REFERENCE_PROMPT: &str = "Tokens prefixed with @ are paths the user explicitly referenced. Relative paths resolve from the workspace root; absolute paths identify files or directories on the host. A trailing slash marks a directory: list it when its contents matter. Anything else is a file: use the read tool when its contents are needed, and do not claim to have inspected it before reading. @\"...\" quotes a path containing spaces.";

/// Cordis service key declared by `FileReferenceService` in the TypeScript
/// implementation.
pub const SERVICE_KEY: &str = "fileReferences";

/// Narrow cross-lane facade for the cancellation signal the TypeScript
/// contract receives as an `AbortSignal`. The owner of the calling operation
/// clones the handle it keeps and flips it when the operation is cancelled.
#[derive(Clone, Default)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
}

/// Narrow cross-lane facade for the `Agent` type the TypeScript contract
/// accepts. Discovery only needs the working directory that bounds it, so
/// consumers adapt their agent type to this surface rather than depending on
/// the unfinished core agent crate.
pub trait FileReferenceAgent: Send + Sync {
    /// Working directory of the target agent's session.
    fn working_directory(&self) -> std::path::PathBuf;
}

/// Error reported by file-reference discovery.
#[derive(Debug, thiserror::Error)]
pub enum FileReferenceError {
    /// The caller cancelled discovery through the abort signal.
    #[error("file-reference discovery aborted")]
    Aborted,
    /// The host filesystem or search backend failed.
    #[error("file-reference discovery failed: {0}")]
    Backend(String),
}

/// Host capability for cancellable file-reference discovery.
#[async_trait]
pub trait FileReferenceService: Send + Sync {
    /// List file and directory candidates for one agent's working directory.
    ///
    /// * `agent` — target agent whose session cwd bounds discovery.
    /// * `query` — path text following `@` or `@"`.
    /// * `signal` — caller cancellation.
    ///
    /// Returns deterministic path-only candidates.
    async fn list(
        &self,
        agent: &dyn FileReferenceAgent,
        query: &str,
        signal: &AbortSignal,
    ) -> Result<Vec<FileReferenceCandidate>, FileReferenceError>;
}

/// Sized cordis service cell for the trait-object provider: `dsh-cordis`
/// stores typed `Arc` values, so trait objects publish behind this newtype.
pub struct FileReferenceProvider(pub Arc<dyn FileReferenceService>);

/// Register a provider under the cordis `fileReferences` service key, mirroring
/// the TypeScript `Service` base-class constructor.
pub fn provide(
    ctx: &dsh_cordis::Context,
    service: Arc<dyn FileReferenceService>,
) -> Result<(), dsh_cordis::ContextError> {
    ctx.provide(SERVICE_KEY, Arc::new(FileReferenceProvider(service)))
}

/// Read the registered provider, mirroring `ctx.fileReferences` for declared
/// consumers.
pub fn locate(ctx: &dsh_cordis::Context) -> Option<Arc<dyn FileReferenceService>> {
    ctx.get::<FileReferenceProvider>(SERVICE_KEY)
        .map(|cell| cell.0.clone())
}
