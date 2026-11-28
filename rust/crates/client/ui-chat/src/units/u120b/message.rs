//! Platform-neutral message row preparation and terminal-notice copy.
//!
//! These functions mirror the non-React logic in `MessageItem.tsx`: content block
//! partitioning, retry countdown arithmetic, failure-copy selection, pending echo
//! conversion, and user-content fact assembly. They deliberately do not know GPUI.

use dsh_prelude::serde_json::{Value, json};
use dsh_ui_prelude::Locale;

use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{ContentBlock, ModelRetryNode, RetryState, TurnErrorNode};
use crate::units::u120c::slots::{
    FileAttachmentRef, ImageAttachmentRef, MessageImageLoader, MessageImagePreview,
    MessageImageSource, PendingSubmission, PendingSubmissionAttachment, PendingSubmissionPlacement,
    UserContentAttachment, UserContentData,
};
use dsh_client_ui_conversation::units::u117a::UserTextFacts;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContentParts {
    pub text: String,
    pub attachments: Vec<UserContentAttachment>,
    pub rest: Vec<Value>,
}

fn image_attachment(value: &Value) -> Option<ImageAttachmentRef> {
    dsh_prelude::serde_json::from_value(value.clone()).ok()
}

fn file_attachment(value: &Value) -> Option<FileAttachmentRef> {
    dsh_prelude::serde_json::from_value(value.clone()).ok()
}

/// Partition raw durable content exactly as `contentParts`: texts join with no separator;
/// image/file blocks preserve display order; every other shape remains visible as extra data.
/// Malformed attachment payloads stay in `rest` because the native attachment contracts are
/// statically typed instead of TypeScript casts.
pub fn content_parts(content: &[Value]) -> ContentParts {
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    let mut rest = Vec::new();
    for block in content {
        let kind = block.get("type").and_then(Value::as_str);
        if kind == Some("text")
            && let Some(text) = block.get("text").and_then(Value::as_str)
        {
            texts.push(text.to_owned());
            continue;
        }
        if kind == Some("image")
            && let Some(attachment) = block.get("attachment").and_then(image_attachment)
        {
            attachments.push(UserContentAttachment::Image {
                image: MessageImageSource::Attachment {
                    attachment,
                    label: None,
                },
            });
            continue;
        }
        if kind == Some("file")
            && let Some(file) = block.get("attachment").and_then(file_attachment)
        {
            attachments.push(UserContentAttachment::File { file });
            continue;
        }
        rest.push(block.clone());
    }
    ContentParts {
        text: texts.join(""),
        attachments,
        rest,
    }
}

/// Typed durable-block convenience wrapper over the raw-block partitioner.
pub fn typed_content_parts(content: &[ContentBlock]) -> ContentParts {
    let raw = content
        .iter()
        .map(|block| dsh_prelude::serde_json::to_value(block).unwrap_or(Value::Null))
        .collect::<Vec<_>>();
    content_parts(&raw)
}

/// Retry display seconds: a positive ceiling, never zero.
pub fn retry_seconds(milliseconds: f64) -> f64 {
    (milliseconds / 1_000.0).ceil().max(1.0)
}

/// Countdown anchor for the active retry row. The browser anchors the host delay to
/// `Date.now()` on first render; native callers pass their monotonic/ephemeral clock in
/// milliseconds and keep only the returned deadline. This deliberately avoids mixing Host
/// event time with render time, exactly as the source comment requires.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetryCountdown {
    pub deadline_ms: f64,
    pub seconds: f64,
}

pub fn retry_countdown_start(now_ms: f64, delay_ms: f64) -> RetryCountdown {
    let deadline_ms = now_ms + delay_ms;
    RetryCountdown {
        deadline_ms,
        seconds: retry_seconds(deadline_ms - now_ms),
    }
}

pub fn retry_countdown_at(deadline_ms: f64, now_ms: f64) -> RetryCountdown {
    RetryCountdown {
        deadline_ms,
        seconds: retry_seconds(deadline_ms - now_ms),
    }
}

/// The browser interval runs at 250ms and clears itself once the displayed remaining
/// count reaches one second.
pub const RETRY_COUNTDOWN_INTERVAL_MS: u64 = 250;
pub fn retry_countdown_running(countdown: RetryCountdown) -> bool {
    countdown.seconds > 1.0
}

/// Provider failure copy selected by stable session-log failure codes.
pub fn failure_message(message: &str, code: Option<&str>, locale: Locale) -> String {
    match code {
        Some("ACCOUNT_SIGNED_OUT") => t(locale, "message.failure.accountSignedOut"),
        Some("INTERRUPTED") => t(locale, "message.failure.interrupted"),
        Some("ACCOUNT_SIGN_IN_REQUIRED") => t(locale, "message.failure.accountSignInRequired"),
        Some("QUOTA" | "ACCOUNT_QUOTA") => t(locale, "message.failure.quota"),
        Some("AUTH") => t(locale, "message.failure.auth"),
        _ => message.to_owned(),
    }
}

impl RetryCountdown {
    pub fn new(first_render_ms: f64, delay_ms: f64) -> Self {
        retry_countdown_start(first_render_ms, delay_ms)
    }

    pub fn remaining(&self, now_ms: f64) -> f64 {
        retry_seconds(self.deadline_ms - now_ms)
    }
}

/// Display-ready retry row facts.
#[derive(Clone, Debug, PartialEq)]
pub struct RetryItemModel {
    pub label: String,
    pub status: String,
    pub delay: String,
    pub failure: String,
    pub active: bool,
    pub seconds: f64,
    pub maximum: String,
}

/// Build the exact copy interpolation inputs for a correlated model retry.
pub fn retry_item_model(
    node: &ModelRetryNode,
    active: bool,
    remaining_seconds: f64,
    locale: Locale,
) -> RetryItemModel {
    let scheduled_seconds = retry_seconds(node.delay_ms as f64);
    let maximum = if node.mode == "normal" {
        node.max_retries.to_string()
    } else {
        "∞".to_owned()
    };
    let label_key = if active {
        "message.retry.active"
    } else {
        match node.retry_state {
            RetryState::Cancelled => "message.retry.cancelled",
            RetryState::Started => "message.retry.started",
            RetryState::Scheduled => "message.retry.scheduled",
        }
    };
    let label = t(locale, label_key);
    let seconds = if active {
        remaining_seconds
    } else {
        scheduled_seconds
    };
    let status = t_with(
        locale,
        "message.retry.status",
        &[
            ("label", label.clone()),
            ("retry", node.retry.to_string()),
            ("maximum", maximum.clone()),
            ("seconds", format_seconds(seconds)),
        ],
    );
    RetryItemModel {
        label,
        status,
        delay: t_with(
            locale,
            "duration.milliseconds",
            &[("milliseconds", node.delay_ms.to_string())],
        ),
        failure: failure_message(&node.failure.message, node.failure.code.as_deref(), locale),
        active,
        seconds,
        maximum,
    }
}

fn format_seconds(seconds: f64) -> String {
    if seconds.fract() == 0.0 {
        format!("{}", seconds as u64)
    } else {
        seconds.to_string()
    }
}

/// Display-ready terminal turn-error facts.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnErrorItemModel {
    pub title: String,
    pub message: String,
    pub code: Option<String>,
}

pub fn turn_error_item_model(node: &TurnErrorNode, locale: Locale) -> TurnErrorItemModel {
    let stopped = matches!(
        node.code.as_deref(),
        Some("ACCOUNT_SIGNED_OUT" | "INTERRUPTED")
    );
    TurnErrorItemModel {
        title: if stopped {
            t(locale, "message.taskStopped")
        } else {
            t(locale, "message.turnError")
        },
        message: failure_message(&node.message, node.code.as_deref(), locale),
        code: node.code.clone().filter(|code| code != "INTERRUPTED"),
    }
}

/// Durable or stand-in row identity consumed by the message-source decoration seat.
#[derive(Clone, Debug, PartialEq)]
pub struct DecoratedRow {
    pub kind: DecoratedRowKind,
    pub source: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoratedRowKind {
    User,
    Steering,
}

pub const UNDECORATED_ROW_SOURCE: Value = Value::Null;

/// Prepared content and transform facts for the shared user/steering bubble.
#[derive(Clone)]
pub struct PreparedUserContent {
    pub content: UserContentData,
    pub facts: UserTextFacts,
}

pub fn prepare_user_content(
    parts: ContentParts,
    preview_attachments: Option<Vec<UserContentAttachment>>,
    reference_labels: Option<Vec<String>>,
    skill_names: Option<Vec<String>>,
    mut input_facts: UserTextFacts,
) -> PreparedUserContent {
    let content = UserContentData {
        text: parts.text,
        attachments: preview_attachments.unwrap_or(parts.attachments),
        extra_blocks: parts.rest,
        reference_labels: reference_labels.clone(),
    };
    if let Some(labels) = reference_labels {
        input_facts.insert(
            "sessionLabels".to_owned(),
            Value::Array(labels.into_iter().map(Value::String).collect()),
        );
    }
    if let Some(names) = skill_names {
        input_facts.insert(
            "skillNames".to_owned(),
            Value::Array(names.into_iter().map(Value::String).collect()),
        );
    }
    PreparedUserContent {
        content,
        facts: input_facts,
    }
}

/// Content blocks represented by one local submission echo.
pub fn pending_submission_content(submission: &PendingSubmission) -> Vec<Value> {
    if submission.text.is_empty() {
        Vec::new()
    } else {
        vec![json!({"type":"text","text":submission.text})]
    }
}

/// Preview/durable attachments replacing the content-derived sequence for a local echo.
pub fn pending_submission_preview_attachments(
    submission: &PendingSubmission,
) -> Vec<UserContentAttachment> {
    submission
        .attachments
        .iter()
        .map(|attachment| match attachment {
            PendingSubmissionAttachment::Image { value } => UserContentAttachment::Image {
                image: MessageImageSource::Preview {
                    preview: MessageImagePreview {
                        url: value.preview_url.clone(),
                        name: value.name.clone(),
                        width: value.width,
                        height: value.height,
                    },
                },
            },
            PendingSubmissionAttachment::File { value } => UserContentAttachment::File {
                file: value.clone(),
            },
        })
        .collect()
}

/// Whether a pending echo uses steering visual language.
pub fn pending_submission_is_steering(submission: &PendingSubmission) -> bool {
    submission.placement == PendingSubmissionPlacement::Steering
}

/// Attachment loader facade passed through row models without coupling logic to GPUI.
pub type UserImageLoader = MessageImageLoader;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{ModelRetryFailure, RetryState};
    use crate::units::u120c::slots::{ImageMediaType, PendingSubmissionImage};

    #[test]
    fn content_parts_join_text_and_keep_attachment_order() {
        let image =
            json!({"attachmentId":"a","mediaType":"image/png","bytes":1,"width":2,"height":3});
        let file = json!({"attachmentId":"f","name":"a.txt","bytes":4});
        let parts = content_parts(&[
            json!({"type":"text","text":"a"}),
            json!({"type":"image","attachment":image}),
            json!({"type":"text","text":"b"}),
            json!({"type":"file","attachment":file}),
            json!({"type":"future","x":1}),
        ]);
        assert_eq!(parts.text, "ab");
        assert_eq!(parts.attachments.len(), 2);
        assert_eq!(parts.rest, vec![json!({"type":"future","x":1})]);
    }

    #[test]
    fn retry_seconds_is_positive_ceiling() {
        assert_eq!(retry_seconds(1_500.0), 2.0);
        assert_eq!(retry_seconds(1_000.0), 1.0);
        assert_eq!(retry_seconds(-20.0), 1.0);
    }

    #[test]
    fn retry_countdown_anchors_to_first_render_clock_and_stops_at_one_second() {
        let countdown = retry_countdown_start(10_000.0, 1_500.0);
        assert_eq!(countdown.deadline_ms, 11_500.0);
        assert_eq!(countdown.seconds, 2.0);
        assert!(retry_countdown_running(countdown));
        let at = retry_countdown_at(countdown.deadline_ms, 10_600.0);
        assert_eq!(at.seconds, 1.0);
        assert!(!retry_countdown_running(at));
        assert_eq!(RETRY_COUNTDOWN_INTERVAL_MS, 250);
    }

    #[test]
    fn failure_codes_replace_provider_copy_exactly() {
        assert_eq!(
            failure_message("raw", Some("AUTH"), Locale::En),
            "API key is invalid"
        );
        assert_eq!(
            failure_message("raw", Some("QUOTA"), Locale::En),
            failure_message("raw", Some("ACCOUNT_QUOTA"), Locale::En)
        );
        assert_eq!(failure_message("raw", Some("OTHER"), Locale::En), "raw");
    }

    #[test]
    fn retry_model_uses_infinity_outside_normal_mode_and_scheduled_seconds_when_inactive() {
        let node = ModelRetryNode {
            seq: 1,
            time: 0,
            turn: 1,
            step: 1,
            retry: 2,
            max_retries: 4,
            mode: "infinite".into(),
            delay_ms: 1_500,
            failure: ModelRetryFailure {
                message: "bad".into(),
                code: None,
            },
            retry_state: RetryState::Cancelled,
        };
        let model = retry_item_model(&node, false, 9.0, Locale::En);
        assert_eq!(model.maximum, "∞");
        assert_eq!(model.seconds, 2.0);
        assert!(model.status.contains('∞'));
    }

    #[test]
    fn facts_receive_session_labels_and_skill_names_without_replacing_input_facts() {
        let mut facts = UserTextFacts::new();
        facts.insert("custom".into(), json!(1));
        let prepared = prepare_user_content(
            ContentParts::default(),
            None,
            Some(vec!["old".into()]),
            Some(vec!["skill".into()]),
            facts,
        );
        assert_eq!(prepared.facts["custom"], json!(1));
        assert_eq!(prepared.facts["sessionLabels"], json!(["old"]));
        assert_eq!(prepared.facts["skillNames"], json!(["skill"]));
    }

    #[test]
    fn pending_echo_content_and_previews_match_submission_shape() {
        let submission = PendingSubmission {
            request_id: "r".into(),
            placement: PendingSubmissionPlacement::Steering,
            time: 10,
            text: "hello".into(),
            attachments: vec![PendingSubmissionAttachment::Image {
                value: PendingSubmissionImage {
                    preview_url: "memory://x".into(),
                    name: Some("x.png".into()),
                    width: Some(2),
                    height: Some(3),
                },
            }],
        };
        assert_eq!(
            pending_submission_content(&submission),
            vec![json!({"type":"text","text":"hello"})]
        );
        assert!(pending_submission_is_steering(&submission));
        match &pending_submission_preview_attachments(&submission)[0] {
            UserContentAttachment::Image {
                image: MessageImageSource::Preview { preview },
            } => {
                assert_eq!(preview.url, "memory://x");
                assert_eq!(preview.width, Some(2));
            }
            other => panic!("unexpected preview conversion: {other:?}"),
        }
        assert_eq!(ImageMediaType::Png.as_str(), "image/png");
    }
}
