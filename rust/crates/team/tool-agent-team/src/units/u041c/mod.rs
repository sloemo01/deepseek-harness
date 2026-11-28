//! Conditionally available task-board tools and guidance for Agent Teams.
//!
//! Rust port of `packages/team/tool-agent-team/src/index.ts`. Registers
//! `team_task_create`, `team_task_list`, `team_task_get`, and
//! `team_task_update` plus the `team:policy` prompt section, each selected by
//! the caller's root Session mode. Board reads are concurrency-safe; writes
//! append to the Team Lead journal through the domain service.
//!
//! Cross-lane facades: [`TeamBoard`] narrows `dsh-agent-team`'s service;
//! [`TeamNameResolver`] narrows the subagent registry; the integration layer
//! adapts both onto the tool registry.

use dsh_prelude::{async_trait, serde_json, serde_json::json};

/// Cordis plugin name.
pub const NAME: &str = "tool-agent-team";

/// Configuration keys removed when Team reused subagent creation and
/// messaging; their presence fails at load.
pub const REMOVED_CONFIG_KEYS: [&str; 3] = ["interrupt", "freshProvider", "forkProvider"];

/// Model-facing collaboration guidance shared by Lead and teammates.
pub const TEAM_POLICY: &str = "Agent Teams is available in this session.\n\nThe Team Lead and all teammates share the same working directory and filesystem. Edits are immediately visible to every member. Split write work into disjoint scopes, record expected write scopes on shared tasks, and use task dependencies when work must be ordered. Write-scope overlap is advisory, not a lock.\n\nUse the names returned by subagent, subagent_fork, or list_agents as owner when assigning or filtering shared tasks. The root can reassign tasks to itself or any continuable descendant; other agents claim ready tasks themselves. Shared-task workflow is list, get, claim with the current revision, perform the work, then complete. Task readiness never starts an owner. The root agent must wait for required teammates before giving the final answer.\n\nTask changes do not end wait_agent calls, add inbox messages, or start idle agents. Use send_message when another agent needs to act on a task.";

/// Validate the empty plugin configuration; removed keys fail loudly.
pub fn validate_config(config: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    for key in REMOVED_CONFIG_KEYS {
        if config.contains_key(key) {
            return Err(format!(
                "tool-agent-team: {key} is no longer supported; create teammates with a subagent tool"
            ));
        }
    }
    Ok(())
}

/// One task as the model sees it: the owner's Session id is replaced by its
/// agent name.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamToolTaskView {
    pub id: String,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub blocked_by: Vec<String>,
    pub write_scopes: Vec<String>,
    pub ready: bool,
    pub write_scope_warnings: Vec<String>,
}

/// Domain task view mirrored from `dsh-agent-team`.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamDomainTaskView {
    pub id: String,
    pub revision: u64,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub owner_id: Option<String>,
    pub owner_name: Option<String>,
    pub blocked_by: Vec<String>,
    pub write_scopes: Vec<String>,
    pub ready: bool,
    pub write_scope_warnings: Vec<String>,
}

/// Replace the owner's Session id with its agent name for the model.
pub fn with_owner_name(task: &TeamDomainTaskView) -> TeamToolTaskView {
    TeamToolTaskView {
        id: task.id.clone(),
        revision: task.revision,
        subject: task.subject.clone(),
        description: task.description.clone(),
        status: task.status.clone(),
        owner: task
            .owner_id
            .as_ref()
            .map(|id| task.owner_name.clone().unwrap_or_else(|| id.clone())),
        blocked_by: task.blocked_by.clone(),
        write_scopes: task.write_scopes.clone(),
        ready: task.ready,
        write_scope_warnings: task.write_scope_warnings.clone(),
    }
}

/// Task creation input forwarded to the domain service.
#[derive(Debug, Clone, Default)]
pub struct TeamTaskCreateInput {
    pub subject: String,
    pub description: String,
    pub blocked_by: Option<Vec<String>>,
    pub write_scopes: Option<Vec<String>>,
}

/// Compare-and-set update input forwarded to the domain service.
#[derive(Debug, Clone, Default)]
pub struct TeamTaskUpdateInput {
    pub task_id: String,
    pub expected_revision: u64,
    pub action: String,
    pub subject: Option<String>,
    pub description: Option<String>,
    pub blocked_by: Option<Vec<String>>,
    pub write_scopes: Option<Vec<String>>,
    /// Resolved owner Session id; `None` keeps current ownership semantics
    /// per action.
    pub owner: Option<String>,
}

/// Narrow Team domain facade.
#[async_trait]
pub trait TeamBoard: Send + Sync {
    async fn create_task(&self, input: TeamTaskCreateInput) -> Result<TeamDomainTaskView, String>;
    fn list_tasks(&self) -> Vec<TeamDomainTaskView>;
    fn get_task(&self, task_id: &str) -> Result<TeamDomainTaskView, String>;
    async fn update_task(&self, input: TeamTaskUpdateInput) -> Result<TeamDomainTaskView, String>;
    /// Whether the caller's root Session composes the Team board.
    fn is_enabled(&self) -> bool;
}

/// Narrow subagent-name resolution facade.
#[async_trait]
pub trait TeamNameResolver: Send + Sync {
    async fn resolve_name(&self, name: &str) -> Result<String, String>;
}

/// Tool-argument validation failure.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{0}")]
pub struct TeamToolArgsError(pub String);

/// Validate the `team_task_list` paging arguments.
pub fn validate_page(
    cursor: &serde_json::Value,
    limit: &serde_json::Value,
) -> Result<(u64, u64), TeamToolArgsError> {
    let cursor = match cursor {
        serde_json::Value::Null => 0,
        value => value.as_u64().ok_or_else(|| {
            TeamToolArgsError("cursor must be a non-negative safe integer".to_string())
        })?,
    };
    let limit = match limit {
        serde_json::Value::Null => 50,
        value => {
            let limit = value.as_u64().ok_or_else(|| {
                TeamToolArgsError("limit must be an integer from 1 through 100".to_string())
            })?;
            if !(1..=100).contains(&limit) {
                return Err(TeamToolArgsError(
                    "limit must be an integer from 1 through 100".to_string(),
                ));
            }
            limit
        }
    };
    Ok((cursor, limit))
}

/// `team_task_list` arguments after validation.
#[derive(Debug, Clone, Default)]
pub struct TeamTaskListArgs {
    pub status: Option<String>,
    pub owner: Option<String>,
    pub unowned: Option<bool>,
    pub ready: Option<bool>,
    pub cursor: u64,
    pub limit: u64,
}

/// Filter shared tasks exactly as the tool does, then return the requested
/// page plus the next cursor when one exists.
pub async fn execute_team_task_list(
    board: &dyn TeamBoard,
    resolver: &dyn TeamNameResolver,
    args: &TeamTaskListArgs,
) -> Result<serde_json::Value, String> {
    if args.owner.is_some() && args.unowned.is_some() {
        return Err(
            TeamToolArgsError("owner and unowned filters cannot be combined".to_string())
                .to_string(),
        );
    }
    let owner = match &args.owner {
        None => None,
        Some(name) => Some(resolver.resolve_name(name).await?),
    };
    let all = board.list_tasks();
    let filtered: Vec<&TeamDomainTaskView> = all
        .iter()
        .filter(|task| {
            (args.status.is_none() || args.status.as_deref() == Some(&task.status))
                && (owner.is_none() || task.owner_id.as_deref() == owner.as_deref())
                && (args.unowned.is_none()
                    || task.owner_id.is_none() == args.unowned.unwrap_or(false))
                && (args.ready.is_none() || args.ready == Some(task.ready))
        })
        .collect();
    let start = args.cursor as usize;
    let end = (start + args.limit as usize).min(filtered.len());
    let page: Vec<TeamToolTaskView> = filtered
        .iter()
        .skip(start)
        .take(args.limit as usize)
        .map(|task| with_owner_name(task))
        .collect();
    let mut value = json!({ "tasks": page });
    if end < filtered.len() {
        value["nextCursor"] = json!(end as u64);
    }
    Ok(value)
}

/// Compact model-facing JSON render shared by every Team output.
pub fn render_json(value: &serde_json::Value) -> String {
    serde_json::to_string(value).expect("serialization is total")
}

/// The `team:policy` prompt-section declaration, selected per caller.
pub fn team_policy_section_text(enabled: bool) -> &'static str {
    if enabled { TEAM_POLICY } else { "" }
}

/// Exact JSON schemas of the four tools, mirrored from the TypeScript
/// declaration for integration-layer registration.
pub fn team_task_view_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": { "type": "string", "required": true },
            "revision": { "type": "integer", "required": true },
            "subject": { "type": "string", "required": true },
            "description": { "type": "string", "required": true },
            "status": { "type": "string", "required": true, "enum": ["pending", "in_progress", "completed", "deleted"] },
            "owner": { "type": "string" },
            "blockedBy": { "type": "array", "required": true, "items": { "type": "string" } },
            "writeScopes": { "type": "array", "required": true, "items": { "type": "string" } },
            "ready": { "type": "boolean", "required": true },
            "writeScopeWarnings": { "type": "array", "required": true, "items": { "type": "string" } }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_config_keys_fail() {
        let mut config = serde_json::Map::new();
        assert!(validate_config(&config).is_ok());
        config.insert("interrupt".to_string(), json!(true));
        assert!(
            validate_config(&config)
                .expect_err("must fail")
                .contains("interrupt")
        );
    }

    #[test]
    fn page_validation_bounds() {
        assert_eq!(
            validate_page(&json!(null), &json!(null)).expect("ok"),
            (0, 50)
        );
        assert!(validate_page(&json!(-1), &json!(null)).is_err());
        assert!(validate_page(&json!(0), &json!(0)).is_err());
        assert!(validate_page(&json!(0), &json!(101)).is_err());
        assert_eq!(validate_page(&json!(2), &json!(25)).expect("ok"), (2, 25));
    }

    #[test]
    fn owner_name_replaces_id() {
        let task = TeamDomainTaskView {
            id: "task-1".to_string(),
            revision: 1,
            subject: "s".to_string(),
            description: "d".to_string(),
            status: "pending".to_string(),
            owner_id: Some("session-9".to_string()),
            owner_name: Some("teammate".to_string()),
            blocked_by: vec![],
            write_scopes: vec![],
            ready: true,
            write_scope_warnings: vec![],
        };
        let named = with_owner_name(&task);
        assert_eq!(named.owner.as_deref(), Some("teammate"));
        let unowned = TeamDomainTaskView {
            owner_id: None,
            owner_name: None,
            ..task
        };
        assert!(with_owner_name(&unowned).owner.is_none());
    }
}
