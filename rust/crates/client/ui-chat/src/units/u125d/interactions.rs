//! Event projections for interactive approval, question, and plan surfaces.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u116c::framework::SessionEventLike;

/// Interactive surface kind projected by Chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InteractionKind {
    Approval,
    Question,
    PlanReview,
}

/// One interaction-relevant tool invocation projection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionProjection {
    pub kind: InteractionKind,
    pub call_id: String,
    pub seq: u64,
    pub time: u64,
    pub name: String,
    /// Arguments as a JSON object. Question and plan cards narrow this payload
    /// in their owning feature crates; retaining it here keeps replay lossless.
    pub arguments: Value,
    /// First question/header text when one is present.
    pub title: Option<String>,
    /// Plan markdown or question detail when one is present.
    pub detail: Option<String>,
}

fn object_arguments(data: &Value) -> Option<Value> {
    if let Some(raw) = data.get("arguments").and_then(Value::as_str) {
        return serde_json::from_str(raw).ok();
    }
    data.get("arguments").cloned().filter(Value::is_object)
}

fn call_identity(data: &Value) -> Option<String> {
    data.get("callId")
        .or_else(|| data.get("subCallId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn question_title(arguments: &Value) -> Option<String> {
    if let Some(question) = arguments.get("question").and_then(Value::as_str) {
        return Some(question.to_owned());
    }
    arguments
        .get("questions")
        .and_then(Value::as_array)?
        .first()?
        .get("question")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn question_detail(arguments: &Value) -> Option<String> {
    if let Some(detail) = arguments.get("detail").and_then(Value::as_str) {
        return Some(detail.to_owned());
    }
    arguments
        .get("questions")
        .and_then(Value::as_array)?
        .first()?
        .get("detail")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn plan_title(markdown: &str) -> Option<String> {
    let text = markdown.trim().strip_prefix('#')?;
    if !text.starts_with(char::is_whitespace) {
        return None;
    }
    let title = text.trim_start().split(['\r', '\n']).next()?.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

/// Project one durable event when it carries an interactive tool invocation.
/// Both direct Tool calls and PTC subcalls share the same shape; unrelated and
/// malformed merge-extensible events replay as `None` rather than failing the log.
pub fn interaction_projection(event: &SessionEventLike) -> Option<InteractionProjection> {
    if !matches!(
        event.event_type.as_str(),
        "tool/call" | "tool/ptc-dispatch-start" | "tool/ptc-dispatch"
    ) {
        return None;
    }
    let data = &event.data;
    let name = data.get("name")?.as_str()?.to_owned();
    let call_id = call_identity(data)?;
    let arguments = object_arguments(data).unwrap_or(Value::Null);
    let (kind, title, detail) = match name.as_str() {
        "ask_user_question" | "request_user_input" => (
            InteractionKind::Question,
            question_title(&arguments),
            question_detail(&arguments),
        ),
        "exit_plan_mode" => {
            let markdown = arguments.get("plan").and_then(Value::as_str)?;
            let title = plan_title(markdown)?;
            (
                InteractionKind::PlanReview,
                Some(title),
                Some(markdown.to_owned()),
            )
        }
        _ => return None,
    };
    Some(InteractionProjection {
        kind,
        call_id,
        seq: event.seq,
        time: event.time,
        name,
        arguments,
        title,
        detail,
    })
}

/// Project an approval waterfall request into the same render identity space.
/// Approval itself is transport-scoped rather than durable Session data, so its
/// caller supplies the current client sequence/time coordinates.
pub fn approval_interaction_projection(
    seq: u64,
    time: u64,
    call_id: Option<String>,
    tool_name: impl Into<String>,
    reason: Option<String>,
) -> InteractionProjection {
    let tool_name = tool_name.into();
    InteractionProjection {
        kind: InteractionKind::Approval,
        call_id: call_id.unwrap_or_default(),
        seq,
        time,
        arguments: serde_json::json!({ "toolName": tool_name }),
        title: reason,
        detail: None,
        name: tool_name,
    }
}

/// Settlement state common to approval, question, and plan-review cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InteractionSettlement {
    Pending,
    Answered,
    Delegated,
    Aborted,
    Cancelled,
}

impl InteractionSettlement {
    pub fn answerable(self) -> bool {
        self == Self::Pending
    }
}

/// One-shot card settlement guard. Feature crates own their transport-specific
/// result channels; this guard centralizes the user-visible single-settlement rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InteractionSettlementGuard {
    key: String,
    state: InteractionSettlement,
}

impl InteractionSettlementGuard {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            state: InteractionSettlement::Pending,
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn state(&self) -> InteractionSettlement {
        self.state
    }

    pub fn answerable(&self) -> bool {
        self.state.answerable()
    }

    pub fn settle(&mut self, state: InteractionSettlement) -> Result<(), String> {
        if state == InteractionSettlement::Pending {
            return Err("pending is not a settlement".into());
        }
        if self.state != InteractionSettlement::Pending {
            return Err(format!(
                "pending interaction {} is already settled",
                self.key
            ));
        }
        self.state = state;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn question_and_plan_calls_project_lossless_interaction_data() {
        let question = SessionEventLike::new(
            "tool/call",
            4,
            10,
            json!({"callId":"q1","name":"ask_user_question","arguments":"{\"questions\":[{\"question\":\"Choose\",\"detail\":\"d\"}]}"}),
        );
        let projected = interaction_projection(&question).unwrap();
        assert_eq!(projected.kind, InteractionKind::Question);
        assert_eq!(projected.title.as_deref(), Some("Choose"));
        assert_eq!(projected.detail.as_deref(), Some("d"));

        let plan = SessionEventLike::new(
            "tool/ptc-dispatch",
            5,
            11,
            json!({"subCallId":"p1","name":"exit_plan_mode","arguments":{"plan":"# Ship it\n\nbody"}}),
        );
        let projected = interaction_projection(&plan).unwrap();
        assert_eq!(projected.kind, InteractionKind::PlanReview);
        assert_eq!(projected.title.as_deref(), Some("Ship it"));
        assert_eq!(projected.detail.as_deref(), Some("# Ship it\n\nbody"));
    }

    #[test]
    fn settlement_is_one_shot() {
        let mut guard = InteractionSettlementGuard::new("approval:1");
        assert!(guard.answerable());
        guard.settle(InteractionSettlement::Answered).unwrap();
        assert!(!guard.answerable());
        assert!(guard.settle(InteractionSettlement::Delegated).is_err());
    }
}
