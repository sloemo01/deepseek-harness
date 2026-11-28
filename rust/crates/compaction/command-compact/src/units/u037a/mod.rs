//! Migration unit `u037a`: the human-facing `/compact` command over the
//! backend-independent compaction seam.
//!
//! Port of `packages/compaction/command-compact/src/index.ts`.
//!
//! # Cross-lane facades
//!
//! The owning seams this plugin consumes are not yet implemented in Rust:
//!
//! - `dsh-interaction-commands` (unit `u007c`) owns the real command registry,
//!   `CommandInvocation`, `CommandResult`, and the branded `CommandId` /
//!   `CommandDefinitionId` types.
//! - `dsh-compaction-compaction` (unit `u027a`) owns the real compaction
//!   engine seam, `ManualCompactionError`, and the compaction result shape.
//! - The agent package owns the `Agent` type the invocation carries.
//!
//! Until those lanes land, this unit defines narrow local facades —
//! [`CommandInvocation`], [`CommandResult`], [`CommandsRegistry`],
//! [`CompactionSeam`], [`ManualCompactionError`], [`AgentHandle`] — mirroring
//! the TypeScript contracts field for field. The integration pass is expected
//! to replace them with the canonical cross-crate types; every behavior of
//! the command itself (argument grammar, exact human-facing copy, cancellation
//! ordering, error classification, registration identity, drain-before-
//! teardown lifecycle) is implemented for real here.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::anyhow;
use dsh_prelude::async_trait;
use dsh_prelude::tokio;
use tokio_util::sync::CancellationToken;

/// Plugin name exactly as exported by the TypeScript module.
pub const NAME: &str = "command-compact";

/// Injected services exactly as declared by the TypeScript module.
pub const INJECT: [&str; 2] = ["commands", "compaction"];

const USAGE: &str = "Usage: /compact (no arguments)";

/// Stable plugin-owned identity of the `/compact` definition, byte-identical
/// to the TypeScript `brandString<CommandDefinitionId>` value.
pub const COMPACT_DEFINITION_ID: &str = "@deepseek-ai/dsh-command-compact";

// ---------------------------------------------------------------------------
// Branded cross-boundary ids (facades for `dsh-brand` backed types).
// ---------------------------------------------------------------------------

/// Branded pairing id minted for one command execution's lifecycle events.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommandId(pub String);

/// Branded stable identity of one command definition.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommandDefinitionId(pub String);

/// Branded durable session event sequence number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionSeq(pub u64);

// ---------------------------------------------------------------------------
// Commands seam facade (owned cross-lane by `dsh-interaction-commands`).
// ---------------------------------------------------------------------------

/// Opaque handle to the exact agent whose UI received the command.
///
/// Facade for the agent package's `Agent` type. This unit never inspects the
/// agent; it forwards the handle verbatim into the compaction seam, mirroring
/// how the TypeScript plugin passes `invocation.agent` through.
pub trait AgentHandle: Send + Sync {
    /// Downcast support so the eventual real agent type can be recovered by
    /// the compaction backend without widening this facade.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// One resolved slash-command invocation, mirroring the TypeScript
/// `CommandInvocation`. The TypeScript shape also carries an `attachments`
/// list; `/compact` declares no `input` descriptor, so no invocation of this
/// command can carry attachments and the field is intentionally absent here.
pub struct CommandInvocation {
    /// Pairing id already written to this invocation's `command/run` event.
    pub command_id: CommandId,
    /// Exact agent whose UI received the command.
    pub agent: Arc<dyn AgentHandle>,
    /// Exact text following the registered command name, including separator
    /// whitespace.
    pub raw_input: String,
    /// Cancellation signal owned by the dispatching UI request.
    pub signal: CancellationToken,
}

/// Expected command outcome rendered directly by the dispatching UI.
///
/// Facade mirroring the TypeScript `CommandResult` sum type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandResult {
    /// The command succeeded; `text` is optional human-facing copy and
    /// `source_event_seq` identifies an earlier authoritative domain event
    /// that owns a richer presentation.
    Success {
        /// Optional human-facing success copy.
        text: Option<String>,
        /// Earlier authoritative domain event that owns a richer presentation.
        source_event_seq: Option<SessionSeq>,
    },
    /// The command failed with a concise human-only outcome.
    Error {
        /// Human-facing failure copy.
        text: String,
    },
}

/// Boxed future returned by command handlers.
pub type CommandFuture = Pin<Box<dyn Future<Output = Result<CommandResult, anyhow::Error>> + Send>>;

/// Plugin-owned command registration, mirroring the TypeScript
/// `CommandDefinition` fields this plugin sets.
pub struct CommandRegistration {
    /// Stable plugin-owned identity.
    pub definition_id: Option<CommandDefinitionId>,
    /// Lowercase command name without the leading slash.
    pub name: String,
    /// Human-readable summary used in discovery UI.
    pub description: String,
    /// Invocation handler.
    pub handler: Arc<dyn Fn(CommandInvocation) -> CommandFuture + Send + Sync>,
}

/// Disposer for one command registration; calling it unregisters the command.
///
/// Facade mirroring the disposer the TypeScript registry's `register()`
/// returns through cordis effect teardown.
pub trait RegistrationDisposer: Send {
    /// Remove the registration from the registry.
    fn dispose(self: Box<Self>);
}

/// Command registry service facade owned cross-lane by
/// `dsh-interaction-commands` (unit `u007c`).
pub trait CommandsRegistry: Send {
    /// Register one command definition, returning its disposer. Registering a
    /// duplicate name fails loud in the real registry; this facade surfaces
    /// that as an error rather than a silent overwrite.
    fn register(
        &mut self,
        registration: CommandRegistration,
    ) -> Result<Box<dyn RegistrationDisposer>, anyhow::Error>;
}

// ---------------------------------------------------------------------------
// Compaction seam facade (owned cross-lane by `dsh-compaction-compaction`).
// ---------------------------------------------------------------------------

/// Stable failure class for an explicit idle-session compaction request,
/// byte-identical to the TypeScript closed union `ManualCompactionErrorCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ManualCompactionErrorCode {
    /// This process has an active compaction, or the agent is not idle.
    Busy,
    /// The compaction was cancelled.
    Cancelled,
    /// The history selected for compaction changed before it could be replaced.
    Changed,
    /// Compaction could not produce a useful summary.
    Summary,
    /// Compaction did not finish cleanly.
    Commit,
    /// Compaction finished, but the session could not be saved.
    Persistence,
}

impl ManualCompactionErrorCode {
    /// TypeScript union member spelling, for wire and log parity.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::Cancelled => "cancelled",
            Self::Changed => "changed",
            Self::Summary => "summary",
            Self::Commit => "commit",
            Self::Persistence => "persistence",
        }
    }
}

impl fmt::Display for ManualCompactionErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Expected manual-compaction failure suitable for a direct human-command
/// result, mirroring the TypeScript `ManualCompactionError` class.
#[derive(Debug)]
pub struct ManualCompactionError {
    /// Stable failure class.
    pub code: ManualCompactionErrorCode,
    /// Backend diagnostic retained as the error message.
    pub message: String,
}

impl fmt::Display for ManualCompactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ManualCompactionError {}

impl ManualCompactionError {
    /// Create one classified compaction failure.
    pub fn new(code: ManualCompactionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Successful manual-compaction outcome as consumed by `/compact`, mirroring
/// the TypeScript `CompactionResult` fields the command reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactOutcome {
    /// The seqs of all shadowed surface nodes, in surface order.
    pub shadowed_seqs: Vec<SessionSeq>,
    /// Estimated token count of the shadowed content.
    pub shadowed_token_count: u64,
    /// The seq of the appended `compaction/summary` event.
    pub summary_seq: SessionSeq,
}

/// Backend-independent compaction seam facade owned cross-lane by
/// `dsh-compaction-compaction` (unit `u027a`).
///
/// Expected failures are delivered as [`ManualCompactionError`] inside the
/// `anyhow::Error` chain so consumers recover the classification with
/// `downcast_ref`, mirroring the TypeScript `error instanceof
/// ManualCompactionError` check. Any other error is unexpected and propagates.
#[async_trait]
pub trait CompactionSeam: Send + Sync {
    /// Run one explicit idle-session compaction. Returns `Ok(None)` when no
    /// compactable history exists yet.
    async fn compact_now(
        &self,
        agent: Arc<dyn AgentHandle>,
        signal: CancellationToken,
        command_id: CommandId,
    ) -> Result<Option<CompactOutcome>, anyhow::Error>;
}

// ---------------------------------------------------------------------------
// Command behavior — the exact port of `executeCompact` / `expectedFailure`.
// ---------------------------------------------------------------------------

/// Convert expected capability failures into concise human-only outcomes.
///
/// The TypeScript closed union ends in `assertNever`; Rust's exhaustive match
/// on [`ManualCompactionErrorCode`] is the compile-time backstop, so an
/// unhandled member cannot compile rather than throwing at runtime.
fn expected_failure(error: &ManualCompactionError) -> CommandResult {
    match error.code {
        ManualCompactionErrorCode::Busy => CommandResult::Error {
            text: "Compaction is unavailable because this process has an active compaction, or the agent is not idle.".to_string(),
        },
        ManualCompactionErrorCode::Cancelled => CommandResult::Error {
            text: "Compaction cancelled.".to_string(),
        },
        ManualCompactionErrorCode::Changed => CommandResult::Error {
            text: "The history selected for compaction changed before it could be replaced. The attempt is recorded in the session log.".to_string(),
        },
        ManualCompactionErrorCode::Summary => CommandResult::Error {
            text: "Compaction could not produce a useful summary. The attempt is recorded in the session log.".to_string(),
        },
        ManualCompactionErrorCode::Commit => CommandResult::Error {
            text: "Compaction did not finish cleanly; some session history may have changed. Inspect the current session state before retrying.".to_string(),
        },
        ManualCompactionErrorCode::Persistence => CommandResult::Error {
            text: "Compaction finished, but the session could not be saved.".to_string(),
        },
    }
}

/// Execute one argument-free manual compaction request.
///
/// Exact port of the TypeScript `executeCompact`:
/// 1. Any non-whitespace `raw_input` settles as the usage error.
/// 2. A `None` outcome means no compactable history yet.
/// 3. A compacted outcome reports the shadowed item count and token estimate,
///    identifying the summary event as the richer presentation source.
/// 4. On failure, an aborted signal wins over every error class — including
///    unexpected ones — with `Compaction cancelled.`; expected classified
///    failures map to their human-only outcomes; anything else propagates.
pub async fn execute_compact(
    compaction: &dyn CompactionSeam,
    invocation: CommandInvocation,
) -> Result<CommandResult, anyhow::Error> {
    if !invocation.raw_input.trim().is_empty() {
        return Ok(CommandResult::Error {
            text: USAGE.to_string(),
        });
    }
    let result = compaction
        .compact_now(
            invocation.agent.clone(),
            invocation.signal.clone(),
            invocation.command_id.clone(),
        )
        .await;
    match result {
        Ok(None) => Ok(CommandResult::Success {
            text: Some("No compactable history yet.".to_string()),
            source_event_seq: None,
        }),
        Ok(Some(outcome)) => Ok(CommandResult::Success {
            text: Some(format!(
                "Compacted {} history items (~{} tokens).",
                outcome.shadowed_seqs.len(),
                outcome.shadowed_token_count,
            )),
            source_event_seq: Some(outcome.summary_seq),
        }),
        Err(error) => {
            if invocation.signal.is_cancelled() {
                return Ok(CommandResult::Error {
                    text: "Compaction cancelled.".to_string(),
                });
            }
            if let Some(manual) = error.downcast_ref::<ManualCompactionError>() {
                return Ok(expected_failure(manual));
            }
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin lifecycle — the exact port of `apply`.
// ---------------------------------------------------------------------------

/// In-flight operation tracker mirroring the TypeScript `active` promise set.
///
/// TypeScript promises progress independent of their observer, so the tracker
/// counts operations rather than borrowing their futures: the handler
/// increments synchronously at invocation time (matching `active.add`), and
/// the spawned operation decrements in both success and failure branches
/// (matching `.then(retire, retire)`), so drain observers can never become an
/// unhandled mirror of an expected handler rejection.
struct ActiveOperations {
    count: AtomicUsize,
    idle: tokio::sync::Notify,
    registration: Mutex<Option<Box<dyn RegistrationDisposer>>>,
}

impl ActiveOperations {
    fn enter(&self) {
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    fn retire(&self) {
        if self.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.idle.notify_waiters();
        }
    }

    /// Drain every already-started operation. Mirrors `Promise.allSettled`:
    /// failures are contained inside each operation's own result channel, so
    /// draining never itself fails.
    async fn drain(&self) {
        loop {
            if self.count.load(Ordering::SeqCst) == 0 {
                return;
            }
            self.idle.notified().await;
        }
    }
}

/// Live `/compact` plugin instance returned by [`apply`].
///
/// Owns the registration disposer and the in-flight tracker. Drop ordering is
/// the cordis effect's LIFO teardown: [`CommandCompact::shutdown`] first
/// unregisters the command so no new invocation can enter, then awaits the
/// quiescence of already-started operations.
pub struct CommandCompact {
    active: Arc<ActiveOperations>,
}

impl CommandCompact {
    /// Composite teardown, mirroring the TypeScript effect's LIFO ordering:
    /// the registration yielded second disposes first, then the drain barrier
    /// yielded first runs while no new invocation can enter.
    pub async fn shutdown(self) {
        let disposer = self
            .active
            .registration
            .lock()
            .expect("command-compact registration lock poisoned")
            .take();
        if let Some(disposer) = disposer {
            disposer.dispose();
        }
        self.active.drain().await;
    }

    /// Number of operations currently in flight; exposed for tests and for
    /// lifecycle diagnostics.
    pub fn in_flight(&self) -> usize {
        self.active.count.load(Ordering::SeqCst)
    }
}

/// Register `/compact` for every composed human-command adapter.
///
/// Exact port of the TypeScript `apply`: each invocation is detached onto the
/// runtime — matching promise semantics, where the operation progresses even
/// if the dispatching executor drops its interest — tracked in the active set
/// from synchronous invocation time until settlement in either branch, with
/// the result relayed through the returned future.
///
/// Must be called from within a Tokio runtime context; command dispatch is an
/// async surface in every embedding.
pub fn apply(
    registry: &mut dyn CommandsRegistry,
    compaction: Arc<dyn CompactionSeam>,
) -> Result<CommandCompact, anyhow::Error> {
    let active = Arc::new(ActiveOperations {
        count: AtomicUsize::new(0),
        idle: tokio::sync::Notify::new(),
        registration: Mutex::new(None),
    });

    let handler_active = active.clone();
    let handler = move |invocation: CommandInvocation| -> CommandFuture {
        let compaction = compaction.clone();
        let active = handler_active.clone();
        // `active.add(operation)`: counted synchronously at invocation time,
        // before the operation is driven by anyone.
        active.enter();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result = execute_compact(compaction.as_ref(), invocation).await;
            // Both branches retire without rethrowing: the outcome — expected
            // or unexpected — travels the result channel, never a panic.
            active.retire();
            // A dropped receiver means the dispatching executor lost interest;
            // the operation still completed and retired, matching the promise
            // settlement the TypeScript plugin observes.
            let _ = tx.send(result);
        });
        Box::pin(async move {
            match rx.await {
                Ok(result) => result,
                Err(_) => Err(anyhow::anyhow!(
                    "command-compact operation terminated before settling"
                )),
            }
        })
    };

    let disposer = registry.register(CommandRegistration {
        definition_id: Some(CommandDefinitionId(COMPACT_DEFINITION_ID.to_string())),
        name: "compact".to_string(),
        description: "Compact older conversation history".to_string(),
        handler: Arc::new(handler),
    })?;
    *active
        .registration
        .lock()
        .expect("command-compact registration lock poisoned") = Some(disposer);

    Ok(CommandCompact { active })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestAgent;

    impl AgentHandle for TestAgent {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn invocation(raw_input: &str, signal: CancellationToken) -> CommandInvocation {
        CommandInvocation {
            command_id: CommandId("command-1".to_string()),
            agent: Arc::new(TestAgent),
            raw_input: raw_input.to_string(),
            signal,
        }
    }

    struct StubCompaction {
        outcome: Mutex<Option<Result<Option<CompactOutcome>, ManualCompactionErrorCode>>>,
    }

    impl StubCompaction {
        fn success(outcome: Option<CompactOutcome>) -> Self {
            Self {
                outcome: Mutex::new(Some(Ok(outcome))),
            }
        }

        fn failing(code: ManualCompactionErrorCode) -> Self {
            Self {
                outcome: Mutex::new(Some(Err(code))),
            }
        }
    }

    #[async_trait]
    impl CompactionSeam for StubCompaction {
        async fn compact_now(
            &self,
            _agent: Arc<dyn AgentHandle>,
            _signal: CancellationToken,
            _command_id: CommandId,
        ) -> Result<Option<CompactOutcome>, anyhow::Error> {
            match self
                .outcome
                .lock()
                .expect("stub lock")
                .take()
                .expect("one-shot stub")
            {
                Ok(outcome) => Ok(outcome),
                Err(code) => Err(ManualCompactionError::new(code, "backend diagnostic").into()),
            }
        }
    }

    fn outcome(items: u64, tokens: u64, summary_seq: u64) -> CompactOutcome {
        CompactOutcome {
            shadowed_seqs: (0..items).map(SessionSeq).collect(),
            shadowed_token_count: tokens,
            summary_seq: SessionSeq(summary_seq),
        }
    }

    #[tokio::test]
    async fn rejects_arguments_with_usage() {
        let seam = StubCompaction::success(None);
        let result = execute_compact(&seam, invocation("  now", CancellationToken::new()))
            .await
            .expect("usage error is an expected result");
        assert_eq!(
            result,
            CommandResult::Error {
                text: "Usage: /compact (no arguments)".to_string()
            }
        );
    }

    #[tokio::test]
    async fn whitespace_only_input_is_argument_free() {
        let seam = StubCompaction::success(Some(outcome(3, 1200, 42)));
        let result = execute_compact(&seam, invocation("   ", CancellationToken::new()))
            .await
            .expect("success");
        assert_eq!(
            result,
            CommandResult::Success {
                text: Some("Compacted 3 history items (~1200 tokens).".to_string()),
                source_event_seq: Some(SessionSeq(42)),
            }
        );
    }

    #[tokio::test]
    async fn no_compactable_history() {
        let seam = StubCompaction::success(None);
        let result = execute_compact(&seam, invocation("", CancellationToken::new()))
            .await
            .expect("success");
        assert_eq!(
            result,
            CommandResult::Success {
                text: Some("No compactable history yet.".to_string()),
                source_event_seq: None,
            }
        );
    }

    #[tokio::test]
    async fn maps_every_expected_failure_code() {
        let cases = [
            (
                ManualCompactionErrorCode::Busy,
                "Compaction is unavailable because this process has an active compaction, or the agent is not idle.",
            ),
            (
                ManualCompactionErrorCode::Cancelled,
                "Compaction cancelled.",
            ),
            (
                ManualCompactionErrorCode::Changed,
                "The history selected for compaction changed before it could be replaced. The attempt is recorded in the session log.",
            ),
            (
                ManualCompactionErrorCode::Summary,
                "Compaction could not produce a useful summary. The attempt is recorded in the session log.",
            ),
            (
                ManualCompactionErrorCode::Commit,
                "Compaction did not finish cleanly; some session history may have changed. Inspect the current session state before retrying.",
            ),
            (
                ManualCompactionErrorCode::Persistence,
                "Compaction finished, but the session could not be saved.",
            ),
        ];
        for (code, text) in cases {
            let seam = StubCompaction::failing(code);
            let result = execute_compact(&seam, invocation("", CancellationToken::new()))
                .await
                .expect("expected failure settles as a result");
            assert_eq!(
                result,
                CommandResult::Error {
                    text: text.to_string()
                },
                "code {code}",
            );
        }
    }

    #[tokio::test]
    async fn aborted_signal_wins_over_unexpected_errors() {
        struct PanicSeam;

        #[async_trait]
        impl CompactionSeam for PanicSeam {
            async fn compact_now(
                &self,
                _agent: Arc<dyn AgentHandle>,
                _signal: CancellationToken,
                _command_id: CommandId,
            ) -> Result<Option<CompactOutcome>, anyhow::Error> {
                Err(anyhow::anyhow!("unexpected backend explosion"))
            }
        }

        let signal = CancellationToken::new();
        signal.cancel();
        let result = execute_compact(&PanicSeam, invocation("", signal))
            .await
            .expect("aborted settles as cancellation");
        assert_eq!(
            result,
            CommandResult::Error {
                text: "Compaction cancelled.".to_string()
            }
        );
    }

    #[tokio::test]
    async fn unexpected_errors_propagate_when_not_aborted() {
        struct PanicSeam;

        #[async_trait]
        impl CompactionSeam for PanicSeam {
            async fn compact_now(
                &self,
                _agent: Arc<dyn AgentHandle>,
                _signal: CancellationToken,
                _command_id: CommandId,
            ) -> Result<Option<CompactOutcome>, anyhow::Error> {
                Err(anyhow::anyhow!("unexpected backend explosion"))
            }
        }

        let error = execute_compact(&PanicSeam, invocation("", CancellationToken::new()))
            .await
            .expect_err("unexpected errors rethrow");
        assert_eq!(error.to_string(), "unexpected backend explosion");
    }

    /// In-memory registry double for lifecycle tests.
    struct TestRegistry {
        registrations: Vec<CommandRegistration>,
    }

    struct TestDisposer {
        disposed: Arc<AtomicUsize>,
    }

    impl RegistrationDisposer for TestDisposer {
        fn dispose(self: Box<Self>) {
            self.disposed.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl CommandsRegistry for TestRegistry {
        fn register(
            &mut self,
            registration: CommandRegistration,
        ) -> Result<Box<dyn RegistrationDisposer>, anyhow::Error> {
            if self
                .registrations
                .iter()
                .any(|existing| existing.name == registration.name)
            {
                return Err(anyhow::anyhow!(
                    "command \"{}\" is already registered",
                    registration.name
                ));
            }
            self.registrations.push(registration);
            Ok(Box::new(TestDisposer {
                disposed: Arc::new(AtomicUsize::new(0)),
            }))
        }
    }

    #[tokio::test]
    async fn registers_compact_with_exact_identity() {
        let mut registry = TestRegistry {
            registrations: Vec::new(),
        };
        let seam: Arc<dyn CompactionSeam> = Arc::new(StubCompaction::success(None));
        let plugin = apply(&mut registry, seam).expect("registration succeeds");
        let registration = &registry.registrations[0];
        assert_eq!(registration.name, "compact");
        assert_eq!(
            registration.description,
            "Compact older conversation history"
        );
        assert_eq!(
            registration.definition_id,
            Some(CommandDefinitionId(
                "@deepseek-ai/dsh-command-compact".to_string()
            ))
        );
        plugin.shutdown().await;
    }

    #[tokio::test]
    async fn handler_executes_and_shutdown_drains() {
        struct SlowSeam;

        #[async_trait]
        impl CompactionSeam for SlowSeam {
            async fn compact_now(
                &self,
                _agent: Arc<dyn AgentHandle>,
                _signal: CancellationToken,
                _command_id: CommandId,
            ) -> Result<Option<CompactOutcome>, anyhow::Error> {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                Ok(Some(outcome(2, 300, 7)))
            }
        }

        let mut registry = TestRegistry {
            registrations: Vec::new(),
        };
        let seam: Arc<dyn CompactionSeam> = Arc::new(SlowSeam);
        let plugin = apply(&mut registry, seam).expect("registration succeeds");
        let registration = registry.registrations.remove(0);
        let future = (registration.handler)(invocation("", CancellationToken::new()));
        assert_eq!(plugin.in_flight(), 1);

        let shutdown = tokio::spawn(async move { plugin.shutdown().await });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        assert!(
            !shutdown.is_finished(),
            "drain waits for the active operation"
        );

        let result = future.await.expect("handler settles");
        assert_eq!(
            result,
            CommandResult::Success {
                text: Some("Compacted 2 history items (~300 tokens).".to_string()),
                source_event_seq: Some(SessionSeq(7)),
            }
        );
        shutdown.await.expect("shutdown completes");
    }

    #[tokio::test]
    async fn operation_retires_even_when_the_caller_drops_the_future() {
        struct SlowSeam;

        #[async_trait]
        impl CompactionSeam for SlowSeam {
            async fn compact_now(
                &self,
                _agent: Arc<dyn AgentHandle>,
                _signal: CancellationToken,
                _command_id: CommandId,
            ) -> Result<Option<CompactOutcome>, anyhow::Error> {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok(None)
            }
        }

        let mut registry = TestRegistry {
            registrations: Vec::new(),
        };
        let seam: Arc<dyn CompactionSeam> = Arc::new(SlowSeam);
        let plugin = apply(&mut registry, seam).expect("registration succeeds");
        let registration = registry.registrations.remove(0);
        let future = (registration.handler)(invocation("", CancellationToken::new()));
        assert_eq!(plugin.in_flight(), 1);
        drop(future);

        plugin.shutdown().await;
    }
}
