//! Assistant node derivation and Markdown-row planning.
//!
//! This is the canonical `u115a` implementation; `u116b` keeps only
//! compatibility exports for pre-consolidation import paths.

use dsh_ui_prelude::gpui::prelude::*;
use std::rc::Rc;

use dsh_prelude::serde_json::{self, Value};
use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u115a::locale::t;
use crate::units::u115a::markdown_view::{MarkdownLinkHandler, markdown_document};
use crate::units::u115a::model::{
    AssistantBlock, AssistantChatData, ConversationLocation, TurnProcessChatData, TurnStatus,
    TurnTailChatData,
};
use crate::units::u116b::controls::RowCallback;
use crate::units::u116b::reasoning::{reasoning_row_model, render_reasoning_row};

fn windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || windows_style_path(path)
}

fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 15) as usize] as char);
        }
    }
    encoded
}

fn decode_uri_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return None;
        }
        let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
        let byte = u8::from_str_radix(hex, 16).ok()?;
        decoded.push(byte);
        index += 3;
    }
    String::from_utf8(decoded).ok()
}

fn join_url(base: &str, relative: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{relative}")
    } else if let Some(scheme) = base.find("://") {
        let after_scheme = scheme + 3;
        match base[after_scheme..].rfind('/') {
            Some(slash) => format!("{}{relative}", &base[..after_scheme + slash + 1]),
            None => format!("{base}/{relative}"),
        }
    } else {
        format!("{base}/{relative}")
    }
}

/// Address a decoded absolute file path through the authenticated file route.
pub fn file_media_url(base: &str, path: &str) -> Option<String> {
    let supported_base = base.starts_with("http:")
        || base.starts_with("https:")
        || base.starts_with("dsh-app://app/");
    if !supported_base
        || !is_absolute_workspace_path(path)
        || path.starts_with("//")
        || path.starts_with("\\\\")
        || path.chars().any(|ch| ch.is_control() || ch == '\u{7f}')
    {
        return None;
    }
    Some(join_url(
        base,
        &format!("api/file?path={}", encode_uri_component(path)),
    ))
}

/// Standalone image destination resolution: strip query/fragment, decode URL
/// escapes once, then route only supported absolute local paths.
pub fn local_path_media_url(base: &str, value: &str) -> Option<String> {
    let cut = value
        .find(|ch| ch == '?' || ch == '#')
        .unwrap_or(value.len());
    let path = decode_uri_component(&value[..cut])?;
    file_media_url(base, &path)
}

/// Turn-process facts used by assistant reasoning folding.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantTurnProcessInput {
    pub spec: TurnProcessChatData,
    pub foldable: bool,
    pub open: bool,
}

/// Derived owner identity and reasoning visibility for `AssistantNodeView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantNodeDerivation {
    pub closing_owner_turn: Option<u32>,
    pub closing_owner_seq: Option<u64>,
    pub reasoning_hidden: bool,
}

/// Apply the keyed renderer's closing-owner and folded-process decisions.
pub fn derive_assistant_node(
    data: &AssistantChatData,
    location: &ConversationLocation,
    tail: Option<&TurnTailChatData>,
    turn_process: Option<&AssistantTurnProcessInput>,
    group_part: Option<&str>,
    folded_replies_all: bool,
) -> AssistantNodeDerivation {
    let turn_context = location.turn_context();
    let final_node = data.final_node.as_ref();
    let owner = match final_node {
        Some(final_node)
            if turn_context.is_some_and(|turn| turn.status == TurnStatus::Closed)
                && tail
                    .and_then(|tail| tail.closing.as_ref())
                    .and_then(|closing| closing.final_node.as_ref())
                    .is_some_and(|tail_final| tail_final.seq == final_node.seq) =>
        {
            Some((
                turn_context.map(|turn| turn.turn).unwrap_or(data.turn),
                final_node.seq,
            ))
        }
        _ => None,
    };
    let reasoning_hidden = turn_process.is_some_and(|process| {
        process.foldable
            && if folded_replies_all {
                group_part != Some("reasoning")
            } else {
                process.spec.answer_step == Some(data.step) && process.spec.inline_reasoning
            }
            && !process.open
    });
    AssistantNodeDerivation {
        closing_owner_turn: owner.map(|(turn, _)| turn),
        closing_owner_seq: owner.map(|(_, seq)| seq),
        reasoning_hidden,
    }
}

/// Exact status-derived inputs passed from `AssistantNodeView` into the
/// Markdown row. `textInteractionSource` is available only to settled durable
/// assistant messages, not partials or interrupted fragments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssistantMarkdownFlags {
    pub streaming: bool,
    pub interrupted: bool,
    pub text_interaction_source: bool,
}

pub fn assistant_markdown_flags(data: &AssistantChatData) -> AssistantMarkdownFlags {
    AssistantMarkdownFlags {
        streaming: data.status == crate::units::u115a::model::AssistantStatus::Running,
        interrupted: data.status == crate::units::u115a::model::AssistantStatus::Interrupted,
        text_interaction_source: data.status
            == crate::units::u115a::model::AssistantStatus::Settled
            && data
                .final_node
                .as_ref()
                .is_some_and(|node| node.message_id.is_some()),
    }
}

/// Context-menu target produced for a prose file mention. Path resolution is
/// deliberately synchronous and total because the source resolve callback owns
/// Session-directory normalization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTriggerTarget {
    pub session_id: String,
    pub path: String,
}

pub fn file_trigger_target(
    session_id: impl Into<String>,
    recorded_path: &str,
    resolve_file_path: impl FnOnce(&str) -> String,
) -> FileTriggerTarget {
    FileTriggerTarget {
        session_id: session_id.into(),
        path: resolve_file_path(recorded_path),
    }
}

/// Visible rows in AssistantMarkdown after group-part filtering, empty
/// reasoning omission, Tool-head grouping, and consecutive-image coalescing.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantMarkdownItem {
    Text {
        index: usize,
        text: String,
    },
    Reasoning {
        index: usize,
        text: String,
        running: bool,
    },
    ImageGroup {
        first_index: usize,
        attachments: Vec<Value>,
    },
    Unknown {
        index: usize,
        block: Value,
    },
}

/// Build the exact item sequence; Tool-call heads are grouped elsewhere and a
/// shell containing only them is not rendered at all.
pub fn assistant_markdown_items(
    blocks: &[AssistantBlock],
    streaming: bool,
    interrupted: bool,
    group_part: Option<&str>,
) -> Option<Vec<AssistantMarkdownItem>> {
    let has_visible = streaming
        || interrupted
        || blocks
            .iter()
            .any(|block| !matches!(block, AssistantBlock::ToolCall { .. }));
    if !has_visible {
        return None;
    }
    let last = blocks.len().saturating_sub(1);
    let mut items = Vec::new();
    let mut index = 0usize;
    while index < blocks.len() {
        let block = &blocks[index];
        let reasoning = matches!(block, AssistantBlock::Reasoning { .. });
        if group_part == Some("reasoning") && !reasoning {
            index += 1;
            continue;
        }
        if group_part == Some("response") && reasoning {
            index += 1;
            continue;
        }
        match block {
            AssistantBlock::Text { text } => items.push(AssistantMarkdownItem::Text {
                index,
                text: text.clone(),
            }),
            AssistantBlock::Reasoning { text } => {
                if !text.trim().is_empty() {
                    items.push(AssistantMarkdownItem::Reasoning {
                        index,
                        text: text.clone(),
                        running: streaming && index == last,
                    });
                }
            }
            AssistantBlock::Image { attachment } => {
                let first_index = index;
                let mut attachments = vec![attachment.clone()];
                while index + 1 < blocks.len() {
                    let AssistantBlock::Image { attachment: next } = &blocks[index + 1] else {
                        break;
                    };
                    attachments.push(next.clone());
                    index += 1;
                }
                items.push(AssistantMarkdownItem::ImageGroup {
                    first_index,
                    attachments,
                });
            }
            AssistantBlock::ToolCall { .. } => {}
            AssistantBlock::Other { block } => items.push(AssistantMarkdownItem::Unknown {
                index,
                block: block.clone(),
            }),
        }
        index += 1;
    }
    Some(items)
}

/// Whether the interrupted marker is visible for this business portion.
pub fn interrupted_marker_visible(
    blocks: &[AssistantBlock],
    group_part: Option<&str>,
    interrupted: bool,
) -> bool {
    interrupted
        && (group_part.is_none()
            || group_part == Some("response")
            || !blocks.iter().any(|block| {
                !matches!(
                    block,
                    AssistantBlock::Reasoning { .. } | AssistantBlock::ToolCall { .. }
                )
            }))
}

/// Render the assistant body using the migration crate's native Markdown and
/// the exact reasoning row from this unit. `render_images` is the integration
/// binding for `conversation.chat.message.images`; grouping/key identity stays
/// here even though the gallery component is slot-owned.
pub fn render_assistant_markdown(
    key: &str,
    blocks: &[AssistantBlock],
    streaming: bool,
    interrupted: bool,
    group_part: Option<&str>,
    reasoning_hidden: bool,
    settled_reasoning_preview: bool,
    reasoning_open: impl Fn(usize) -> bool,
    reasoning_toggle: impl Fn(usize) -> RowCallback,
    render_images: impl Fn(usize, &[Value]) -> AnyElement,
    markdown_links: Option<&MarkdownLinkHandler>,
    content_font_delta: f32,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let Some(items) = assistant_markdown_items(blocks, streaming, interrupted, group_part) else {
        return div().into_any_element();
    };
    let palette = cx.theme().palette;
    let gap = if group_part == Some("reasoning") {
        4.0
    } else {
        16.0
    };
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(gap))
        .min_w_0()
        .text_size(px(14.0 + content_font_delta))
        .line_height(px(24.0 + content_font_delta))
        .text_color(palette.alias_label_primary);
    for item in items {
        match item {
            AssistantMarkdownItem::Text { text, .. } => {
                body = body.child(markdown_document(&text, markdown_links, cx));
            }
            AssistantMarkdownItem::Reasoning {
                index,
                text,
                running,
            } => {
                if !reasoning_hidden {
                    let open = reasoning_open(index);
                    let model = reasoning_row_model(text, running, open, settled_reasoning_preview);
                    body = body.child(render_reasoning_row(
                        &format!("{key}-{index}"),
                        &model,
                        false,
                        None,
                        reasoning_toggle(index),
                        locale,
                        cx,
                    ));
                }
            }
            AssistantMarkdownItem::ImageGroup {
                first_index,
                attachments,
            } => {
                body = body.child(render_images(first_index, &attachments));
            }
            AssistantMarkdownItem::Unknown { block, .. } => {
                body = body.child(
                    div()
                        .rounded(px(6.0))
                        .bg(palette.alias_markdown_code_block)
                        .px(px(8.0))
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(palette.alias_label_tertiary)
                        .child(format!(
                            "{}\n{}",
                            t(locale, "message.unknownBlock"),
                            serde_json::to_string_pretty(&block).unwrap_or_else(|_| "null".into())
                        )),
                );
            }
        }
    }
    if interrupted_marker_visible(blocks, group_part, interrupted) {
        body = body.child(
            div()
                .flex_none()
                .px(px(6.0))
                .rounded(px(6.0))
                .bg(palette.alias_interactive_bg_hover)
                .text_size(px(11.0))
                .line_height(px(18.0))
                .text_color(palette.alias_label_tertiary)
                .child(t(locale, "message.stopped")),
        );
    }
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(body)
        .into_any_element()
}

/// Convenience callback factory for integrations that keep per-block disclosure
/// state in a closure rather than a store.
pub fn rc_reasoning_toggle(toggle: impl Fn(usize) + 'static, index: usize) -> RowCallback {
    Rc::new(move |_, _| toggle(index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{AssistantStatus, TurnContext};

    #[test]
    fn local_media_url_decodes_once_and_encodes_route() {
        assert_eq!(
            local_path_media_url("dsh-app://app/", "/tmp/a%20b.png?x=1"),
            Some("dsh-app://app/api/file?path=%2Ftmp%2Fa%20b.png".into())
        );
        assert_eq!(local_path_media_url("dsh-app://app/", "/tmp/%zz"), None);
        assert_eq!(local_path_media_url("https://x/", "relative"), None);
        assert_eq!(local_path_media_url("https://x/", "//share/file"), None);
    }

    #[test]
    fn consecutive_images_coalesce_by_first_index() {
        let attachment = serde_json::json!({"id":"a"});
        let items = assistant_markdown_items(
            &[
                AssistantBlock::Image {
                    attachment: attachment.clone(),
                },
                AssistantBlock::Image {
                    attachment: attachment.clone(),
                },
                AssistantBlock::text("done"),
            ],
            false,
            false,
            None,
        )
        .unwrap();
        assert!(matches!(
            &items[0],
            AssistantMarkdownItem::ImageGroup { first_index: 0, attachments } if attachments.len() == 2
        ));
    }

    #[test]
    fn reasoning_hiding_matches_folded_reply_rules() {
        let data = AssistantChatData {
            status: AssistantStatus::Running,
            turn: 1,
            step: 2,
            blocks: vec![],
            time: 0,
            usage: None,
            final_node: None,
        };
        let location = ConversationLocation::Turn {
            turn: TurnContext {
                turn: 1,
                status: TurnStatus::Open,
                start_seq: None,
                end_reason: None,
            },
        };
        let process = AssistantTurnProcessInput {
            spec: TurnProcessChatData {
                turn: 1,
                control_anchor_seq: 0,
                process_start_seq: 0,
                answer_anchor_seq: None,
                answer_step: Some(2),
                inline_reasoning: true,
                message_count: 0,
                tool_call_count: 0,
                subagent_count: 0,
                turn_status: None,
                end_reason: None,
                start_time_ms: None,
                end_time_ms: None,
            },
            foldable: true,
            open: false,
        };
        let derived = derive_assistant_node(&data, &location, None, Some(&process), None, false);
        assert!(derived.reasoning_hidden);
        let derived = derive_assistant_node(
            &data,
            &location,
            None,
            Some(&process),
            Some("response"),
            true,
        );
        assert!(derived.reasoning_hidden);
        let derived = derive_assistant_node(
            &data,
            &location,
            None,
            Some(&process),
            Some("reasoning"),
            true,
        );
        assert!(!derived.reasoning_hidden);
    }
}
