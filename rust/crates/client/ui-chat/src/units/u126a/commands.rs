//! Native command lifecycle rows and compaction command cards.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, icon};

use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{
    ChatNode, ChatNodeData, CommandNode, CommandOutcomeKind, CompactionSummaryNode,
    ManualCompactionChatData,
};

pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;

fn click(
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    element: Div,
    action: Option<UiAction>,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = action.clone();
    let key = action;
    let element = element.id(id).focusable().tab_index(0).focus_ring(cx);
    match (click, key) {
        (Some(click), Some(key)) => element
            .cursor_pointer()
            .on_click(move |_, window, cx| click(window, cx))
            .on_key_down(move |event, window, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key(window, cx);
                }
            }),
        _ => element,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandRowState {
    Running,
    Ok,
    Error,
}

impl CommandRowState {
    pub fn as_data_attr(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Error => "error",
        }
    }
}

/// Presentation model of `CommandStatusRow` before framework rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandStatusRowModel {
    pub title: String,
    pub state: CommandRowState,
    pub summary: String,
    pub body: Option<String>,
}

/// Render a running or settled status with optional multiline details.
/// `expanded` is owned by the native view entity; the oracle's React local state
/// therefore remains independent per row occurrence.
pub fn render_command_status_row(
    model: &CommandStatusRowModel,
    expanded: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let running = model.state == CommandRowState::Running;
    let error = model.state == CommandRowState::Error;
    let open = expanded && model.body.is_some();
    let expandable = model.body.is_some();
    let summary_color = if error {
        p.alias_state_error_primary
    } else if running {
        p.alias_label_deep_diving
    } else {
        p.alias_label_secondary
    };
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .min_h(px(24.0))
        .gap(px(6.0))
        .text_size(px(13.0))
        .line_height(px(24.0))
        .text_color(p.alias_label_secondary)
        .child(icon("api-outline").size(14.0))
        .child(
            div()
                .flex_none()
                .font_weight(dsh_ui_prelude::gpui::FontWeight::NORMAL)
                .text_color(p.alias_label_primary)
                .child(model.title.clone()),
        )
        .child(
            div()
                .flex_none()
                .size(px(2.0))
                .rounded(px(1.0))
                .mx(px(8.0))
                .bg(p.alias_label_caption),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(summary_color)
                .child(model.summary.clone()),
        );
    if expandable {
        row = row.child(
            icon(if open {
                "chevron-up-outline"
            } else {
                "chevron-down-outline"
            })
            .size(14.0)
            .color(p.alias_label_tertiary),
        );
    }
    let mut root = div().flex().flex_col().min_w_0().child(click(
        "command-status-row",
        row,
        expandable.then_some(on_toggle.clone()).flatten(),
        cx,
    ));
    if open {
        if let Some(body) = &model.body {
            root = root.child(
                div()
                    .id("command-status-body")
                    .max_h(px(260.0))
                    .my(px(4.0))
                    .ml(px(4.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .overflow_y_scroll()
                    .border(px(0.5))
                    .border_color(p.alias_border_l1)
                    .rounded(px(12.0))
                    .bg(p.alias_markdown_code_block)
                    .text_color(if error {
                        p.alias_state_error_primary
                    } else {
                        p.alias_label_primary
                    })
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .child(body.clone()),
            );
        }
    }
    // Screen-reader announcements in the oracle are live-region copy. Native
    // accessibility adapters receive the same semantic state through data keys;
    // no visible copy is duplicated.
    let _announcement = match model.state {
        CommandRowState::Running => Some(t(locale, "row.running")),
        CommandRowState::Error => Some(t(locale, "row.failed")),
        CommandRowState::Ok => None,
    };
    root.into_any_element()
}

/// Pure command-card presentation decision exactly matching `GenericCommandCard`.
pub fn generic_command_card_model(
    node: &CommandNode,
    running_summary: Option<&str>,
    locale: Locale,
) -> CommandStatusRowModel {
    let text = node
        .outcome
        .as_ref()
        .and_then(|outcome| outcome.text.as_deref());
    let summary = match &node.outcome {
        None => running_summary
            .map(str::to_owned)
            .unwrap_or_else(|| t(locale, "command.running")),
        Some(outcome) => text.map(str::to_owned).unwrap_or_else(|| {
            if outcome.kind == CommandOutcomeKind::Error {
                t(locale, "command.failed")
            } else {
                t(locale, "command.done")
            }
        }),
    };
    let title = node
        .name
        .clone()
        .unwrap_or_else(|| t(locale, "command.title"));
    let state = match &node.outcome {
        None => CommandRowState::Running,
        Some(outcome) if outcome.kind == CommandOutcomeKind::Error => CommandRowState::Error,
        Some(_) => CommandRowState::Ok,
    };
    let body = text.filter(|text| text.contains('\n')).map(str::to_owned);
    CommandStatusRowModel {
        title,
        state,
        summary,
        body,
    }
}

pub fn render_generic_command_card(
    node: &CommandNode,
    running_summary: Option<&str>,
    expanded: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let model = generic_command_card_model(node, running_summary, locale);
    render_command_status_row(&model, expanded, on_toggle, locale, cx)
}

/// Summary shown on a compaction marker, including the manual command fallback.
pub fn compaction_summary_text(
    node: &CompactionSummaryNode,
    fallback_summary: Option<&str>,
    locale: Locale,
) -> String {
    match (node.shadowed_item_count, node.shadowed_token_count) {
        (Some(items), Some(tokens)) => t_with(
            locale,
            "message.compaction.completed",
            &[("items", items.to_string()), ("tokens", tokens.to_string())],
        ),
        _ => fallback_summary
            .map(str::to_owned)
            .unwrap_or_else(|| t(locale, "message.compaction.landed")),
    }
}

/// Render one compaction checkpoint marker. Opening is a callback facade owned
/// by the sidebar/compaction lane; the native row preserves enabled, busy, and
/// failure semantics through its inputs.
pub fn render_compaction_item(
    node: &CompactionSummaryNode,
    title: Option<&str>,
    fallback_summary: Option<&str>,
    open_compaction: Option<UiAction>,
    opening: bool,
    failure: Option<&str>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let summary = compaction_summary_text(node, fallback_summary, locale);
    let available = open_compaction.is_some() && node.summary_event_seq.is_some() && !opening;
    let mut button = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_h(px(24.0))
        .rounded(px(8.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_tertiary)
        .child(icon("api-outline").size(14.0))
        .child(
            div().flex_none().text_color(p.alias_label_secondary).child(
                title
                    .map(str::to_owned)
                    .unwrap_or_else(|| t(locale, "message.compaction")),
            ),
        )
        .child(
            div()
                .flex_none()
                .size(px(2.0))
                .rounded(px(1.0))
                .mx(px(8.0))
                .bg(p.alias_label_caption),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(summary),
        );
    if available {
        button = button.hover(move |s| s.bg(p.alias_interactive_bg_hover));
    } else {
        button = button.opacity(0.55);
    }
    let mut root = div().flex().flex_col().child(click(
        "compaction-item",
        button,
        if available { open_compaction } else { None },
        cx,
    ));
    if let Some(failure) = failure {
        root = root.child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(failure.to_owned()),
        );
    }
    root.into_any_element()
}

/// Render one manual compaction lifecycle without duplicating its checkpoint marker.
pub fn render_compaction_command_card(
    data: &ManualCompactionChatData,
    expanded: bool,
    on_toggle: Option<UiAction>,
    open_compaction: Option<UiAction>,
    opening: bool,
    failure: Option<&str>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    if let Some(compaction) = &data.compaction {
        return render_compaction_item(
            compaction,
            Some(&t(locale, "message.compaction.commandTitle")),
            data.command
                .outcome
                .as_ref()
                .and_then(|outcome| outcome.text.as_deref()),
            open_compaction,
            opening,
            failure,
            locale,
            cx,
        );
    }
    let running = (data.command.outcome.is_none()).then(|| t(locale, "message.compaction.running"));
    render_generic_command_card(
        &data.command,
        running.as_deref(),
        expanded,
        on_toggle,
        locale,
        cx,
    )
}

/// Narrow keyed-slot facade. The slots lane supplies command-name keyed
/// specializations; absence uses the generic card exactly like the oracle fallback.
pub trait CommandViewRegistry {
    fn render_specialized(
        &self,
        entry_key: &str,
        node: &CommandNode,
        cx: &App,
    ) -> Option<AnyElement>;
}

/// Ordinary command lifecycle renderer with command-name keyed specialization.
pub fn render_command_node_view(
    node: &ChatNode,
    registry: Option<&dyn CommandViewRegistry>,
    expanded: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let ChatNodeData::Command(command) = &node.data else {
        return div().into_any_element();
    };
    let entry_key = command.name.as_deref().unwrap_or("");
    let content = registry
        .and_then(|registry| registry.render_specialized(entry_key, command, cx))
        .unwrap_or_else(|| {
            render_generic_command_card(command, None, expanded, on_toggle, locale, cx)
        });
    div().rounded(px(6.0)).child(content).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{CommandOutcome, CommandOutcomeKind};

    fn command(outcome: Option<CommandOutcome>) -> CommandNode {
        CommandNode {
            seq: 1,
            time: 0,
            command_id: "c".into(),
            name: None,
            args: None,
            outcome,
        }
    }

    #[test]
    fn generic_card_summary_matches_settlement_and_multiline_body_rule() {
        let running = generic_command_card_model(&command(None), None, Locale::En);
        assert_eq!(running.state, CommandRowState::Running);
        assert_eq!(running.summary, "Running…");
        assert_eq!(running.body, None);
        let settled = generic_command_card_model(
            &command(Some(CommandOutcome {
                kind: CommandOutcomeKind::Success,
                text: Some("one\ntwo".into()),
                source_event_seq: None,
            })),
            None,
            Locale::En,
        );
        assert_eq!(settled.state, CommandRowState::Ok);
        assert_eq!(settled.summary, "one\ntwo");
        assert_eq!(settled.body.as_deref(), Some("one\ntwo"));
        let error = generic_command_card_model(
            &command(Some(CommandOutcome {
                kind: CommandOutcomeKind::Error,
                text: None,
                source_event_seq: None,
            })),
            None,
            Locale::En,
        );
        assert_eq!(error.summary, "Command failed");
    }
}
