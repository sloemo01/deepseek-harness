//! Native GPUI presentation for the Chat transcript.
//!
//! The functions are pure over the unit's projection and explicit gestures. Shell
//! integration owns focus, scroll handles, persistence, and network callbacks;
//! this module owns row structure, spacing, colors, icons, and copy selection.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing, Locale, icon};

use crate::units::u115a::format::{
    format_cache_hit_percent, format_exact_tokens, format_message_clock, format_run_duration,
    format_tokens, reasoning_text,
};
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::markdown_view::{MarkdownLinkHandler, markdown_document};
use crate::units::u115a::model::{
    AssistantBlock, AssistantStatus, ChatGroupTree, ChatNode, ChatNodeData, CommandOutcomeKind,
    ContentBlock, ProcessActivity, ToolCallBlock, TurnContext, TurnTokenUsage, is_at_or_outside,
};
use crate::units::u115a::projection::{
    ChatProjection, ChatTurnProcessPresentation, GroupSnapshot, RenderEntry,
};
use crate::units::u115a::settings::{
    ChatPresentationPolicy, CollapseTiming, FoldedReplies, LinkOpening, PerformanceUsageMode,
    StepGrouping, TranscriptViewMode, presentation_policy_for,
};
use crate::units::u115a::store::ChatStoreState;
use crate::units::u115a::turn_navigator::{
    MAX_RAIL_VIEWPORT_PX, TURN_SPACING_PX, TurnNavigatorController, TurnRailAnchor, TurnRailItem,
    merge_turn_rail_items, turn_rail_total_size, turn_scroll_target, virtual_turn_marks,
};
use crate::units::u126a::turn_process_view::{TurnProcessPresentation, turn_process_footer_model};
use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::gpui::ScrollHandle;

/// User gestures emitted by native Chat chrome. Integration adapters map them to
/// session-controller, sidebar, clipboard, and settings operations.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatGesture {
    ReturnToBottom,
    LoadEarlier,
    NavigateTurn(u32),
    PreviewTurn(Option<u32>),
    FocusTurn(Option<u32>),
    TurnRailPointerInside(bool),
    ToggleTurnProcess(u32),
    ToggleProcessGroup(String),
    ToggleReasoning(String),
    OpenFile { path: String, line: Option<u32> },
    OpenExternal(String),
    OpenCompaction(u64),
    ForkAt(u64),
    CopyText(String),
    FeedbackPositive(String),
    FeedbackNegative(String),
    RetryFileOpen(String),
    CloseFileOpenError,
    SetTranscriptMode(TranscriptViewMode),
    SetPerformanceUsage(PerformanceUsageMode),
    SetLinkOpening(LinkOpening),
    SetCollapseTiming(CollapseTiming),
    SetFoldedReplies(FoldedReplies),
    ToggleTurnUsage(u32),
}

pub type ChatDispatch = Rc<dyn Fn(ChatGesture, &mut Window, &mut App)>;

/// Apply the disclosure-only subset of a gesture to Chat's per-session store.
/// Returns false for gestures owned by clipboard, session, navigation, or shell
/// integration. Keeping this reducer beside the rows prevents every host adapter
/// from reimplementing key scoping and inversion.
pub fn apply_chat_gesture_to_store(
    state: &mut ChatStoreState,
    gesture: &ChatGesture,
    projection: &ChatProjection,
) -> bool {
    match gesture {
        ChatGesture::ToggleProcessGroup(key) => {
            let next = !state.process_group_open(key);
            state.set_process_group_open(key, next);
            true
        }
        ChatGesture::ToggleReasoning(key) => {
            let next = !state.reasoning_open(key);
            state.set_reasoning_open(key, next);
            true
        }
        ChatGesture::ToggleTurnUsage(turn) => {
            let next = !state.turn_usage_open(*turn);
            state.set_turn_usage_open(*turn, next);
            true
        }
        ChatGesture::ToggleTurnProcess(turn) => {
            let Some(presentation) = projection.process.get(turn) else {
                return false;
            };
            let current = crate::units::u115a::store::turn_process_open(
                state,
                &presentation.spec,
                presentation.turn_closed,
            );
            state.set_turn_process_open(
                *turn,
                presentation.spec.answer_step.unwrap_or(0),
                !current,
            );
            true
        }
        _ => false,
    }
}

fn markdown_link_handler(dispatch: &ChatDispatch) -> MarkdownLinkHandler {
    let dispatch = dispatch.clone();
    Rc::new(move |destination, window, cx| {
        dispatch(ChatGesture::OpenExternal(destination), window, cx)
    })
}

/// Native turn-rail interaction and platform state. The scroll handle is the
/// GPUI adapter; all sizing and imperative decisions remain in `turn_navigator`.
#[derive(Clone, Debug)]
pub struct TurnNavigatorChrome {
    pub scroll: ScrollHandle,
    pub controller: TurnNavigatorController,
    pub busy_turn: Option<u32>,
    pub preview_turn: Option<u32>,
    pub focused_turn: Option<u32>,
    pub outline: Value,
}

impl Default for TurnNavigatorChrome {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            controller: TurnNavigatorController::default(),
            busy_turn: None,
            preview_turn: None,
            focused_turn: None,
            outline: Value::Null,
        }
    }
}

/// Runtime chrome state not represented by durable conversation nodes.
#[derive(Clone, Debug)]
pub struct ChatChrome {
    pub running: bool,
    pub running_since_ms: Option<i64>,
    pub now_ms: i64,
    pub following_tail: bool,
    pub active_turn: Option<u32>,
    pub navigator: TurnNavigatorChrome,
    pub history_state: HistoryChrome,
    pub file_open_error: Option<FileOpenError>,
    pub presentation: ChatPresentationPolicy,
    pub store: ChatStoreState,
}

impl Default for ChatChrome {
    fn default() -> Self {
        Self {
            running: false,
            running_since_ms: None,
            now_ms: 0,
            following_tail: true,
            active_turn: None,
            navigator: TurnNavigatorChrome::default(),
            history_state: HistoryChrome::Start,
            file_open_error: None,
            presentation: presentation_policy_for(
                TranscriptViewMode::Detailed,
                CollapseTiming::Completion,
                FoldedReplies::All,
            ),
            store: ChatStoreState::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryChrome {
    Hidden,
    Start,
    More,
    Loading,
    Processing,
    Retry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileOpenError {
    pub path: String,
    pub message: String,
    pub busy: bool,
}

fn click(
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    element: Div,
    gesture: ChatGesture,
    dispatch: &ChatDispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch.clone();
    let click_gesture = gesture.clone();
    element
        .id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(click_gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(gesture.clone(), window, cx);
            }
        })
}

fn activity_key(activity: ProcessActivity, running: bool, preparing: bool) -> String {
    let base = match activity {
        ProcessActivity::Read => "read",
        ProcessActivity::ReadImage => "readImage",
        ProcessActivity::Search => "search",
        ProcessActivity::Write => "write",
        ProcessActivity::Edit => "edit",
        ProcessActivity::Commands => "commands",
        ProcessActivity::Code => "code",
        ProcessActivity::WebSearch => "webSearch",
        ProcessActivity::WebFetch => "webFetch",
        ProcessActivity::Subagents => "subagents",
        ProcessActivity::Plan => "plan",
        ProcessActivity::Questions => "questions",
        ProcessActivity::Tools => "tools",
        ProcessActivity::Context => "context",
    };
    if running {
        if preparing {
            format!("message.stepProcess.prepare.{base}")
        } else {
            format!("message.stepProcess.{base}")
        }
    } else {
        format!("message.stepProcess.done.{base}")
    }
}

fn activity_glyph(activity: ProcessActivity) -> &'static str {
    match activity {
        ProcessActivity::Read | ProcessActivity::ReadImage => "eye-outline",
        ProcessActivity::Search | ProcessActivity::WebSearch => "search-outline",
        ProcessActivity::Write | ProcessActivity::Edit => "edit-outline",
        ProcessActivity::Commands => "chevron-right-outline",
        ProcessActivity::Code => "code-outline",
        ProcessActivity::WebFetch => "globe-outline",
        ProcessActivity::Subagents => "agent-preset-outline",
        ProcessActivity::Plan => "plan-outline",
        ProcessActivity::Questions => "question-outline",
        ProcessActivity::Context => "context-injection-outline",
        ProcessActivity::Tools => "apps-add-outline",
    }
}

/// Join ranked process activities exactly like `processTitle`: no counts, shared
/// leading prefix elision for two items, comma joining for three, and `more`
/// only when evidence exists beyond the displayed three.
pub fn process_summary_text(group: &GroupSnapshot, live_detail: bool, locale: Locale) -> String {
    if let Some(running) = group.data.summary.running {
        let label = if group.data.summary.preparing {
            let key = if running == ProcessActivity::Tools {
                "message.stepProcess.prepare.tools".to_owned()
            } else {
                activity_key(running, true, true)
            };
            t(locale, &key)
        } else {
            t(locale, &activity_key(running, true, false))
        };
        if group.data.summary.running_detail.is_empty() || !live_detail {
            return label;
        }
        return format!(
            "{}{}{}",
            label,
            t(locale, "message.turnProcess.separator"),
            group.data.summary.running_detail
        );
    }
    let labels: Vec<String> = group
        .data
        .summary
        .counts
        .iter()
        .take(3)
        .map(|count| t(locale, &activity_key(count.kind, false, false)))
        .collect();
    let Some(first) = labels.first().cloned() else {
        return t(locale, "message.stepProcess.done.thinking");
    };
    fn continuation(label: &str) -> String {
        let mut chars = label.chars();
        match chars.next() {
            Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    }
    if labels.len() == 1 {
        return first;
    }
    if labels.len() == 2 {
        let second = &labels[1];
        let prefix = t(locale, "message.stepProcess.sharedPrefix");
        let shared =
            !prefix.is_empty() && first.starts_with(&prefix) && second.starts_with(&prefix);
        let shortened = if shared {
            second.strip_prefix(&prefix).unwrap_or(second).to_owned()
        } else {
            second.clone()
        };
        return t_with(
            locale,
            "message.stepProcess.joinTwo",
            &[("first", first), ("second", continuation(&shortened))],
        );
    }
    let mut parts = vec![first];
    parts.extend(labels.iter().skip(1).map(|label| continuation(label)));
    let title = parts.join(&t(locale, "message.stepProcess.comma"));
    if group.data.summary.counts.len() > 3 {
        t_with(locale, "message.stepProcess.more", &[("title", title)])
    } else {
        title
    }
}

fn row_text_color(cx: &App) -> dsh_ui_prelude::gpui::Hsla {
    cx.theme().palette.alias_label_primary.into()
}

fn secondary_text(cx: &App) -> dsh_ui_prelude::gpui::Hsla {
    cx.theme().palette.alias_label_secondary.into()
}

fn tertiary_text(cx: &App) -> dsh_ui_prelude::gpui::Hsla {
    cx.theme().palette.alias_label_tertiary.into()
}

fn content_text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| block.as_text())
        .collect::<Vec<_>>()
        .join("")
}

fn user_row(node: &ChatNode, _steering: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    // Steering and user rows deliberately share one visual language; the two
    // durable node structs differ only in message-id cardinality.
    let (content, reference_labels, skill_names) = match &node.data {
        ChatNodeData::User(data) => (&data.content, &data.reference_labels, &data.skill_names),
        ChatNodeData::Steering(data) => (&data.content, &data.reference_labels, &data.skill_names),
        _ => unreachable!("user_row requires user or steering"),
    };
    let mut bubble = div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.0))
        .max_w(px(525.0))
        .rounded(px(16.0))
        .rounded_br(px(4.0))
        .px(px(14.0))
        .py(px(10.0))
        .bg(p.alias_bg_layer_2)
        .text_color(p.alias_label_primary)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .child(content_text(content));
    if let Some(labels) = reference_labels {
        bubble = bubble.child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(t_with(
                    Locale::detect(),
                    "message.referenceSummary",
                    &[(
                        "labels",
                        labels.join(&t(Locale::detect(), "message.referenceSeparator")),
                    )],
                )),
        );
    }
    if let Some(names) = skill_names {
        bubble = bubble.child(div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
            names.iter().map(|name| {
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(format!("/{name}"))
            }),
        ));
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .child(bubble)
        .into_any_element()
}

fn reasoning_row(
    node_key: &str,
    text: &str,
    running: bool,
    open: bool,
    settled_preview: bool,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let prepared = reasoning_text(text);
    let preview = prepared
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(120)
        .collect::<String>();
    let locale = Locale::detect();
    let links = markdown_link_handler(dispatch);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(if running {
                    p.alias_label_deep_diving
                } else {
                    p.alias_label_secondary
                })
                .child(icon("think-outline").size(14.0))
                .child(t(locale, "message.think"))
                .when(!preview.is_empty() && (running || settled_preview), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(p.alias_label_tertiary)
                            .child(preview),
                    )
                }),
        )
        .when(open, |row| {
            row.child(
                div()
                    .pl(px(20.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_secondary)
                    .child(markdown_document(prepared, Some(&links), cx)),
            )
        });
    click(
        dsh_ui_prelude::gpui::ElementId::Name(format!("reasoning-{node_key}").into()),
        body,
        ChatGesture::ToggleReasoning(node_key.to_owned()),
        dispatch,
        cx,
    )
    .into_any_element()
}

fn assistant_row(
    node: &ChatNode,
    group_part: Option<&str>,
    policy: &ChatPresentationPolicy,
    store: &ChatStoreState,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let ChatNodeData::AssistantStep(data) = &node.data else {
        unreachable!()
    };
    let links = markdown_link_handler(dispatch);
    let mut column = div().flex().flex_col().gap(px(8.0)).min_w_0();
    for block in &data.blocks {
        let is_reasoning = matches!(block, AssistantBlock::Reasoning { .. });
        if group_part == Some("reasoning") && !is_reasoning {
            continue;
        }
        if group_part == Some("response") && is_reasoning {
            continue;
        }
        match block {
            AssistantBlock::Reasoning { text } => {
                column = column.child(reasoning_row(
                    &node.key,
                    text,
                    data.status == AssistantStatus::Running,
                    store.reasoning_open(&node.key),
                    policy.settled_reasoning_preview,
                    dispatch,
                    cx,
                ));
            }
            AssistantBlock::Text { text } => {
                if !text.trim().is_empty() {
                    column = column.child(
                        div()
                            .text_color(row_text_color(cx))
                            .text_size(px(14.0))
                            .line_height(px(24.0))
                            .child(markdown_document(text, Some(&links), cx)),
                    );
                }
            }
            AssistantBlock::Image { .. } => {
                column = column.child(
                    div()
                        .h(px(120.0))
                        .rounded(px(8.0))
                        .bg(cx.theme().palette.alias_bg_layer_1)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(tertiary_text(cx))
                        .child(t(Locale::detect(), "image.loading")),
                );
            }
            AssistantBlock::ToolCall { name, .. } => {
                column = column.child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(secondary_text(cx))
                        .child(name.clone()),
                );
            }
            AssistantBlock::Other { .. } => {
                column = column.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(tertiary_text(cx))
                        .child(t(Locale::detect(), "message.unknownBlock")),
                );
            }
        }
    }
    if data.status == AssistantStatus::Interrupted {
        column = column.child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(cx.theme().palette.alias_label_tertiary)
                .child(t(Locale::detect(), "message.stopped")),
        );
    }
    column.into_any_element()
}

fn tool_detail(call: &ToolCallBlock) -> String {
    let args = call.args();
    for key in [
        "command",
        "cmd",
        "query",
        "pattern",
        "path",
        "file_path",
        "url",
        "task",
        "prompt",
    ] {
        if let Some(detail) = args.text_prefix(key, 120) {
            let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
            if !detail.is_empty() {
                return detail;
            }
        }
    }
    String::new()
}

fn tool_row(node: &ChatNode, cx: &App) -> AnyElement {
    let ChatNodeData::ToolCall(data) = &node.data else {
        unreachable!()
    };
    let root = &data.root;
    let running = crate::units::u115a::model::is_running_tool(root);
    let error = matches!(root, ToolCallBlock::Result(result) if result.is_error);
    let p = cx.theme().palette;
    let detail = tool_detail(root);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_h(px(24.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(if error {
            p.alias_state_error_primary
        } else {
            p.alias_label_secondary
        })
        .child(
            icon(activity_glyph(
                crate::units::u115a::projection::process_activity_kind(root.name()),
            ))
            .size(14.0),
        )
        .child(root.name().to_owned())
        .when(!detail.is_empty(), |d| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(p.alias_label_tertiary)
                    .child(detail),
            )
        })
        .when(running, |d| {
            d.child(
                div()
                    .ml_auto()
                    .text_color(p.alias_label_deep_diving)
                    .child(t(Locale::detect(), "row.running")),
            )
        })
        .when(error, |d| {
            d.child(
                div()
                    .ml_auto()
                    .text_color(p.alias_state_error_primary)
                    .child(t(Locale::detect(), "row.failed")),
            )
        })
        .into_any_element()
}

fn command_row(node: &ChatNode, cx: &App) -> AnyElement {
    let ChatNodeData::Command(command) = &node.data else {
        unreachable!()
    };
    let locale = Locale::detect();
    let (label, color) = match command.outcome.as_ref().map(|outcome| outcome.kind) {
        None => (
            t(locale, "command.running"),
            cx.theme().palette.alias_label_deep_diving,
        ),
        Some(CommandOutcomeKind::Error) => (
            t(locale, "command.failed"),
            cx.theme().palette.alias_state_error_primary,
        ),
        Some(CommandOutcomeKind::Success) => (
            t(locale, "command.done"),
            cx.theme().palette.alias_label_tertiary,
        ),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(color)
        .child(icon("chevron-right-outline").size(14.0))
        .child(
            command
                .name
                .clone()
                .unwrap_or_else(|| t(locale, "command.title")),
        )
        .when_some(command.args.clone(), |d, args| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(cx.theme().palette.alias_label_tertiary)
                    .child(args),
            )
        })
        .child(div().ml_auto().child(label))
        .into_any_element()
}

fn compaction_row(node: &ChatNode, dispatch: &ChatDispatch, cx: &App) -> AnyElement {
    let locale = Locale::detect();
    let (seq, items, tokens) = match &node.data {
        ChatNodeData::Compaction(data) => (
            data.summary_event_seq.unwrap_or(data.seq),
            data.shadowed_item_count,
            data.shadowed_token_count,
        ),
        ChatNodeData::ManualCompaction(data) => (
            data.compaction
                .as_ref()
                .and_then(|c| c.summary_event_seq)
                .unwrap_or(data.command.seq),
            data.compaction.as_ref().and_then(|c| c.shadowed_item_count),
            data.compaction
                .as_ref()
                .and_then(|c| c.shadowed_token_count),
        ),
        _ => unreachable!(),
    };
    let title = t(locale, "message.compaction");
    let summary = match (items, tokens) {
        (Some(items), Some(tokens)) => t_with(
            locale,
            "message.compaction.completed",
            &[
                ("items", items.to_string()),
                ("tokens", format_tokens(tokens, locale)),
            ],
        ),
        _ => t(locale, "message.compaction.landed"),
    };
    click(
        dsh_ui_prelude::gpui::ElementId::Name(format!("compaction-{seq}").into()),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(24.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(icon("compact-outline").size(14.0))
            .child(title)
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(summary),
            ),
        ChatGesture::OpenCompaction(seq),
        dispatch,
        cx,
    )
    .hover(move |s| s.bg(cx.theme().palette.alias_interactive_bg_hover))
    .into_any_element()
}

fn failure_message(message: &str, code: Option<&str>, locale: Locale) -> String {
    match code {
        Some("ACCOUNT_SIGNED_OUT") => t(locale, "message.failure.accountSignedOut"),
        Some("INTERRUPTED") => t(locale, "message.failure.interrupted"),
        Some("ACCOUNT_SIGN_IN_REQUIRED") => t(locale, "message.failure.accountSignInRequired"),
        Some("QUOTA" | "ACCOUNT_QUOTA") => t(locale, "message.failure.quota"),
        Some("AUTH") => t(locale, "message.failure.auth"),
        _ => message.to_owned(),
    }
}

fn error_row(node: &ChatNode, cx: &App) -> AnyElement {
    let locale = Locale::detect();
    let p = cx.theme().palette;
    let (title, message, code, warning) = match &node.data {
        ChatNodeData::TurnError(data) => (
            if matches!(
                data.code.as_deref(),
                Some("ACCOUNT_SIGNED_OUT" | "INTERRUPTED")
            ) {
                t(locale, "message.taskStopped")
            } else {
                t(locale, "message.turnError")
            },
            failure_message(&data.message, data.code.as_deref(), locale),
            data.code.clone(),
            false,
        ),
        ChatNodeData::TurnMaxTokens(_) => (
            t(locale, "message.maxTokens"),
            t(locale, "message.maxTokens.hint"),
            None,
            true,
        ),
        _ => unreachable!(),
    };
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .rounded(px(8.0))
        .border(px(0.5))
        .border_color(if warning {
            p.alias_state_warn_primary
        } else {
            p.alias_state_error_primary
        })
        .px(px(10.0))
        .py(px(8.0))
        .child(
            icon(if warning {
                "warning-triangle-outline"
            } else {
                "warning-outline"
            })
            .size(14.0),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_secondary)
                        .child(message),
                ),
        )
        .when_some(code, |d, code| {
            d.child(
                div()
                    .ml_auto()
                    .font_family("monospace")
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(code),
            )
        })
        .into_any_element()
}

fn retry_row(node: &ChatNode, cx: &App) -> AnyElement {
    let ChatNodeData::ModelRetry(data) = &node.data else {
        unreachable!()
    };
    let locale = Locale::detect();
    let current = &data.current;
    let state_key = match current.retry_state {
        crate::units::u115a::model::RetryState::Scheduled => "message.retry.scheduled",
        crate::units::u115a::model::RetryState::Started => "message.retry.started",
        crate::units::u115a::model::RetryState::Cancelled => "message.retry.cancelled",
    };
    let seconds = (current.delay_ms as f64 / 1000.0).ceil().max(1.0) as u64;
    let maximum = if current.mode == "normal" {
        current.max_retries.to_string()
    } else {
        "∞".into()
    };
    div()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(t_with(
            locale,
            "message.retry.status",
            &[
                ("label", t(locale, state_key)),
                ("retry", current.retry.to_string()),
                ("maximum", maximum),
                ("seconds", seconds.to_string()),
            ],
        ))
        .into_any_element()
}

fn process_group_row(
    group: &GroupSnapshot,
    open: bool,
    live_detail: bool,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let first = group
        .data
        .summary
        .running
        .or_else(|| group.data.summary.counts.first().map(|count| count.kind))
        .unwrap_or(ProcessActivity::Tools);
    let locale = Locale::detect();
    click(
        dsh_ui_prelude::gpui::ElementId::Name(format!("process-group-{}", group.key).into()),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(24.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(if group.data.summary.running.is_some() {
                cx.theme().palette.alias_label_deep_diving
            } else {
                cx.theme().palette.alias_label_secondary
            })
            .child(icon(activity_glyph(first)).size(14.0))
            .child(process_summary_text(group, live_detail, locale))
            .child(
                div()
                    .ml_auto()
                    .text_color(cx.theme().palette.alias_label_tertiary)
                    .child(
                        icon(if open {
                            "chevron-up-outline"
                        } else {
                            "chevron-down-outline"
                        })
                        .size(14.0),
                    ),
            ),
        ChatGesture::ToggleProcessGroup(group.key.clone()),
        dispatch,
        cx,
    )
    .into_any_element()
}

fn turn_process_input<'a>(
    data: &'a crate::units::u115a::model::TurnProcessChatData,
    location_turn: Option<&TurnContext>,
    presentation: Option<&ChatTurnProcessPresentation>,
    policy: &ChatPresentationPolicy,
    store: &ChatStoreState,
) -> (
    crate::units::u126a::turn_process_view::TurnProcessPresentation<'a>,
    bool,
) {
    let turn_status = presentation
        .and_then(|presentation| presentation.turn_status)
        .or_else(|| location_turn.map(|turn| turn.status));
    let end_reason = presentation
        .and_then(|presentation| presentation.end_reason)
        .or_else(|| location_turn.and_then(|turn| turn.end_reason));
    let start_time_ms = presentation
        .and_then(|presentation| presentation.start_time_ms)
        .or_else(|| location_turn.and_then(|turn| turn.start_time_ms))
        .and_then(|time| i64::try_from(time).ok());
    let end_time_ms = presentation
        .and_then(|presentation| presentation.end_time_ms)
        .or_else(|| location_turn.and_then(|turn| turn.end_time_ms))
        .and_then(|time| i64::try_from(time).ok());
    let process_window_ready = presentation.is_some_and(|presentation| {
        policy.fold_completed_turns
            && presentation.turn == data.turn
            && (presentation.turn_started || presentation.turn_closed)
    });
    // The control node owns its disclosure in the oracle (`ownsDisclosure`), so a
    // ready process window is sufficient here; member visibility is decided row by row.
    let foldable = process_window_ready;
    let has_content = presentation.is_some_and(|presentation| {
        !presentation.has_interleaved_input
            && (data.inline_reasoning
                || if policy.folded_replies == FoldedReplies::All {
                    presentation.has_non_reply_process
                } else {
                    presentation.has_external_process
                })
    });
    let contract_always_open = turn_status == Some(crate::units::u115a::model::TurnStatus::Open)
        || matches!(
            end_reason,
            Some(
                crate::units::u115a::model::TurnEndReason::Aborted
                    | crate::units::u115a::model::TurnEndReason::Interrupted
                    | crate::units::u115a::model::TurnEndReason::Error
            )
        );
    let effective_always_open = contract_always_open
        || presentation.is_some_and(|presentation| {
            !presentation.turn_closed || presentation.has_interleaved_input
        });
    let stored_open = crate::units::u115a::store::turn_process_open(store, data, false);
    let open = !foldable || effective_always_open || stored_open;
    (
        crate::units::u126a::turn_process_view::TurnProcessPresentation {
            data,
            turn_status,
            end_reason,
            start_time_ms,
            end_time_ms,
            foldable,
            has_content,
            always_open: contract_always_open,
        },
        open,
    )
}

fn turn_process_row(
    node: &ChatNode,
    presentation: Option<&ChatTurnProcessPresentation>,
    policy: &ChatPresentationPolicy,
    store: &ChatStoreState,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let ChatNodeData::TurnProcess(data) = &node.data else {
        unreachable!()
    };
    let locale = Locale::detect();
    let presentation = TurnProcessPresentation {
        data,
        turn_status: data.turn_status,
        end_reason: data.end_reason,
        start_time_ms: data.start_time_ms,
        end_time_ms: data.end_time_ms,
        foldable: true,
        has_content: true,
        always_open: false,
    };
    let Some(model) = turn_process_footer_model(&presentation, locale) else {
        return div().into_any_element();
    };
    let mut label = div()
        .flex()
        .flex_row()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(model.label.clone());
    for part in &model.duration {
        let fragment = div().child(part.text.clone());
        label = label.child(if part.numeric {
            fragment
                .font_family("ui-monospace, SFMono-Regular, Menlo, Consolas, monospace")
                .into_any_element()
        } else {
            fragment.into_any_element()
        });
    }
    click(
        dsh_ui_prelude::gpui::ElementId::Name(format!("turn-process-{}", data.turn).into()),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(33.0))
            .pb(px(8.0))
            .border_b(px(0.5))
            .border_color(cx.theme().palette.alias_border_l2)
            .text_size(px(13.0))
            .line_height(px(24.0))
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(label)
            .when(model.can_collapse, |this| {
                this.child(icon("chevron-down-outline").size(14.0))
            }),
        ChatGesture::ToggleTurnProcess(data.turn),
        dispatch,
    let (input, open) = turn_process_input(
        data,
        node.location.turn_context(),
        presentation,
        policy,
        store,
    );
    if crate::units::u126a::turn_process_view::turn_process_footer_content(&input, locale).is_none()
    {
        return div().into_any_element();
    }
    let toggle = dispatch.clone();
    let turn_id = data.turn;
    let action: crate::units::u126a::commands::UiAction = Rc::new(move |window, cx| {
        toggle(ChatGesture::ToggleTurnProcess(turn_id), window, cx);
    });
    crate::units::u126a::turn_process_view::render_turn_process_footer(
        &input,
        open,
        Some(action),
        locale,
        cx,
    )
}

fn usage_count(value: u64, locale: Locale, compact: bool) -> String {
    let count = if compact {
        format_tokens(value, locale)
    } else {
        format_exact_tokens(value, locale)
    };
    t_with(locale, "message.turnUsage.count", &[("count", count)])
}

fn usage_lines(usage: &TurnTokenUsage, locale: Locale) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let routes = usage
        .routes
        .as_ref()
        .map(|routes| {
            routes
                .iter()
                .map(|route| format!("{}/{}", route.provider, route.model))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if !routes.is_empty() {
        rows.push((t(locale, "message.turnUsage.model"), routes));
    }
    if let Some(cache_read) = usage.cache_read_tokens {
        let prompt = usage.total_tokens.saturating_sub(usage.output_tokens);
        if let Some(percent) = format_cache_hit_percent(cache_read, prompt, 1) {
            rows.push((
                t(locale, "message.turnUsage.cacheHit"),
                format!("{percent}%"),
            ));
        }
    }
    rows.push((
        t(locale, "message.turnUsage.input"),
        usage_count(usage.uncached_input_tokens, locale, false),
    ));
    if let Some(cache_read) = usage.cache_read_tokens {
        rows.push((
            t(locale, "message.turnUsage.cacheRead"),
            usage_count(cache_read, locale, false),
        ));
    }
    if let Some(cache_write) = usage.cache_write_tokens {
        rows.push((
            t(locale, "message.turnUsage.cacheWrite"),
            usage_count(cache_write, locale, false),
        ));
    }
    let mut output = usage_count(usage.output_tokens, locale, false);
    if let Some(reasoning) = usage.reasoning_tokens {
        output.push_str(&t_with(
            locale,
            "message.turnUsage.reasoning",
            &[("tokens", usage_count(reasoning, locale, false))],
        ));
    }
    rows.push((t(locale, "message.turnUsage.output"), output));
    rows
}

fn turn_tail_row_with_state(
    node: &ChatNode,
    store: &ChatStoreState,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let ChatNodeData::TurnTail(data) = &node.data else {
        unreachable!()
    };
    let locale = Locale::detect();
    let p = cx.theme().palette;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let mut row = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .min_h(px(28.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_tertiary);
    let closing = data.closing.clone();
    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(28.0));
    if let Some(closing) = &closing {
        let text = closing
            .blocks
            .iter()
            .filter_map(|block| match block {
                AssistantBlock::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        actions = actions
            .child(click(
                dsh_ui_prelude::gpui::ElementId::Name(
                    format!("turn-tail-{}-copy", data.turn).into(),
                ),
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(6.0))
                    .child(icon("copy-outline").size(13.0)),
                ChatGesture::CopyText(text),
                dispatch,
                cx,
            ))
            .child(click(
                dsh_ui_prelude::gpui::ElementId::Name(
                    format!("turn-tail-{}-branch", data.turn).into(),
                ),
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(6.0))
                    .opacity(if data.branch_unavailable { 0.45 } else { 1.0 })
                    .child(icon("branch-outline").size(13.0)),
                ChatGesture::ForkAt(data.seq),
                dispatch,
                cx,
            ));
    }
    if let Some(usage) = &data.token_usage {
        let total = usage_count(usage.total_tokens, locale, true);
        let usage_button = click(
            dsh_ui_prelude::gpui::ElementId::Name(format!("turn-usage-{}", data.turn).into()),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .h(px(22.0))
                .rounded(px(6.0))
                .child(icon("database-outline").size(13.0))
                .child(t_with(
                    locale,
                    "message.turnUsage.consumed",
                    &[("total", total)],
                )),
            ChatGesture::ToggleTurnUsage(data.turn),
            dispatch,
            cx,
        );
        actions = actions.child(div().ml_auto().child(usage_button));
        if store.turn_usage_open(data.turn) {
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .rounded(px(8.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .bg(p.alias_bg_layer_1)
                    .px(px(10.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.alias_label_primary)
                                    .child(t(locale, "message.turnUsage.title")),
                            )
                            .child(usage_count(usage.total_tokens, locale, false)),
                    )
                    .child(div().h(px(0.5)).bg(p.alias_border_l2))
                    .children(
                        usage_lines(usage, locale)
                            .into_iter()
                            .map(|(label, value)| {
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .gap(px(16.0))
                                    .child(div().text_color(p.alias_label_tertiary).child(label))
                                    .child(div().text_color(p.alias_label_secondary).child(value))
                            }),
                    ),
            );
        }
    } else {
        actions = actions.child(div().ml_auto());
    }
    if let Some(closing) = &closing {
        actions = actions.child(
            div()
                .ml(px(4.0))
                .text_color(p.alias_label_tertiary)
                .child(format_message_clock(closing.time as i64, now_ms, locale)),
        );
    }
    row.child(actions).into_any_element()
}

fn context_row(node: &ChatNode, cx: &App) -> AnyElement {
    let locale = Locale::detect();
    let (title, body) = match &node.data {
        ChatNodeData::Context(data) => (
            if data.producer.role == "recall" {
                t(locale, "message.contextRecall")
            } else {
                t(locale, "message.contextInjection")
            },
            content_text(&data.content),
        ),
        ChatNodeData::SystemPrompt(data) => (
            t(locale, "message.systemPrompt"),
            content_text(&data.content),
        ),
        ChatNodeData::TurnTrigger(_) => (t(locale, "message.trigger.request"), String::new()),
        ChatNodeData::InheritedHistory(_) => (t(locale, "message.inheritedHistory"), String::new()),
        ChatNodeData::Unknown(data) => (
            t_with(
                locale,
                "message.unknownSurface",
                &[("type", data.event_type.clone())],
            ),
            String::new(),
        ),
        _ => unreachable!(),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_h(px(24.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(icon("context-injection-outline").size(14.0))
        .child(title)
        .when(!body.trim().is_empty(), |d| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(body.split_whitespace().collect::<Vec<_>>().join(" ")),
            )
        })
        .into_any_element()
}

fn node_turn(node: &ChatNode) -> Option<u32> {
    node.location.coordinates().0
}

fn turn_process_state(projection: &ChatProjection, chrome: &ChatChrome, turn: u32) -> Option<bool> {
    let presentation = projection.process.get(&turn)?;
    Some(crate::units::u115a::store::turn_process_open(
        &chrome.store,
        &presentation.spec,
        false,
    ))
}

/// Approximate the ChatNodeSeat process-member calculation as a pure visibility
/// decision. Live, aborted, interrupted, and interleaved processes never fold;
/// reply rows follow the folded-replies setting exactly.
fn process_member_hidden(
    projection: &ChatProjection,
    chrome: &ChatChrome,
    node: &ChatNode,
    group_part: Option<&str>,
) -> bool {
    let policy = chrome.presentation;
    if !policy.fold_completed_turns {
        return false;
    }
    let Some(turn) = node_turn(node) else {
        return false;
    };
    let Some(presentation) = projection.process.get(&turn) else {
        return false;
    };
    let spec = &presentation.spec;
    if presentation.turn != spec.turn || (!presentation.turn_started && !presentation.turn_closed) {
        return false;
    }
    let keep_replies = policy.folded_replies == FoldedReplies::All;
    let reply_row = keep_replies
        && matches!(&node.data, ChatNodeData::AssistantStep(data) if crate::units::u115a::model::has_assistant_reply_content(&data.blocks))
        && group_part != Some("reasoning");
    let live_process = !presentation.turn_closed;
    let process_member = !reply_row
        && !is_at_or_outside(node.group_tree, ChatGroupTree::Turn)
        && node.anchor_seq >= spec.process_start_seq
        && (live_process
            || spec.answer_anchor_seq.is_none()
            || node.anchor_seq < spec.answer_anchor_seq.unwrap_or(u64::MAX)
            || (group_part == Some("reasoning")
                && matches!(&node.data, ChatNodeData::AssistantStep(data) if Some(data.step) == spec.answer_step)));
    if !process_member {
        return false;
    }
    let reason = node
        .location
        .turn_context()
        .and_then(|turn| turn.end_reason);
    let always_open = live_process
        || presentation.has_interleaved_input
        || matches!(
            reason,
            Some(
                crate::units::u115a::model::TurnEndReason::Aborted
                    | crate::units::u115a::model::TurnEndReason::Interrupted
                    | crate::units::u115a::model::TurnEndReason::Error
            )
        );
    if always_open {
        return false;
    }
    !turn_process_state(projection, chrome, turn).unwrap_or(false)
}

fn render_visible_node(
    projection: &ChatProjection,
    chrome: &ChatChrome,
    node: &ChatNode,
    group_part: Option<&str>,
    dispatch: &ChatDispatch,
    cx: &App,
) -> Option<AnyElement> {
    (!process_member_hidden(projection, chrome, node, group_part)).then(|| {
        render_chat_node_with_process(
            node,
            group_part,
            &chrome.presentation,
            &chrome.store,
            node_turn(node).and_then(|turn| projection.process.get(&turn)),
            dispatch,
            cx,
        )
    })
}

/// Render one materialized node. Group membership is supplied by the flow entries;
/// this function is deliberately independent of ordering and scrolling.
fn render_chat_node_with_process(
    node: &ChatNode,
    group_part: Option<&str>,
    policy: &ChatPresentationPolicy,
    store: &ChatStoreState,
    process: Option<&ChatTurnProcessPresentation>,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    match &node.data {
        ChatNodeData::User(_) => user_row(node, false, cx),
        ChatNodeData::Steering(_) => user_row(node, true, cx),
        ChatNodeData::AssistantStep(_) => {
            assistant_row(node, group_part, policy, store, dispatch, cx)
        }
        ChatNodeData::ToolCall(_) => tool_row(node, cx),
        ChatNodeData::Command(_) => command_row(node, cx),
        ChatNodeData::ManualCompaction(_) | ChatNodeData::Compaction(_) => {
            compaction_row(node, dispatch, cx)
        }
        ChatNodeData::Context(_)
        | ChatNodeData::SystemPrompt(_)
        | ChatNodeData::TurnTrigger(_)
        | ChatNodeData::InheritedHistory(_)
        | ChatNodeData::Unknown(_) => context_row(node, cx),
        ChatNodeData::ModelRetry(_) => retry_row(node, cx),
        ChatNodeData::TurnError(_) | ChatNodeData::TurnMaxTokens(_) => error_row(node, cx),
        ChatNodeData::TurnProcess(_) => {
            turn_process_row(node, process, policy, store, dispatch, cx)
        }
        ChatNodeData::TurnTail(_) => turn_tail_row_with_state(node, store, dispatch, cx),
    }
}

/// Render one materialized node without cross-node process projection state.
///
/// Production transcript rendering uses the projection-aware internal path; this
/// public compatibility entry preserves the pre-consolidation API for isolated rows.
pub fn render_chat_node_with_state(
    node: &ChatNode,
    group_part: Option<&str>,
    policy: &ChatPresentationPolicy,
    store: &ChatStoreState,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    render_chat_node_with_process(node, group_part, policy, store, None, dispatch, cx)
}

/// Compatibility wrapper using a fresh, all-collapsed disclosure state.
pub fn render_chat_node(node: &ChatNode, dispatch: &ChatDispatch, cx: &App) -> AnyElement {
    render_chat_node_with_state(
        node,
        None,
        &presentation_policy_for(
            TranscriptViewMode::Detailed,
            CollapseTiming::Completion,
            FoldedReplies::All,
        ),
        &ChatStoreState::default(),
        dispatch,
        cx,
    )
}

fn history_control(state: HistoryChrome, dispatch: &ChatDispatch, cx: &App) -> AnyElement {
    if matches!(state, HistoryChrome::Hidden) {
        return div().into_any_element();
    }
    let locale = Locale::detect();
    let (key, enabled) = match state {
        HistoryChrome::Start => ("chat.historyStart", false),
        HistoryChrome::More => ("chat.loadOlder", true),
        HistoryChrome::Loading => ("chat.loadingOlder", false),
        HistoryChrome::Processing => ("chat.processingOlder", false),
        HistoryChrome::Retry => ("chat.retryOlder", true),
        HistoryChrome::Hidden => unreachable!(),
    };
    let body = div()
        .px(px(12.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(cx.theme().palette.alias_interactive_bg_hover)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(t(locale, key));
    if !enabled {
        return div()
            .flex()
            .justify_center()
            .child(body.opacity(0.6))
            .into_any_element();
    }
    div()
        .flex()
        .justify_center()
        .child(click(
            "chat-load-earlier",
            body,
            ChatGesture::LoadEarlier,
            dispatch,
            cx,
        ))
        .into_any_element()
}

fn running_status(chrome: &ChatChrome, cx: &App) -> AnyElement {
    if !chrome.running {
        return div().into_any_element();
    }
    let locale = Locale::detect();
    let elapsed = chrome
        .running_since_ms
        .map(|since| chrome.now_ms.saturating_sub(since))
        .unwrap_or(0);
    let duration: String = format_run_duration(elapsed, locale)
        .into_iter()
        .map(|part| part.text)
        .collect();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .mt(px(4.0))
        .text_size(px(12.0))
        .line_height(px(22.0))
        .text_color(cx.theme().palette.alias_label_deep_diving)
        .child(icon("sparkle").size(14.0))
        .child(if elapsed > 0 {
            t_with(locale, "chat.deepDivingFor", &[("duration", duration)])
        } else {
            t(locale, "chat.deepDiving")
        })
        .into_any_element()
}

fn turn_mark(
    item: &TurnRailItem,
    _index: usize,
    active: bool,
    chrome: &TurnNavigatorChrome,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let previewed = chrome.preview_turn == Some(item.turn);
    let focused = chrome.focused_turn == Some(item.turn);
    let busy = chrome.busy_turn == Some(item.turn);
    let unloaded = matches!(item.anchor, TurnRailAnchor::Unloaded { .. });
    let width = if active || focused {
        20.0
    } else if previewed {
        18.0
    } else if unloaded {
        8.0
    } else {
        12.0
    };
    let color = if focused {
        p.alias_state_business_primary
    } else if active {
        p.alias_label_primary
    } else if previewed {
        p.alias_label_tertiary
    } else {
        p.alias_border_l4
    };
    let hover_dispatch = dispatch.clone();
    let hover_turn = item.turn;
    click(
        dsh_ui_prelude::gpui::ElementId::Name(format!("turn-mark-{}", item.turn).into()),
        div()
            .w(px(28.0))
            .h(px(TURN_SPACING_PX))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(width))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(color)
                    .opacity(if busy || unloaded { 0.55 } else { 1.0 }),
            ),
        ChatGesture::NavigateTurn(item.turn),
        dispatch,
        cx,
    )
    .on_hover(move |hovered, window, cx| {
        hover_dispatch(
            ChatGesture::PreviewTurn(if *hovered { Some(hover_turn) } else { None }),
            window,
            cx,
        );
    })
    .into_any_element()
}

/// Render the fixed-pitch virtualized Turn rail. Hosts own gesture reduction,
/// transcript activation, unloaded history paging, and reduced-motion injection;
/// this adapter owns bounded materialization, mark geometry, hover preview, and
/// scroll-handle application.
pub fn render_turn_navigator(
    items: &[TurnRailItem],
    active_turn: Option<u32>,
    chrome: &TurnNavigatorChrome,
    dispatch: ChatDispatch,
    cx: &App,
) -> AnyElement {
    navigator_impl(items, active_turn, chrome, &dispatch, cx)
}

fn navigator_impl(
    items: &[TurnRailItem],
    active_turn: Option<u32>,
    chrome: &TurnNavigatorChrome,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    if items.len() < 2 {
        return div().into_any_element();
    }
    let p = cx.theme().palette;
    let scroll = &chrome.scroll;
    let measured_height: f32 = scroll.bounds().size.height.into();
    let viewport = if measured_height > 1.0 {
        measured_height.min(MAX_RAIL_VIEWPORT_PX)
    } else {
        MAX_RAIL_VIEWPORT_PX.min(turn_rail_total_size(items.len()))
    };
    let scroll_top: f32 = scroll.offset().y.into();
    let focused_index = chrome
        .focused_turn
        .and_then(|turn| TurnNavigatorController::index_of(items, turn));
    let marks = virtual_turn_marks(items.len(), scroll_top, viewport, focused_index);

    if !chrome.controller.pointer_inside
        && let Some(turn) = active_turn
        && let Some(index) = TurnNavigatorController::index_of(items, turn)
        && let Some((target, _behavior)) = turn_scroll_target(
            index,
            items.len(),
            scroll_top,
            viewport,
            true,
            chrome.controller.reduced_motion,
        )
    {
        scroll.set_offset(point(px(0.0), px(target)));
    }

    let total = turn_rail_total_size(items.len());
    let mut virtualized = div().relative().w(px(28.0)).h(px(total));
    for mark in marks {
        let Some(item) = items.get(mark.index) else {
            continue;
        };
        virtualized = virtualized.child(div().absolute().left(px(0.0)).top(px(mark.start)).child(
            turn_mark(
                item,
                mark.index,
                active_turn == Some(item.turn),
                chrome,
                dispatch,
                cx,
            ),
        ));
    }

    let pointer_dispatch = dispatch.clone();
    let frame_height = total.min(MAX_RAIL_VIEWPORT_PX);
    let scroller = div()
        .id("chat-turn-navigation-scroller")
        .w_full()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(virtualized);
    let mut frame = div()
        .id("chat-turn-navigation")
        .relative()
        .w(px(28.0))
        .h(px(frame_height))
        .max_h(px(MAX_RAIL_VIEWPORT_PX))
        .child(scroller)
        .on_hover(move |inside, window, cx| {
            pointer_dispatch(ChatGesture::TurnRailPointerInside(*inside), window, cx);
            if !*inside {
                pointer_dispatch(ChatGesture::PreviewTurn(None), window, cx);
            }
        });
    let transparent = dsh_ui_prelude::gpui::Rgba {
        a: 0.0,
        ..p.alias_bg_layer_1
    };
    if scroll_top > 1.0 {
        frame = frame.child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .w_full()
                .h(px(24.0))
                .bg(dsh_ui_prelude::gpui::linear_gradient(
                    180.0,
                    dsh_ui_prelude::gpui::linear_color_stop(p.alias_bg_layer_1, 0.0),
                    dsh_ui_prelude::gpui::linear_color_stop(transparent, 1.0),
                )),
        );
    }
    if scroll_top < (total - viewport - 1.0).max(0.0) {
        frame = frame.child(
            div()
                .absolute()
                .bottom(px(0.0))
                .left(px(0.0))
                .w_full()
                .h(px(24.0))
                .bg(dsh_ui_prelude::gpui::linear_gradient(
                    180.0,
                    dsh_ui_prelude::gpui::linear_color_stop(transparent, 0.0),
                    dsh_ui_prelude::gpui::linear_color_stop(p.alias_bg_layer_1, 1.0),
                )),
        );
    }

    if let Some(preview_turn) = chrome.preview_turn
        && let Some(index) = TurnNavigatorController::index_of(items, preview_turn)
        && let Some(item) = items.get(index)
    {
        let center = crate::units::u115a::turn_navigator::turn_mark_start(index)
            + TURN_SPACING_PX / 2.0
            - scroll_top;
        let top = (center - 50.0).clamp(0.0, (viewport - 100.0).max(0.0));
        let prompt = if item.prompt.is_empty() {
            t_with(
                Locale::detect(),
                "chat.turnNavigation.turn",
                &[("turn", item.turn.to_string())],
            )
        } else {
            item.prompt.clone()
        };
        let mut preview = div()
            .absolute()
            .left(px(38.0))
            .top(px(top))
            .w(px(300.0))
            .max_h(px(100.0))
            .overflow_hidden()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .bg(p.alias_bg_layer_1)
            .shadow(cx.theme().elevation_panel(p.alias_border_l3))
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight::MEDIUM)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(prompt),
            );
        if !item.response.is_empty() {
            preview = preview.child(
                div()
                    .mt(px(4.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .max_h(px(48.0))
                    .overflow_hidden()
                    .text_color(p.alias_label_caption)
                    .child(item.response.clone()),
            );
        }
        frame = frame.child(preview);
    }
    frame.into_any_element()
}

fn gpui_transparent() -> dsh_ui_prelude::gpui::Rgba {
    dsh_ui_prelude::gpui::transparent_black().into()
}

fn to_bottom(dispatch: &ChatDispatch, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    click(
        "chat-to-bottom",
        div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(34.0))
            .rounded(px(17.0))
            .bg(p.alias_button_floating_fill)
            .shadow(cx.theme().elevation_panel(p.alias_border_l3))
            .text_color(p.alias_label_primary)
            .child(icon("chevron-down-outline").size(16.0)),
        ChatGesture::ReturnToBottom,
        dispatch,
        cx,
    )
    .hover(move |s| s.bg(p.alias_button_floating_hover))
    .into_any_element()
}

/// Render the transcript column and floating chat chrome. The owning shell places
/// the returned element inside its GPUI scrollport and connects `ChatGesture`
/// handlers to scroll/session actions.
pub fn render_chat(
    projection: &ChatProjection,
    chrome: &ChatChrome,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let mut flow = div().flex().flex_col().gap(px(4.0)).min_w_0();
    flow = flow.child(history_control(chrome.history_state, dispatch, cx));
    for entry in &projection.entries {
        match entry {
            RenderEntry::Node { key, group_part } => {
                if let Some(node) = projection.nodes.get(key) {
                    flow = flow.child(
                        div()
                            .id(dsh_ui_prelude::gpui::ElementId::Name(
                                format!("chat-row-{key}").into(),
                            ))
                            .min_w_0()
                            .children(render_visible_node(
                                projection,
                                chrome,
                                node,
                                group_part.as_deref(),
                                dispatch,
                                cx,
                            )),
                    );
                }
            }
            RenderEntry::Group { key } => {
                if let Some(group) = projection.groups.get(key) {
                    let open = chrome.store.process_group_open(&group.key);
                    if group.members.first().and_then(|member| {
                        projection.nodes.get(&member.key).map(|node| {
                            process_member_hidden(
                                projection,
                                chrome,
                                node,
                                member.group_part.as_deref(),
                            )
                        })
                    }) == Some(true)
                    {
                        continue;
                    }
                    let turn_closed = projection
                        .process
                        .get(&group.data.turn)
                        .map(|presentation| presentation.turn_closed)
                        .unwrap_or(group.data.closed);
                    let grouped = match chrome.presentation.step_grouping {
                        StepGrouping::Collapsed => true,
                        StepGrouping::History => turn_closed,
                        StepGrouping::None => false,
                    };
                    let mut seat = div()
                        .id(dsh_ui_prelude::gpui::ElementId::Name(
                            format!("chat-group-{key}").into(),
                        ))
                        .min_w_0();
                    if grouped {
                        seat = seat.child(process_group_row(
                            group,
                            open,
                            chrome.presentation.live_process_detail,
                            dispatch,
                            cx,
                        ));
                    }
                    if !grouped || open {
                        seat =
                            seat.child(div().flex().flex_col().gap(px(4.0)).ml(px(20.0)).children(
                                group.members.iter().filter_map(|member| {
                                    projection.nodes.get(&member.key).and_then(|node| {
                                        render_visible_node(
                                            projection,
                                            chrome,
                                            node,
                                            member.group_part.as_deref(),
                                            dispatch,
                                            cx,
                                        )
                                    })
                                }),
                            ));
                    }
                    flow = flow.child(seat);
                }
            }
        }
    }
    flow = flow.child(running_status(chrome, cx));

    let column = div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(748.0))
        .mx_auto()
        .min_w_0()
        .child(flow);
    let transcript = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .px(px(16.0))
        .py(px(16.0))
        .child(column);
    div()
        .relative()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .child(transcript)
        .child(
            div()
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .justify_center()
                .pr(px(8.0))
                .child(navigator_impl(
                    &merge_turn_rail_items(&projection.navigation, &chrome.navigator.outline),
                    chrome.active_turn,
                    &chrome.navigator,
                    dispatch,
                    cx,
                )),
        )
        .when(!chrome.following_tail, |root| {
            root.child(
                div()
                    .absolute()
                    .right(px(24.0))
                    .bottom(px(16.0))
                    .child(to_bottom(dispatch, cx)),
            )
        })
        .into_any_element()
}

/// Native settings row for transcript detail preference.
pub fn render_transcript_mode_row(
    mode: TranscriptViewMode,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    settings_choice_row(
        "settings.transcript.title",
        "settings.transcript.description",
        TranscriptViewMode::ALL
            .into_iter()
            .map(|choice| {
                (
                    format!("settings.transcript.{}", choice.as_str()),
                    choice == mode,
                    ChatGesture::SetTranscriptMode(choice),
                )
            })
            .collect(),
        dispatch,
        cx,
    )
}

/// Native settings row for performance/usage detail preference.
pub fn render_performance_usage_row(
    mode: PerformanceUsageMode,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    settings_choice_row(
        "settings.performance.title",
        "settings.performance.description",
        PerformanceUsageMode::ALL
            .into_iter()
            .map(|choice| {
                (
                    format!("settings.performance.{}", choice.as_str()),
                    choice == mode,
                    ChatGesture::SetPerformanceUsage(choice),
                )
            })
            .collect(),
        dispatch,
        cx,
    )
}

/// Native settings row for where chat links open.
pub fn render_link_opening_row(mode: LinkOpening, dispatch: &ChatDispatch, cx: &App) -> AnyElement {
    settings_choice_row(
        "settings.links.title",
        "settings.links.description",
        LinkOpening::ALL
            .into_iter()
            .map(|choice| {
                let key = match choice {
                    LinkOpening::Sidebar => "settings.links.sidebar".to_owned(),
                    LinkOpening::NewTab => "settings.links.newTab".to_owned(),
                };
                (key, choice == mode, ChatGesture::SetLinkOpening(choice))
            })
            .collect(),
        dispatch,
        cx,
    )
}

/// Native settings row controlling when completed work folds.
pub fn render_collapse_timing_row(
    mode: CollapseTiming,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    settings_choice_row(
        "settings.collapse.title",
        "settings.collapse.description",
        CollapseTiming::ALL
            .into_iter()
            .map(|choice| {
                (
                    match choice {
                        CollapseTiming::Completion => "settings.collapse.completion".to_owned(),
                        CollapseTiming::NextInput => "settings.collapse.nextInput".to_owned(),
                    },
                    choice == mode,
                    ChatGesture::SetCollapseTiming(choice),
                )
            })
            .collect(),
        dispatch,
        cx,
    )
}

/// Native settings row controlling how many replies survive folded work.
pub fn render_folded_replies_row(
    mode: FoldedReplies,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    settings_choice_row(
        "settings.foldedReplies.title",
        "settings.foldedReplies.description",
        FoldedReplies::ALL
            .into_iter()
            .map(|choice| {
                (
                    format!("settings.foldedReplies.{}", choice.as_str()),
                    choice == mode,
                    ChatGesture::SetFoldedReplies(choice),
                )
            })
            .collect(),
        dispatch,
        cx,
    )
}

fn settings_choice_row(
    title_key: &str,
    description_key: &str,
    choices: Vec<(String, bool, ChatGesture)>,
    dispatch: &ChatDispatch,
    cx: &App,
) -> AnyElement {
    let locale = Locale::detect();
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .py(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_label_primary)
                        .child(t(locale, title_key)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(t(locale, description_key)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .rounded(px(8.0))
                .bg(p.alias_bg_layer_2)
                .p(px(2.0))
                .children(choices.into_iter().map(|(label_key, selected, gesture)| {
                    let body = div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(if selected {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .when(selected, |d| d.bg(p.alias_bg_layer_1))
                        .child(t(locale, &label_key));
                    click(
                        dsh_ui_prelude::gpui::ElementId::Name(
                            format!("setting-{label_key}").into(),
                        ),
                        body,
                        gesture,
                        dispatch,
                        cx,
                    )
                    .into_any_element()
                })),
        )
        .into_any_element()
}

pub fn format_clock(time_ms: i64, now_ms: i64, locale: Locale) -> String {
    format_message_clock(time_ms, now_ms, locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn_process_spec() -> crate::units::u115a::model::TurnProcessChatData {
        crate::units::u115a::model::TurnProcessChatData {
            turn: 1,
            control_anchor_seq: 10,
            process_start_seq: 10,
            answer_anchor_seq: Some(20),
            answer_step: Some(1),
            inline_reasoning: true,
            message_count: 1,
            tool_call_count: 1,
            subagent_count: 0,
        }
    }

    fn projected_process(
        spec: &crate::units::u115a::model::TurnProcessChatData,
        status: crate::units::u115a::model::TurnStatus,
        end_reason: Option<crate::units::u115a::model::TurnEndReason>,
    ) -> ChatTurnProcessPresentation {
        ChatTurnProcessPresentation {
            turn: spec.turn,
            spec: spec.clone(),
            turn_started: true,
            turn_closed: status == crate::units::u115a::model::TurnStatus::Closed,
            turn_status: Some(status),
            end_reason,
            start_time_ms: Some(1_000),
            end_time_ms: Some(49_000),
            has_external_process: true,
            has_non_reply_process: true,
            has_interleaved_input: false,
        }
    }

    fn stale_open_location() -> TurnContext {
        TurnContext {
            turn: 1,
            status: crate::units::u115a::model::TurnStatus::Open,
            start_seq: Some(10),
            start_time_ms: None,
            end_time_ms: None,
            end_reason: None,
        }
    }

    #[test]
    fn projected_48_second_closed_turn_drives_completed_footer_input() {
        let spec = turn_process_spec();
        let location = stale_open_location();
        let presentation = projected_process(
            &spec,
            crate::units::u115a::model::TurnStatus::Closed,
            Some(crate::units::u115a::model::TurnEndReason::Completed),
        );
        let policy = presentation_policy_for(
            TranscriptViewMode::Detailed,
            CollapseTiming::Completion,
            FoldedReplies::All,
        );
        let (input, _open) = turn_process_input(
            &spec,
            Some(&location),
            Some(&presentation),
            &policy,
            &ChatStoreState::default(),
        );
        assert_eq!(input.start_time_ms, Some(1_000));
        assert_eq!(input.end_time_ms, Some(49_000));
        assert_eq!(
            input.turn_status,
            Some(crate::units::u115a::model::TurnStatus::Closed)
        );
        let content =
            crate::units::u126a::turn_process_view::turn_process_footer_content(&input, Locale::En)
                .expect("closed footer");
        assert_eq!(content.text(), "Completed in 48s");
    }

    #[test]
    fn projected_stopped_and_failed_turns_drive_replacement_footer_input() {
        let spec = turn_process_spec();
        let location = stale_open_location();
        let policy = presentation_policy_for(
            TranscriptViewMode::Detailed,
            CollapseTiming::Completion,
            FoldedReplies::All,
        );
        for (reason, expected) in [
            (
                crate::units::u115a::model::TurnEndReason::Aborted,
                "Stopped",
            ),
            (
                crate::units::u115a::model::TurnEndReason::Interrupted,
                "Stopped",
            ),
            (crate::units::u115a::model::TurnEndReason::Error, "Failed"),
        ] {
            let presentation = projected_process(
                &spec,
                crate::units::u115a::model::TurnStatus::Closed,
                Some(reason),
            );
            let (input, _open) = turn_process_input(
                &spec,
                Some(&location),
                Some(&presentation),
                &policy,
                &ChatStoreState::default(),
            );
            let content = crate::units::u126a::turn_process_view::turn_process_footer_content(
                &input,
                Locale::En,
            )
            .expect("closed footer");
            assert_eq!(content.text(), expected);
            assert!(content.duration_parts.is_empty());
        }
    }

    #[test]
    fn closed_process_titles_follow_shared_prefix_and_more_rules() {
        let mut group = GroupSnapshot {
            key: "g".into(),
            members: Vec::new(),
            data: crate::units::u115a::model::ProcessGroupData {
                turn: 1,
                closed: true,
                summary: crate::units::u115a::model::ProcessActivitySummary {
                    counts: vec![
                        crate::units::u115a::model::ProcessActivityCount {
                            kind: ProcessActivity::Read,
                            count: 2,
                        },
                        crate::units::u115a::model::ProcessActivityCount {
                            kind: ProcessActivity::Search,
                            count: 1,
                        },
                    ],
                    running: None,
                    running_detail: String::new(),
                    preparing: false,
                },
            },
        };
        assert_eq!(
            process_summary_text(&group, true, Locale::En),
            "Read files and searched code"
        );
        group
            .data
            .summary
            .counts
            .push(crate::units::u115a::model::ProcessActivityCount {
                kind: ProcessActivity::Edit,
                count: 1,
            });
        group
            .data
            .summary
            .counts
            .push(crate::units::u115a::model::ProcessActivityCount {
                kind: ProcessActivity::Commands,
                count: 1,
            });
        assert_eq!(
            process_summary_text(&group, true, Locale::En),
            "Read files, searched code, edited files, etc."
        );
    }
}
