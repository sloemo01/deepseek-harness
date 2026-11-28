//! Rust port of `packages/experimental/tool-worktree` (unit `u068c`).
//!
//! Model tools for entering a Git worktree — created when no worktree has the
//! requested name — and for returning to the source checkout. The worktree
//! runtime, agent identity, cancellation token, Cordis lifecycle, and tool
//! registry are cross-lane services. This unit therefore exposes the complete
//! tool behavior behind narrow integration seams: exact model-visible copy,
//! compiled schemas, validation diagnostics, output JSON ordering, execution
//! routing, error identity, rendering, presentation, and registration order.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use dsh_prelude::serde_json::{self, Map, Value, json};

/// Cordis plugin name, exported as `name` by the TypeScript module.
#[allow(non_upper_case_globals)]
pub const name: &str = "tool-worktree";
/// Services required to register and execute the worktree tools, in source
/// export order.
#[allow(non_upper_case_globals)]
pub const inject: [&str; 2] = ["tools", "worktrees"];

/// Rust-conventional alias of [`name`].
pub const PLUGIN_NAME: &str = name;
/// Rust-conventional alias of [`inject`].
pub const INJECT: [&str; 2] = inject;

/// Registered name of the entry tool.
pub const ENTER_WORKTREE_NAME: &str = "enter_worktree";
/// Registered name of the exit tool.
pub const EXIT_WORKTREE_NAME: &str = "exit_worktree";

/// Exact model-visible description of `enter_worktree`.
pub const ENTER_WORKTREE_DESCRIPTION: &str = "Change this session's working directory to a Git worktree of the checkout it is in. An existing worktree named name is entered as it is. Otherwise a new branch and worktree are created from a local commit, branch, or tag, and uncommitted files stay in the source checkout. exit_worktree returns to the source checkout.";

/// Exact model-visible description of `exit_worktree`.
pub const EXIT_WORKTREE_DESCRIPTION: &str = "Change this session's working directory from the worktree it is in back to the checkout it entered that worktree from, and report the worktree left. The worktree and its branch remain.";

/// Description of the `name` parameter of `enter_worktree`.
pub const ENTER_NAME_DESCRIPTION: &str = "Worktree to enter, also the branch name and checkout directory of a new one: a few lowercase words joined by hyphens that describe the task, such as fix-login-retry. Omit to create a worktree with a generated name.";

/// Description of the `from` parameter of `enter_worktree`.
pub const ENTER_FROM_DESCRIPTION: &str = "Local commit, branch, or tag a new worktree starts from. Defaults to HEAD; no fetch is performed. Fails when the worktree already exists.";

/// Exact message thrown when `enter_worktree` has no calling agent.
pub const ENTER_CONTEXT_UNAVAILABLE_MESSAGE: &str = "enter_worktree requires a calling agent";
/// Exact message thrown when `exit_worktree` has no calling agent.
pub const EXIT_CONTEXT_UNAVAILABLE_MESSAGE: &str = "exit_worktree requires a calling agent";

/// Harness error name of a missing tool context.
pub const TOOL_CONTEXT_UNAVAILABLE_NAME: &str = "ToolContextUnavailableError";
/// Harness error code of a missing tool context.
pub const TOOL_CONTEXT_UNAVAILABLE_CODE: &str = "TOOL_CONTEXT_UNAVAILABLE";
/// Harness error name of invalid typed tool arguments.
pub const TOOL_ARGS_ERROR_NAME: &str = "ToolArgsError";
/// Harness error code of invalid typed tool arguments.
pub const TOOL_ARGS_ERROR_CODE: &str = "INVALID_ARGS";
/// Harness error name of a successful value violating a tool output schema.
pub const TOOL_OUTPUT_ERROR_NAME: &str = "ToolOutputError";
/// Harness error code of a successful value violating a tool output schema.
pub const TOOL_OUTPUT_ERROR_CODE: &str = "INVALID_TOOL_OUTPUT";
/// Harness error name of the worktree runtime.
pub const WORKTREE_ERROR_NAME: &str = "WorktreeError";

/// Backwards-compatible alias retained from the initial port. Use
/// [`ENTER_CONTEXT_UNAVAILABLE_MESSAGE`] or [`EXIT_CONTEXT_UNAVAILABLE_MESSAGE`]
/// for tool-specific messages.
pub const TOOL_CONTEXT_UNAVAILABLE: &str = ENTER_CONTEXT_UNAVAILABLE_MESSAGE;

/// Every stable worktree failure code, in the source package's exported order.
pub const WORKTREE_ERROR_CODES: [&str; 9] = [
    "WORKTREE_INVALID_ARGUMENT",
    "WORKTREE_ALREADY_EXISTS",
    "WORKTREE_LOCKED",
    "WORKTREE_NOT_FOUND",
    "WORKTREE_NOT_ENTERED",
    "WORKTREE_COMMAND_FAILED",
    "WORKTREE_OUTPUT_TOO_LARGE",
    "WORKTREE_TIMEOUT",
    "WORKTREE_UNAVAILABLE",
];

/// Every stable worktree failure class, in the source package's exported order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeErrorCode {
    /// Branch name, start revision, or restoration request violates a constraint.
    InvalidArgument,
    /// Branch or checkout path already exists.
    AlreadyExists,
    /// Git keeps the missing checkout's registration locked.
    Locked,
    /// No registered worktree of the requested name exists in the pool.
    NotFound,
    /// No recorded worktree contains the Session working directory.
    NotEntered,
    /// A Git or directory-allocation command exited unsuccessfully.
    CommandFailed,
    /// A command output exceeded the configured byte cap.
    OutputTooLarge,
    /// A command exceeded the configured timeout.
    Timeout,
    /// The worktree service was disposed.
    Unavailable,
}

impl WorktreeErrorCode {
    /// Stable wire/string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "WORKTREE_INVALID_ARGUMENT",
            Self::AlreadyExists => "WORKTREE_ALREADY_EXISTS",
            Self::Locked => "WORKTREE_LOCKED",
            Self::NotFound => "WORKTREE_NOT_FOUND",
            Self::NotEntered => "WORKTREE_NOT_ENTERED",
            Self::CommandFailed => "WORKTREE_COMMAND_FAILED",
            Self::OutputTooLarge => "WORKTREE_OUTPUT_TOO_LARGE",
            Self::Timeout => "WORKTREE_TIMEOUT",
            Self::Unavailable => "WORKTREE_UNAVAILABLE",
        }
    }

    /// Parse the stable wire/string form.
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "WORKTREE_INVALID_ARGUMENT" => Some(Self::InvalidArgument),
            "WORKTREE_ALREADY_EXISTS" => Some(Self::AlreadyExists),
            "WORKTREE_LOCKED" => Some(Self::Locked),
            "WORKTREE_NOT_FOUND" => Some(Self::NotFound),
            "WORKTREE_NOT_ENTERED" => Some(Self::NotEntered),
            "WORKTREE_COMMAND_FAILED" => Some(Self::CommandFailed),
            "WORKTREE_OUTPUT_TOO_LARGE" => Some(Self::OutputTooLarge),
            "WORKTREE_TIMEOUT" => Some(Self::Timeout),
            "WORKTREE_UNAVAILABLE" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

/// Structured `{ name, code }` identity recorded for a thrown HarnessError.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorIdentity {
    /// Error class name.
    pub name: String,
    /// Stable machine-routable code.
    pub code: String,
}

impl ErrorIdentity {
    /// Construct a structured error identity.
    pub fn new(name: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            code: code.into(),
        }
    }
}

/// One failure thrown by the worktree runtime. In addition to message and
/// optional Harness identity, `worktree_error` preserves the TypeScript
/// `instanceof WorktreeError` distinction: only that class enables the
/// enter/create fallback for `WORKTREE_NOT_FOUND`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeFailure {
    /// Human-readable thrown message.
    pub message: String,
    /// Harness identity, absent for a plain JavaScript `Error` or thrown value.
    pub identity: Option<ErrorIdentity>,
    /// Whether the thrown value was a `WorktreeError`.
    pub worktree_error: bool,
}

impl RuntimeFailure {
    /// Construct a `WorktreeError` failure.
    pub fn worktree(code: WorktreeErrorCode, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            identity: Some(ErrorIdentity::new(WORKTREE_ERROR_NAME, code.as_str())),
            worktree_error: true,
        }
    }

    /// Construct a non-worktree HarnessError failure.
    pub fn harness(
        name: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            identity: Some(ErrorIdentity::new(name, code)),
            worktree_error: false,
        }
    }

    /// Construct a plain, unstructured failure.
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            identity: None,
            worktree_error: false,
        }
    }

    /// Whether this exact value satisfies the source's fallback predicate:
    /// `error instanceof WorktreeError && error.code === 'WORKTREE_NOT_FOUND'`.
    pub fn is_worktree_not_found(&self) -> bool {
        self.worktree_error
            && self
                .identity
                .as_ref()
                .is_some_and(|identity| identity.code == WorktreeErrorCode::NotFound.as_str())
    }
}

impl fmt::Display for RuntimeFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RuntimeFailure {}

/// Errors the legacy narrow runtime reports. The string code form is retained
/// for the initial migration facade; [`RuntimeFailure`] carries the exact
/// class distinction used by the production execution path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRuntimeError {
    /// Stable machine-routable code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
}

impl WorktreeRuntimeError {
    /// Parse `code` as a stable worktree class when it is one.
    pub fn worktree_code(&self) -> Option<WorktreeErrorCode> {
        WorktreeErrorCode::parse(&self.code)
    }

    /// Convert to a failure marked as a true `WorktreeError`.
    pub fn into_failure(self) -> RuntimeFailure {
        RuntimeFailure {
            message: self.message,
            identity: Some(ErrorIdentity::new(WORKTREE_ERROR_NAME, self.code)),
            worktree_error: true,
        }
    }
}

impl fmt::Display for WorktreeRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for WorktreeRuntimeError {}

/// Exact typed validation failure raised by `defineTool` before a body runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError {
    /// Individual violations in schema-walk order.
    pub violations: Vec<String>,
}

impl ToolArgsError {
    /// Construct from schema violations.
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }

    /// Exact HarnessError message.
    pub fn message(&self) -> String {
        format!("invalid arguments: {}", self.violations.join("; "))
    }

    /// Exact HarnessError identity.
    pub fn identity(&self) -> ErrorIdentity {
        ErrorIdentity::new(TOOL_ARGS_ERROR_NAME, TOOL_ARGS_ERROR_CODE)
    }
}

impl fmt::Display for ToolArgsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for ToolArgsError {}

/// Exact validation failure raised when a successful body value violates the
/// registered output schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputError {
    /// Tool whose value failed validation.
    pub tool_name: String,
    /// Individual violations in validation order.
    pub violations: Vec<String>,
}

impl ToolOutputError {
    /// Construct one output-validation failure.
    pub fn new(tool_name: impl Into<String>, violations: Vec<String>) -> Self {
        Self {
            tool_name: tool_name.into(),
            violations,
        }
    }

    /// Exact HarnessError message.
    pub fn message(&self) -> String {
        format!(
            "tool \"{}\" returned invalid output: {}",
            self.tool_name,
            self.violations.join("; ")
        )
    }

    /// Exact HarnessError identity.
    pub fn identity(&self) -> ErrorIdentity {
        ErrorIdentity::new(TOOL_OUTPUT_ERROR_NAME, TOOL_OUTPUT_ERROR_CODE)
    }
}

impl fmt::Display for ToolOutputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for ToolOutputError {}

/// Error produced by this unit's self-contained execution path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeToolError {
    /// `enter_worktree` had no calling agent.
    EnterContextUnavailable,
    /// `exit_worktree` had no calling agent.
    ExitContextUnavailable,
    /// Raw JSON arguments failed the compiled parameter schema.
    InvalidArguments(ToolArgsError),
    /// A successful body value failed the compiled output schema.
    InvalidOutput(ToolOutputError),
    /// The runtime operation failed.
    Runtime(RuntimeFailure),
}

impl WorktreeToolError {
    /// Exact thrown message.
    pub fn message(&self) -> String {
        match self {
            Self::EnterContextUnavailable => ENTER_CONTEXT_UNAVAILABLE_MESSAGE.to_string(),
            Self::ExitContextUnavailable => EXIT_CONTEXT_UNAVAILABLE_MESSAGE.to_string(),
            Self::InvalidArguments(error) => error.message(),
            Self::InvalidOutput(error) => error.message(),
            Self::Runtime(error) => error.message.clone(),
        }
    }

    /// Structured Harness identity, when the corresponding thrown value has one.
    pub fn identity(&self) -> Option<ErrorIdentity> {
        match self {
            Self::EnterContextUnavailable | Self::ExitContextUnavailable => Some(
                ErrorIdentity::new(TOOL_CONTEXT_UNAVAILABLE_NAME, TOOL_CONTEXT_UNAVAILABLE_CODE),
            ),
            Self::InvalidArguments(error) => Some(error.identity()),
            Self::InvalidOutput(error) => Some(error.identity()),
            Self::Runtime(error) => error.identity.clone(),
        }
    }
}

impl fmt::Display for WorktreeToolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for WorktreeToolError {}

/// Type-erased calling-agent reference. Runtime integrations downcast this to
/// their concrete agent type; the tool itself requires only presence.
pub type AgentRef<'a> = &'a (dyn Any + Send + Sync);

/// Cancellation signal forwarded to the worktree runtime. Integrations adapt
/// their native cancellation token to this narrow interface.
pub trait CancellationSignal: Send + Sync {
    /// Whether cancellation has already been requested.
    fn is_aborted(&self) -> bool;
}

/// Shared reference to a cancellation signal.
pub type SignalRef<'a> = &'a (dyn CancellationSignal + Send + Sync);

/// Never-cancelled signal useful for direct invocations and tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct NeverCancelled;

impl CancellationSignal for NeverCancelled {
    fn is_aborted(&self) -> bool {
        false
    }
}

/// Execution context corresponding to the fields this tool reads from
/// `ToolRunContext`: the optional calling agent and cancellation signal.
pub struct ToolExecutionContext<'agent, 'signal> {
    /// Calling agent, absent for agent-less/PTC contexts.
    pub agent: Option<AgentRef<'agent>>,
    /// Cancellation signal forwarded unchanged to runtime operations.
    pub signal: Option<SignalRef<'signal>>,
}

impl<'agent, 'signal> ToolExecutionContext<'agent, 'signal> {
    /// Construct one execution context.
    pub fn new(agent: Option<AgentRef<'agent>>, signal: Option<SignalRef<'signal>>) -> Self {
        Self { agent, signal }
    }

    /// Construct an agent-less context.
    pub fn agentless(signal: Option<SignalRef<'signal>>) -> ToolExecutionContext<'static, 'signal> {
        ToolExecutionContext {
            agent: None,
            signal,
        }
    }
}

/// Validated arguments of `enter_worktree`. Undeclared fields have already
/// been dropped, exactly as destructuring does in the TypeScript body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnterWorktreeArguments {
    /// Optional worktree/branch/directory name.
    pub name: Option<String>,
    /// Optional local start revision. Its presence always requests creation.
    pub from: Option<String>,
}

/// Request passed to the runtime for an existing worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnterWorktreeRequest {
    /// Worktree name inside the checkout's pool.
    pub name: String,
}

/// Request passed to the runtime for a new worktree. It intentionally has no
/// `fetch` field: undeclared model arguments never reach the runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCreateWorktreeRequest {
    /// Optional generated-or-requested branch/directory name.
    pub name: Option<String>,
    /// Optional local start revision.
    pub from: Option<String>,
}

impl EnterWorktreeArguments {
    /// Build the exact creation request object: declared fields only.
    pub fn create_request(&self) -> ToolCreateWorktreeRequest {
        ToolCreateWorktreeRequest {
            name: self.name.clone(),
            from: self.from.clone(),
        }
    }
}

/// A created worktree as returned by the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedWorktree {
    /// Canonical absolute checkout directory.
    pub path: String,
    /// Newly created branch name.
    pub branch: String,
    /// Resolved commit object name.
    pub base_commit: String,
    /// Canonical root of the source checkout.
    pub repository_root: String,
}

/// An existing worktree entered by a Session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnteredWorktree {
    /// Canonical absolute checkout directory.
    pub path: String,
    /// Branch checked out there, absent on a detached HEAD.
    pub branch: Option<String>,
    /// Canonical root of the checkout whose pool holds the worktree.
    pub repository_root: String,
}

/// The worktree reported by `exit`: either its creation record or entry record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitedWorktree {
    /// A creation record, including `baseCommit`.
    Created(CreatedWorktree),
    /// An entry record, without `baseCommit`.
    Entered(EnteredWorktree),
}

fn insert_owned_string(map: &mut Map<String, Value>, key: &str, value: &str) {
    map.insert(key.to_string(), Value::String(value.to_string()));
}

impl CreatedWorktree {
    /// Fields in the exact insertion order of the runtime object:
    /// `path`, `branch`, `baseCommit`, `repositoryRoot`.
    pub fn to_json_object(&self) -> Value {
        let mut map = Map::new();
        insert_owned_string(&mut map, "path", &self.path);
        insert_owned_string(&mut map, "branch", &self.branch);
        insert_owned_string(&mut map, "baseCommit", &self.base_commit);
        insert_owned_string(&mut map, "repositoryRoot", &self.repository_root);
        Value::Object(map)
    }

    /// Canonical `enter_worktree` value for a creation, with `created` appended.
    pub fn to_enter_result_json(&self) -> Value {
        let mut value = self.to_json_object();
        if let Value::Object(map) = &mut value {
            map.insert("created".to_string(), Value::Bool(true));
        }
        value
    }

    /// Canonical `exit_worktree` value when the creation record wins.
    pub fn to_exit_result_json(&self) -> Value {
        self.to_json_object()
    }
}

impl EnteredWorktree {
    /// Fields in the exact insertion order of the runtime object:
    /// `path`, optional `branch`, `repositoryRoot`.
    pub fn to_json_object(&self) -> Value {
        let mut map = Map::new();
        insert_owned_string(&mut map, "path", &self.path);
        if let Some(branch) = &self.branch {
            insert_owned_string(&mut map, "branch", branch);
        }
        insert_owned_string(&mut map, "repositoryRoot", &self.repository_root);
        Value::Object(map)
    }

    /// Canonical `enter_worktree` value for an existing worktree, with
    /// `created` appended.
    pub fn to_enter_result_json(&self) -> Value {
        let mut value = self.to_json_object();
        if let Value::Object(map) = &mut value {
            map.insert("created".to_string(), Value::Bool(false));
        }
        value
    }

    /// Canonical `exit_worktree` value when an entry record wins.
    pub fn to_exit_result_json(&self) -> Value {
        self.to_json_object()
    }
}

impl ExitedWorktree {
    /// Canonical `exit_worktree` value, preserving whether the left worktree
    /// was recorded as a creation or an entry.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Created(worktree) => worktree.to_exit_result_json(),
            Self::Entered(worktree) => worktree.to_exit_result_json(),
        }
    }
}

/// Exact runtime seam consumed by the tools. Implementations adapt the native
/// worktree service, concrete agent type, filesystem authority, and
/// cancellation token. All methods must settle only after their owned work is
/// quiescent, matching the TypeScript service contract.
#[dsh_prelude::async_trait]
pub trait WorktreeService: Send + Sync {
    /// Enter an existing named worktree.
    async fn enter(
        &self,
        agent: AgentRef<'_>,
        request: &EnterWorktreeRequest,
        signal: Option<SignalRef<'_>>,
    ) -> Result<EnteredWorktree, RuntimeFailure>;

    /// Create a new worktree from local state. The request cannot carry
    /// `fetch`; the tool never forwards undeclared arguments.
    async fn create(
        &self,
        agent: AgentRef<'_>,
        request: &ToolCreateWorktreeRequest,
        signal: Option<SignalRef<'_>>,
    ) -> Result<CreatedWorktree, RuntimeFailure>;

    /// Return to the source checkout and report the worktree left.
    async fn exit(
        &self,
        agent: AgentRef<'_>,
        signal: Option<SignalRef<'_>>,
    ) -> Result<ExitedWorktree, RuntimeFailure>;
}

/// Complete `enter_worktree` executor.
#[derive(Clone)]
pub struct EnterWorktreeTool {
    runtime: Arc<dyn WorktreeService>,
}

impl EnterWorktreeTool {
    /// Construct the executor over an integration-provided runtime adapter.
    pub fn new(runtime: Arc<dyn WorktreeService>) -> Self {
        Self { runtime }
    }

    /// Execute the exact TypeScript body for already-validated arguments.
    pub async fn execute(
        &self,
        args: &EnterWorktreeArguments,
        exec: &ToolExecutionContext<'_, '_>,
    ) -> Result<Value, WorktreeToolError> {
        let Some(agent) = exec.agent else {
            return Err(WorktreeToolError::EnterContextUnavailable);
        };

        // A start revision asks for a new worktree, as does a call without a name.
        if args.name.is_some() && args.from.is_none() {
            let request = EnterWorktreeRequest {
                name: args.name.clone().expect("checked"),
            };
            match self.runtime.enter(agent, &request, exec.signal).await {
                Ok(entered) => return Ok(entered.to_enter_result_json()),
                Err(error) if error.is_worktree_not_found() => {}
                Err(error) => return Err(WorktreeToolError::Runtime(error)),
            }
        }

        // The request type is closed, so undeclared arguments such as `fetch`
        // cannot reach the runtime; creation remains local-only for this tool.
        let request = args.create_request();
        let created = self
            .runtime
            .create(agent, &request, exec.signal)
            .await
            .map_err(WorktreeToolError::Runtime)?;
        Ok(created.to_enter_result_json())
    }
}

/// Complete `exit_worktree` executor.
#[derive(Clone)]
pub struct ExitWorktreeTool {
    runtime: Arc<dyn WorktreeService>,
}

impl ExitWorktreeTool {
    /// Construct the executor over an integration-provided runtime adapter.
    pub fn new(runtime: Arc<dyn WorktreeService>) -> Self {
        Self { runtime }
    }

    /// Execute the exact TypeScript body.
    pub async fn execute(
        &self,
        exec: &ToolExecutionContext<'_, '_>,
    ) -> Result<Value, WorktreeToolError> {
        let Some(agent) = exec.agent else {
            return Err(WorktreeToolError::ExitContextUnavailable);
        };
        let exited = self
            .runtime
            .exit(agent, exec.signal)
            .await
            .map_err(WorktreeToolError::Runtime)?;
        Ok(exited.to_json())
    }
}

/// Author-facing parameter map passed to `defineTool` for `enter_worktree`.
pub fn enter_parameter_spec() -> Value {
    json!({
        "name": { "type": "string", "description": ENTER_NAME_DESCRIPTION },
        "from": { "type": "string", "description": ENTER_FROM_DESCRIPTION },
    })
}

/// Author-facing parameter map passed to `defineTool` for `exit_worktree`.
pub fn exit_parameter_spec() -> Value {
    json!({})
}

/// Compiled implicit-open JSON Schema of `enter_worktree` arguments.
pub fn enter_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "description": ENTER_NAME_DESCRIPTION },
            "from": { "type": "string", "description": ENTER_FROM_DESCRIPTION },
        },
    })
}

/// Compiled implicit-open JSON Schema of `exit_worktree` arguments.
pub fn exit_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
    })
}

/// Result fields of the worktree a Session entered; a created one adds
/// `baseCommit`, and `branch` is absent on a detached HEAD. This is the exact
/// author-facing schema DSL value from the TypeScript module.
pub fn entered_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "path": { "type": "string", "required": true },
            "branch": { "type": "string" },
            "baseCommit": { "type": "string" },
            "repositoryRoot": { "type": "string", "required": true },
            "created": { "type": "boolean", "required": true },
        },
    })
}

/// Result fields of the worktree a Session left: those of its creation, or of
/// its entry. This is the exact author-facing schema DSL value.
pub fn exited_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "path": { "type": "string", "required": true },
            "branch": { "type": "string" },
            "baseCommit": { "type": "string" },
            "repositoryRoot": { "type": "string", "required": true },
        },
    })
}

/// Raw compiled JSON Schema enforced against successful `enter_worktree`
/// values by the tool pipeline.
pub fn compiled_entered_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "path": { "type": "string" },
            "branch": { "type": "string" },
            "baseCommit": { "type": "string" },
            "repositoryRoot": { "type": "string" },
            "created": { "type": "boolean" },
        },
        "required": ["path", "repositoryRoot", "created"],
    })
}

/// Raw compiled JSON Schema enforced against successful `exit_worktree`
/// values by the tool pipeline.
pub fn compiled_exited_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "path": { "type": "string" },
            "branch": { "type": "string" },
            "baseCommit": { "type": "string" },
            "repositoryRoot": { "type": "string" },
        },
        "required": ["path", "repositoryRoot"],
    })
}

/// Validate raw JSON against the implicit-open `enter_worktree` parameter
/// schema. Diagnostics and walk order match `validateJsonSchemaValue`.
pub fn enter_argument_violations(args: &Value) -> Vec<String> {
    let Value::Object(object) = args else {
        return vec!["\"arguments\" must be an object".to_string()];
    };
    let mut violations = Vec::new();
    if let Some(name) = object.get("name")
        && !name.is_string()
    {
        violations.push("\"name\" must be a string".to_string());
    }
    if let Some(from) = object.get("from")
        && !from.is_string()
    {
        violations.push("\"from\" must be a string".to_string());
    }
    violations
}

/// Validate raw JSON against the implicit-open `exit_worktree` parameter
/// schema.
pub fn exit_argument_violations(args: &Value) -> Vec<String> {
    if args.is_object() {
        Vec::new()
    } else {
        vec!["\"arguments\" must be an object".to_string()]
    }
}

/// Parse and narrow `enter_worktree` arguments, dropping undeclared fields.
pub fn parse_enter_arguments(args: &Value) -> Result<EnterWorktreeArguments, ToolArgsError> {
    let violations = enter_argument_violations(args);
    if !violations.is_empty() {
        return Err(ToolArgsError::new(violations));
    }
    let object = args.as_object().expect("validated object");
    Ok(EnterWorktreeArguments {
        name: object
            .get("name")
            .map(|value| value.as_str().expect("validated string").to_string()),
        from: object
            .get("from")
            .map(|value| value.as_str().expect("validated string").to_string()),
    })
}

/// Validate `exit_worktree` arguments. The declared field set is empty and the
/// implicit root remains open, so every object is accepted.
pub fn parse_exit_arguments(args: &Value) -> Result<(), ToolArgsError> {
    let violations = exit_argument_violations(args);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(ToolArgsError::new(violations))
    }
}

#[derive(Debug, Clone, Copy)]
enum OutputFieldType {
    String,
    Boolean,
}

fn validate_output_object(
    value: &Value,
    fields: &[(&str, OutputFieldType)],
    required: &[&str],
) -> Vec<String> {
    let Value::Object(object) = value else {
        return vec!["\"value\" must be an object".to_string()];
    };
    let mut violations = Vec::new();
    for &key in required {
        if !object.contains_key(key) {
            violations.push(format!("missing required property \"value.{key}\""));
        }
    }
    for &(key, field_type) in fields {
        let Some(field) = object.get(key) else {
            continue;
        };
        let valid = match field_type {
            OutputFieldType::String => field.is_string(),
            OutputFieldType::Boolean => field.is_boolean(),
        };
        if !valid {
            let type_name = match field_type {
                OutputFieldType::String => "string",
                OutputFieldType::Boolean => "boolean",
            };
            violations.push(format!("\"value.{key}\" must be a {type_name}"));
        }
    }
    for key in object.keys() {
        if !fields.iter().any(|&(declared, _)| key.as_str() == declared) {
            violations.push(format!(
                "\"value.{key}\" is not a declared property (additionalProperties: false)"
            ));
        }
    }
    violations
}

/// Validate one canonical `enter_worktree` value against its compiled output
/// schema, in the same diagnostic order as the tool pipeline.
pub fn entered_output_violations(value: &Value) -> Vec<String> {
    validate_output_object(
        value,
        &[
            ("path", OutputFieldType::String),
            ("branch", OutputFieldType::String),
            ("baseCommit", OutputFieldType::String),
            ("repositoryRoot", OutputFieldType::String),
            ("created", OutputFieldType::Boolean),
        ],
        &["path", "repositoryRoot", "created"],
    )
}

/// Validate one canonical `exit_worktree` value against its compiled output
/// schema.
pub fn exited_output_violations(value: &Value) -> Vec<String> {
    validate_output_object(
        value,
        &[
            ("path", OutputFieldType::String),
            ("branch", OutputFieldType::String),
            ("baseCommit", OutputFieldType::String),
            ("repositoryRoot", OutputFieldType::String),
        ],
        &["path", "repositoryRoot"],
    )
}

/// Enforce the `enter_worktree` output schema, producing the exact pipeline
/// error on violation.
pub fn validate_entered_output(value: &Value) -> Result<(), ToolOutputError> {
    let violations = entered_output_violations(value);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(ToolOutputError::new(ENTER_WORKTREE_NAME, violations))
    }
}

/// Enforce the `exit_worktree` output schema, producing the exact pipeline
/// error on violation.
pub fn validate_exited_output(value: &Value) -> Result<(), ToolOutputError> {
    let violations = exited_output_violations(value);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(ToolOutputError::new(EXIT_WORKTREE_NAME, violations))
    }
}

/// Render a tool result scalar object as the model-visible text: exactly
/// `JSON.stringify(value)` — compact JSON with object insertion order intact.
pub fn render_output(value: &Value) -> String {
    serde_json::to_string(value).expect("serde_json::Value serialization is total")
}

/// Render the complete Native/model content blocks returned by `output.render`.
pub fn render_output_content(value: &Value) -> Value {
    json!([{ "type": "text", "text": render_output(value) }])
}

/// The generic card presentation of a call. `args` is preserved verbatim,
/// including undeclared but schema-valid extra fields.
pub fn present_call(title: &str, args: &Value) -> Value {
    json!({ "card": "generic", "title": title, "rawInput": args })
}

/// `enter_worktree`'s replay-safe `presentCall`: invalid logged arguments fall
/// back to the generic presenter by returning `None`, as `defineTool` does.
pub fn present_enter_call(args: &Value) -> Option<Value> {
    if enter_argument_violations(args).is_empty() {
        Some(present_call(ENTER_WORKTREE_NAME, args))
    } else {
        None
    }
}

/// `exit_worktree`'s replay-safe `presentCall`.
pub fn present_exit_call(args: &Value) -> Option<Value> {
    if exit_argument_violations(args).is_empty() {
        Some(present_call(EXIT_WORKTREE_NAME, args))
    } else {
        None
    }
}

/// Model/schema metadata shared by both concrete tool executors. `parameters`
/// is the compiled model-visible JSON Schema; `output_schema` is the compiled
/// enforcement schema, which is not sent to the model.
#[derive(Debug, Clone)]
pub struct ToolDefinitionMetadata {
    /// Registered and model-visible tool name.
    pub name: &'static str,
    /// Model-visible description.
    pub description: &'static str,
    /// Compiled model-visible parameter schema.
    pub parameters: Value,
    /// Compiled successful-value schema.
    pub output_schema: Value,
}

impl ToolDefinitionMetadata {
    /// Project the exact model-facing schema object (`projectToolSchema`).
    pub fn model_schema(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "parameters": self.parameters.clone(),
        })
    }
}

/// Metadata of `enter_worktree` after `defineTool` compilation.
pub fn enter_worktree_metadata() -> ToolDefinitionMetadata {
    ToolDefinitionMetadata {
        name: ENTER_WORKTREE_NAME,
        description: ENTER_WORKTREE_DESCRIPTION,
        parameters: enter_parameters_schema(),
        output_schema: compiled_entered_schema(),
    }
}

/// Metadata of `exit_worktree` after `defineTool` compilation.
pub fn exit_worktree_metadata() -> ToolDefinitionMetadata {
    ToolDefinitionMetadata {
        name: EXIT_WORKTREE_NAME,
        description: EXIT_WORKTREE_DESCRIPTION,
        parameters: exit_parameters_schema(),
        output_schema: compiled_exited_schema(),
    }
}

/// Type-erased registered tool object handed to a registry integration.
#[derive(Clone)]
pub enum WorktreeTool {
    /// `enter_worktree`.
    Enter(EnterWorktreeTool),
    /// `exit_worktree`.
    Exit(ExitWorktreeTool),
}

impl WorktreeTool {
    /// Construct `enter_worktree`.
    pub fn enter(runtime: Arc<dyn WorktreeService>) -> Self {
        Self::Enter(EnterWorktreeTool::new(runtime))
    }

    /// Construct `exit_worktree`.
    pub fn exit(runtime: Arc<dyn WorktreeService>) -> Self {
        Self::Exit(ExitWorktreeTool::new(runtime))
    }

    /// Registered tool name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Enter(_) => ENTER_WORKTREE_NAME,
            Self::Exit(_) => EXIT_WORKTREE_NAME,
        }
    }

    /// Compiled metadata after `defineTool` projection.
    pub fn metadata(&self) -> ToolDefinitionMetadata {
        match self {
            Self::Enter(_) => enter_worktree_metadata(),
            Self::Exit(_) => exit_worktree_metadata(),
        }
    }

    /// Validate raw JSON arguments and execute the corresponding exact body.
    pub async fn execute_json(
        &self,
        args: &Value,
        exec: &ToolExecutionContext<'_, '_>,
    ) -> Result<Value, WorktreeToolError> {
        match self {
            Self::Enter(tool) => {
                let parsed =
                    parse_enter_arguments(args).map_err(WorktreeToolError::InvalidArguments)?;
                let value = tool.execute(&parsed, exec).await?;
                validate_entered_output(&value).map_err(WorktreeToolError::InvalidOutput)?;
                Ok(value)
            }
            Self::Exit(tool) => {
                parse_exit_arguments(args).map_err(WorktreeToolError::InvalidArguments)?;
                let value = tool.execute(exec).await?;
                validate_exited_output(&value).map_err(WorktreeToolError::InvalidOutput)?;
                Ok(value)
            }
        }
    }

    /// Replay-safe pending presentation.
    pub fn present_call(&self, args: &Value) -> Option<Value> {
        match self {
            Self::Enter(_) => present_enter_call(args),
            Self::Exit(_) => present_exit_call(args),
        }
    }
}

/// Narrow registrar seam used by [`apply`]. A registry integration owns scope,
/// replacement, durability, and disposal; this plugin supplies the two fully
/// initialized tool objects in source registration order.
pub trait ToolRegistrar {
    /// Integration-owned registration handle or disposer.
    type Handle;

    /// Register one initialized tool.
    fn register(&mut self, tool: WorktreeTool) -> Self::Handle;
}

/// Register `enter_worktree` and `exit_worktree` in exact source order. The
/// returned handles must be tied to the plugin lifetime by the integrating
/// Cordis adapter, reproducing the automatic disposal of `ctx.tools.register`.
pub fn apply<R: ToolRegistrar>(
    registrar: &mut R,
    runtime: Arc<dyn WorktreeService>,
) -> [R::Handle; 2] {
    let enter = registrar.register(WorktreeTool::enter(runtime.clone()));
    let exit = registrar.register(WorktreeTool::exit(runtime));
    [enter, exit]
}

/// One legacy worktree report as the initial narrow facade produced it.
/// Retained for early migration consumers; new integrations should use the
/// exact [`CreatedWorktree`], [`EnteredWorktree`], and [`ExitedWorktree`]
/// shapes above.
#[derive(Debug, Clone)]
pub struct WorktreeReport {
    /// Worktree path.
    pub path: String,
    /// Branch name; absent on a detached HEAD.
    pub branch: Option<String>,
    /// Commit a created worktree started from.
    pub base_commit: Option<String>,
    /// Repository root of the source checkout.
    pub repository_root: String,
}

impl From<&CreatedWorktree> for WorktreeReport {
    fn from(worktree: &CreatedWorktree) -> Self {
        Self {
            path: worktree.path.clone(),
            branch: Some(worktree.branch.clone()),
            base_commit: Some(worktree.base_commit.clone()),
            repository_root: worktree.repository_root.clone(),
        }
    }
}

impl From<&EnteredWorktree> for WorktreeReport {
    fn from(worktree: &EnteredWorktree) -> Self {
        Self {
            path: worktree.path.clone(),
            branch: worktree.branch.clone(),
            base_commit: None,
            repository_root: worktree.repository_root.clone(),
        }
    }
}

impl WorktreeReport {
    /// Project into the tool-result JSON shape. Creation order is
    /// `path/branch/baseCommit/repositoryRoot/created`; entry order is
    /// `path/branch/repositoryRoot/created`. `baseCommit` is part of the exit
    /// projection only when this report represents a creation.
    pub fn to_json(&self, created: bool) -> Value {
        let mut map = Map::new();
        insert_owned_string(&mut map, "path", &self.path);
        if let Some(branch) = &self.branch {
            insert_owned_string(&mut map, "branch", branch);
        }
        if created && let Some(base_commit) = &self.base_commit {
            insert_owned_string(&mut map, "baseCommit", base_commit);
        }
        insert_owned_string(&mut map, "repositoryRoot", &self.repository_root);
        map.insert("created".to_string(), Value::Bool(created));
        Value::Object(map)
    }

    /// Project as an `exit_worktree` result. A creation carries `baseCommit`;
    /// an entry does not.
    pub fn to_exit_json(&self) -> Value {
        let mut map = Map::new();
        insert_owned_string(&mut map, "path", &self.path);
        if let Some(branch) = &self.branch {
            insert_owned_string(&mut map, "branch", branch);
        }
        if let Some(base_commit) = &self.base_commit {
            insert_owned_string(&mut map, "baseCommit", base_commit);
        }
        insert_owned_string(&mut map, "repositoryRoot", &self.repository_root);
        Value::Object(map)
    }
}

/// Legacy narrow facade of the worktree runtime service (`ctx.worktrees`),
/// retained for compatibility with the first migration pass.
#[dsh_prelude::async_trait]
pub trait WorktreeRuntime: Send + Sync {
    /// Enter an existing named worktree.
    async fn enter(&self, name: &str) -> Result<WorktreeReport, WorktreeRuntimeError>;
    /// Create a new worktree, optionally named, optionally from a start
    /// revision; never fetches for this tool.
    async fn create(
        &self,
        name: Option<&str>,
        from: Option<&str>,
    ) -> Result<WorktreeReport, WorktreeRuntimeError>;
    /// Return to the source checkout, reporting the worktree left.
    async fn exit(&self) -> Result<WorktreeReport, WorktreeRuntimeError>;
}

/// Legacy routing helper retained from the initial implementation. New code
/// should use [`EnterWorktreeTool::execute`], which enforces agent presence and
/// the exact `instanceof WorktreeError` fallback distinction.
pub async fn execute_enter_worktree(
    runtime: &dyn WorktreeRuntime,
    name: Option<&str>,
    from: Option<&str>,
) -> Result<Value, WorktreeRuntimeError> {
    if name.is_some() && from.is_none() {
        match runtime.enter(name.expect("checked")).await {
            Ok(report) => return Ok(report.to_json(false)),
            Err(error) => {
                if error.code != WorktreeErrorCode::NotFound.as_str() {
                    return Err(error);
                }
            }
        }
    }
    let report = runtime.create(name, from).await?;
    Ok(report.to_json(true))
}

/// Legacy exit helper over the initial facade.
pub async fn execute_exit_worktree(
    runtime: &dyn WorktreeRuntime,
) -> Result<Value, WorktreeRuntimeError> {
    Ok(runtime.exit().await?.to_exit_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn created() -> CreatedWorktree {
        CreatedWorktree {
            path: "/repo/.agents/worktrees/new-checkout".into(),
            branch: "new-checkout".into(),
            base_commit: "abc123".into(),
            repository_root: "/repo".into(),
        }
    }

    fn entered() -> EnteredWorktree {
        EnteredWorktree {
            path: "/repo/.agents/worktrees/new-checkout".into(),
            branch: Some("new-checkout".into()),
            repository_root: "/repo".into(),
        }
    }

    struct FakeService {
        enter_result: Result<EnteredWorktree, RuntimeFailure>,
        create_result: Result<CreatedWorktree, RuntimeFailure>,
        exit_result: Result<ExitedWorktree, RuntimeFailure>,
        calls: Mutex<Vec<String>>,
        create_requests: Mutex<Vec<ToolCreateWorktreeRequest>>,
        agent_ids: Mutex<Vec<Option<usize>>>,
    }

    impl FakeService {
        fn new(enter_result: Result<EnteredWorktree, RuntimeFailure>) -> Self {
            Self {
                enter_result,
                create_result: Ok(created()),
                exit_result: Ok(ExitedWorktree::Created(created())),
                calls: Mutex::new(Vec::new()),
                create_requests: Mutex::new(Vec::new()),
                agent_ids: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls lock").clone()
        }

        fn create_requests(&self) -> Vec<ToolCreateWorktreeRequest> {
            self.create_requests.lock().expect("requests lock").clone()
        }
    }

    #[dsh_prelude::async_trait]
    impl WorktreeService for FakeService {
        async fn enter(
            &self,
            agent: AgentRef<'_>,
            request: &EnterWorktreeRequest,
            _signal: Option<SignalRef<'_>>,
        ) -> Result<EnteredWorktree, RuntimeFailure> {
            self.agent_ids
                .lock()
                .expect("agents lock")
                .push(agent.downcast_ref::<usize>().copied());
            self.calls
                .lock()
                .expect("calls lock")
                .push(format!("enter:{}", request.name));
            self.enter_result.clone()
        }

        async fn create(
            &self,
            agent: AgentRef<'_>,
            request: &ToolCreateWorktreeRequest,
            _signal: Option<SignalRef<'_>>,
        ) -> Result<CreatedWorktree, RuntimeFailure> {
            self.agent_ids
                .lock()
                .expect("agents lock")
                .push(agent.downcast_ref::<usize>().copied());
            self.calls
                .lock()
                .expect("calls lock")
                .push("create".to_string());
            self.create_requests
                .lock()
                .expect("requests lock")
                .push(request.clone());
            self.create_result.clone()
        }

        async fn exit(
            &self,
            agent: AgentRef<'_>,
            _signal: Option<SignalRef<'_>>,
        ) -> Result<ExitedWorktree, RuntimeFailure> {
            self.agent_ids
                .lock()
                .expect("agents lock")
                .push(agent.downcast_ref::<usize>().copied());
            self.calls
                .lock()
                .expect("calls lock")
                .push("exit".to_string());
            self.exit_result.clone()
        }
    }

    struct Fixture {
        agent: usize,
        signal: NeverCancelled,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                agent: 42,
                signal: NeverCancelled,
            }
        }

        fn context<'a>(&'a self) -> ToolExecutionContext<'a, 'a> {
            let agent: AgentRef<'a> = &self.agent;
            let signal: SignalRef<'a> = &self.signal;
            ToolExecutionContext::new(Some(agent), Some(signal))
        }
    }

    struct MemoryRegistry {
        tools: Vec<WorktreeTool>,
    }

    impl MemoryRegistry {
        fn new() -> Self {
            Self { tools: Vec::new() }
        }

        fn unregister(&mut self, handle: usize) -> bool {
            if handle < self.tools.len() {
                self.tools.remove(handle);
                true
            } else {
                false
            }
        }
    }

    impl ToolRegistrar for MemoryRegistry {
        type Handle = usize;

        fn register(&mut self, tool: WorktreeTool) -> Self::Handle {
            self.tools.push(tool);
            self.tools.len() - 1
        }
    }

    #[test]
    fn plugin_metadata_and_model_schemas_match_the_source_contract() {
        assert_eq!(name, "tool-worktree");
        assert_eq!(inject, ["tools", "worktrees"]);

        let enter = enter_worktree_metadata();
        assert_eq!(enter.name, "enter_worktree");
        assert_eq!(enter.description, ENTER_WORKTREE_DESCRIPTION);
        assert_eq!(enter.parameters, enter_parameters_schema());
        let parameter_keys = enter
            .parameters
            .as_object()
            .expect("parameter root")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(parameter_keys, vec!["type", "properties"]);
        let property_keys = enter.parameters["properties"]
            .as_object()
            .expect("parameter properties")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(property_keys, vec!["name", "from"]);
        assert_eq!(
            enter.model_schema(),
            json!({
                "name": "enter_worktree",
                "description": ENTER_WORKTREE_DESCRIPTION,
                "parameters": enter_parameters_schema(),
            })
        );

        let exit = exit_worktree_metadata();
        assert_eq!(exit.parameters, exit_parameters_schema());
        assert_eq!(exit.output_schema, compiled_exited_schema());
    }

    #[test]
    fn result_json_and_rendering_preserve_javascript_insertion_order() {
        let created_json = created().to_enter_result_json();
        assert_eq!(
            render_output(&created_json),
            "{\"path\":\"/repo/.agents/worktrees/new-checkout\",\"branch\":\"new-checkout\",\"baseCommit\":\"abc123\",\"repositoryRoot\":\"/repo\",\"created\":true}"
        );
        assert!(entered_output_violations(&created_json).is_empty());

        let entered_json = entered().to_enter_result_json();
        assert_eq!(
            render_output(&entered_json),
            "{\"path\":\"/repo/.agents/worktrees/new-checkout\",\"branch\":\"new-checkout\",\"repositoryRoot\":\"/repo\",\"created\":false}"
        );
        assert!(entered_json.get("baseCommit").is_none());

        let mut detached = entered();
        detached.branch = None;
        assert_eq!(
            render_output(&detached.to_enter_result_json()),
            "{\"path\":\"/repo/.agents/worktrees/new-checkout\",\"repositoryRoot\":\"/repo\",\"created\":false}"
        );

        assert_eq!(
            render_output(&ExitedWorktree::Created(created()).to_json()),
            "{\"path\":\"/repo/.agents/worktrees/new-checkout\",\"branch\":\"new-checkout\",\"baseCommit\":\"abc123\",\"repositoryRoot\":\"/repo\"}"
        );
        assert_eq!(
            render_output_content(&entered_json),
            json!([{ "type": "text", "text": render_output(&entered_json) }])
        );
    }

    #[test]
    fn parameter_validation_is_open_at_root_and_checks_declared_types() {
        assert!(enter_argument_violations(&json!({})).is_empty());
        assert!(
            enter_argument_violations(&json!({"name":"x","from":"HEAD","fetch":true})).is_empty()
        );
        assert_eq!(
            enter_argument_violations(&json!(null)),
            vec!["\"arguments\" must be an object"]
        );
        assert_eq!(
            enter_argument_violations(&json!({"name": 1, "from": false})),
            vec!["\"name\" must be a string", "\"from\" must be a string"]
        );

        let parsed = parse_enter_arguments(&json!({"name":"x","from":"HEAD","fetch":true}))
            .expect("valid arguments");
        assert_eq!(
            parsed.create_request(),
            ToolCreateWorktreeRequest {
                name: Some("x".into()),
                from: Some("HEAD".into()),
            }
        );
        assert!(parse_exit_arguments(&json!({"anything": "allowed"})).is_ok());
        assert!(parse_exit_arguments(&json!([])).is_err());
    }

    #[test]
    fn output_validation_matches_schema_walk_order() {
        let invalid = json!({
            "path": 1,
            "branch": 2,
            "baseCommit": null,
            "repositoryRoot": "/repo",
            "created": "yes",
            "extra": true,
        });
        assert_eq!(
            entered_output_violations(&invalid),
            vec![
                "\"value.path\" must be a string",
                "\"value.branch\" must be a string",
                "\"value.baseCommit\" must be a string",
                "\"value.created\" must be a boolean",
                "\"value.extra\" is not a declared property (additionalProperties: false)",
            ]
        );
        assert_eq!(
            exited_output_violations(&json!({"repositoryRoot": "/repo"})),
            vec!["missing required property \"value.path\""]
        );
    }

    #[test]
    fn output_errors_carry_the_exact_pipeline_identity() {
        let error = validate_entered_output(&json!({"repositoryRoot": "/repo"}))
            .expect_err("missing path and created are invalid");
        assert_eq!(
            error.message(),
            "tool \"enter_worktree\" returned invalid output: missing required property \"value.path\"; missing required property \"value.created\""
        );
        assert_eq!(
            error.identity(),
            ErrorIdentity::new(TOOL_OUTPUT_ERROR_NAME, TOOL_OUTPUT_ERROR_CODE)
        );
    }

    #[test]
    fn presentation_preserves_raw_input_and_rejects_invalid_replay_arguments() {
        let args = json!({"name":"named","fetch":true});
        assert_eq!(
            present_enter_call(&args),
            Some(json!({"card":"generic","title":"enter_worktree","rawInput":args}))
        );
        assert!(present_enter_call(&json!({"name": 1})).is_none());
        assert_eq!(
            present_exit_call(&json!({})),
            Some(json!({"card":"generic","title":"exit_worktree","rawInput":{}}))
        );
        assert!(present_exit_call(&json!("bad")).is_none());
    }

    #[dsh_prelude::tokio::test]
    async fn existing_worktree_is_entered_without_creation() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let tool = EnterWorktreeTool::new(service.clone());
        let fixture = Fixture::new();
        let value = tool
            .execute(
                &EnterWorktreeArguments {
                    name: Some("new-checkout".into()),
                    from: None,
                },
                &fixture.context(),
            )
            .await
            .expect("entry succeeds");

        assert_eq!(value["created"], false);
        assert!(value.get("baseCommit").is_none());
        assert_eq!(service.calls(), vec!["enter:new-checkout"]);
    }

    #[dsh_prelude::tokio::test]
    async fn worktree_not_found_falls_back_to_local_creation() {
        let service = Arc::new(FakeService::new(Err(RuntimeFailure::worktree(
            WorktreeErrorCode::NotFound,
            "missing",
        ))));
        let tool = EnterWorktreeTool::new(service.clone());
        let fixture = Fixture::new();
        let value = tool
            .execute(
                &EnterWorktreeArguments {
                    name: Some("new-checkout".into()),
                    from: None,
                },
                &fixture.context(),
            )
            .await
            .expect("creation succeeds");

        assert_eq!(value["created"], true);
        assert_eq!(value["baseCommit"], "abc123");
        assert_eq!(service.calls(), vec!["enter:new-checkout", "create"]);
        assert_eq!(
            service.create_requests(),
            vec![ToolCreateWorktreeRequest {
                name: Some("new-checkout".into()),
                from: None,
            }]
        );
    }

    #[dsh_prelude::tokio::test]
    async fn only_a_true_worktree_not_found_error_falls_back() {
        for failure in [
            RuntimeFailure::worktree(WorktreeErrorCode::InvalidArgument, "invalid"),
            RuntimeFailure::harness("OtherError", "WORKTREE_NOT_FOUND", "not worktree"),
            RuntimeFailure::plain("lookup failed"),
        ] {
            let service = Arc::new(FakeService::new(Err(failure.clone())));
            let tool = EnterWorktreeTool::new(service.clone());
            let fixture = Fixture::new();
            let error = tool
                .execute(
                    &EnterWorktreeArguments {
                        name: Some("new-checkout".into()),
                        from: None,
                    },
                    &fixture.context(),
                )
                .await
                .expect_err("failure propagates");
            assert_eq!(error, WorktreeToolError::Runtime(failure));
            assert_eq!(service.calls(), vec!["enter:new-checkout"]);
        }
    }

    #[dsh_prelude::tokio::test]
    async fn from_or_missing_name_always_creates_and_never_enters() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let tool = EnterWorktreeTool::new(service.clone());
        let fixture = Fixture::new();

        for args in [
            EnterWorktreeArguments {
                name: Some("new-checkout".into()),
                from: Some("HEAD".into()),
            },
            EnterWorktreeArguments::default(),
        ] {
            let value = tool
                .execute(&args, &fixture.context())
                .await
                .expect("creation succeeds");
            assert_eq!(value["created"], true);
        }
        assert_eq!(service.calls(), vec!["create", "create"]);
    }

    #[dsh_prelude::tokio::test]
    async fn json_execution_drops_undeclared_fetch_before_runtime() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let tool = WorktreeTool::enter(service.clone());
        let fixture = Fixture::new();
        tool.execute_json(&json!({"from":"main","fetch":true}), &fixture.context())
            .await
            .expect("creation succeeds");

        assert_eq!(
            service.create_requests(),
            vec![ToolCreateWorktreeRequest {
                name: None,
                from: Some("main".into()),
            }]
        );
    }

    #[dsh_prelude::tokio::test]
    async fn agentless_calls_fail_before_touching_the_runtime_with_exact_identity() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let enter = EnterWorktreeTool::new(service.clone());
        let exit = ExitWorktreeTool::new(service.clone());
        let signal = NeverCancelled;
        let signal_ref: SignalRef<'_> = &signal;
        let exec = ToolExecutionContext::agentless(Some(signal_ref));

        let enter_error = enter
            .execute(&EnterWorktreeArguments::default(), &exec)
            .await
            .expect_err("enter requires an agent");
        assert_eq!(enter_error.message(), ENTER_CONTEXT_UNAVAILABLE_MESSAGE);
        assert_eq!(
            enter_error.identity(),
            Some(ErrorIdentity::new(
                TOOL_CONTEXT_UNAVAILABLE_NAME,
                TOOL_CONTEXT_UNAVAILABLE_CODE
            ))
        );

        let exit_error = exit
            .execute(&exec)
            .await
            .expect_err("exit requires an agent");
        assert_eq!(exit_error.message(), EXIT_CONTEXT_UNAVAILABLE_MESSAGE);
        assert!(service.calls().is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn exit_reports_creation_or_entry_shape_exactly() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let fixture = Fixture::new();
        let tool = ExitWorktreeTool::new(service.clone());
        let value = tool
            .execute(&fixture.context())
            .await
            .expect("exit succeeds");
        assert_eq!(
            render_output(&value),
            "{\"path\":\"/repo/.agents/worktrees/new-checkout\",\"branch\":\"new-checkout\",\"baseCommit\":\"abc123\",\"repositoryRoot\":\"/repo\"}"
        );
        assert!(exited_output_violations(&value).is_empty());

        let mut entry_service = FakeService::new(Ok(entered()));
        entry_service.exit_result = Ok(ExitedWorktree::Entered(entered()));
        let entry_tool = ExitWorktreeTool::new(Arc::new(entry_service));
        let value = entry_tool
            .execute(&fixture.context())
            .await
            .expect("exit succeeds");
        assert!(value.get("baseCommit").is_none());
    }

    #[test]
    fn invalid_json_arguments_have_exact_tool_args_error_identity() {
        let error = parse_enter_arguments(&json!({"name": 1})).expect_err("invalid");
        assert_eq!(
            error.message(),
            "invalid arguments: \"name\" must be a string"
        );
        assert_eq!(
            error.identity(),
            ErrorIdentity::new(TOOL_ARGS_ERROR_NAME, TOOL_ARGS_ERROR_CODE)
        );
    }

    #[dsh_prelude::tokio::test]
    async fn apply_registers_both_tools_in_source_order() {
        let service = Arc::new(FakeService::new(Ok(entered())));
        let mut registry = MemoryRegistry::new();
        let handles = apply(&mut registry, service);
        assert_eq!(handles, [0, 1]);
        assert_eq!(
            registry
                .tools
                .iter()
                .map(WorktreeTool::name)
                .collect::<Vec<_>>(),
            vec!["enter_worktree", "exit_worktree"]
        );
        assert!(registry.unregister(handles[0]));
        assert_eq!(registry.tools[0].name(), "exit_worktree");
    }

    struct LegacyRuntime {
        enter_result: Result<WorktreeReport, WorktreeRuntimeError>,
    }

    fn legacy_report() -> WorktreeReport {
        WorktreeReport::from(&created())
    }

    #[dsh_prelude::async_trait]
    impl WorktreeRuntime for LegacyRuntime {
        async fn enter(&self, _name: &str) -> Result<WorktreeReport, WorktreeRuntimeError> {
            self.enter_result.clone()
        }

        async fn create(
            &self,
            _name: Option<&str>,
            _from: Option<&str>,
        ) -> Result<WorktreeReport, WorktreeRuntimeError> {
            Ok(legacy_report())
        }

        async fn exit(&self) -> Result<WorktreeReport, WorktreeRuntimeError> {
            Ok(legacy_report())
        }
    }

    #[dsh_prelude::tokio::test]
    async fn legacy_facade_routing_is_retained() {
        let runtime = LegacyRuntime {
            enter_result: Err(WorktreeRuntimeError {
                code: "WORKTREE_NOT_FOUND".into(),
                message: "missing".into(),
            }),
        };
        let value = execute_enter_worktree(&runtime, Some("new-checkout"), None)
            .await
            .expect("legacy creation succeeds");
        assert_eq!(value["created"], true);
        assert_eq!(
            execute_exit_worktree(&runtime)
                .await
                .expect("exit succeeds")["baseCommit"],
            "abc123"
        );
    }
}
