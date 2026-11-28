//! Service definition for the PTC execution capability seam.
//!
//! This is the native Rust form of `packages/ptc-runtime/ptc-runtime/src/index.ts`:
//! provider implementations expose one runtime, consumers own sessions and tools,
//! and program outcomes stay inside [`PtcRunResult`] rather than becoming Rust
//! errors. Rust `Err` is reserved for service-contract misuse.

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use super::types::{
    PtcProgramFormat, PtcRunRequest, PtcRunResult, PtcRunSpec, PtcStateOwner, SandboxMode,
};

/// Cordis service key used by the TypeScript `Service` base constructor.
pub const PTC_RUNTIME_SERVICE_KEY: &str = "ptcRuntime";

/// Read-only reserved-name set retaining the TypeScript `Set` insertion order.
///
/// Membership is the behavioral contract, but the source tests also pin
/// enumeration order for the small output/error-member sets.
#[derive(Debug, Clone, Copy)]
pub struct ReservedWordSet {
    words: &'static [&'static str],
}

impl ReservedWordSet {
    pub const fn new(words: &'static [&'static str]) -> Self {
        Self { words }
    }

    pub fn contains(&self, word: &str) -> bool {
        self.words.contains(&word)
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.words.iter().copied()
    }
}

impl<'a> IntoIterator for &'a ReservedWordSet {
    type Item = &'static str;
    type IntoIter = std::iter::Copied<std::slice::Iter<'a, &'static str>>;

    fn into_iter(self) -> Self::IntoIter {
        self.words.iter().copied()
    }
}

/// Output globals reserved for the runtime console, inspection function, and image constructor.
pub const RESERVED_BINDING_GLOBALS: ReservedWordSet =
    ReservedWordSet::new(&["console", "inspect", "Image"]);

/// Error fields unavailable as `PtcBindingErrorClass.memberNameProperty`.
pub const RESERVED_ERROR_MEMBERS: ReservedWordSet =
    ReservedWordSet::new(&["name", "message", "stack"]);

/// ECMAScript keywords and strict-mode names unavailable as binding globals or error class names.
pub const RESERVED_BINDING_WORDS: ReservedWordSet = ReservedWordSet::new(&[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "arguments",
    "eval",
]);

/// Every `PtcRuntimeError` code in declaration order.
pub const PTC_RUNTIME_ERROR_CODES: [&str; 3] = [
    "PTC_RUNTIME_UNAVAILABLE",
    "PTC_RUNTIME_CONFLICT",
    "PTC_RUNTIME_INVALID_ARGUMENT",
];

/// One machine-routable PTC service-contract failure code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum PtcRuntimeErrorCode {
    #[serde(rename = "PTC_RUNTIME_UNAVAILABLE")]
    Unavailable,
    #[serde(rename = "PTC_RUNTIME_CONFLICT")]
    Conflict,
    #[serde(rename = "PTC_RUNTIME_INVALID_ARGUMENT")]
    InvalidArgument,
}

impl PtcRuntimeErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "PTC_RUNTIME_UNAVAILABLE",
            Self::Conflict => "PTC_RUNTIME_CONFLICT",
            Self::InvalidArgument => "PTC_RUNTIME_INVALID_ARGUMENT",
        }
    }
}

impl fmt::Display for PtcRuntimeErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Contract misuse rejected by a [`PtcRuntime`] implementation.
#[derive(Debug)]
pub struct PtcRuntimeError {
    message: String,
    code: PtcRuntimeErrorCode,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl PtcRuntimeError {
    pub fn new(message: impl Into<String>, code: PtcRuntimeErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        code: PtcRuntimeErrorCode,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            cause: Some(Box::new(cause)),
        }
    }

    /// JavaScript `Error.name` exposed by the TypeScript class.
    pub const fn name(&self) -> &'static str {
        "PtcRuntimeError"
    }

    pub const fn code(&self) -> PtcRuntimeErrorCode {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PtcRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for PtcRuntimeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|error| error as &(dyn Error + 'static))
    }
}

/// Failure from environment-initializer registration or disposal.
///
/// The TypeScript default throws a plain `Error` rather than a coded
/// `PtcRuntimeError`; this type intentionally carries display text only.
#[derive(Debug)]
pub struct PtcRuntimeLifecycleError {
    message: String,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl PtcRuntimeLifecycleError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            cause: Some(Box::new(cause)),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PtcRuntimeLifecycleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for PtcRuntimeLifecycleError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|error| error as &(dyn Error + 'static))
    }
}

/// Idempotent asynchronous disposer returned by environment-initializer registration.
pub type PtcEnvironmentInitializerDisposer = Arc<
    dyn Fn() -> BoxFuture<'static, Result<(), PtcRuntimeLifecycleError>> + Send + Sync + 'static,
>;

/// Configured numeric elapsed-time defaults and cap.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcRuntimeTimeout {
    pub default_ms: f64,
    pub max_ms: f64,
}

/// Native PTC provider contract implemented by execution backends.
#[async_trait]
pub trait PtcRuntime: Send + Sync {
    /// Lowercase source language identifier expected by `run`.
    fn language(&self) -> &str;

    /// Lowercase execution-substrate descriptor.
    fn isolation(&self) -> &str;

    /// Source evaluation form, independent of retained state.
    fn program_format(&self) -> PtcProgramFormat {
        PtcProgramFormat::FunctionBody
    }

    /// Whether this provider retains program memory for one state owner.
    fn retains_state(&self) -> bool {
        false
    }

    /// Release an owner's retained environment and await its execution resources.
    async fn release(&self, owner: &PtcStateOwner) -> Result<(), PtcRuntimeLifecycleError> {
        let _ = owner;
        Ok(())
    }

    /// Register source evaluated once when each execution environment is created.
    ///
    /// The default is the exact unsupported-provider behavior of the TypeScript
    /// abstract class.
    fn register_environment_initializer(
        &self,
        program: String,
    ) -> Result<PtcEnvironmentInitializerDisposer, PtcRuntimeLifecycleError> {
        let _ = program;
        Err(PtcRuntimeLifecycleError::new(
            "PTC runtime: environment initialization is unsupported",
        ))
    }

    /// Provider-owned program usage guidance.
    fn execution_instructions(&self) -> &str {
        ""
    }

    /// Deployment file-policy mode, or `None` without confinement support.
    fn sandbox_mode(&self) -> Option<SandboxMode> {
        None
    }

    /// Configured numeric elapsed-time defaults and cap, if overrides are supported.
    fn timeout(&self) -> Option<PtcRuntimeTimeout> {
        None
    }

    /// Resolve supported options and provider defaults before execution.
    fn resolve(&self, request: PtcRunRequest) -> Result<PtcRunSpec, PtcRuntimeError>;

    /// Execute resolved inputs; program outcomes resolve as result fields.
    async fn run(&self, spec: PtcRunSpec) -> Result<PtcRunResult, PtcRuntimeError>;
}
