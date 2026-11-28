//! Model-facing `schedule_create`, `schedule_list`, `schedule_view`, and `schedule_edit`
//! tools over the Host `ScheduleServiceFacade`, enforcing root-agent-only access
//! (`subagent_session` refusal when `delegation_depth > 0`) and declared error codes.
//!
//! Ported from `packages/schedule/tool-schedule/src/index.ts`.

use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

pub const TOOL_SCHEDULE_CREATE: &str = "schedule_create";
pub const TOOL_SCHEDULE_LIST: &str = "schedule_list";
pub const TOOL_SCHEDULE_VIEW: &str = "schedule_view";
pub const TOOL_SCHEDULE_EDIT: &str = "schedule_edit";

pub const MANAGEMENT_AUTHORIZATION_PROMPT: &str = "Only create or modify scheduled tasks at the user's explicit request; \
     prior explicit user authorization for the running scheduled task remains valid.";

/// Model-selectable delivery target choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum ModelScheduleTarget {
    ThisSession,
    NewOnce,
    New,
}

/// Resolved delivery target passed to the Host schedule service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "snake_case")]
pub enum ScheduleTargetRequest {
    Session {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    NewOnce {
        cwd: Option<String>,
        #[serde(rename = "agentPreset")]
        agent_preset: Option<String>,
    },
    New {
        cwd: Option<String>,
        #[serde(rename = "agentPreset")]
        agent_preset: Option<String>,
    },
}

/// Declared error payload returned to the model (`{ code, message }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ScheduleToolError {
    pub code: String,
    pub message: String,
}

impl ScheduleToolError {
    pub fn subagent_session() -> Self {
        Self {
            code: "subagent_session".into(),
            message: "A delegated subagent cannot use scheduled tasks.".into(),
        }
    }

    pub fn internal_error() -> Self {
        Self {
            code: "internal_error".into(),
            message: "The schedule operation failed.".into(),
        }
    }
}

/// Caller metadata required for schedule tool authorization and target resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleCallerContext {
    pub session_id: String,
    pub delegation_depth: u64,
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
}

/// Narrow cross-lane facade for the Host `ctx.schedule` service.
#[async_trait]
pub trait ScheduleServiceFacade: Send + Sync {
    fn new_session_interval_seconds(&self) -> u64;
    async fn create(
        &self,
        title: &str,
        prompt: &str,
        rrule: &str,
        target: ScheduleTargetRequest,
        caller_session_id: &str,
    ) -> Result<Value, ScheduleToolError>;
    async fn list(
        &self,
        active: Option<bool>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> Result<Value, ScheduleToolError>;
    async fn view(&self, id: &str) -> Result<Value, ScheduleToolError>;
    async fn edit(&self, id: &str, action: &str, patch: &Value)
    -> Result<Value, ScheduleToolError>;
}

/// Resolve a model target choice against the calling root agent's session metadata.
pub fn resolve_target(
    caller: &ScheduleCallerContext,
    target: ModelScheduleTarget,
) -> ScheduleTargetRequest {
    match target {
        ModelScheduleTarget::ThisSession => ScheduleTargetRequest::Session {
            session_id: caller.session_id.clone(),
        },
        ModelScheduleTarget::NewOnce => ScheduleTargetRequest::NewOnce {
            cwd: caller.cwd.clone(),
            agent_preset: caller.agent_preset.clone(),
        },
        ModelScheduleTarget::New => ScheduleTargetRequest::New {
            cwd: caller.cwd.clone(),
            agent_preset: caller.agent_preset.clone(),
        },
    }
}

/// Build the `target` parameter description incorporating `new_session_interval_seconds`.
pub fn format_target_help(new_session_interval_seconds: u64, min_every_seconds: u64) -> String {
    let spacing = if new_session_interval_seconds <= min_every_seconds {
        String::new()
    } else if new_session_interval_seconds % 60 == 0 {
        format!(
            ", at most once every {} minutes",
            new_session_interval_seconds / 60
        )
    } else {
        format!(", at most once every {new_session_interval_seconds} seconds")
    };
    format!(
        "this_session delivers to this session; new_once delivers to the same new session every time, \
         opened at the first delivery; new opens a different new session for every delivery{spacing}. \
         New sessions use this session's working directory and preset."
    )
}

/// Dispatcher enforcing root-agent-only access and declared error filtering.
#[derive(Clone)]
pub struct ScheduleToolDispatcher {
    service: Arc<dyn ScheduleServiceFacade>,
}

impl ScheduleToolDispatcher {
    pub fn new(service: Arc<dyn ScheduleServiceFacade>) -> Self {
        Self { service }
    }

    fn guard_caller(
        caller: Option<&ScheduleCallerContext>,
    ) -> Result<&ScheduleCallerContext, ScheduleToolError> {
        let Some(c) = caller else {
            return Err(ScheduleToolError::internal_error());
        };
        if c.delegation_depth > 0 {
            return Err(ScheduleToolError::subagent_session());
        }
        Ok(c)
    }

    pub async fn create(
        &self,
        caller: Option<&ScheduleCallerContext>,
        title: &str,
        prompt: &str,
        rrule: &str,
        target: ModelScheduleTarget,
    ) -> Result<Value, ScheduleToolError> {
        let c = Self::guard_caller(caller)?;
        let resolved = resolve_target(c, target);
        self.service
            .create(title, prompt, rrule, resolved, &c.session_id)
            .await
    }

    pub async fn list(
        &self,
        caller: Option<&ScheduleCallerContext>,
        active: Option<bool>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> Result<Value, ScheduleToolError> {
        let _c = Self::guard_caller(caller)?;
        self.service.list(active, limit, offset).await
    }

    pub async fn view(
        &self,
        caller: Option<&ScheduleCallerContext>,
        id: &str,
    ) -> Result<Value, ScheduleToolError> {
        let _c = Self::guard_caller(caller)?;
        self.service.view(id).await
    }

    pub async fn edit(
        &self,
        caller: Option<&ScheduleCallerContext>,
        id: &str,
        action: &str,
        patch: &Value,
    ) -> Result<Value, ScheduleToolError> {
        let _c = Self::guard_caller(caller)?;
        if action != "update" && action != "delete" {
            return Err(ScheduleToolError {
                code: "invalid_selector".into(),
                message: format!("unsupported schedule_edit action `{action}`"),
            });
        }
        self.service.edit(id, action, patch).await
    }

    pub fn render_value(value: &Value) -> String {
        serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct DummySchedule;
    #[async_trait]
    impl ScheduleServiceFacade for DummySchedule {
        fn new_session_interval_seconds(&self) -> u64 {
            300
        }
        async fn create(
            &self,
            title: &str,
            _prompt: &str,
            _rrule: &str,
            _target: ScheduleTargetRequest,
            _caller_session_id: &str,
        ) -> Result<Value, ScheduleToolError> {
            Ok(json!({ "id": "sch-1", "title": title }))
        }
        async fn list(
            &self,
            _active: Option<bool>,
            _limit: Option<usize>,
            _offset: Option<usize>,
        ) -> Result<Value, ScheduleToolError> {
            Ok(json!({ "items": [], "shown": 0, "total": 0, "limit": 20, "offset": 0 }))
        }
        async fn view(&self, id: &str) -> Result<Value, ScheduleToolError> {
            Ok(json!({ "id": id, "code": "schedule_not_found" }))
        }
        async fn edit(
            &self,
            id: &str,
            _action: &str,
            _patch: &Value,
        ) -> Result<Value, ScheduleToolError> {
            Ok(json!({ "id": id, "deleted": true }))
        }
    }

    #[test]
    fn refuses_delegated_subagent_and_resolves_root_target() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let disp = ScheduleToolDispatcher::new(Arc::new(DummySchedule));
            let sub = ScheduleCallerContext {
                session_id: "child".into(),
                delegation_depth: 1,
                cwd: Some("/repo".into()),
                agent_preset: None,
            };
            let err = disp.list(Some(&sub), None, None, None).await.unwrap_err();
            assert_eq!(err.code, "subagent_session");

            let root = ScheduleCallerContext {
                session_id: "root".into(),
                delegation_depth: 0,
                cwd: Some("/repo".into()),
                agent_preset: Some("default".into()),
            };
            let created = disp
                .create(
                    Some(&root),
                    "Daily",
                    "Check CI",
                    "DTSTART:...",
                    ModelScheduleTarget::New,
                )
                .await
                .unwrap();
            assert_eq!(created["id"], "sch-1");
            assert!(format_target_help(300, 60).contains("5 minutes"));
        });
    }
}
