//! Native GPUI presentation adapters for context and message rows.
//!
//! The render functions are pure over the platform-neutral models in this unit and
//! explicit facade renderers for seats owned by other migration lanes. Geometry and color
//! constants come from `ContextBody.module.css`, `MessageItem.module.css`, and the Chat
//! view flow rules; no DOM or web-view emulation is involved.

use std::collections::HashSet;
use std::rc::Rc;

use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Transformation, Window, div, px, radians,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing, Locale, icon};

use crate::units::u115a::locale::t;
use crate::units::u115a::model::{
    ChatNode, ChatNodeData, CommandOutcomeKind, CompactionSummaryNode, ContextMessageNode,
    ModelRetryNode, SteeringMessageNode, UserMessageNode,
};
use crate::units::u120b::context::{
    ContextBodyModel, ContextBodyNode, catalog_more_text, context_catalog_replaced_text,
    context_snapshot_supersedes_text, instruction_action_label, recall_counts_text,
    truncated_label, unknown_block_label,
};
use crate::units::u120b::message::{
    DecoratedRow, PreparedUserContent, RetryItemModel, TurnErrorItemModel, content_parts,
    pending_submission_content, pending_submission_is_steering,
    pending_submission_preview_attachments, prepare_user_content, retry_item_model,
    turn_error_item_model, typed_content_parts,
};
use crate::units::u120c::slots::{
    MessageImageLoader, PendingSubmission, UserBeforeKind, UserBeforeOwnerProps, UserContentInput,
};

/// Renderer facade for `conversation.chat.user.content` (owned by the conversation/user-text lane).
pub type UserContentFactory = Rc<dyn Fn(UserContentInput, &App) -> AnyElement>;
/// Renderer facade for the `conversation.chat.user.before` chain.
pub type UserBeforeChain = Rc<dyn Fn(UserBeforeOwnerProps, &App) -> AnyElement>;
/// Renderer facade for `MessageIconActions` (owned by unit u116b).
pub type MessageActionsRenderer = Rc<dyn Fn(MessageActionsInput, &App) -> AnyElement>;
/// Renderer facade for `ContextInjectionRow` (owned by unit u116b).
pub type ContextInjectionRenderer = Rc<dyn Fn(ContextInjectionInput, &App) -> AnyElement>;
/// Renderer facade for `CompactionItem` (owned by unit u116b).
pub type CompactionRenderer = Rc<dyn Fn(CompactionInput, &App) -> AnyElement>;
/// Renderer facade for `CommandStatusRow` (owned by unit u126a).
pub type CommandStatusRenderer = Rc<dyn Fn(CommandStatusInput, &App) -> AnyElement>;

#[derive(Clone)]
pub struct MessageActionsInput {
    pub text: String,
    pub time: Option<u64>,
    pub clock: MessageActionClock,
    pub compact: bool,
    pub locale: Locale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageActionClock {
    Start,
    End,
}

#[derive(Clone)]
pub struct ContextInjectionInput {
    pub content: Vec<crate::units::u115a::model::ContentBlock>,
    pub source: Value,
    pub producer: crate::units::u115a::model::ContextProducerView,
    pub form: Option<String>,
    pub body: ContextBodyModel,
    pub locale: Locale,
}

#[derive(Clone)]
pub struct CompactionInput {
    pub node: CompactionSummaryNode,
    pub open_compaction: Option<Rc<dyn Fn(u64, &mut Window, &mut App)>>,
    pub locale: Locale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandStatusInput {
    pub title: String,
    pub state: CommandStatusState,
    pub summary: String,
    pub body: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStatusState {
    Running,
    Ok,
    Error,
}

fn click(
    id: impl Into<ElementId>,
    element: Div,
    activate: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let key_activate = activate.clone();
    element
        .id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| activate(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key_activate(window, cx);
            }
        })
}

/// JSON stringify + browser truncation semantics for one open JsonBlock body.
pub fn json_block_body(payload: &Value, locale: Locale) -> String {
    let body = dsh_prelude::serde_json::to_string_pretty(payload).unwrap_or_else(|_| "null".into());
    let total = crate::units::u120b::context::utf16_len(&body);
    if total > 20_000 {
        format!(
            "{}\n{}",
            crate::units::u120b::context::utf16_prefix(&body, 20_000),
            truncated_label(total, locale)
        )
    } else {
        body
    }
}

/// Native `JsonBlock`: 12/18 toggle, 4px root gap, 200px capped code surface.
pub fn json_block_view(
    id: ElementId,
    label: String,
    payload: Value,
    open: bool,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut root = div().flex().flex_col().my(px(4.0)).min_w_0();
    let marker = if open { "▾" } else { "▸" };
    root = root.child(click(
        id.clone(),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_secondary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(format!("{marker} {label}")),
        on_toggle,
        cx,
    ));
    if open {
        root = root.child(
            div()
                .id(ElementId::Name(format!("{id:?}-body").into()))
                .mt(px(4.0))
                .p(px(8.0))
                .max_h(px(200.0))
                .overflow_y_scroll()
                .bg(p.alias_markdown_code_block)
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .rounded(px(10.0))
                .font_family(cx.theme().typography.code_family.clone())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_primary)
                .child(json_block_body(&payload, locale)),
        );
    }
    root.into_any_element()
}

/// Render the semantic context tree with exact ContextBody geometry. JSON block open
/// identity is the semantic node's index in the body tree.
pub fn context_body_view(
    model: &ContextBodyModel,
    open_json_blocks: &HashSet<usize>,
    toggle_json_block: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let code_family = cx.theme().typography.code_family.clone();
    let mut root = div()
        .flex()
        .flex_col()
        .min_w_0()
        .font_family(code_family)
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(p.alias_label_tertiary);
    for (index, node) in model.nodes.iter().enumerate() {
        match node {
            ContextBodyNode::ModelText(text) => {
                root = root.child(
                    div()
                        .text_color(p.alias_label_secondary)
                        .whitespace_normal()
                        .child(text.clone()),
                );
            }
            ContextBodyNode::UnknownBlock(payload) => {
                let toggle = toggle_json_block.clone();
                root = root.child(json_block_view(
                    ElementId::Name(format!("context-json-{index}").into()),
                    unknown_block_label(locale),
                    payload.clone(),
                    open_json_blocks.contains(&index),
                    Rc::new(move |window, cx| toggle(index, window, cx)),
                    locale,
                    cx,
                ));
            }
            ContextBodyNode::SourceFields(rows) => {
                root = root.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .mt(px(8.0))
                        .pt(px(8.0))
                        .border_t(px(0.5))
                        .border_color(p.alias_border_l2)
                        .children(rows.iter().map(|row| {
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_none()
                                        .min_w(px(96.0))
                                        .text_color(p.alias_label_caption)
                                        .child(row.key.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(p.alias_label_tertiary)
                                        .child(row.value.clone()),
                                )
                        })),
                );
            }
            ContextBodyNode::InstructionFiles { changes, baseline } => {
                root = root.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.0))
                        .mb(px(8.0))
                        .children(changes.iter().map(|change| {
                            div()
                                .flex()
                                .flex_row()
                                .items_baseline()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_color(p.alias_label_secondary)
                                        .child(change.path.clone()),
                                )
                                .child(div().text_color(p.alias_label_caption).child(
                                    instruction_action_label(change.action, *baseline, locale),
                                ))
                        })),
                );
            }
            ContextBodyNode::CatalogUpdateNotice => {
                root = root.child(
                    div()
                        .mb(px(6.0))
                        .text_color(p.alias_label_caption)
                        .child(context_catalog_replaced_text(locale)),
                );
            }
            ContextBodyNode::CatalogEntries(entries) => {
                root = root.child(div().flex().flex_col().gap(px(4.0)).children(
                    entries.iter().map(|entry| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(p.alias_label_secondary)
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(p.alias_label_tertiary)
                                    .child(entry.description.clone()),
                            )
                    }),
                ));
            }
            ContextBodyNode::CatalogEntriesTruncated { count } => {
                root = root.child(
                    div()
                        .mt(px(6.0))
                        .text_color(p.alias_label_caption)
                        .child(catalog_more_text(*count, locale)),
                );
            }
            ContextBodyNode::SnapshotSupersedesNotice => {
                root = root.child(
                    div()
                        .mb(px(6.0))
                        .text_color(p.alias_label_caption)
                        .child(context_snapshot_supersedes_text(locale)),
                );
            }
            ContextBodyNode::SnapshotSections(sections) => {
                root = root.child(div().flex().flex_col().gap(px(8.0)).children(
                    sections.iter().map(|section| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(p.alias_label_caption)
                                    .child(section.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(p.alias_label_secondary)
                                    .whitespace_normal()
                                    .child(crate::units::u120b::context::bounded_text(
                                        &section.text,
                                        locale,
                                    )),
                            )
                    }),
                ));
            }
            ContextBodyNode::RelaySender { text, .. } => {
                root = root.child(
                    div()
                        .mb(px(6.0))
                        .text_color(p.alias_label_caption)
                        .child(text.clone()),
                );
            }
            ContextBodyNode::RecallSessions(sessions) => {
                root = root.child(div().flex().flex_col().gap(px(2.0)).mb(px(8.0)).children(
                    sessions.iter().map(|session| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(p.alias_label_secondary)
                                    .child(session.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(p.alias_label_caption)
                                    .child(recall_counts_text(session, locale)),
                            )
                            .when(session.truncated, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_color(p.alias_label_caption)
                                        .child(t(locale, "message.context.recall.truncated")),
                                )
                            })
                    }),
                ));
            }
        }
    }
    root.into_any_element()
}

fn state_dot(error: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let color = if error {
        p.alias_state_error_primary
    } else {
        p.alias_state_warn_primary
    };
    div()
        .flex_none()
        .size(px(10.0))
        .child(div().absolute().inset(px(2.0)).rounded_full().bg(color))
        .into_any_element()
}

/// Native retry disclosure. The browser uses `<details>`; native integration supplies
/// `open` and the toggle callback, preserving the same geometry and copy.
pub fn model_retry_item_view(
    node: &ModelRetryNode,
    model: &RetryItemModel,
    open: bool,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(if model.active {
            p.alias_label_deep_diving
        } else {
            p.alias_label_tertiary
        });
    let chevron_rotation: f32 = if open { 0.0 } else { -90.0 };
    root = root.child(click(
        ElementId::Name(format!("retry-{}-{}", node.turn, node.seq).into()),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .hover(move |s| s.text_color(p.alias_label_secondary))
            .child(div().min_w_0().child(model.status.clone()))
            .child(
                div()
                    .flex_none()
                    .w(px(8.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        dsh_ui_prelude::gpui::svg()
                            .path(dsh_ui_prelude::icons::icon_asset_path(
                                "chevron-down-outline",
                                dsh_ui_prelude::icons::IconWeight::Regular,
                            ))
                            .size(px(6.0))
                            .text_color(p.alias_label_tertiary)
                            .with_transformation(Transformation::rotate(radians(
                                chevron_rotation.to_radians(),
                            ))),
                    ),
            ),
        on_toggle,
        cx,
    ));
    if open {
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .mt(px(3.0))
                .pl(px(14.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(p.alias_label_secondary)
                                .child(t(locale, "message.retry.delay")),
                        )
                        .child(model.delay.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(p.alias_label_secondary)
                                .child(t(locale, "message.retry.failure")),
                        )
                        .child(model.failure.clone()),
                ),
        );
    }
    root.into_any_element()
}

/// Persistent, turn-positioned feedback for a terminal failure.
pub fn turn_error_item_view(model: &TurnErrorItemModel, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .py(px(2.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .child(div().mt(px(5.0)).child(state_dot(true, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .child(
                    div()
                        .mr(px(6.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_state_error_primary)
                        .child(model.title.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.alias_label_secondary)
                        .child(model.message.clone()),
                ),
        )
        .when_some(model.code.clone(), |row, code| {
            row.child(
                div()
                    .flex_none()
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(code),
            )
        })
        .into_any_element()
}

/// Persistent notice for a turn ended at the output-token cap.
pub fn turn_max_tokens_item_view(locale: Locale, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .py(px(2.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .child(div().mt(px(5.0)).child(state_dot(false, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .child(
                    div()
                        .mr(px(6.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_state_warn_primary)
                        .child(t(locale, "message.maxTokens")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.alias_label_secondary)
                        .child(t(locale, "message.maxTokens.hint")),
                ),
        )
        .into_any_element()
}

/// Exact user stack width rule: `min(content_axis * 0.702, parent * 0.82)`, with the
/// browser fallback axis of 748px when the caller has no Chat column measurement.
pub fn user_stack_max_width(chat_content_width: Option<f32>, parent_width: f32) -> f32 {
    let axis = chat_content_width.unwrap_or(748.0);
    (axis * 0.702).min(parent_width * 0.82)
}

#[derive(Clone)]
pub struct UserStyleBubbleInput {
    pub prepared: PreparedUserContent,
    pub node: DecoratedRow,
    pub pending: bool,
    pub echo: bool,
    pub batch_start: bool,
    pub interactive: bool,
    pub load_image: crate::units::u120c::slots::MessageImageLoader,
    pub chat_content_width: Option<f32>,
    pub parent_width: f32,
}

/// Right-aligned bubble shared by user, steering, pending, and local-echo rows.
pub fn user_style_bubble_view(
    input: UserStyleBubbleInput,
    render_user_before: Option<UserBeforeChain>,
    render_user_content: UserContentFactory,
    render_actions: Option<MessageActionsRenderer>,
    action_time: Option<u64>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let max_width = user_stack_max_width(input.chat_content_width, input.parent_width);
    let mut row = div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.0))
        .min_w_0();
    if let Some(render_before) = render_user_before {
        row = row.child(render_before(
            UserBeforeOwnerProps {
                source: input.node.source.clone(),
                kind: match input.node.kind {
                    crate::units::u120b::message::DecoratedRowKind::User => UserBeforeKind::User,
                    crate::units::u120b::message::DecoratedRowKind::Steering => {
                        UserBeforeKind::Steering
                    }
                },
            },
            cx,
        ));
    }
    let content_input = UserContentInput {
        content: input.prepared.content.clone(),
        load_image: input.load_image.clone(),
        facts: input.prepared.facts.clone(),
        interactive: input.interactive,
        ellipsis: false,
    };
    let mut stack = div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(8.0))
        .min_w_0()
        .max_w(px(max_width))
        .child(render_user_content(content_input, cx));
    if input.pending {
        stack = stack.opacity(0.86);
    }
    row = row.child(stack);
    if let Some(actions) = render_actions {
        row = row.child(actions(
            MessageActionsInput {
                text: input.prepared.content.text.clone(),
                time: action_time,
                clock: MessageActionClock::Start,
                compact: true,
                locale,
            },
            cx,
        ));
    }
    // Echo and batch-start are structural identity markers in DOM. Native ordering consumes
    // these booleans directly; they intentionally do not alter bubble paint.
    let _ = (input.echo, input.batch_start, p);
    row.into_any_element()
}

/// Prepare and render a Host-authoritative pending steering item.
pub fn pending_steering_bubble_view(
    content: &[Value],
    load_image: crate::units::u120c::slots::MessageImageLoader,
    render_user_content: UserContentFactory,
    render_actions: MessageActionsRenderer,
    parent_width: f32,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let prepared =
        prepare_user_content(content_parts(content), None, None, None, Default::default());
    user_style_bubble_view(
        UserStyleBubbleInput {
            prepared,
            node: DecoratedRow {
                kind: crate::units::u120b::message::DecoratedRowKind::User,
                source: Value::Null,
            },
            pending: true,
            echo: false,
            batch_start: false,
            interactive: false,
            load_image,
            chat_content_width: None,
            parent_width,
        },
        None,
        render_user_content,
        Some(render_actions),
        None,
        locale,
        cx,
    )
}

/// Prepare and render one local transcript/steering submission echo.
pub fn pending_submission_bubble_view(
    submission: &PendingSubmission,
    load_image: crate::units::u120c::slots::MessageImageLoader,
    render_user_content: UserContentFactory,
    render_actions: MessageActionsRenderer,
    parent_width: f32,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let content = pending_submission_content(submission);
    let preview = pending_submission_preview_attachments(submission);
    let prepared = prepare_user_content(
        content_parts(&content),
        Some(preview),
        None,
        None,
        Default::default(),
    );
    user_style_bubble_view(
        UserStyleBubbleInput {
            prepared,
            node: DecoratedRow {
                kind: crate::units::u120b::message::DecoratedRowKind::User,
                source: Value::Null,
            },
            pending: pending_submission_is_steering(submission),
            echo: true,
            batch_start: false,
            interactive: false,
            load_image,
            chat_content_width: None,
            parent_width,
        },
        None,
        render_user_content,
        Some(render_actions),
        Some(submission.time),
        locale,
        cx,
    )
}

/// Official durable user/admitted-steering keyed renderer.
pub fn user_message_node_view(
    node_kind: DecoratedRow,
    data: &UserMessageNodeData,
    batch_start: bool,
    render_user_before: Option<UserBeforeChain>,
    load_image: crate::units::u120c::slots::MessageImageLoader,
    render_user_content: UserContentFactory,
    render_actions: MessageActionsRenderer,
    parent_width: f32,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let prepared = prepare_user_content(
        typed_content_parts(data.content()),
        None,
        data.reference_labels().cloned(),
        data.skill_names().cloned(),
        Default::default(),
    );
    user_style_bubble_view(
        UserStyleBubbleInput {
            prepared,
            node: node_kind,
            pending: false,
            echo: false,
            batch_start,
            interactive: true,
            load_image,
            chat_content_width: None,
            parent_width,
        },
        render_user_before,
        render_user_content,
        Some(render_actions),
        Some(data.time()),
        locale,
        cx,
    )
}

/// Common shape of durable user and steering records consumed by the keyed renderer.
pub enum UserMessageNodeData<'a> {
    User(&'a UserMessageNode),
    Steering(&'a SteeringMessageNode),
}

impl UserMessageNodeData<'_> {
    fn content(&self) -> &[crate::units::u115a::model::ContentBlock] {
        match self {
            Self::User(node) => &node.content,
            Self::Steering(node) => &node.content,
        }
    }
    fn reference_labels(&self) -> Option<&Vec<String>> {
        match self {
            Self::User(node) => node.reference_labels.as_ref(),
            Self::Steering(node) => node.reference_labels.as_ref(),
        }
    }
    fn skill_names(&self) -> Option<&Vec<String>> {
        match self {
            Self::User(node) => node.skill_names.as_ref(),
            Self::Steering(node) => node.skill_names.as_ref(),
        }
    }
    fn time(&self) -> u64 {
        match self {
            Self::User(node) => node.time,
            Self::Steering(node) => node.time,
        }
    }
}

/// Injected-context keyed renderer through the owning row facade.
pub fn context_message_node_view(
    data: &ContextMessageNode,
    body: ContextBodyModel,
    renderer: ContextInjectionRenderer,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    renderer(
        ContextInjectionInput {
            content: data.content.clone(),
            source: data.source.clone(),
            producer: data.producer.clone(),
            form: data.form.clone(),
            body,
            locale,
        },
        cx,
    )
}

/// Automatic compaction keyed renderer, including the progress-row discrimination.
pub fn compaction_node_view(
    data: &ChatNodeData,
    compaction_renderer: CompactionRenderer,
    command_renderer: CommandStatusRenderer,
    open_compaction: Option<Rc<dyn Fn(u64, &mut Window, &mut App)>>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    match data {
        ChatNodeData::Compaction(node) => compaction_renderer(
            CompactionInput {
                node: node.clone(),
                open_compaction,
                locale,
            },
            cx,
        ),
        ChatNodeData::ManualCompaction(manual) => {
            let input = match manual.command.outcome.as_ref() {
                None => CommandStatusInput {
                    title: t(locale, "message.compaction.commandTitle"),
                    state: CommandStatusState::Running,
                    summary: t(locale, "message.compaction.running"),
                    body: None,
                },
                Some(outcome) => {
                    let error = (outcome.kind == CommandOutcomeKind::Error)
                        .then(|| outcome.text.clone().unwrap_or_default());
                    CommandStatusInput {
                        title: t(locale, "message.compaction.commandTitle"),
                        state: if error.is_some() {
                            CommandStatusState::Error
                        } else {
                            CommandStatusState::Ok
                        },
                        summary: error.clone().unwrap_or_else(|| t(locale, "command.done")),
                        body: error.filter(|text| text.contains('\n')),
                    }
                }
            };
            command_renderer(input, cx)
        }
        _ => div().into_any_element(),
    }
}

/// Divider between a forked Session's inherited history and its own messages.
pub fn inherited_history_node_view(locale: Locale, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let line = || {
        div()
            .flex_1()
            .min_w(px(16.0))
            .h(px(0.5))
            .bg(p.alias_border_l2)
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .pt(px(2.0))
        .pb(px(20.0))
        .child(line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .text_color(p.alias_label_tertiary)
                .child(icon("branch-outline").size(14.0))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .line_height(px(24.0))
                        .child(t(locale, "message.inheritedHistory")),
                ),
        )
        .child(line())
        .into_any_element()
}

/// Explicit unknown-surface keyed renderer.
pub fn unknown_node_view(
    event_type: &str,
    payload: &Value,
    open: bool,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    div()
        .py(px(2.0))
        .child(json_block_view(
            ElementId::Name(format!("unknown-surface-{event_type}").into()),
            crate::units::u115a::locale::t_with(
                locale,
                "message.unknownSurface",
                &[("type", event_type.to_owned())],
            ),
            payload.clone(),
            open,
            on_toggle,
            locale,
            cx,
        ))
        .into_any_element()
}

/// Dispatch one keyed node to the exact renderer exported by `MessageItem.tsx`.
pub fn message_item_node_view(
    node: &ChatNode,
    facades: MessageItemFacades,
    parent_width: f32,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    match &node.data {
        ChatNodeData::User(data) => {
            let (Some(content), Some(actions), Some(load_image)) =
                (facades.user_content, facades.actions, facades.load_image)
            else {
                return div().into_any_element();
            };
            user_message_node_view(
                DecoratedRow {
                    kind: crate::units::u120b::message::DecoratedRowKind::User,
                    source: data.source.clone(),
                },
                &UserMessageNodeData::User(data),
                false,
                facades.user_before,
                load_image,
                content,
                actions,
                parent_width,
                locale,
                cx,
            )
        }
        ChatNodeData::Steering(data) => {
            let (Some(content), Some(actions), Some(load_image)) =
                (facades.user_content, facades.actions, facades.load_image)
            else {
                return div().into_any_element();
            };
            let batch_start = facades
                .steering_batch_start
                .as_ref()
                .is_some_and(|selector| selector(data));
            user_message_node_view(
                DecoratedRow {
                    kind: crate::units::u120b::message::DecoratedRowKind::Steering,
                    source: data.source.clone(),
                },
                &UserMessageNodeData::Steering(data),
                batch_start,
                // The source chain seat is declared only by the keyed `user` entry;
                // steering rows use the shared bubble renderer but receive no seat.
                None,
                load_image,
                content,
                actions,
                parent_width,
                locale,
                cx,
            )
        }
        ChatNodeData::ModelRetry(data) => {
            let model = retry_item_model(
                &data.current,
                data.current.retry_state == crate::units::u115a::model::RetryState::Scheduled,
                facades.retry_remaining_seconds.unwrap_or_else(|| {
                    crate::units::u120b::message::retry_seconds(data.current.delay_ms as f64)
                }),
                locale,
            );
            model_retry_item_view(
                &data.current,
                &model,
                facades.retry_open,
                facades
                    .toggle_retry
                    .clone()
                    .unwrap_or_else(|| Rc::new(|_, _| {})),
                locale,
                cx,
            )
        }
        ChatNodeData::TurnError(data) => {
            turn_error_item_view(&turn_error_item_model(data, locale), cx)
        }
        ChatNodeData::TurnMaxTokens(_) => turn_max_tokens_item_view(locale, cx),
        ChatNodeData::InheritedHistory(_) => inherited_history_node_view(locale, cx),
        ChatNodeData::Unknown(data) => unknown_node_view(
            &data.event_type,
            &data.data,
            facades.unknown_open,
            facades
                .toggle_unknown
                .clone()
                .unwrap_or_else(|| Rc::new(|_, _| {})),
            locale,
            cx,
        ),
        ChatNodeData::Context(data) => {
            let body = crate::units::u120b::context::context_body(
                data.form.as_deref(),
                &data.content,
                &data.source,
                locale,
            );
            if let Some(renderer) = facades.context_renderer {
                context_message_node_view(data, body, renderer, locale, cx)
            } else {
                context_body_view(&body, &HashSet::new(), Rc::new(|_, _, _| {}), locale, cx)
            }
        }
        data @ (ChatNodeData::Compaction(_) | ChatNodeData::ManualCompaction(_)) => {
            let (Some(compaction), Some(command)) =
                (facades.compaction_renderer, facades.command_renderer)
            else {
                return div().into_any_element();
            };
            compaction_node_view(
                data,
                compaction,
                command,
                facades.open_compaction,
                locale,
                cx,
            )
        }
        _ => div().into_any_element(),
    }
}

/// Optional cross-lane occupants used by the keyed dispatcher. Missing seats render the
/// same absence the browser slot system renders when no occupant is registered.
#[derive(Clone, Default)]
pub struct MessageItemFacades {
    pub user_content: Option<UserContentFactory>,
    pub user_before: Option<UserBeforeChain>,
    /// Narrow cross-lane selector for the steering model's `batchStart` fact. The
    /// currently migrated u115a model does not carry that field, so integration can
    /// supply the authoritative projection here without this unit editing u115a.
    pub steering_batch_start:
        Option<Rc<dyn Fn(&crate::units::u115a::model::SteeringMessageNode) -> bool>>,
    pub actions: Option<MessageActionsRenderer>,
    pub context_renderer: Option<ContextInjectionRenderer>,
    pub compaction_renderer: Option<CompactionRenderer>,
    pub command_renderer: Option<CommandStatusRenderer>,
    pub load_image: Option<MessageImageLoader>,
    pub open_compaction: Option<Rc<dyn Fn(u64, &mut Window, &mut App)>>,
    /// Remaining active-retry countdown computed from the row's first-render clock.
    /// Integration updates it every 250ms until one second; absent means the inactive
    /// scheduled value, which is also the correct first render before clock ownership lands.
    pub retry_remaining_seconds: Option<f64>,
    pub retry_open: bool,
    pub unknown_open: bool,
    pub toggle_retry: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub toggle_unknown: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_stack_width_uses_axis_share_capped_by_parent_share() {
        assert_eq!(user_stack_max_width(None, 748.0), 525.096);
        assert_eq!(user_stack_max_width(Some(1_000.0), 800.0), 656.0);
    }

    #[test]
    fn json_block_body_pretty_prints_and_truncates() {
        let body = json_block_body(&dsh_prelude::serde_json::json!({"a":[1,true]}), Locale::En);
        assert!(body.contains("\n  \"a\": ["));
        let long = dsh_prelude::serde_json::Value::String("x".repeat(21_000));
        assert!(json_block_body(&long, Locale::En).contains("characters total"));
    }
}
