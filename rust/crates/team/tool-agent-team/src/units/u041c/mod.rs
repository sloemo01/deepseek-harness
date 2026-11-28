//! Model-facing Agent Teams task-board tools.
//!
//! Ported from `packages/team/tool-agent-team/src/index.ts`. The Agent Teams
//! service, subagent name resolver, tool registry, and system-prompt registry
//! are cross-lane integrations; this unit owns the complete portable adapter
//! contract: exact policy text, schemas, conditional enablement, argument
//! validation, owner-name projection, filtering, pagination, compact JSON
//! rendering, and error metadata behind narrow service facades.

use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value, json};

/// Cordis plugin name.
pub const PLUGIN_NAME: &str = "tool-agent-team";
/// Services required by the TypeScript function plugin.
pub const INJECT: [&str; 4] = ["agentTeams", "subagents", "tools", "systemPrompt"];
/// System-prompt section contributed while the plugin is loaded.
pub const TEAM_POLICY_SECTION: &str = "team:policy";
/// Prompt retirement copy used when the plugin unloads.
pub const TEAM_POLICY_RETIREMENT: &str =
    "The shared task board is no longer available. Its instructions no longer apply.";
/// Named order key passed to `getSectionOrder` by the TypeScript plugin.
pub const TEAM_POLICY_ORDER_KEY: &str = "TEAM_POLICY";

/// Model-facing collaboration guidance shared by the Lead and teammates.
pub const TEAM_POLICY: &str = "Agent Teams is available in this session.\n\nThe Team Lead and all teammates share the same working directory and filesystem. Edits are immediately visible to every member. Split write work into disjoint scopes, record expected write scopes on shared tasks, and use task dependencies when work must be ordered. Write-scope overlap is advisory, not a lock.\n\nUse the names returned by subagent, subagent_fork, or list_agents as owner when assigning or filtering shared tasks. The root can reassign tasks to itself or any continuable descendant; other agents claim ready tasks themselves. Shared-task workflow is list, get, claim with the current revision, perform the work, then complete. Task readiness never starts an owner. The root agent must wait for required teammates before giving the final answer.\n\nTask changes do not end wait_agent calls, add inbox messages, or start idle agents. Use send_message when another agent needs to act on a task.";

/// Configuration keys removed when Team reused subagent creation and messaging.
pub const REMOVED_CONFIG_KEYS: [&str; 3] = ["interrupt", "freshProvider", "forkProvider"];

/// TypeScript `Config = Record<never, never>` as a runtime object before
/// removal-key validation. Unknown non-removed keys are schema-validation
/// concerns of the loader, not of `apply` itself.
pub type Config = Map<String, Value>;

/// Maximum exact integer representable like a JavaScript safe integer.
pub const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Stable identifier for one task in a Team. Branding is compile-time-only in
/// TypeScript and transparent on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct TeamTaskId(pub String);

impl TeamTaskId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for TeamTaskId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for TeamTaskId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for TeamTaskId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque Session identity used for task ownership. The adapter only compares
/// and forwards this value; authority remains in the Team service.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Durable task lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum TeamTaskStatus {
    Pending,
    InProgress,
    Completed,
    Deleted,
}

/// Runtime-enriched task view supplied by `ctx.agentTeams`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TeamTaskView {
    pub id: TeamTaskId,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: TeamTaskStatus,
    pub blocked_by: Vec<TeamTaskId>,
    pub write_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_name: Option<String>,
    pub ready: bool,
    pub write_scope_warnings: Vec<String>,
}

/// One task as the model sees it: `ownerId` and `ownerName` are replaced by a
/// single optional `owner` field. Field order intentionally matches the object
/// spread order in the TypeScript adapter for compact JSON parity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct NamedTaskView {
    pub id: TeamTaskId,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: TeamTaskStatus,
    pub blocked_by: Vec<TeamTaskId>,
    pub write_scopes: Vec<String>,
    pub ready: bool,
    pub write_scope_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

/// One page returned by `team_task_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TeamTaskListPage {
    pub tasks: Vec<NamedTaskView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<u64>,
}

/// Input for creating one shared task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTeamTaskRequest {
    pub subject: String,
    pub description: String,
    pub blocked_by: Option<Vec<TeamTaskId>>,
    pub write_scopes: Option<Vec<String>>,
}

/// Supported task mutation actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum TeamTaskAction {
    Claim,
    Release,
    Edit,
    SetDependencies,
    Complete,
    Reopen,
    Reassign,
    Delete,
}

/// Compare-and-set mutation of one shared task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTeamTaskRequest {
    pub task_id: TeamTaskId,
    pub expected_revision: u64,
    pub action: TeamTaskAction,
    pub subject: Option<String>,
    pub description: Option<String>,
    pub blocked_by: Option<Vec<TeamTaskId>>,
    pub write_scopes: Option<Vec<String>>,
    pub owner: Option<SessionId>,
}

/// Exact typed arguments of `team_task_create` after parameter-schema validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CreateTaskArgs {
    pub subject: String,
    pub description: String,
    #[serde(default)]
    pub blocked_by: Option<Vec<String>>,
    #[serde(default)]
    pub write_scopes: Option<Vec<String>>,
}

/// Status values accepted by the list filter. Deleted tombstones are readable
/// through `team_task_get` but intentionally cannot be listed by status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum ListTaskStatus {
    Pending,
    InProgress,
    Completed,
}

impl From<ListTaskStatus> for TeamTaskStatus {
    fn from(value: ListTaskStatus) -> Self {
        match value {
            ListTaskStatus::Pending => Self::Pending,
            ListTaskStatus::InProgress => Self::InProgress,
            ListTaskStatus::Completed => Self::Completed,
        }
    }
}

/// Exact typed arguments of `team_task_list`. Numeric fields remain `f64` so
/// the body-level JavaScript safe-integer validation is preserved exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ListTasksArgs {
    #[serde(default)]
    pub status: Option<ListTaskStatus>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub unowned: Option<bool>,
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    pub cursor: Option<f64>,
    #[serde(default)]
    pub limit: Option<f64>,
}

/// Exact typed arguments of `team_task_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct GetTaskArgs {
    pub task_id: String,
}

/// Exact typed arguments of `team_task_update` after parameter-schema validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct UpdateTaskArgs {
    pub task_id: String,
    pub expected_revision: u64,
    pub action: TeamTaskAction,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub blocked_by: Option<Vec<String>>,
    #[serde(default)]
    pub write_scopes: Option<Vec<String>>,
    #[serde(default)]
    pub owner: Option<String>,
}

/// Error information carried by the TypeScript `HarnessError` subclasses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacadeError {
    pub name: String,
    pub code: String,
    pub message: String,
}

impl FacadeError {
    pub fn new(
        name: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn subagent(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new("SubagentError", code, message)
    }

    pub fn team(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new("TeamError", code, message)
    }
}

impl std::fmt::Display for FacadeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FacadeError {}

/// Adapter-level failure with exact externally visible message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamToolError {
    /// Schemastery rejected the loader configuration value before `apply`.
    InvalidConfig(String),
    /// A removed configuration key was supplied to `apply`.
    RemovedConfigKey(String),
    /// `ToolArgsError` violations raised by body-level validation.
    InvalidArgs(Vec<String>),
    /// `ToolContextUnavailableError`; execution lacked its exact calling Agent.
    ContextUnavailable(String),
    /// Failure propagated from a cross-lane Team or subagent service.
    Facade(FacadeError),
}

impl TeamToolError {
    pub fn removed_config_key(key: &str) -> Self {
        Self::RemovedConfigKey(format!(
            "tool-agent-team: {key} is no longer supported; create teammates with a subagent tool"
        ))
    }

    pub fn invalid_args(violation: impl Into<String>) -> Self {
        Self::InvalidArgs(vec![violation.into()])
    }

    pub fn context_unavailable(tool_name: &str) -> Self {
        Self::ContextUnavailable(format!("{tool_name} requires a calling Agent"))
    }

    /// JavaScript `Error.prototype.message` text.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidConfig(message)
            | Self::RemovedConfigKey(message)
            | Self::ContextUnavailable(message) => message.clone(),
            Self::InvalidArgs(violations) => {
                format!("invalid arguments: {}", violations.join("; "))
            }
            Self::Facade(error) => error.message.clone(),
        }
    }

    /// JavaScript `Error.prototype.name`.
    pub fn error_name(&self) -> &str {
        match self {
            Self::InvalidConfig(_) => "ValidationError",
            Self::RemovedConfigKey(_) => "Error",
            Self::InvalidArgs(_) => "ToolArgsError",
            Self::ContextUnavailable(_) => "ToolContextUnavailableError",
            Self::Facade(error) => error.name.as_str(),
        }
    }

    /// Stable machine code when the corresponding TypeScript error has one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::InvalidConfig(_) | Self::RemovedConfigKey(_) => None,
            Self::InvalidArgs(_) => Some("INVALID_ARGS"),
            Self::ContextUnavailable(_) => Some("TOOL_CONTEXT_UNAVAILABLE"),
            Self::Facade(error) => Some(error.code.as_str()),
        }
    }
}

impl std::fmt::Display for TeamToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for TeamToolError {}

impl From<FacadeError> for TeamToolError {
    fn from(value: FacadeError) -> Self {
        Self::Facade(value)
    }
}

/// Cancellation token shape forwarded to the service boundary. The adapter
/// does not independently decide cancellation; the service observes the same
/// signal at the points documented by the TypeScript contract.
#[async_trait]
pub trait CancellationSignal: Send + Sync {
    fn is_cancelled(&self) -> bool;

    /// Resolve when cancellation is first observed. Implementations mirror
    /// AbortSignal notification rather than requiring polling.
    async fn cancelled(&self);
}

/// Cancellation state for calls that do not carry a signal.
pub struct NoCancellation;

#[async_trait]
impl CancellationSignal for NoCancellation {
    fn is_cancelled(&self) -> bool {
        false
    }

    async fn cancelled(&self) {
        std::future::pending::<()>().await
    }
}

/// Exact live Agent identity required by conditional Team-tool discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamCaller {
    pub id: SessionId,
}

impl TeamCaller {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: SessionId(id.into()),
        }
    }
}

/// Narrow facade for `ctx.agentTeams` as consumed by this plugin.
#[async_trait]
pub trait AgentTeamsFacade: Send + Sync {
    fn is_enabled(&self, caller: &TeamCaller) -> Result<bool, FacadeError>;

    async fn create_task(
        &self,
        caller: &TeamCaller,
        request: CreateTeamTaskRequest,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<TeamTaskView, FacadeError>;

    fn list_tasks(&self, caller: &TeamCaller) -> Result<Vec<TeamTaskView>, FacadeError>;

    fn get_task(&self, caller: &TeamCaller, id: &TeamTaskId) -> Result<TeamTaskView, FacadeError>;

    async fn update_task(
        &self,
        caller: &TeamCaller,
        request: UpdateTeamTaskRequest,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<TeamTaskView, FacadeError>;
}

/// Narrow facade for the subagent name resolver.
#[async_trait]
pub trait SubagentsFacade: Send + Sync {
    async fn resolve_name(
        &self,
        caller: &TeamCaller,
        name: &str,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<SessionId, FacadeError>;
}

/// Reject removed plugin keys before any registration is installed.
pub fn validate_config(config: &Config) -> Result<(), TeamToolError> {
    for key in REMOVED_CONFIG_KEYS {
        if config.contains_key(key) {
            return Err(TeamToolError::removed_config_key(key));
        }
    }
    Ok(())
}

fn js_interpolation(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                Value::Object(_) => "[object Object]".into(),
                _ => js_interpolation(value),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// Resolve `Config = z.object({})` with Schemastery's object default. An
/// absent or null object becomes `{}`; every plain object retains unknown keys
/// for the subsequent explicit removed-key rejection, while non-objects fail
/// as a root `ValidationError`.
pub fn resolve_config(value: Option<&Value>) -> Result<Config, TeamToolError> {
    match value {
        None | Some(Value::Null) => Ok(Config::new()),
        Some(Value::Object(object)) => Ok(object.clone()),
        Some(value) => Err(TeamToolError::InvalidConfig(format!(
            "expected object but got {}",
            js_interpolation(value)
        ))),
    }
}

/// Combine loader schema resolution and the configuration half of `apply` for
/// callers that represent an omitted config as `None`.
pub fn apply_config_value(value: Option<&Value>) -> Result<TeamRegistrationPlan, TeamToolError> {
    let config = resolve_config(value)?;
    apply(&config)
}

/// Recover the exact caller guaranteed by conditional Team-tool discovery.
pub fn calling_agent<'a>(
    agent: Option<&'a TeamCaller>,
    tool_name: &str,
) -> Result<&'a TeamCaller, TeamToolError> {
    agent.ok_or_else(|| TeamToolError::context_unavailable(tool_name))
}

/// Project one service task into the model-facing named-owner shape.
pub fn with_owner_name(task: &TeamTaskView) -> NamedTaskView {
    NamedTaskView {
        id: task.id.clone(),
        revision: task.revision,
        subject: task.subject.clone(),
        description: task.description.clone(),
        status: task.status,
        blocked_by: task.blocked_by.clone(),
        write_scopes: task.write_scopes.clone(),
        ready: task.ready,
        write_scope_warnings: task.write_scope_warnings.clone(),
        owner: task.owner_id.as_ref().map(|owner_id| {
            task.owner_name
                .clone()
                .unwrap_or_else(|| owner_id.0.clone())
        }),
    }
}

/// One text content block in the model-facing result representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct TextContent {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
}

impl TextContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            text: text.into(),
        }
    }
}

/// Canonical output declaration produced by the TypeScript `jsonOutput`
/// helper: one schema plus a pure compact-JSON renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonOutput {
    pub schema: Value,
}

impl JsonOutput {
    /// Render exactly one text block containing `JSON.stringify(value)`'s
    /// compact representation. The args parameter is intentionally unused in
    /// the source contract and is retained at the boundary for parity.
    pub fn render<T: Serialize>(&self, _args: &Value, value: &T) -> Vec<TextContent> {
        vec![TextContent::text(render_json_value(value))]
    }
}

/// Construct one canonical output declaration, mirroring `jsonOutput` in the
/// TypeScript source.
pub fn json_output(schema: Value) -> JsonOutput {
    JsonOutput { schema }
}

/// Compact model rendering used by every Team tool output declaration.
pub fn render_json_value<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("Team task output values are always serializable")
}

/// Exact canonical schema spec for one task view in the TypeScript source.
pub fn task_view_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": { "type": "string", "required": true },
            "revision": { "type": "integer", "required": true },
            "subject": { "type": "string", "required": true },
            "description": { "type": "string", "required": true },
            "status": {
                "type": "string",
                "required": true,
                "enum": ["pending", "in_progress", "completed", "deleted"]
            },
            "owner": { "type": "string" },
            "blockedBy": { "type": "array", "required": true, "items": { "type": "string" } },
            "writeScopes": { "type": "array", "required": true, "items": { "type": "string" } },
            "ready": { "type": "boolean", "required": true },
            "writeScopeWarnings": { "type": "array", "required": true, "items": { "type": "string" } }
        }
    })
}

/// Exact canonical schema spec for one list page in the TypeScript source.
pub fn task_list_value_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "tasks": { "type": "array", "required": true, "items": task_view_schema() },
            "nextCursor": { "type": "integer" }
        }
    })
}

fn create_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "subject": {
                "type": "string",
                "description": "Concise task title."
            },
            "description": {
                "type": "string",
                "description": "Complete task details and acceptance criteria."
            },
            "blocked_by": {
                "type": "array",
                "description": "Task ids that must complete first.",
                "items": { "type": "string" }
            },
            "write_scopes": {
                "type": "array",
                "description": "Advisory file or directory prefixes relative to the workspace root; no absolute paths or \"..\" segments. Omit or pass [] if no workspace files will be modified.",
                "items": { "type": "string" }
            }
        },
        "required": ["subject", "description"]
    })
}

fn get_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "task_id": {
                "type": "string",
                "description": "Shared task id."
            }
        },
        "required": ["task_id"]
    })
}

fn list_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "status": {
                "type": "string",
                "description": "Optional exact status filter.",
                "enum": ["pending", "in_progress", "completed"]
            },
            "owner": {
                "type": "string",
                "description": "Optional owner agent name filter; cannot be combined with unowned."
            },
            "unowned": {
                "type": "boolean",
                "description": "Filter tasks by whether they have no owner; cannot be combined with owner."
            },
            "ready": {
                "type": "boolean",
                "description": "Optional readiness filter."
            },
            "cursor": {
                "type": "integer",
                "description": "Zero-based result offset. Defaults to 0."
            },
            "limit": {
                "type": "integer",
                "description": "Number of rows, 1 through 100. Defaults to 50."
            }
        }
    })
}

fn update_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "task_id": {
                "type": "string",
                "description": "Shared task id."
            },
            "expected_revision": {
                "type": "integer",
                "description": "Current task revision used as the CAS precondition."
            },
            "action": {
                "type": "string",
                "description": "Task transition to apply.",
                "enum": [
                    "claim", "release", "edit", "set_dependencies",
                    "complete", "reopen", "reassign", "delete"
                ]
            },
            "subject": {
                "type": "string",
                "description": "Replacement title for edit."
            },
            "description": {
                "type": "string",
                "description": "Replacement details for edit."
            },
            "blocked_by": {
                "type": "array",
                "description": "Complete blocker list for set_dependencies.",
                "items": { "type": "string" }
            },
            "write_scopes": {
                "type": "array",
                "description": "Replacement workspace-relative write scopes for edit. Omit to keep current scopes; [] clears them.",
                "items": { "type": "string" }
            },
            "owner": {
                "type": "string",
                "description": "Agent name of the root or any continuable descendant for root-only reassign; omit to unassign."
            }
        },
        "required": ["task_id", "expected_revision", "action"]
    })
}

/// Static model-facing registration data for one conditional tool.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    pub output_schema: Value,
    pub concurrency_safe: bool,
}

impl TeamToolSpec {
    /// Canonical output declaration accepted by the tool registry.
    pub fn output(&self) -> JsonOutput {
        json_output(self.output_schema.clone())
    }

    /// Source `isConcurrencySafe(args)` classifier. Neither read tool inspects
    /// its arguments, so this is constant for each registration.
    pub fn is_concurrency_safe(&self, _args: &Value) -> bool {
        self.concurrency_safe
    }
}

/// Tool registrations in source registration order.
pub fn tool_specs() -> Vec<TeamToolSpec> {
    vec![
        TeamToolSpec {
            name: "team_task_create",
            description: "Create one unowned pending task on the shared Team task board.",
            parameters: create_parameters_schema(),
            output_schema: task_view_schema(),
            concurrency_safe: false,
        },
        TeamToolSpec {
            name: "team_task_list",
            description: "List shared tasks, including readiness, owner, revision, blockers, and write-scope warnings.",
            parameters: list_parameters_schema(),
            output_schema: task_list_value_schema(),
            concurrency_safe: true,
        },
        TeamToolSpec {
            name: "team_task_get",
            description: "Read the complete latest value of one shared task before changing or executing it.",
            parameters: get_parameters_schema(),
            output_schema: task_view_schema(),
            concurrency_safe: true,
        },
        TeamToolSpec {
            name: "team_task_update",
            description: "Compare-and-set a shared task action using the latest revision from team_task_get or team_task_list.",
            parameters: update_parameters_schema(),
            output_schema: task_view_schema(),
            concurrency_safe: false,
        },
    ]
}

/// Static registration plan produced by `apply` before cross-lane registry
/// mounting. Conditional evaluation remains dynamic through the dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamRegistrationPlan {
    pub plugin_name: &'static str,
    pub inject: [&'static str; 4],
    pub prompt_section: &'static str,
    pub prompt_retirement: &'static str,
    pub prompt_order_key: &'static str,
    pub policy_text: &'static str,
    pub tools: Vec<TeamToolSpec>,
}

/// Rust equivalent of the configuration half of `apply`: removed keys fail
/// loudly before any registration contribution is exposed.
pub fn apply(config: &Config) -> Result<TeamRegistrationPlan, TeamToolError> {
    validate_config(config)?;
    Ok(TeamRegistrationPlan {
        plugin_name: PLUGIN_NAME,
        inject: INJECT,
        prompt_section: TEAM_POLICY_SECTION,
        prompt_retirement: TEAM_POLICY_RETIREMENT,
        prompt_order_key: TEAM_POLICY_ORDER_KEY,
        policy_text: TEAM_POLICY,
        tools: tool_specs(),
    })
}

/// Dynamic `team:policy` system-prompt contribution. Metadata is fixed;
/// text is selected at every prompt assembly through the same enabled logic
/// as tool discovery.
#[derive(Clone)]
pub struct TeamPolicySection {
    dispatcher: TeamToolDispatcher,
}

impl TeamPolicySection {
    pub fn new(dispatcher: TeamToolDispatcher) -> Self {
        Self { dispatcher }
    }

    pub fn name(&self) -> &'static str {
        TEAM_POLICY_SECTION
    }

    pub fn retirement(&self) -> &'static str {
        TEAM_POLICY_RETIREMENT
    }

    pub fn order_key(&self) -> &'static str {
        TEAM_POLICY_ORDER_KEY
    }

    pub fn text(&self, agent: Option<&TeamCaller>) -> Result<&'static str, TeamToolError> {
        self.dispatcher.policy_text(agent)
    }
}

/// Adapter implementing the executable behavior of all four Team tools.
#[derive(Clone)]
pub struct TeamToolDispatcher {
    agent_teams: Arc<dyn AgentTeamsFacade>,
    subagents: Arc<dyn SubagentsFacade>,
}

impl TeamToolDispatcher {
    pub fn new(
        agent_teams: Arc<dyn AgentTeamsFacade>,
        subagents: Arc<dyn SubagentsFacade>,
    ) -> Self {
        Self {
            agent_teams,
            subagents,
        }
    }

    /// Conditional discovery predicate shared by tool registration and prompt
    /// rendering. An independently resumed child whose root is unavailable is
    /// treated as disabled; unrelated root lookup failures propagate.
    pub fn enabled(&self, agent: Option<&TeamCaller>) -> Result<bool, TeamToolError> {
        let Some(agent) = agent else {
            return Ok(false);
        };
        match self.agent_teams.is_enabled(agent) {
            Ok(enabled) => Ok(enabled),
            Err(error) => {
                if error.name == "SubagentError" && error.code == "UNAUTHORIZED" {
                    Ok(false)
                } else {
                    Err(TeamToolError::Facade(error))
                }
            }
        }
    }

    /// Dynamic `team:policy` text: exact guidance while enabled, empty while unavailable.
    pub fn policy_text(&self, agent: Option<&TeamCaller>) -> Result<&'static str, TeamToolError> {
        Ok(if self.enabled(agent)? {
            TEAM_POLICY
        } else {
            ""
        })
    }

    /// Execute `team_task_create`.
    pub async fn create(
        &self,
        agent: Option<&TeamCaller>,
        args: CreateTaskArgs,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<NamedTaskView, TeamToolError> {
        let caller = calling_agent(agent, "team_task_create")?;
        let request = CreateTeamTaskRequest {
            subject: args.subject,
            description: args.description,
            blocked_by: args
                .blocked_by
                .map(|ids| ids.into_iter().map(TeamTaskId).collect()),
            write_scopes: args.write_scopes,
        };
        let task = self
            .agent_teams
            .create_task(caller, request, signal)
            .await?;
        Ok(with_owner_name(&task))
    }

    /// Execute `team_task_get`.
    pub fn get(
        &self,
        agent: Option<&TeamCaller>,
        args: GetTaskArgs,
    ) -> Result<NamedTaskView, TeamToolError> {
        let caller = calling_agent(agent, "team_task_get")?;
        let task = self
            .agent_teams
            .get_task(caller, &TeamTaskId(args.task_id))?;
        Ok(with_owner_name(&task))
    }

    /// Execute `team_task_list`, including body-level cursor/limit validation,
    /// owner resolution, exact filtering, slicing, and next-cursor projection.
    pub async fn list(
        &self,
        agent: Option<&TeamCaller>,
        args: ListTasksArgs,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<TeamTaskListPage, TeamToolError> {
        let cursor = args.cursor.unwrap_or(0.0);
        let limit = args.limit.unwrap_or(50.0);
        if !is_safe_integer(cursor) || cursor < 0.0 {
            return Err(TeamToolError::invalid_args(
                "cursor must be a non-negative safe integer",
            ));
        }
        if !is_safe_integer(limit) || !(1.0..=100.0).contains(&limit) {
            return Err(TeamToolError::invalid_args(
                "limit must be an integer from 1 through 100",
            ));
        }
        let caller = calling_agent(agent, "team_task_list")?;
        if args.owner.is_some() && args.unowned.is_some() {
            return Err(TeamToolError::invalid_args(
                "owner and unowned filters cannot be combined",
            ));
        }
        let owner = match args.owner.as_deref() {
            None => None,
            Some(name) => Some(self.subagents.resolve_name(caller, name, signal).await?),
        };
        let filtered: Vec<TeamTaskView> = self
            .agent_teams
            .list_tasks(caller)?
            .into_iter()
            .filter(|task| {
                (args.status.is_none() || Some(task.status) == args.status.map(Into::into))
                    && (owner.is_none() || task.owner_id.as_ref() == owner.as_ref())
                    && (args.unowned.is_none()
                        || task.owner_id.is_none() == args.unowned.unwrap_or(false))
                    && (args.ready.is_none() || Some(task.ready) == args.ready)
            })
            .collect();

        let cursor_usize = cursor as usize;
        let limit_usize = limit as usize;
        let end = cursor_usize.saturating_add(limit_usize);
        let page: Vec<NamedTaskView> = filtered
            .iter()
            .skip(cursor_usize)
            .take(limit_usize)
            .map(with_owner_name)
            .collect();
        let next_cursor = (end < filtered.len()).then_some(end as u64);
        Ok(TeamTaskListPage {
            tasks: page,
            next_cursor,
        })
    }

    /// Execute `team_task_update`, resolving an optional owner name before the
    /// CAS operation exactly as the TypeScript adapter does.
    pub async fn update(
        &self,
        agent: Option<&TeamCaller>,
        args: UpdateTaskArgs,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<NamedTaskView, TeamToolError> {
        let caller = calling_agent(agent, "team_task_update")?;
        let owner = match args.owner.as_deref() {
            None => None,
            Some(name) => Some(self.subagents.resolve_name(caller, name, signal).await?),
        };
        let request = UpdateTeamTaskRequest {
            task_id: TeamTaskId(args.task_id),
            expected_revision: args.expected_revision,
            action: args.action,
            subject: args.subject,
            description: args.description,
            blocked_by: args
                .blocked_by
                .map(|ids| ids.into_iter().map(TeamTaskId).collect()),
            write_scopes: args.write_scopes,
            owner,
        };
        let task = self
            .agent_teams
            .update_task(caller, request, signal)
            .await?;
        Ok(with_owner_name(&task))
    }
}

/// One conditional tool registration, in the same role as the object returned
/// by `defineTool` and passed to `ctx.tools.register` in TypeScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamToolKind {
    Create,
    List,
    Get,
    Update,
}

impl TeamToolKind {
    /// Source registration order.
    pub const ALL: [Self; 4] = [Self::Create, Self::List, Self::Get, Self::Update];

    fn index(self) -> usize {
        match self {
            Self::Create => 0,
            Self::List => 1,
            Self::Get => 2,
            Self::Update => 3,
        }
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }

    pub fn spec(self) -> TeamToolSpec {
        tool_specs()
            .into_iter()
            .nth(self.index())
            .expect("TeamToolKind indexes the fixed registration order")
    }
}

/// A complete conditional tool binding: static schema, dynamic availability,
/// typed execution, and canonical compact-JSON rendering.
#[derive(Clone)]
pub struct ConditionalTeamTool {
    kind: TeamToolKind,
    dispatcher: TeamToolDispatcher,
}

impl ConditionalTeamTool {
    pub fn new(kind: TeamToolKind, dispatcher: TeamToolDispatcher) -> Self {
        Self { kind, dispatcher }
    }

    pub fn kind(&self) -> TeamToolKind {
        self.kind
    }

    pub fn spec(&self) -> TeamToolSpec {
        self.kind.spec()
    }

    /// Registration-time `when` predicate evaluated for each proposed step.
    pub fn when(&self, agent: Option<&TeamCaller>) -> Result<bool, TeamToolError> {
        self.dispatcher.enabled(agent)
    }

    /// Execute one schema-validated JSON argument object. Conversion failures
    /// are reported as `ToolArgsError` because the registry boundary owns the
    /// full schema walk; valid model input follows the exact typed body path.
    pub async fn execute(
        &self,
        agent: Option<&TeamCaller>,
        args: Value,
        signal: Option<&dyn CancellationSignal>,
    ) -> Result<Vec<TextContent>, TeamToolError> {
        fn decode<T: dsh_prelude::serde::de::DeserializeOwned>(
            args: &Value,
        ) -> Result<T, TeamToolError> {
            dsh_prelude::serde_json::from_value(args.clone())
                .map_err(|error| TeamToolError::invalid_args(error.to_string()))
        }

        let spec = self.spec();
        match self.kind {
            TeamToolKind::Create => {
                let typed: CreateTaskArgs = decode(&args)?;
                let value = self.dispatcher.create(agent, typed, signal).await?;
                Ok(spec.output().render(&args, &value))
            }
            TeamToolKind::List => {
                let typed: ListTasksArgs = decode(&args)?;
                let value = self.dispatcher.list(agent, typed, signal).await?;
                Ok(spec.output().render(&args, &value))
            }
            TeamToolKind::Get => {
                let typed: GetTaskArgs = decode(&args)?;
                let value = self.dispatcher.get(agent, typed)?;
                Ok(spec.output().render(&args, &value))
            }
            TeamToolKind::Update => {
                let typed: UpdateTaskArgs = decode(&args)?;
                let value = self.dispatcher.update(agent, typed, signal).await?;
                Ok(spec.output().render(&args, &value))
            }
        }
    }
}

/// Construct the four conditional registrations in source order.
pub fn conditional_tools(dispatcher: TeamToolDispatcher) -> Vec<ConditionalTeamTool> {
    TeamToolKind::ALL
        .into_iter()
        .map(|kind| ConditionalTeamTool::new(kind, dispatcher.clone()))
        .collect()
}

fn is_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn task(
        id: &str,
        status: TeamTaskStatus,
        owner: Option<(&str, Option<&str>)>,
        ready: bool,
    ) -> TeamTaskView {
        TeamTaskView {
            id: TeamTaskId::from(id),
            revision: 1,
            subject: format!("subject {id}"),
            description: format!("description {id}"),
            status,
            blocked_by: Vec::new(),
            write_scopes: vec!["src/team".into()],
            owner_id: owner.map(|(id, _)| SessionId::from(id)),
            owner_name: owner.and_then(|(_, name)| name.map(str::to_owned)),
            ready,
            write_scope_warnings: Vec::new(),
        }
    }

    struct FakeTeams {
        enabled: bool,
        tasks: Mutex<Vec<TeamTaskView>>,
        updates: Mutex<Vec<UpdateTeamTaskRequest>>,
    }

    #[async_trait]
    impl AgentTeamsFacade for FakeTeams {
        fn is_enabled(&self, _caller: &TeamCaller) -> Result<bool, FacadeError> {
            Ok(self.enabled)
        }

        async fn create_task(
            &self,
            _caller: &TeamCaller,
            request: CreateTeamTaskRequest,
            _signal: Option<&dyn CancellationSignal>,
        ) -> Result<TeamTaskView, FacadeError> {
            Ok(TeamTaskView {
                id: TeamTaskId::from("created"),
                revision: 1,
                subject: request.subject,
                description: request.description,
                status: TeamTaskStatus::Pending,
                blocked_by: request.blocked_by.unwrap_or_default(),
                write_scopes: request.write_scopes.unwrap_or_default(),
                owner_id: None,
                owner_name: None,
                ready: true,
                write_scope_warnings: Vec::new(),
            })
        }

        fn list_tasks(&self, _caller: &TeamCaller) -> Result<Vec<TeamTaskView>, FacadeError> {
            Ok(self.tasks.lock().unwrap().clone())
        }

        fn get_task(
            &self,
            _caller: &TeamCaller,
            id: &TeamTaskId,
        ) -> Result<TeamTaskView, FacadeError> {
            self.tasks
                .lock()
                .unwrap()
                .iter()
                .find(|task| &task.id == id)
                .cloned()
                .ok_or_else(|| FacadeError::team("TEAM_TASK_NOT_FOUND", "unknown team task"))
        }

        async fn update_task(
            &self,
            _caller: &TeamCaller,
            request: UpdateTeamTaskRequest,
            _signal: Option<&dyn CancellationSignal>,
        ) -> Result<TeamTaskView, FacadeError> {
            self.updates.lock().unwrap().push(request.clone());
            let mut tasks = self.tasks.lock().unwrap();
            let task = tasks
                .iter_mut()
                .find(|task| task.id == request.task_id)
                .ok_or_else(|| FacadeError::team("TEAM_TASK_NOT_FOUND", "unknown team task"))?;
            if let Some(owner) = request.owner {
                task.owner_id = Some(owner);
                task.owner_name = Some("agent-1".into());
            }
            if let Some(write_scopes) = request.write_scopes {
                task.write_scopes = write_scopes;
            }
            task.revision += 1;
            Ok(task.clone())
        }
    }

    struct FakeSubagents;

    #[async_trait]
    impl SubagentsFacade for FakeSubagents {
        async fn resolve_name(
            &self,
            _caller: &TeamCaller,
            name: &str,
            _signal: Option<&dyn CancellationSignal>,
        ) -> Result<SessionId, FacadeError> {
            if name == "missing" {
                Err(FacadeError::subagent("UNAUTHORIZED", "unknown agent"))
            } else {
                Ok(SessionId::from(format!("session-{name}")))
            }
        }
    }

    fn dispatcher(tasks: Vec<TeamTaskView>) -> (TeamToolDispatcher, Arc<FakeTeams>) {
        let teams = Arc::new(FakeTeams {
            enabled: true,
            tasks: Mutex::new(tasks),
            updates: Mutex::new(Vec::new()),
        });
        (
            TeamToolDispatcher::new(teams.clone(), Arc::new(FakeSubagents)),
            teams,
        )
    }

    fn runtime() -> dsh_prelude::tokio::runtime::Runtime {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn removed_config_keys_fail_before_registration() {
        for key in REMOVED_CONFIG_KEYS {
            let mut config = Config::new();
            config.insert(key.into(), Value::Null);
            let error = apply(&config).unwrap_err();
            assert_eq!(error.error_name(), "Error");
            assert_eq!(
                error.message(),
                format!(
                    "tool-agent-team: {key} is no longer supported; create teammates with a subagent tool"
                )
            );
        }
        assert!(apply(&Config::new()).is_ok());
        assert!(apply_config_value(None).is_ok());
        assert!(apply_config_value(Some(&Value::Null)).is_ok());
        let unknown = json!({ "futureKey": "preserved" });
        let resolved = resolve_config(Some(&unknown)).unwrap();
        assert_eq!(resolved["futureKey"], "preserved");
        let invalid = resolve_config(Some(&json!(["not", "object"]))).unwrap_err();
        assert_eq!(invalid.error_name(), "ValidationError");
        assert_eq!(invalid.message(), "expected object but got not,object");
    }

    #[test]
    fn static_registration_plan_preserves_model_contract() {
        let plan = apply(&Config::new()).unwrap();
        assert_eq!(plan.plugin_name, "tool-agent-team");
        assert_eq!(plan.inject, INJECT);
        assert_eq!(plan.policy_text, TEAM_POLICY);
        assert_eq!(plan.prompt_retirement, TEAM_POLICY_RETIREMENT);
        assert_eq!(plan.tools.len(), 4);
        assert_eq!(plan.tools[0].name, "team_task_create");
        assert!(!plan.tools[0].concurrency_safe);
        assert!(plan.tools[1].concurrency_safe);
        assert_eq!(plan.tools[1].name, "team_task_list");
        assert!(plan.tools[2].concurrency_safe);
        assert_eq!(plan.tools[2].name, "team_task_get");
        assert!(!plan.tools[3].concurrency_safe);
        assert_eq!(plan.tools[3].name, "team_task_update");
        assert_eq!(
            plan.tools[0].parameters["required"],
            json!(["subject", "description"])
        );
        assert_eq!(
            plan.tools[3].parameters["properties"]["action"]["enum"],
            json!([
                "claim",
                "release",
                "edit",
                "set_dependencies",
                "complete",
                "reopen",
                "reassign",
                "delete"
            ])
        );
    }

    #[test]
    fn owner_projection_and_compact_json_match_source_order() {
        let owned = task(
            "task-1",
            TeamTaskStatus::InProgress,
            Some(("session-agent-1", Some("agent-1"))),
            false,
        );
        let projected = with_owner_name(&owned);
        assert_eq!(projected.owner.as_deref(), Some("agent-1"));
        assert_eq!(
            render_json_value(&projected),
            "{\"id\":\"task-1\",\"revision\":1,\"subject\":\"subject task-1\",\"description\":\"description task-1\",\"status\":\"in_progress\",\"blockedBy\":[],\"writeScopes\":[\"src/team\"],\"ready\":false,\"writeScopeWarnings\":[],\"owner\":\"agent-1\"}"
        );

        let historical = task(
            "task-2",
            TeamTaskStatus::InProgress,
            Some(("missing-worker", None)),
            false,
        );
        assert_eq!(
            with_owner_name(&historical).owner.as_deref(),
            Some("missing-worker")
        );
        let unowned = task("task-3", TeamTaskStatus::Pending, None, true);
        let rendered = render_json_value(&with_owner_name(&unowned));
        assert!(!rendered.contains("ownerId"));
        assert!(!rendered.contains("ownerName"));
        assert!(!rendered.contains("\"owner\""));
    }

    #[test]
    fn list_validates_paginates_and_filters_exactly() {
        runtime().block_on(async {
            let caller = TeamCaller::new("lead");
            let tasks = vec![
                task(
                    "first",
                    TeamTaskStatus::InProgress,
                    Some(("session-agent-1", Some("agent-1"))),
                    false,
                ),
                task("second", TeamTaskStatus::Pending, None, true),
                task("third", TeamTaskStatus::Completed, None, false),
            ];
            let (dispatcher, _) = dispatcher(tasks);
            let page = dispatcher
                .list(
                    Some(&caller),
                    ListTasksArgs {
                        status: None,
                        owner: None,
                        unowned: None,
                        ready: None,
                        cursor: Some(0.0),
                        limit: Some(2.0),
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(page.tasks.len(), 2);
            assert_eq!(page.next_cursor, Some(2));
            assert_eq!(
                render_json_value(&page),
                "{\"tasks\":[{\"id\":\"first\",\"revision\":1,\"subject\":\"subject first\",\"description\":\"description first\",\"status\":\"in_progress\",\"blockedBy\":[],\"writeScopes\":[\"src/team\"],\"ready\":false,\"writeScopeWarnings\":[],\"owner\":\"agent-1\"},{\"id\":\"second\",\"revision\":1,\"subject\":\"subject second\",\"description\":\"description second\",\"status\":\"pending\",\"blockedBy\":[],\"writeScopes\":[\"src/team\"],\"ready\":true,\"writeScopeWarnings\":[]}],\"nextCursor\":2}"
            );

            let unowned = dispatcher
                .list(
                    Some(&caller),
                    ListTasksArgs {
                        status: None,
                        owner: None,
                        unowned: Some(true),
                        ready: None,
                        cursor: None,
                        limit: None,
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(unowned.tasks.len(), 2);
            assert!(unowned.next_cursor.is_none());

            let owner = dispatcher
                .list(
                    Some(&caller),
                    ListTasksArgs {
                        status: Some(ListTaskStatus::InProgress),
                        owner: Some("agent-1".into()),
                        unowned: None,
                        ready: None,
                        cursor: None,
                        limit: None,
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(owner.tasks.len(), 1);
            assert_eq!(owner.tasks[0].id.as_str(), "first");

            for (cursor, limit, message) in [
                (
                    Some(-1.0),
                    None,
                    "cursor must be a non-negative safe integer",
                ),
                (
                    Some(0.5),
                    None,
                    "cursor must be a non-negative safe integer",
                ),
                (
                    None,
                    Some(101.0),
                    "limit must be an integer from 1 through 100",
                ),
                (
                    None,
                    Some(0.0),
                    "limit must be an integer from 1 through 100",
                ),
            ] {
                let error = dispatcher
                    .list(
                        Some(&caller),
                        ListTasksArgs {
                            status: None,
                            owner: None,
                            unowned: None,
                            ready: None,
                            cursor,
                            limit,
                        },
                        None,
                    )
                    .await
                    .unwrap_err();
                assert_eq!(error.error_name(), "ToolArgsError");
                assert_eq!(error.code(), Some("INVALID_ARGS"));
                assert_eq!(error.message(), format!("invalid arguments: {message}"));
            }

            let error = dispatcher
                .list(
                    Some(&caller),
                    ListTasksArgs {
                        status: None,
                        owner: Some("agent-1".into()),
                        unowned: Some(true),
                        ready: None,
                        cursor: None,
                        limit: None,
                    },
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.message(),
                "invalid arguments: owner and unowned filters cannot be combined"
            );
        });
    }

    #[test]
    fn create_get_and_update_delegate_exact_requests() {
        runtime().block_on(async {
            let caller = TeamCaller::new("lead");
            let initial = task("task", TeamTaskStatus::Pending, None, true);
            let (dispatcher, teams) = dispatcher(vec![initial]);
            let created = dispatcher
                .create(
                    Some(&caller),
                    CreateTaskArgs {
                        subject: "queued work".into(),
                        description: "await explicit assignment".into(),
                        blocked_by: Some(vec!["blocker".into()]),
                        write_scopes: Some(vec!["src/team".into()]),
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(created.id.as_str(), "created");
            assert_eq!(created.blocked_by, vec![TeamTaskId::from("blocker")]);
            assert_eq!(created.write_scopes, vec!["src/team"]);

            let read = dispatcher
                .get(
                    Some(&caller),
                    GetTaskArgs {
                        task_id: "task".into(),
                    },
                )
                .unwrap();
            assert_eq!(read.revision, 1);

            let updated = dispatcher
                .update(
                    Some(&caller),
                    UpdateTaskArgs {
                        task_id: "task".into(),
                        expected_revision: 1,
                        action: TeamTaskAction::Reassign,
                        subject: None,
                        description: None,
                        blocked_by: None,
                        write_scopes: Some(Vec::new()),
                        owner: Some("agent-1".into()),
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(updated.owner.as_deref(), Some("agent-1"));
            assert_eq!(updated.write_scopes, Vec::<String>::new());
            let requests = teams.updates.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].owner, Some(SessionId::from("session-agent-1")));
            assert_eq!(requests[0].action, TeamTaskAction::Reassign);
            assert_eq!(requests[0].write_scopes, Some(Vec::new()));
        });
    }

    #[test]
    fn conditional_tools_execute_and_render_canonical_content() {
        runtime().block_on(async {
            let caller = TeamCaller::new("lead");
            let (dispatcher, _) = dispatcher(vec![
                task("first", TeamTaskStatus::Pending, None, true),
                task("second", TeamTaskStatus::Pending, None, true),
            ]);
            let tools = conditional_tools(dispatcher);
            assert_eq!(
                tools.iter().map(|tool| tool.spec().name).collect::<Vec<_>>(),
                vec![
                    "team_task_create",
                    "team_task_list",
                    "team_task_get",
                    "team_task_update"
                ]
            );
            assert!(tools.iter().all(|tool| tool.when(Some(&caller)).unwrap()));
            assert!(!tools[0].spec().is_concurrency_safe(&json!({})));
            assert!(tools[1].spec().is_concurrency_safe(&json!({})));
            assert!(tools[2].spec().is_concurrency_safe(&json!({})));
            assert!(!tools[3].spec().is_concurrency_safe(&json!({})));

            let content = tools[1]
                .execute(Some(&caller), json!({ "limit": 1 }), None)
                .await
                .unwrap();
            assert_eq!(content.len(), 1);
            assert_eq!(content[0].kind, "text");
            assert_eq!(
                content[0].text,
                "{\"tasks\":[{\"id\":\"first\",\"revision\":1,\"subject\":\"subject first\",\"description\":\"description first\",\"status\":\"pending\",\"blockedBy\":[],\"writeScopes\":[\"src/team\"],\"ready\":true,\"writeScopeWarnings\":[]}],\"nextCursor\":1}"
            );
            let serialized = render_json_value(&content);
            assert!(serialized.starts_with("[{\"type\":\"text\",\"text\":"));

            let output = json_output(task_view_schema());
            assert_eq!(output.schema["type"], "object");
            let rendered = output.render(&json!({}), &json!({ "compact": true }));
            assert_eq!(rendered[0].kind, "text");
            assert_eq!(rendered[0].text, "{\"compact\":true}");
        });
    }

    #[test]
    fn missing_agent_and_unauthorized_root_fail_safely() {
        let (dispatcher, _) = dispatcher(Vec::new());
        let error = calling_agent(None, "team_task_list").unwrap_err();
        assert_eq!(error.error_name(), "ToolContextUnavailableError");
        assert_eq!(error.code(), Some("TOOL_CONTEXT_UNAVAILABLE"));
        assert_eq!(error.message(), "team_task_list requires a calling Agent");
        assert!(!dispatcher.enabled(None).unwrap());
        assert_eq!(dispatcher.policy_text(None).unwrap(), "");

        struct UnauthorizedTeams;
        #[async_trait]
        impl AgentTeamsFacade for UnauthorizedTeams {
            fn is_enabled(&self, _caller: &TeamCaller) -> Result<bool, FacadeError> {
                Err(FacadeError::subagent(
                    "UNAUTHORIZED",
                    "Team root is unavailable",
                ))
            }
            async fn create_task(
                &self,
                _caller: &TeamCaller,
                _request: CreateTeamTaskRequest,
                _signal: Option<&dyn CancellationSignal>,
            ) -> Result<TeamTaskView, FacadeError> {
                unreachable!()
            }
            fn list_tasks(&self, _caller: &TeamCaller) -> Result<Vec<TeamTaskView>, FacadeError> {
                unreachable!()
            }
            fn get_task(
                &self,
                _caller: &TeamCaller,
                _id: &TeamTaskId,
            ) -> Result<TeamTaskView, FacadeError> {
                unreachable!()
            }
            async fn update_task(
                &self,
                _caller: &TeamCaller,
                _request: UpdateTeamTaskRequest,
                _signal: Option<&dyn CancellationSignal>,
            ) -> Result<TeamTaskView, FacadeError> {
                unreachable!()
            }
        }
        let unavailable =
            TeamToolDispatcher::new(Arc::new(UnauthorizedTeams), Arc::new(FakeSubagents));
        let caller = TeamCaller::new("orphan");
        assert!(!unavailable.enabled(Some(&caller)).unwrap());
        assert_eq!(unavailable.policy_text(Some(&caller)).unwrap(), "");
    }
}
