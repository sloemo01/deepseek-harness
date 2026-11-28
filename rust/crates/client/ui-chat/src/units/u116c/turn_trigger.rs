//! Presentation of durable non-human messages claimed to begin a Turn.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u115a::model::ContextMessageNode;

/// Existing primitive glyph selected for a Turn trigger's source family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnTriggerIcon {
    Agent,
    Continue,
    Github,
    Goal,
    Job,
    Plugin,
    Request,
    Schedule,
    Subagent,
    Team,
    Webhook,
}

/// Localized title key, source-family icon, and compact continuation marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnTriggerDetails {
    pub title: &'static str,
    pub icon: TurnTriggerIcon,
    pub compact: bool,
}

fn field<'a>(source: &'a Value, key: &str) -> &'a str {
    source.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Missing or malformed historical reasons stay generic; unfamiliar reasons
/// never imply success.
fn subagent_title(reason: Option<&Value>) -> &'static str {
    let Some(reason) = reason
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty())
    else {
        return "message.trigger.subagent";
    };
    match reason {
        "completed" => "message.trigger.subagent.completed",
        "aborted" => "message.trigger.subagent.aborted",
        "error" => "message.trigger.subagent.error",
        "max-tokens" => "message.trigger.subagent.maxTokens",
        "refusal" => "message.trigger.subagent.refusal",
        // Backends may extend the recorded reason vocabulary.
        _ => "message.trigger.subagent.unknown",
    }
}

/// Describe a waking message using its recorded source.
pub fn turn_trigger_details(node: &ContextMessageNode) -> TurnTriggerDetails {
    let source = if node.source.is_object() {
        &node.source
    } else {
        &Value::Null
    };
    let kind = field(source, "kind");
    let mut title = "message.trigger.request";
    let mut icon = TurnTriggerIcon::Request;
    match kind {
        "retry" => {
            if node.content.is_empty() {
                return TurnTriggerDetails {
                    title: "message.continuation.requested",
                    icon: TurnTriggerIcon::Continue,
                    compact: true,
                };
            }
        }
        "goal" => {
            title = "message.trigger.goal";
            icon = TurnTriggerIcon::Goal;
        }
        "agent-message" => {
            title = "message.trigger.agent";
            icon = TurnTriggerIcon::Agent;
        }
        "team-message" => {
            title = "message.trigger.team";
            icon = TurnTriggerIcon::Team;
        }
        "subagent-settled" => {
            title = subagent_title(source.get("stopReason"));
            icon = TurnTriggerIcon::Subagent;
        }
        "webhook" => {
            let github = field(source, "provider") == "github";
            title = if github {
                "message.trigger.github"
            } else {
                "message.trigger.webhook"
            };
            icon = if github {
                TurnTriggerIcon::Github
            } else {
                TurnTriggerIcon::Webhook
            };
        }
        "schedule" => {
            title = "message.trigger.schedule";
            icon = TurnTriggerIcon::Schedule;
        }
        "tool-jobs" => {
            title = "message.trigger.job";
            icon = TurnTriggerIcon::Job;
        }
        "cordis-host-runner" => {
            title = "message.trigger.plugin";
            icon = TurnTriggerIcon::Plugin;
        }
        // Custom sources remain visible without attributing unrecorded identity or success.
        _ => {}
    }
    TurnTriggerDetails {
        title,
        icon,
        compact: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::ContextProducerView;
    use serde_json::json;

    fn node(source: Value, content_len: usize) -> ContextMessageNode {
        ContextMessageNode {
            seq: 1,
            time: 1,
            content: (0..content_len)
                .map(|_| crate::units::u115a::model::ContentBlock::text("x"))
                .collect(),
            source,
            producer: ContextProducerView {
                role: "agent".into(),
                producer: "test".into(),
            },
            form: None,
        }
    }

    #[test]
    fn retry_continue_is_compact() {
        let details = turn_trigger_details(&node(json!({"kind":"retry"}), 0));
        assert_eq!(details.title, "message.continuation.requested");
        assert_eq!(details.icon, TurnTriggerIcon::Continue);
        assert!(details.compact);
    }

    #[test]
    fn webhook_uses_github_family_only_for_github_provider() {
        let github = turn_trigger_details(&node(json!({"kind":"webhook","provider":"github"}), 1));
        assert_eq!(github.icon, TurnTriggerIcon::Github);
        let generic = turn_trigger_details(&node(json!({"kind":"webhook","provider":"x"}), 1));
        assert_eq!(generic.icon, TurnTriggerIcon::Webhook);
    }
}
