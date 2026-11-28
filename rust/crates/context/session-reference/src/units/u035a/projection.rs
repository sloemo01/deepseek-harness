//! Current-surface projection and byte-bounded rendering.

use crate::units::u035a::serialization::stringify_tag_safe_json;
use crate::units::u035a::types::{ReferencedConversationItem, SessionId, SessionSurfaceSnapshot};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone)]
struct ProjectedItem {
    role: String,
    text: String,
    checkpoint: bool,
    original_text: String,
    omitted_bytes: u64,
}

/// Snapshot data serialized inside the untrusted prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReferencedSessionData {
    pub session_id: SessionId,
    pub label: String,
    pub cwd: Option<String>,
    pub captured_through_seq: Option<u64>,
    pub conversation: Vec<ReferencedConversationItem>,
}

/// Retention facts stored beside the durable context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReferenceRetentionStats {
    pub compacted: bool,
    pub original_messages: u64,
    pub retained_messages: u64,
    pub omitted_messages: u64,
    pub omitted_bytes: u64,
    pub truncated: bool,
}

/// Complete result of fitting one source projection.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedReferencedSession {
    pub data: ReferencedSessionData,
    pub full_data: ReferencedSessionData,
    pub stats: ReferenceRetentionStats,
}

fn extract_text_content_value(content: &Value, separator: &str) -> String {
    let Some(blocks) = content.as_array() else {
        return String::new();
    };
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(separator)
}

fn is_compact_checkpoint_source(source: &Value) -> bool {
    source.get("kind").and_then(Value::as_str) == Some("compact-checkpoint")
}

/// Project current user/assistant conversation while excluding tools,
/// reasoning, and injected context.
fn project_session_conversation(snapshot: &SessionSurfaceSnapshot) -> Vec<ProjectedItem> {
    let mut conversation = Vec::new();
    for event in &snapshot.events {
        match event.kind.as_str() {
            "user/message" => {
                let source = event.data.get("source").unwrap_or(&Value::Null);
                let checkpoint = is_compact_checkpoint_source(source);
                if !checkpoint && source.get("kind").and_then(Value::as_str) != Some("user") {
                    continue;
                }
                let text = extract_text_content_value(
                    event.data.get("content").unwrap_or(&Value::Null),
                    "\n",
                );
                if !text.is_empty() {
                    conversation.push(ProjectedItem {
                        role: "user".to_owned(),
                        text: text.clone(),
                        checkpoint,
                        original_text: text,
                        omitted_bytes: 0,
                    });
                }
            }
            "assistant/message" => {
                let content = event
                    .data
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .unwrap_or(&Value::Null);
                let text = extract_text_content_value(content, "\n");
                if !text.is_empty() {
                    conversation.push(ProjectedItem {
                        role: "assistant".to_owned(),
                        text: text.clone(),
                        checkpoint: false,
                        original_text: text,
                        omitted_bytes: 0,
                    });
                }
            }
            "developer/message" | "system/message" | "tool/result" => {}
            _ => {}
        }
    }
    conversation
}

fn utf8_len(text: &str) -> usize {
    text.as_bytes().len()
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

/// One-string equivalent of `TextRetainer({ kind: 'headTail' })` over valid
/// UTF-8. It returns retained text plus the exact count of omitted UTF-8 bytes,
/// including partial-codepoint bytes cut away at either boundary.
fn retain_head_tail(text: &str, head_bytes: usize, tail_bytes: usize) -> (String, u64) {
    let total = text.len();
    let prefix_len = total.min(head_bytes);
    let suffix_len = (total - prefix_len).min(tail_bytes);
    if prefix_len + suffix_len == total {
        return (text.to_owned(), 0);
    }

    let prefix_end = floor_char_boundary(text, prefix_len);
    let suffix_start = ceil_char_boundary(text, total - suffix_len);
    let mut retained = String::with_capacity(prefix_end + (total - suffix_start));
    retained.push_str(&text[..prefix_end]);
    retained.push_str(&text[suffix_start..]);
    let omitted = total - prefix_end - (total - suffix_start);
    (retained, omitted as u64)
}

fn truncate_with_notice(text: &str, max_output_bytes: usize) -> (String, u64) {
    if utf8_len(text) <= max_output_bytes {
        return (text.to_owned(), 0);
    }
    let mut low = 0usize;
    let mut high = max_output_bytes;
    let mut best = (String::new(), utf8_len(text) as u64);
    while low <= high {
        let retained_bytes = low + (high - low) / 2;
        let head_bytes = retained_bytes.div_ceil(2);
        let tail_bytes = retained_bytes / 2;
        let (retained, omitted) = retain_head_tail(text, head_bytes, tail_bytes);
        let candidate = format!("{retained}\n[… omitted {omitted} UTF-8 bytes …]");
        if utf8_len(&candidate) <= max_output_bytes {
            best = (candidate, omitted);
            low = retained_bytes + 1;
        } else {
            if retained_bytes == 0 {
                break;
            }
            high = retained_bytes - 1;
        }
    }
    best
}

fn data_for(
    snapshot: &SessionSurfaceSnapshot,
    label: &str,
    retained: &[ProjectedItem],
) -> ReferencedSessionData {
    ReferencedSessionData {
        session_id: snapshot.session.id.clone(),
        label: label.to_owned(),
        cwd: snapshot.session.cwd.clone(),
        captured_through_seq: snapshot.captured_through_seq,
        conversation: retained
            .iter()
            .map(|item| ReferencedConversationItem {
                role: item.role.clone(),
                text: item.text.clone(),
            })
            .collect(),
    }
}

fn rendered_size(data: &ReferencedSessionData) -> usize {
    stringify_tag_safe_json(data)
        .expect("referenced session data is JSON-serializable")
        .as_bytes()
        .len()
}

/// Fit one projected snapshot into an exact rendered JSON-object byte cap.
/// Returns `None` when fixed data cannot fit.
pub fn retain_referenced_session(
    snapshot: &SessionSurfaceSnapshot,
    label: &str,
    max_bytes: usize,
) -> Option<RetainedReferencedSession> {
    let original = project_session_conversation(snapshot);
    let mut retained = original.clone();
    let mut omitted_messages = 0u64;
    let mut dropped_omitted_bytes = 0u64;

    while rendered_size(&data_for(snapshot, label, &retained)) > max_bytes {
        let newest_index = retained.len().saturating_sub(1);
        let drop_index = retained
            .iter()
            .enumerate()
            .position(|(index, item)| !item.checkpoint && index != newest_index);
        let Some(drop_index) = drop_index else {
            break;
        };
        let removed = retained.remove(drop_index);
        omitted_messages += 1;
        dropped_omitted_bytes += utf8_len(&removed.original_text) as u64;
    }

    while rendered_size(&data_for(snapshot, label, &retained)) > max_bytes {
        let mut longest_index = None;
        let mut longest_bytes = 0usize;
        for (index, item) in retained.iter().enumerate() {
            let bytes = utf8_len(&item.text);
            if bytes > longest_bytes {
                longest_bytes = bytes;
                longest_index = Some(index);
            }
        }
        let Some(longest_index) = longest_index else {
            return None;
        };
        if longest_bytes == 0 {
            return None;
        }
        let overflow = rendered_size(&data_for(snapshot, label, &retained)) - max_bytes;
        let target = longest_bytes.saturating_sub(overflow);
        let item = retained[longest_index].clone();
        let (shortened_text, omitted_bytes) = truncate_with_notice(&item.original_text, target);
        if shortened_text == retained[longest_index].text {
            return None;
        }
        retained[longest_index] = ProjectedItem {
            text: shortened_text,
            omitted_bytes,
            ..item
        };
    }

    let compacted = original.iter().any(|item| item.checkpoint);
    let retained_omitted_bytes: u64 = retained.iter().map(|item| item.omitted_bytes).sum();
    let omitted_bytes = retained_omitted_bytes + dropped_omitted_bytes;
    Some(RetainedReferencedSession {
        data: data_for(snapshot, label, &retained),
        full_data: data_for(snapshot, label, &original),
        stats: ReferenceRetentionStats {
            compacted,
            original_messages: original.len() as u64,
            retained_messages: retained.len() as u64,
            omitted_messages,
            omitted_bytes,
            truncated: omitted_messages > 0 || omitted_bytes > 0,
        },
    })
}
