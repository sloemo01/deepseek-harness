//! Evaluation contracts shared by the child evaluator implementations.
//!
//! Rust cannot materialize JavaScript object identity, prototypes, or closures
//! outside a JavaScript engine. The migration therefore keeps evaluator values
//! as opaque engine slots while preserving the same decision, lifecycle, and
//! error envelopes at the process boundary.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// An import requested by a program or one of its VM-loaded dependencies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramImportRequest {
    /// Specifier after JavaScript's import argument conversion.
    pub specifier: String,
    /// Absolute filename containing this import.
    pub referrer: String,
    /// Import attributes supplied by the program.
    #[serde(default)]
    pub attributes: BTreeMap<String, Option<String>>,
}

/// Runner-local exports exposed as one module. `Arc` identity is significant:
/// one exports object identifies one module per evaluator, exactly as object
/// identity does in the TypeScript implementation.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramModuleExports {
    pub values: Arc<BTreeMap<String, Value>>,
}

impl ProgramModuleExports {
    pub fn new(values: BTreeMap<String, Value>) -> Self {
        Self {
            values: Arc::new(values),
        }
    }

    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.values) as usize
    }

    pub fn names(&self) -> Vec<String> {
        self.values.keys().cloned().collect()
    }
}

/// Runner-owned handling of one import.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgramImportResult {
    Default,
    Redirect { specifier: String },
    Module { exports: ProgramModuleExports },
}

/// Failure raised by a runner-local import handler. `evaluation_ended` carries
/// the `retainsState` bit when the failure is the typed evaluation-ended
/// cancellation rather than an ordinary import failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramImportFailure {
    pub message: String,
    pub evaluation_ended: Option<bool>,
}

impl ProgramImportFailure {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            evaluation_ended: None,
        }
    }

    pub fn evaluation_ended(message: impl Into<String>, retains_state: bool) -> Self {
        Self {
            message: message.into(),
            evaluation_ended: Some(retains_state),
        }
    }
}

impl From<String> for ProgramImportFailure {
    fn from(message: String) -> Self {
        Self::message(message)
    }
}

impl From<&str> for ProgramImportFailure {
    fn from(message: &str) -> Self {
        Self::message(message)
    }
}

impl From<ProgramImportFailure> for String {
    fn from(failure: ProgramImportFailure) -> Self {
        failure.message
    }
}

pub type ImportFuture = Pin<
    Box<dyn Future<Output = Result<ProgramImportResult, ProgramImportFailure>> + Send + 'static>,
>;

/// Either a synchronous decision or the promise-shaped asynchronous decision
/// accepted by VM-backed evaluators. This mirrors the TypeScript union without
/// hiding asynchrony behind a blocking call.
pub enum ProgramImportDecision {
    Ready(Result<ProgramImportResult, ProgramImportFailure>),
    Pending(ImportFuture),
}

pub type ProgramImportHandler =
    Arc<dyn Fn(ProgramImportRequest) -> ProgramImportDecision + Send + Sync + 'static>;

/// Runner capabilities supplied to every evaluator.
#[derive(Clone)]
pub struct ProgramEvaluatorOptions {
    pub report_error: Arc<dyn Fn(String) + Send + Sync + 'static>,
    pub import_handler: Option<ProgramImportHandler>,
}

impl std::fmt::Debug for ProgramEvaluatorOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramEvaluatorOptions")
            .field("report_error", &"<callback>")
            .field(
                "import_handler",
                &self.import_handler.as_ref().map(|_| "<handler>"),
            )
            .finish()
    }
}

/// One evaluation's completion or thrown value. Values that cross this crate's
/// serialized boundary are JSON; evaluator-internal JavaScript values stay
/// behind the engine bridge represented by the evaluator implementation.
#[derive(Debug, Clone, PartialEq)]
pub enum EvaluationResult {
    Ok { value: Option<Value> },
    Err { error: String },
}

/// Program globals and resources owned by one evaluator.
pub trait ProgramEvaluator: Send {
    /// Evaluate source and invoke `finish` exactly once with its completion.
    fn evaluate(&mut self, code: &str, finish: Box<dyn FnOnce(EvaluationResult) + Send>);
    /// Release evaluator-owned resources after evaluation or process shutdown.
    fn close(&mut self);
}

/// Exact closed-evaluator diagnostic used by every evaluator variant.
pub const EVALUATOR_CLOSED_MESSAGE: &str = "PTC evaluator is closed";

/// Construct the shared options object used by the evaluator selector.
pub fn evaluator_options(
    report_error: Arc<dyn Fn(String) + Send + Sync + 'static>,
    import_handler: Option<ProgramImportHandler>,
) -> ProgramEvaluatorOptions {
    ProgramEvaluatorOptions {
        report_error,
        import_handler,
    }
}
