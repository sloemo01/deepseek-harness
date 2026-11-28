//! Shared vocabulary and narrow host seams for the model-facing goal tools.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use dsh_prelude::uuid::Uuid;

/// JavaScript's positive `Number.MAX_SAFE_INTEGER` bound.
pub const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Structured error equivalent to the harness's coded `HarnessError` surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct HarnessError {
    pub message: String,
    pub code: String,
}

impl HarnessError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for HarnessError {}

/// Direct configuration validation failure. TypeScript raises a plain `TypeError`;
/// only its exact message is externally significant at this migration seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalToolConfigError(pub String);

impl fmt::Display for GoalToolConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for GoalToolConfigError {}

/// Plugin configuration accepted by cordis or by a direct `apply` call.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_after_consecutive_rounds: Option<f64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            blocked_after_consecutive_rounds: None,
        }
    }
}

/// Fully materialized goal-tool policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ResolvedConfig {
    pub blocked_after_consecutive_rounds: u64,
}

/// Compare-and-set identity of one exact goal revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalRef {
    pub id: String,
    pub revision: u64,
}

/// Durable goal lifecycle phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum GoalPhase {
    Active,
    Paused,
    Blocked,
    Complete,
}

/// Process-local continuation activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum GoalActivation {
    Armed,
    Disarmed,
}

/// Stable machine code plus human/model-readable blocked explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalBlockReason {
    pub code: String,
    pub message: String,
}

/// Current goal view supplied by the goal domain service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalView {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: GoalPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<GoalBlockReason>,
    pub max_goal_rounds: u64,
    pub rounds_started: u64,
    pub created_at: u64,
    pub updated_at: u64,
    pub activation: GoalActivation,
}

/// Goal object inside the compact tool result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalValue {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: GoalPhase,
    pub rounds_started: u64,
    pub max_goal_rounds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<GoalBlockReason>,
}

/// Canonical compact value returned by all three goal tools.
///
/// This is the exact two-branch source union: either `goal` is null with no
/// activation, or a current goal and its live activation observation are both present.
#[derive(Debug, Clone, PartialEq)]
pub enum GoalToolValue {
    NoGoal,
    Current {
        goal: GoalValue,
        activation: GoalActivation,
    },
}

impl GoalToolValue {
    pub fn goal(&self) -> Option<&GoalValue> {
        match self {
            Self::NoGoal => None,
            Self::Current { goal, .. } => Some(goal),
        }
    }

    pub fn activation(&self) -> Option<GoalActivation> {
        match self {
            Self::NoGoal => None,
            Self::Current { activation, .. } => Some(*activation),
        }
    }
}

impl Serialize for GoalToolValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        use dsh_prelude::serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(match self {
            Self::NoGoal => 1,
            Self::Current { .. } => 2,
        }))?;
        match self {
            Self::NoGoal => map.serialize_entry("goal", &Option::<GoalValue>::None)?,
            Self::Current { goal, activation } => {
                map.serialize_entry("goal", goal)?;
                map.serialize_entry("activation", activation)?;
            }
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for GoalToolValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
        struct Repr {
            goal: Option<GoalValue>,
            #[serde(default)]
            activation: Option<GoalActivation>,
        }

        let repr = Repr::deserialize(deserializer)?;
        match (repr.goal, repr.activation) {
            (None, None) => Ok(Self::NoGoal),
            (Some(goal), Some(activation)) => Ok(Self::Current { goal, activation }),
            _ => Err(dsh_prelude::serde::de::Error::custom(
                "goal tool value must contain either null goal or goal plus activation",
            )),
        }
    }
}

/// Creation request forwarded to the goal domain after tool validation.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateGoalRequest {
    pub objective: String,
    pub max_goal_rounds: Option<f64>,
}

/// Edit request forwarded to the goal domain after empty-filler removal.
#[derive(Debug, Clone, PartialEq)]
pub struct EditGoalRequest {
    pub objective: Option<String>,
    pub max_goal_rounds: Option<f64>,
}

/// One immutable session event relevant to authority projection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionEvent {
    pub seq: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub data: Value,
}

impl SessionEvent {
    pub fn new(seq: u64, event_type: impl Into<String>, data: Value) -> Self {
        Self {
            seq,
            event_type: event_type.into(),
            data,
        }
    }
}

/// Live agent status vocabulary used by the authority check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum AgentStatus {
    Idle,
    Running,
}

/// Coarse durable session origin. Only `subagent` removes direct-human authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SessionOrigin {
    Subagent,
}

/// Narrow exact agent handle required by goal-tool execution authority.
///
/// `instance_id` distinguishes two agent objects over the same session, matching
/// TypeScript object identity. `events` is the immutable session snapshot read at
/// execution time by the integration adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentHandle {
    pub id: String,
    pub instance_id: String,
    pub status: AgentStatus,
    pub session_origin: Option<SessionOrigin>,
    pub events: Arc<Vec<SessionEvent>>,
}

impl AgentHandle {
    pub fn new(
        id: impl Into<String>,
        instance_id: impl Into<String>,
        status: AgentStatus,
        session_origin: Option<SessionOrigin>,
        events: Vec<SessionEvent>,
    ) -> Self {
        Self {
            id: id.into(),
            instance_id: instance_id.into(),
            status,
            session_origin,
            events: Arc::new(events),
        }
    }

    pub fn is_subagent(&self) -> bool {
        self.session_origin == Some(SessionOrigin::Subagent)
    }
}

/// Authenticated execution snapshot used by authority checks.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalToolExecution {
    pub agent: AgentHandle,
    pub events: Vec<SessionEvent>,
    pub open_turn_start_seq: u64,
}

/// Hard authority granted to one state-changing call.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum GoalToolAuthority {
    DirectHuman,
    GoalRound { goal: GoalView },
}

/// Text content block, the only block produced by this package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "kebab-case")]
pub enum ContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
}

/// Extensible message-source representation preserving producer-owned fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MessageSource {
    pub kind: String,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl MessageSource {
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            fields: Map::new(),
        }
    }

    pub fn with_field(mut self, key: impl Into<String>, value: Value) -> Self {
        self.fields.insert(key.into(), value);
        self
    }
}

/// User-role message passed to `ToolRunContext.deferContext`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct UserMessage {
    pub id: String,
    pub role: String,
    pub content: Vec<ContentBlock>,
    pub source: MessageSource,
}

/// Create an identified immutable user message equivalent to `createUserMessage`.
pub fn create_user_message(content: Vec<ContentBlock>, source: MessageSource) -> UserMessage {
    UserMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".into(),
        content,
        source,
    }
}

/// Bound one notice summary to the shared 120 UTF-16-code-unit budget.
///
/// Rust strings cannot contain the lone surrogate JavaScript can produce when a
/// slice splits a surrogate pair; this implementation chooses the nearest valid
/// scalar boundary while preserving the budget and ellipsis exactly for valid text.
pub fn bound_context_summary(summary: &str) -> String {
    const LIMIT_UNITS: usize = 120;
    if summary.encode_utf16().count() <= LIMIT_UNITS {
        return summary.to_owned();
    }
    let mut units = 0usize;
    let mut end = 0usize;
    for (index, ch) in summary.char_indices() {
        let width = ch.len_utf16();
        if units + width >= LIMIT_UNITS {
            break;
        }
        units += width;
        end = index + ch.len_utf8();
    }
    format!("{}…", &summary[..end])
}

/// Tool execution metadata visible to this package, plus its deferred contexts.
#[derive(Debug, Default)]
pub struct ToolRunContext {
    pub agent: Option<AgentHandle>,
    deferred_contexts: Vec<UserMessage>,
}

impl ToolRunContext {
    pub fn new(agent: Option<AgentHandle>) -> Self {
        Self {
            agent,
            deferred_contexts: Vec::new(),
        }
    }

    /// Attach context exactly as `ToolRunContext.deferContext()` does.
    pub fn defer_context(&mut self, context: UserMessage) {
        self.deferred_contexts.push(context);
    }

    pub fn take_deferred_contexts(&mut self) -> Vec<UserMessage> {
        std::mem::take(&mut self.deferred_contexts)
    }
}

/// Narrow agent-registry authority seam consumed by the goal tools.
pub trait GoalAgentAuthority: Send + Sync {
    /// Whether this handle is the exact live registered agent object.
    fn is_live_agent(&self, agent: &AgentHandle) -> bool;

    /// Whether this handle is the current driver initiator.
    fn is_current_initiator(&self, agent: &AgentHandle) -> bool;

    /// Sequence number of the current open turn-start event, if a turn is open.
    fn open_turn_start_seq(&self, agent: &AgentHandle) -> Option<u64>;
}

/// Narrow goal-domain seam consumed by the goal tools.
pub trait GoalDomain: Send + Sync {
    fn get_goal(&self, agent: &AgentHandle) -> Result<Option<GoalView>, HarnessError>;
    fn create_goal(
        &self,
        agent: &AgentHandle,
        request: CreateGoalRequest,
    ) -> Result<GoalView, HarnessError>;
    fn edit_goal(
        &self,
        agent: &AgentHandle,
        reference: &GoalRef,
        request: EditGoalRequest,
    ) -> Result<GoalView, HarnessError>;
    fn pause_goal(
        &self,
        agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError>;
    fn resume_goal(
        &self,
        agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError>;
    fn complete_goal(
        &self,
        agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError>;
    fn block_goal(
        &self,
        agent: &AgentHandle,
        reference: &GoalRef,
        reason: GoalBlockReason,
    ) -> Result<GoalView, HarnessError>;
}

/// Composite host seam required by the tool implementation.
pub trait GoalToolHost: GoalAgentAuthority + GoalDomain {}

impl<T> GoalToolHost for T where T: GoalAgentAuthority + GoalDomain {}

/// Generic pending-call presentation shared by the goal tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GenericCallView {
    pub card: String,
    pub title: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
}

/// Model-facing static declaration of one goal tool.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub output_schema: Value,
    pub execution_mode: String,
}

/// Successful execution value plus its Native rendering and deferred contexts.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalToolSuccess {
    pub value: GoalToolValue,
    pub content: Vec<ContentBlock>,
    pub additional_contexts: Vec<UserMessage>,
}
