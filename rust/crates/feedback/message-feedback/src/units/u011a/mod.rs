//! Migration unit `u011a`: canonical message-feedback projection and mutation policy.
use std::collections::{BTreeMap, HashMap};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::uuid::Uuid;

pub type MessageFeedbackVersion = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeedbackCategory {
    #[serde(rename = "task-result")]
    TaskResult,
    #[serde(rename = "instruction-following")]
    InstructionFollowing,
    #[serde(rename = "product-interaction")]
    ProductInteraction,
    #[serde(rename = "service-stability")]
    ServiceStability,
    #[serde(rename = "resource-cost")]
    ResourceCost,
    #[serde(rename = "security-privacy-permission")]
    SecurityPrivacyPermission,
    #[serde(rename = "other")]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageFeedbackRating {
    Positive,
    Negative,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageFeedbackItem {
    pub message_id: String,
    pub rating: MessageFeedbackRating,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<FeedbackCategory>,
    pub version: MessageFeedbackVersion,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FeedbackLogEvent {
    Put {
        session_id: String,
        item: MessageFeedbackItem,
    },
    Delete {
        session_id: String,
        message_id: String,
    },
    Other(Value),
}

/// Fold put/delete events in first-creation order for exactly one session.
pub fn current_items(session_id: &str, events: &[FeedbackLogEvent]) -> Vec<MessageFeedbackItem> {
    let mut rows = BTreeMap::<usize, MessageFeedbackItem>::new();
    let mut positions = HashMap::<String, usize>::new();
    let mut next = 0usize;
    for event in events {
        match event {
            FeedbackLogEvent::Put {
                session_id: owner,
                item,
            } if owner == session_id => {
                let position = *positions.entry(item.message_id.clone()).or_insert_with(|| {
                    let p = next;
                    next += 1;
                    p
                });
                rows.insert(position, item.clone());
            }
            FeedbackLogEvent::Delete {
                session_id: owner,
                message_id,
            } if owner == session_id => {
                if let Some(position) = positions.get(message_id).copied() {
                    rows.remove(&position);
                }
            }
            _ => {}
        }
    }
    rows.into_values().collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
pub enum MessageFeedbackFailure {
    #[serde(rename = "session-not-found")]
    SessionNotFound {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    #[serde(rename = "target-not-found")]
    TargetNotFound {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "messageId")]
        message_id: String,
    },
    #[serde(rename = "version-conflict")]
    VersionConflict {
        current: Option<MessageFeedbackItem>,
    },
    #[serde(rename = "note-blank")]
    NoteBlank,
    #[serde(rename = "note-too-large")]
    NoteTooLarge {
        #[serde(rename = "maxBytes")]
        max_bytes: usize,
        #[serde(rename = "actualBytes")]
        actual_bytes: usize,
    },
}

/// Validate but preserve a note verbatim; byte length is UTF-8 length in Rust.
pub fn resolve_note(
    note: Option<&str>,
    max_note_bytes: usize,
) -> Result<Option<String>, MessageFeedbackFailure> {
    let Some(note) = note else { return Ok(None) };
    if note.trim().is_empty() {
        return Err(MessageFeedbackFailure::NoteBlank);
    }
    let actual = note.len();
    if actual > max_note_bytes {
        return Err(MessageFeedbackFailure::NoteTooLarge {
            max_bytes: max_note_bytes,
            actual_bytes: actual,
        });
    }
    Ok(Some(note.to_owned()))
}

#[derive(Debug, Clone, PartialEq)]
pub enum PutOutcome {
    Failure(MessageFeedbackFailure),
    Unchanged(MessageFeedbackItem),
    Changed {
        item: MessageFeedbackItem,
        event: FeedbackLogEvent,
    },
}

/// Optimistic create/replace semantics: exact no-ops retain their version and
/// append no material event; material mutations replace the version.
pub fn plan_put(
    session_id: &str,
    message_exists: bool,
    existing: Option<&MessageFeedbackItem>,
    message_id: &str,
    rating: MessageFeedbackRating,
    note: Option<String>,
    category: Option<FeedbackCategory>,
    if_version: Option<&str>,
    now_ms: i64,
) -> PutOutcome {
    if !message_exists {
        return PutOutcome::Failure(MessageFeedbackFailure::TargetNotFound {
            session_id: session_id.into(),
            message_id: message_id.into(),
        });
    }
    if if_version != existing.map(|item| item.version.as_str()) {
        return PutOutcome::Failure(MessageFeedbackFailure::VersionConflict {
            current: existing.cloned(),
        });
    }
    if let Some(existing) = existing {
        if existing.rating == rating && existing.note == note && existing.category == category {
            return PutOutcome::Unchanged(existing.clone());
        }
    }
    let item = MessageFeedbackItem {
        message_id: message_id.into(),
        rating,
        note,
        category,
        version: Uuid::new_v4().to_string(),
        created_at: existing.map_or(now_ms, |item| item.created_at),
        updated_at: existing.map_or(now_ms, |item| now_ms.max(item.updated_at)),
    };
    PutOutcome::Changed {
        event: FeedbackLogEvent::Put {
            session_id: session_id.into(),
            item: item.clone(),
        },
        item,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeleteOutcome {
    Failure(MessageFeedbackFailure),
    AbsentNoop,
    Deleted(FeedbackLogEvent),
}

/// Delete is idempotent once absent; existing rows require exact version equality.
pub fn plan_delete(
    session_id: &str,
    existing: Option<&MessageFeedbackItem>,
    message_id: &str,
    if_version: &str,
) -> DeleteOutcome {
    match existing {
        Some(item) if item.version != if_version => {
            DeleteOutcome::Failure(MessageFeedbackFailure::VersionConflict {
                current: existing.cloned(),
            })
        }
        Some(_) => DeleteOutcome::Deleted(FeedbackLogEvent::Delete {
            session_id: session_id.into(),
            message_id: message_id.into(),
        }),
        None => DeleteOutcome::AbsentNoop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notes_use_utf8_bytes_and_stay_verbatim() {
        assert_eq!(
            resolve_note(Some("  x  "), 10).unwrap().as_deref(),
            Some("  x  ")
        );
        assert!(matches!(
            resolve_note(Some("  "), 10),
            Err(MessageFeedbackFailure::NoteBlank)
        ));
        assert!(matches!(
            resolve_note(Some("éé"), 3),
            Err(MessageFeedbackFailure::NoteTooLarge {
                actual_bytes: 4,
                ..
            })
        ));
    }
}
