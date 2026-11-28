//! Rust port of `packages/experimental/tool-worktree` (unit `u068c`).
//!
//! Model tools for entering a Git worktree — created when no worktree has the
//! requested name — and for returning to the source checkout, through the
//! shared runtime. The worktree runtime and tool registry are cross-lane;
//! this crate implements the complete tool contracts (exact model-visible
//! text, schemas, routing logic) behind narrow facades.

use dsh_prelude::serde_json::{self, Value, json};

/// Exact model-visible description of `enter_worktree`.
pub const ENTER_WORKTREE_DESCRIPTION: &str = "Change this session's working directory to a Git worktree of the checkout it is in. An existing worktree named name is entered as it is. Otherwise a new branch and worktree are created from a local commit, branch, or tag, and uncommitted files stay in the source checkout. exit_worktree returns to the source checkout.";

/// Exact model-visible description of `exit_worktree`.
pub const EXIT_WORKTREE_DESCRIPTION: &str = "Change this session's working directory from the worktree it is in back to the checkout it entered that worktree from, and report the worktree left. The worktree and its branch remain.";

/// Description of the `name` parameter of `enter_worktree`.
pub const ENTER_NAME_DESCRIPTION: &str = "Worktree to enter, also the branch name and checkout directory of a new one: a few lowercase words joined by hyphens that describe the task, such as fix-login-retry. Omit to create a worktree with a generated name.";

/// Description of the `from` parameter of `enter_worktree`.
pub const ENTER_FROM_DESCRIPTION: &str = "Local commit, branch, or tag a new worktree starts from. Defaults to HEAD; no fetch is performed. Fails when the worktree already exists.";

/// Result fields of the worktree a Session entered; a created one adds
/// `baseCommit`, and `branch` is absent on a detached HEAD.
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
/// its entry.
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

/// One worktree report as the runtime produces it.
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

impl WorktreeReport {
    /// Project into the tool-result JSON shape.
    pub fn to_json(&self, created: bool) -> Value {
        let mut out = json!({
            "path": self.path,
            "repositoryRoot": self.repository_root,
        });
        if let Some(branch) = &self.branch {
            out["branch"] = json!(branch);
        }
        if let Some(base_commit) = &self.base_commit {
            out["baseCommit"] = json!(base_commit);
        }
        if created {
            out["created"] = json!(true);
        } else {
            out["created"] = json!(false);
        }
        out
    }
}

/// Errors the runtime reports; routing depends on the `WORKTREE_NOT_FOUND`
/// code exactly as the TypeScript execute does.
#[derive(Debug)]
pub struct WorktreeRuntimeError {
    /// Stable machine-routable code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
}

/// Narrow facade of the worktree runtime service (`ctx.worktrees`).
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

/// Error thrown when the tool runs without a calling agent.
pub const TOOL_CONTEXT_UNAVAILABLE: &str = "enter_worktree requires a calling agent";

/// The routing decision of the `enter_worktree` execute implementation:
/// a named call without `from` tries entering first and falls back to
/// creation only on `WORKTREE_NOT_FOUND`; a start revision or a nameless call
/// always creates. Returns the result JSON including the `created` flag.
pub async fn execute_enter_worktree(
    runtime: &dyn WorktreeRuntime,
    name: Option<&str>,
    from: Option<&str>,
) -> Result<Value, WorktreeRuntimeError> {
    if name.is_some() && from.is_none() {
        match runtime.enter(name.expect("checked")).await {
            Ok(report) => return Ok(report.to_json(false)),
            Err(error) => {
                if error.code != "WORKTREE_NOT_FOUND" {
                    return Err(error);
                }
            }
        }
    }
    let report = runtime.create(name, from).await?;
    Ok(report.to_json(true))
}

/// Render a tool result value as the model-visible text: verbatim JSON.
pub fn render_output(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// The generic card presentation of a call.
pub fn present_call(title: &str, args: &Value) -> Value {
    json!({ "card": "generic", "title": title, "rawInput": args })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRuntime {
        enter_result: Result<WorktreeReport, WorktreeRuntimeError>,
    }

    fn report() -> WorktreeReport {
        WorktreeReport {
            path: "/repo/wt".into(),
            branch: Some("fix-login-retry".into()),
            base_commit: Some("abc123".into()),
            repository_root: "/repo".into(),
        }
    }

    #[dsh_prelude::async_trait]
    impl WorktreeRuntime for FakeRuntime {
        async fn enter(&self, _name: &str) -> Result<WorktreeReport, WorktreeRuntimeError> {
            match &self.enter_result {
                Ok(report) => Ok(WorktreeReport {
                    path: report.path.clone(),
                    branch: report.branch.clone(),
                    base_commit: report.base_commit.clone(),
                    repository_root: report.repository_root.clone(),
                }),
                Err(error) => Err(WorktreeRuntimeError {
                    code: error.code.clone(),
                    message: error.message.clone(),
                }),
            }
        }
        async fn create(
            &self,
            _name: Option<&str>,
            _from: Option<&str>,
        ) -> Result<WorktreeReport, WorktreeRuntimeError> {
            Ok(report())
        }
        async fn exit(&self) -> Result<WorktreeReport, WorktreeRuntimeError> {
            Ok(report())
        }
    }

    #[dsh_prelude::tokio::test]
    async fn existing_worktree_is_entered_not_created() {
        let runtime = FakeRuntime {
            enter_result: Ok(report()),
        };
        let value = execute_enter_worktree(&runtime, Some("fix-login-retry"), None)
            .await
            .unwrap();
        assert_eq!(value["created"], false);
        assert_eq!(value["branch"], "fix-login-retry");
    }

    #[dsh_prelude::tokio::test]
    async fn not_found_falls_back_to_creation() {
        let runtime = FakeRuntime {
            enter_result: Err(WorktreeRuntimeError {
                code: "WORKTREE_NOT_FOUND".into(),
                message: "missing".into(),
            }),
        };
        let value = execute_enter_worktree(&runtime, Some("new-wt"), None)
            .await
            .unwrap();
        assert_eq!(value["created"], true);
        assert!(value.get("baseCommit").is_some());
    }

    #[dsh_prelude::tokio::test]
    async fn other_enter_errors_propagate() {
        let runtime = FakeRuntime {
            enter_result: Err(WorktreeRuntimeError {
                code: "DIRTY".into(),
                message: "x".into(),
            }),
        };
        let error = execute_enter_worktree(&runtime, Some("wt"), None)
            .await
            .expect_err("non-not-found errors propagate");
        assert_eq!(error.code, "DIRTY");
    }

    #[dsh_prelude::tokio::test]
    async fn from_revision_always_creates() {
        let runtime = FakeRuntime {
            enter_result: Ok(report()),
        };
        let value = execute_enter_worktree(&runtime, Some("wt"), Some("HEAD~1"))
            .await
            .unwrap();
        assert_eq!(value["created"], true);
    }

    #[test]
    fn schemas_match_the_wire_contract() {
        let entered = entered_schema();
        assert!(
            entered["properties"]["created"]["required"]
                .as_bool()
                .unwrap()
        );
        assert!(exited_schema()["properties"].get("created").is_none());
    }
}
