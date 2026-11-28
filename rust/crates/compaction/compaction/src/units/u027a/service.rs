//! Compaction service-definition contracts and manual failure classification.

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::brand::CommandId;
use super::tool_pairing::CompactionSessionSurface;
use super::types::{CompactionResult, CompactionTrigger};

/// Expected failure classes for an explicit idle-session compaction request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ManualCompactionErrorCode {
    Busy,
    Cancelled,
    Changed,
    Summary,
    Commit,
    Persistence,
}

/// Expected manual-compaction failure suitable for a direct human-command result.
///
/// `busy` may also originate from automatic compaction paths when they assert
/// the shared durable-lock entry. The stable classification is carried in
/// [`ManualCompactionError::code`]; the display text is exactly the backend
/// diagnostic message, as in the TypeScript `Error` subclass.
#[derive(Debug)]
pub struct ManualCompactionError {
    pub code: ManualCompactionErrorCode,
    message: String,
    source: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl ManualCompactionError {
    pub fn new(code: ManualCompactionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            source: None,
        }
    }

    pub fn with_source(
        code: ManualCompactionErrorCode,
        message: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ManualCompactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ManualCompactionError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

/// Cancellation signal facade with AbortSignal-like externally visible state.
///
/// Compaction backends must forward cancellation into model calls. The reason
/// is retained as a string because Rust has no direct equivalent of JavaScript's
/// arbitrary abort-reason value; integration with a richer cancellation lane
/// should preserve that lane's exact reason before converting it here.
#[derive(Clone, Debug, Default)]
pub struct CancellationSignal {
    state: Arc<Mutex<Option<String>>>,
    notify: Arc<Notify>,
}

impl CancellationSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self, reason: impl Into<String>) {
        let mut state = self.state.lock().unwrap();
        if state.is_none() {
            *state = Some(reason.into());
            drop(state);
            self.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.lock().unwrap().is_some()
    }

    pub fn reason(&self) -> Option<String> {
        self.state.lock().unwrap().clone()
    }

    /// Resolve once cancellation is observed. Repeated callers all resolve.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

/// Provider/model routing options visible to compaction summarization.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRoutingOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Minimal agent capability compaction needs without depending on the agent crate.
///
/// CROSS-LANE FACADE: the canonical Rust Session object is being migrated in a
/// separate lane. Implementations adapt it to [`CompactionSessionSurface`] and
/// expose routing options here; this trait intentionally contains no agent-loop
/// behavior.
pub trait CompactionAgentContext {
    fn session(&mut self) -> &mut dyn CompactionSessionSurface;
    fn options(&self) -> &AgentRoutingOptions;
}

/// Agent capability required to serialize explicit idle-session compaction
/// against driver turns.
///
/// The generic maintenance operation preserves the task's output or structured
/// failure and supplies an operation-scoped cancellation signal. The outer
/// `Result` is returned synchronously by the method: implementations use it for
/// `busy` when the agent is already active and must not start the operation in
/// that case. The returned future preserves the operation's own settlement.
pub trait ManualCompactAgentContext: CompactionAgentContext {
    fn run_maintenance<T, F, Fut>(
        &self,
        task: F,
    ) -> Result<impl Future<Output = Result<T, CompactionFailure>> + Send, ManualCompactionError>
    where
        T: Send,
        F: FnOnce(CancellationSignal) -> Fut + Send,
        Fut: Future<Output = Result<T, CompactionFailure>> + Send;
}

/// Boxed error used by backend implementations for operation failure.
///
/// Manual entry points downcast or preserve [`ManualCompactionError`] so command
/// callers receive its stable code; cancellation implementations preserve their
/// exact cancellation failure rather than reclassifying it.
pub type CompactionFailure = Box<dyn Error + Send + Sync + 'static>;

/// Abstract compaction service definition.
///
/// Implementations own trigger policy, retention, summarization, durable event
/// append ordering, and the surface replacement commit. The successful run
/// protocol is: `compaction/start`, `compaction/summary`, the immediately
/// following replacement `user/message`, then `compaction/end`; failure paths
/// make exactly one close attempt, and only a successful close append becomes
/// visible with `error` populated.
#[async_trait]
pub trait CompactionEngine {
    /// Consider automatic compaction for pressure or provider-confirmed overflow.
    async fn compact_if_needed<A>(
        &self,
        agent: &mut A,
        trigger: CompactionTrigger,
        signal: CancellationSignal,
    ) -> Result<Option<CompactionResult>, CompactionFailure>
    where
        A: CompactionAgentContext + Send;

    /// Explicitly compact useful history even below automatic pressure thresholds.
    async fn compact_now<A>(
        &self,
        agent: &mut A,
        signal: CancellationSignal,
        source_command_id: Option<CommandId>,
    ) -> Result<Option<CompactionResult>, CompactionFailure>
    where
        A: ManualCompactAgentContext + Send;

    /// Compact an inclusive surface-position range into one summary node.
    ///
    /// Implementations reject active, missing, positionally reversed, or
    /// unbalanced ranges. Both edge checks use the tool-pairing functions in
    /// this unit. The replacement user message must carry the correlated
    /// compact-checkpoint source.
    async fn compact_region<A>(
        &self,
        start: dsh_core::ids::SessionSeq,
        end: dsh_core::ids::SessionSeq,
        agent: &mut A,
        signal: Option<CancellationSignal>,
    ) -> Result<CompactionResult, CompactionFailure>
    where
        A: CompactionAgentContext + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_is_terminal_and_retains_first_reason() {
        let signal = CancellationSignal::new();
        signal.cancel("first");
        signal.cancel("second");
        assert!(signal.is_cancelled());
        assert_eq!(signal.reason().as_deref(), Some("first"));
        signal.cancelled().await;
    }

    #[test]
    fn manual_error_exposes_code_message_and_source() {
        let error = ManualCompactionError::with_source(
            ManualCompactionErrorCode::Summary,
            "summary failed",
            std::io::Error::other("backend"),
        );
        assert_eq!(error.code, ManualCompactionErrorCode::Summary);
        assert_eq!(error.to_string(), "summary failed");
        assert_eq!(error.source().unwrap().to_string(), "backend");
    }
    struct EmptySurface {
        balance: super::super::tool_pairing::ToolPairingBalance,
    }

    impl super::super::tool_pairing::CompactionSessionSurface for EmptySurface {
        fn surface_nodes(&self) -> &[dsh_core::ids::SessionSeq] {
            &[]
        }

        fn surface_replace_generation(&self) -> u64 {
            0
        }

        fn event_at(
            &self,
            _seq: dsh_core::ids::SessionSeq,
        ) -> Option<&dsh_core::events::EventEnvelope> {
            None
        }

        fn tool_pairing_balance(&self) -> &super::super::tool_pairing::ToolPairingBalance {
            &self.balance
        }
    }

    struct IdleAgent {
        session: EmptySurface,
        options: AgentRoutingOptions,
    }

    impl CompactionAgentContext for IdleAgent {
        fn session(&mut self) -> &mut dyn CompactionSessionSurface {
            &mut self.session
        }

        fn options(&self) -> &AgentRoutingOptions {
            &self.options
        }
    }

    impl ManualCompactAgentContext for IdleAgent {
        fn run_maintenance<T, F, Fut>(
            &self,
            task: F,
        ) -> Result<impl Future<Output = Result<T, CompactionFailure>> + Send, ManualCompactionError>
        where
            T: Send,
            F: FnOnce(CancellationSignal) -> Fut + Send,
            Fut: Future<Output = Result<T, CompactionFailure>> + Send,
        {
            let signal = CancellationSignal::new();
            Ok(async move { task(signal).await })
        }
    }

    #[tokio::test]
    async fn maintenance_contract_can_run_a_typed_operation() {
        let agent = IdleAgent {
            session: EmptySurface {
                balance: super::super::tool_pairing::ToolPairingBalance::new(),
            },
            options: AgentRoutingOptions::default(),
        };
        let operation = agent
            .run_maintenance(|signal| async move {
                assert!(!signal.is_cancelled());
                Ok::<_, CompactionFailure>(7_u64)
            })
            .unwrap();
        assert_eq!(operation.await.unwrap(), 7);
    }
}
