//! Durable non-human Turn-trigger attribution and compact continuation receipts.

use crate::units::u115a::format::format_message_clock;
use crate::units::u115a::locale::t;
use crate::units::u115a::model::{ContentBlock, ContextMessageNode};
use crate::units::u126a::commands::UiAction;
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use dsh_ui_prelude::serde_json::Value;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

impl TurnTriggerIcon {
    pub fn asset(self) -> &'static str {
        match self {
            Self::Agent => "paper-plane-outline",
            Self::Continue => "play-outline",
            Self::Github => "branch-outline",
            Self::Goal => "goal-outline",
            Self::Job => "queue-outline",
            Self::Plugin => "cordis-plugin-outline",
            Self::Request => "context-injection-outline",
            Self::Schedule => "clock-outline",
            Self::Subagent => "users-outline",
            Self::Team => "agent-preset-outline",
            Self::Webhook => "globe-outline",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnTriggerDetails {
    pub title_key: &'static str,
    pub icon: TurnTriggerIcon,
    pub compact: bool,
}

fn source_kind(source: &Value) -> &str {
    source.get("kind").and_then(Value::as_str).unwrap_or("")
}

fn subagent_title(reason: Option<&str>) -> &'static str {
    match reason {
        None | Some("") => "message.trigger.subagent",
        Some("completed") => "message.trigger.subagent.completed",
        Some("aborted") => "message.trigger.subagent.aborted",
        Some("error") => "message.trigger.subagent.error",
        Some("max-tokens") => "message.trigger.subagent.maxTokens",
        Some("refusal") => "message.trigger.subagent.refusal",
        Some(_) => "message.trigger.subagent.unknown",
    }
}

/// Missing or malformed historical sources stay generic; custom sources never
/// imply success or an unrecorded identity.
pub fn turn_trigger_details(node: &ContextMessageNode) -> TurnTriggerDetails {
    let source = &node.source;
    let kind = source_kind(source);
    let mut title = "message.trigger.request";
    let mut glyph = TurnTriggerIcon::Request;
    match kind {
        "retry" if node.content.is_empty() => {
            return TurnTriggerDetails {
                title_key: "message.continuation.requested",
                icon: TurnTriggerIcon::Continue,
                compact: true,
            };
        }
        "goal" => {
            title = "message.trigger.goal";
            glyph = TurnTriggerIcon::Goal;
        }
        "agent-message" => {
            title = "message.trigger.agent";
            glyph = TurnTriggerIcon::Agent;
        }
        "team-message" => {
            title = "message.trigger.team";
            glyph = TurnTriggerIcon::Team;
        }
        "subagent-settled" => {
            title = subagent_title(source.get("stopReason").and_then(Value::as_str));
            glyph = TurnTriggerIcon::Subagent;
        }
        "webhook" => {
            let github = source.get("provider").and_then(Value::as_str) == Some("github");
            title = if github {
                "message.trigger.github"
            } else {
                "message.trigger.webhook"
            };
            glyph = if github {
                TurnTriggerIcon::Github
            } else {
                TurnTriggerIcon::Webhook
            };
        }
        "schedule" => {
            title = "message.trigger.schedule";
            glyph = TurnTriggerIcon::Schedule;
        }
        "tool-jobs" => {
            title = "message.trigger.job";
            glyph = TurnTriggerIcon::Job;
        }
        "cordis-host-runner" => {
            title = "message.trigger.plugin";
            glyph = TurnTriggerIcon::Plugin;
        }
        _ => {}
    }
    TurnTriggerDetails {
        title_key: title,
        icon: glyph,
        compact: false,
    }
}

/// Raw notice body without Markdown or chat decorations. Content blocks are
/// concatenated in durable order, separated by newlines.
pub fn turn_trigger_notice_text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_turn_trigger_node_view(
    node: &ContextMessageNode,
    open: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let details = turn_trigger_details(node);
    let p = cx.theme().palette;
    let glyph = icon(details.icon.asset())
        .size(14.0)
        .color(p.alias_label_tertiary);
    if details.compact {
        return div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(24.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_tertiary)
            .child(glyph)
            .child(t(locale, details.title_key))
            .into_any_element();
    }
    let header_body = || {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .w_full()
            .rounded(px(6.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_secondary)
            .child(glyph)
            .child(t(locale, details.title_key))
            .child(div().flex_1())
            .child(format_message_clock(
                node.time as i64,
                node.time as i64,
                locale,
            ))
            .child(
                icon(if open {
                    "chevron-up-outline"
                } else {
                    "chevron-down-outline"
                })
                .size(12.0),
            )
    };
    let header: AnyElement = if let Some(action) = on_toggle {
        header_body()
            .id("turn-trigger-header")
            .cursor_pointer()
            .on_click(move |_, window, cx| action(window, cx))
            .into_any_element()
    } else {
        header_body().into_any_element()
    };
    let mut root = div().flex().flex_col().child(header);
    if open {
        root = root.child(
            div()
                .ml(px(22.0))
                .mb(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(p.alias_markdown_code_block)
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(t(locale, "message.trigger.explanation")),
                )
                .child(
                    div()
                        .mt(px(4.0))
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .child(turn_trigger_notice_text(&node.content)),
                ),
        );
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::ContextProducerView;
    use dsh_ui_prelude::serde_json::json;

    fn node(source: Value, content_len: usize) -> ContextMessageNode {
        ContextMessageNode {
            seq: 1,
            time: 0,
            content: vec![ContentBlock::text("x"); content_len],
            source,
            producer: ContextProducerView {
                role: "system".into(),
                producer: "system".into(),
            },
            form: None,
        }
    }

    #[test]
    fn retry_with_empty_content_is_compact_continuation() {
        let details = turn_trigger_details(&node(json!({"kind":"retry"}), 0));
        assert!(details.compact);
        assert_eq!(details.icon, TurnTriggerIcon::Continue);
    }

    #[test]
    fn unknown_subagent_reason_never_implies_success() {
        let details = turn_trigger_details(&node(
            json!({"kind":"subagent-settled","stopReason":"new"}),
            1,
        ));
        assert_eq!(details.title_key, "message.trigger.subagent.unknown");
    }
}
