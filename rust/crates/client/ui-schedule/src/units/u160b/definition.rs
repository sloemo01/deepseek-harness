//! Stage one of the task tab type's registration, ported from `definition.ts`.

use serde_json::Value;

use crate::units::u160c::task_tab_target::{TaskTabTarget, task_target_from_params};

/// This implementation's identity in the tab system.
pub const SCHEDULE_TASK_ID: &str = "@deepseek-ai/dsh-client-ui-schedule/task";

/// The tab kind this package owns.
pub const SCHEDULE_TASK_KIND: &str = "scheduleTask";

/// Sidebar registry priority of a type shipped with the product.
pub const SCHEDULE_TASK_PRIORITY: &str = "builtin";

/// Static chip text captured at registration time; the title contribution
/// replaces it with the shown task's stored title.
pub const SCHEDULE_TASK_TITLE_KEY: &str = "detail.label";

/// Registry metadata of the task tab type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarRightTabDefinition {
    pub id: &'static str,
    pub kind: &'static str,
    pub priority: &'static str,
    pub title_key: &'static str,
}

/// The task type's registry definition.
pub fn schedule_task_definition() -> SidebarRightTabDefinition {
    SidebarRightTabDefinition {
        id: SCHEDULE_TASK_ID,
        kind: SCHEDULE_TASK_KIND,
        priority: SCHEDULE_TASK_PRIORITY,
        title_key: SCHEDULE_TASK_TITLE_KEY,
    }
}

/// Narrow one tab's navigation parameters to this type's task binding.
pub fn schedule_task_params(params: Option<&Value>) -> Option<TaskTabTarget> {
    task_target_from_params(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn definition_identity_is_stable() {
        let definition = schedule_task_definition();
        assert_eq!(definition.id, SCHEDULE_TASK_ID);
        assert_eq!(definition.kind, "scheduleTask");
        assert_eq!(definition.priority, "builtin");
    }

    #[test]
    fn params_require_session_and_task_identity() {
        assert_eq!(
            schedule_task_params(Some(&json!({"sessionId":"s","id":"t"}))),
            Some(TaskTabTarget {
                session_id: "s".into(),
                id: "t".into(),
            }),
        );
        assert_eq!(schedule_task_params(Some(&json!({"sessionId":"s"}))), None);
        assert_eq!(schedule_task_params(None), None);
    }
}
