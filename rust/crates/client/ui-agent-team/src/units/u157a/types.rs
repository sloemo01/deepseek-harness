//! Client-safe Agent Teams projection and command-record vocabulary.
//!
//! These shapes mirror `@deepseek-ai/dsh-agent-team/client` and the
//! `conversation.chat.commandview` command node. They are intentionally owned
//! locally until the Rust agent-team projection and conversation crates land;
//! integrators should replace the aliases with their branded cross-crate types
//! without changing field semantics.

/// Root or child Session identity (`SessionId` in TypeScript).
pub type SessionId = String;
/// Team-local durable task identity (`TeamTaskId` in TypeScript).
pub type TeamTaskId = String;

/// Durable task lifecycle (`TeamTaskStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TeamTaskStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
    Deleted,
}

impl TeamTaskStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Deleted => "deleted",
        }
    }
}

/// Runtime-enriched shared task wire view (`TeamTaskView`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamTaskView {
    pub id: TeamTaskId,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: TeamTaskStatus,
    pub blocked_by: Vec<TeamTaskId>,
    pub write_scopes: Vec<String>,
    pub owner_id: Option<SessionId>,
    pub owner_name: Option<String>,
    pub ready: bool,
    pub write_scope_warnings: Vec<String>,
}

/// Durable Team mode plus the non-deleted task board (`TeamProjection`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamProjection {
    pub enabled: bool,
    pub tasks: Vec<TeamTaskView>,
    pub failure: Option<String>,
}

/// Settlement payload of a recorded slash command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
    Success {
        text: Option<String>,
        source_event_seq: Option<u64>,
    },
    Error {
        text: Option<String>,
        source_event_seq: Option<u64>,
    },
}

impl CommandOutcome {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Success { text, .. } | Self::Error { text, .. } => text.as_deref(),
        }
    }

    pub const fn failed(&self) -> bool {
        matches!(self, Self::Error { .. })
    }
}

/// The command node fields this surface reads (`CommandNode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamCommandNode {
    pub seq: u64,
    pub time: u64,
    pub command_id: String,
    pub name: Option<String>,
    pub args: Option<String>,
    pub outcome: Option<CommandOutcome>,
}

/// Minimal `modelSelection` projection fact read by the mode pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelSelectionProjection {
    /// TypeScript uses `null` versus a model identity; the identity itself is irrelevant here.
    pub last_used: Option<String>,
}

/// Session/target visibility facts used by both model-menu components.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TeamSessionEligibility {
    /// `useSession(snapshot => snapshot.subagent !== null)`.
    pub addressed_child: bool,
    /// `useSessions(state => state.byId[sessionId]?.origin === 'subagent')`.
    pub listed_child: bool,
}

impl TeamSessionEligibility {
    pub const fn root(self) -> bool {
        !self.addressed_child && !self.listed_child
    }
}

/// Shell-open confirmation target (`TeamDisableRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamDisableRequest {
    pub session_id: SessionId,
}
