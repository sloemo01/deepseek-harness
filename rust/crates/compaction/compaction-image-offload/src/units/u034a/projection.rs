//! Durable image selection declaration and pure replay definition.
//!
//! Port of `packages/compaction/compaction-image-offload/src/projection.ts`.
//!
//! The pure replay function keeps a narrow borrowed context for detached
//! callers; [`ImageOffloadMessageProjection`] adapts it to the canonical
//! `dsh-core-session` projection trait used by live surface folds. Event
//! windows use `dsh_core::events::EventEnvelope`, the canonical durable wire record.

use std::collections::{HashMap, HashSet};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionSeq};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_core_session::units::u023a::{
    ProjectedMessages, SessionMessageProjection,
    SessionMessageProjectionContext as CanonicalProjectionContext,
};
use dsh_llm_llm::units::u085a::Message;

use super::project_message::offload_message_images;

/// Exact input-image occurrences selected by one durable offload decision.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageOffloadTarget {
    /// Current message-producing event containing these occurrences.
    pub seq: SessionSeq,
    /// Zero-based depth-first image indexes within the immutable message.
    pub image_indexes: Vec<u64>,
}

/// Exact durable `image/offload` event data: a nonempty targets array.
///
/// Wire shape: `{"targets":[{"seq":N,"imageIndexes":[...]}]}`.
pub fn image_offload_event_data(targets: &[ImageOffloadTarget]) -> Value {
    serde_json::json!({ "targets": targets })
}

/// Validation or replay failure of one durable `image/offload` decision.
/// Display text matches the TypeScript error messages verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageOffloadError(String);

impl ImageOffloadError {
    pub fn new(message: String) -> Self {
        Self(message)
    }
}

impl std::fmt::Display for ImageOffloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageOffloadError {}

/// Readonly history immediately before an `image/offload` candidate event.
///
/// Facade mirror of `SessionMessageProjectionContext` in
/// `packages/core/session/src/surface.ts`; see the module comment.
pub struct ImageOffloadProjectionContext<'a> {
    /// Current message-producing event sequences in model-visible order.
    pub nodes: &'a [SessionSeq],
    /// Contiguous event window; entries at or beyond the candidate seq are not
    /// committed inputs.
    pub events: &'a [EventEnvelope],
    /// Absolute sequence of the window's first event.
    pub base_seq: u64,
    /// Previously projected messages keyed by their original event sequences.
    pub messages: &'a HashMap<SessionSeq, Message>,
}

/// Whether a durable occurrence index or sequence is canonical: a non-negative
/// safe integer. JSON `-0` deserializes as a float in serde_json, so it fails
/// `as_u64` exactly as the TypeScript `!Object.is(value, -0)` check rejects it.
fn is_index(value: &Value) -> Option<u64> {
    value.as_u64().filter(|index| *index <= MAX_SAFE_INTEGER)
}

/// Atomic validation and reconstruction shared by live sessions and detached
/// replay. Validates the complete durable decision before returning any
/// updates; no partial application escapes through an error.
///
/// `data` is the candidate event's opaque payload. Returns the changed current
/// messages keyed by their original sequences, in target order.
///
/// # Errors
///
/// The exact TypeScript validation messages:
/// - `image/offload: data must contain a nonempty targets array`
/// - `image/offload: each target must contain a seq and nonempty imageIndexes`
/// - `image/offload: duplicate target seq {seq}`
/// - `image/offload: target seq {seq} is not a current surface node`
/// - `image/offload: target seq {seq} must be user/message or tool/result`
/// - `image/offload: imageIndexes must be strictly increasing non-negative safe integers`
/// - plus the `offload_message_images` occurrence errors.
pub fn project_image_offload(
    data: &Value,
    context: &ImageOffloadProjectionContext<'_>,
) -> Result<Vec<(SessionSeq, Message)>, ImageOffloadError> {
    let malformed_data = || {
        ImageOffloadError::new("image/offload: data must contain a nonempty targets array".into())
    };
    let malformed_target = || {
        ImageOffloadError::new(
            "image/offload: each target must contain a seq and nonempty imageIndexes".into(),
        )
    };
    let object = data.as_object().filter(|object| object.len() == 1);
    let targets = object
        .and_then(|object| object.get("targets"))
        .and_then(Value::as_array)
        .filter(|targets| !targets.is_empty())
        .ok_or_else(malformed_data)?;

    let nodes: HashSet<SessionSeq> = context.nodes.iter().copied().collect();
    let mut messages: Vec<(SessionSeq, Message)> = Vec::with_capacity(targets.len());
    let mut seen: HashSet<SessionSeq> = HashSet::with_capacity(targets.len());
    for target in targets {
        let fields = target.as_object().filter(|fields| fields.len() == 2);
        let fields = fields.ok_or_else(malformed_target)?;
        let seq = fields
            .get("seq")
            .and_then(is_index)
            .ok_or_else(malformed_target)?;
        let indexes = fields
            .get("imageIndexes")
            .and_then(Value::as_array)
            .filter(|indexes| !indexes.is_empty())
            .ok_or_else(malformed_target)?;
        let seq = SessionSeq::try_from(seq).map_err(|_| malformed_target())?;
        if !seen.insert(seq) {
            return Err(ImageOffloadError::new(format!(
                "image/offload: duplicate target seq {}",
                seq.get()
            )));
        }
        if !nodes.contains(&seq) {
            return Err(ImageOffloadError::new(format!(
                "image/offload: target seq {} is not a current surface node",
                seq.get()
            )));
        }
        let source = seq
            .get()
            .checked_sub(context.base_seq)
            .and_then(|offset| context.events.get(offset as usize));
        let kind = source.map(|event| event.kind.as_str());
        if kind != Some("user/message") && kind != Some("tool/result") {
            return Err(ImageOffloadError::new(format!(
                "image/offload: target seq {} must be user/message or tool/result",
                seq.get()
            )));
        }
        let source = source.expect("kind check implies a source event");
        let mut previous: Option<u64> = None;
        let mut parsed_indexes: Vec<u64> = Vec::with_capacity(indexes.len());
        for index in indexes {
            let index = is_index(index).ok_or_else(|| {
                ImageOffloadError::new(
                    "image/offload: imageIndexes must be strictly increasing non-negative safe integers"
                        .into(),
                )
            })?;
            if previous.is_some_and(|previous| index <= previous) {
                return Err(ImageOffloadError::new(
                    "image/offload: imageIndexes must be strictly increasing non-negative safe integers"
                        .into(),
                ));
            }
            previous = Some(index);
            parsed_indexes.push(index);
        }
        let message = match context.messages.get(&seq) {
            Some(message) => message.clone(),
            None => {
                let durable = if source.kind == "user/message" {
                    &source.data
                } else {
                    source.data.get("message").unwrap_or(&Value::Null)
                };
                serde_json::from_value::<Message>(durable.clone()).map_err(|error| {
                    ImageOffloadError::new(format!(
                        "image/offload: target seq {} message does not decode: {error}",
                        seq.get()
                    ))
                })?
            }
        };
        messages.push((seq, offload_message_images(&message, &parsed_indexes)?));
    }
    Ok(messages)
}

/// Canonical live-session projection definition for `image/offload`.
///
/// The pure replay implementation remains typed over LLM messages; this
/// adapter performs the exact JSON interpretation at the core-session boundary
/// and returns immutable projected message values keyed by original event seq.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageOffloadMessageProjection;

impl SessionMessageProjection for ImageOffloadMessageProjection {
    fn event_type(&self) -> &str {
        "image/offload"
    }

    fn project(
        &self,
        event: &EventEnvelope,
        context: &CanonicalProjectionContext,
    ) -> Result<ProjectedMessages, String> {
        let mut messages = HashMap::with_capacity(context.messages.len());
        for (seq, value) in &context.messages {
            let message: Message = serde_json::from_value(value.clone()).map_err(|error| {
                format!(
                    "image/offload: projected message at seq {} does not decode: {error}",
                    seq.get()
                )
            })?;
            messages.insert(*seq, message);
        }
        let borrowed = ImageOffloadProjectionContext {
            nodes: &context.nodes,
            events: &context.events,
            base_seq: context.base_seq.get(),
            messages: &messages,
        };
        let updates =
            project_image_offload(&event.data, &borrowed).map_err(|error| error.to_string())?;
        updates
            .into_iter()
            .map(|(seq, message)| {
                serde_json::to_value(message)
                    .map(|value| (seq, value))
                    .map_err(|error| {
                        format!("image/offload: projected message does not encode: {error}")
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{
        ContentBlock, ImageAttachmentRef, MessageSource, create_tool_result_message,
        create_user_message,
    };
    use serde_json::json;

    fn image() -> ContentBlock {
        ContentBlock::Image {
            attachment: ImageAttachmentRef {
                attachment_id: dsh_llm_llm::units::u085a::AttachmentId::new(format!(
                    "sha256:{}",
                    "a".repeat(64)
                ))
                .unwrap(),
                width: 1,
                height: 1,
                bytes: 1,
                media_type: dsh_llm_llm::units::u085a::ImageMediaType::Png,
                name: None,
                original_dimensions: None,
            },
            offloaded: None,
        }
    }

    fn user_event(seq: u64, images: usize) -> EventEnvelope {
        let message = create_user_message(vec![image(); images], MessageSource::User);
        EventEnvelope {
            kind: "user/message".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 0,
            data: serde_json::to_value(message).unwrap(),
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        }
    }

    fn tool_result_event(seq: u64, images: usize) -> EventEnvelope {
        let message = create_tool_result_message("shot".into(), vec![image(); images], false);
        EventEnvelope {
            kind: "tool/result".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 0,
            data: json!({ "turn": 1, "step": 1, "message": serde_json::to_value(message).unwrap() }),
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        }
    }

    fn context<'a>(
        nodes: &'a [SessionSeq],
        events: &'a [EventEnvelope],
        messages: &'a HashMap<SessionSeq, Message>,
    ) -> ImageOffloadProjectionContext<'a> {
        ImageOffloadProjectionContext {
            nodes,
            events,
            base_seq: 0,
            messages,
        }
    }

    fn seq(value: u64) -> SessionSeq {
        SessionSeq::try_from(value).unwrap()
    }

    fn marked(message: &Message) -> Vec<bool> {
        message
            .content()
            .iter()
            .map(|block| match block {
                ContentBlock::Image { offloaded, .. } => *offloaded == Some(true),
                _ => false,
            })
            .collect()
    }

    #[test]
    fn projects_valid_selections_from_durable_events() {
        let events = vec![user_event(0, 2)];
        let nodes = vec![seq(0)];
        let messages = HashMap::new();
        let data = json!({ "targets": [{ "seq": 0, "imageIndexes": [1] }] });
        let projected = project_image_offload(&data, &context(&nodes, &events, &messages)).unwrap();
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].0, seq(0));
        assert_eq!(marked(&projected[0].1), vec![false, true]);
        // The durable event data is untouched.
        assert!(!events[0].data.to_string().contains("offloaded"));
    }

    #[test]
    fn canonical_projection_adapts_core_surface_context() {
        let events = vec![user_event(0, 2)];
        let decision = EventEnvelope {
            kind: "image/offload".into(),
            seq: seq(1),
            time: 0,
            data: json!({ "targets": [{ "seq": 0, "imageIndexes": [1] }] }),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        let context = dsh_core_session::units::u023a::SessionMessageProjectionContext {
            nodes: vec![seq(0)],
            events,
            base_seq: dsh_core::ids::SessionLogOffset::ZERO,
            messages: ProjectedMessages::new(),
        };

        let projected = ImageOffloadMessageProjection
            .project(&decision, &context)
            .unwrap();

        let message = projected.get(&seq(0)).unwrap();
        assert_eq!(message["content"][1]["offloaded"], json!(true));
    }

    #[test]
    fn reads_tool_result_messages_and_previously_projected_state() {
        let events = vec![tool_result_event(0, 2)];
        let nodes = vec![seq(0)];
        let messages = HashMap::new();
        let data = json!({ "targets": [{ "seq": 0, "imageIndexes": [1] }] });
        let projected = project_image_offload(&data, &context(&nodes, &events, &messages)).unwrap();
        assert_eq!(marked(&projected[0].1), vec![false, true]);
        assert_eq!(projected[0].1.role(), "tool");

        // A projected message from the live fold wins over durable data and
        // repeated selections of the same occurrence fail as already offloaded.
        let mut live = HashMap::new();
        live.insert(seq(0), projected[0].1.clone());
        let data = json!({ "targets": [{ "seq": 0, "imageIndexes": [0] }] });
        let second = project_image_offload(&data, &context(&nodes, &events, &live)).unwrap();
        assert_eq!(marked(&second[0].1), vec![true, true]);
        let data = json!({ "targets": [{ "seq": 0, "imageIndexes": [1] }] });
        let error = project_image_offload(&data, &context(&nodes, &events, &live)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: image index 1 is already offloaded"
        );
    }

    #[test]
    fn rejects_malformed_selections_with_exact_messages() {
        let events = vec![user_event(0, 2)];
        let nodes = vec![seq(0)];
        let messages = HashMap::new();
        let cases: Vec<(Value, &str)> = vec![
            (
                json!(null),
                "image/offload: data must contain a nonempty targets array",
            ),
            (
                json!({}),
                "image/offload: data must contain a nonempty targets array",
            ),
            (
                json!({ "targets": [] }),
                "image/offload: data must contain a nonempty targets array",
            ),
            (
                json!({ "targets": "bad" }),
                "image/offload: data must contain a nonempty targets array",
            ),
            (
                json!({ "targets": [], "extra": true }),
                "image/offload: data must contain a nonempty targets array",
            ),
            (
                json!({ "targets": [null] }),
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [] }] }),
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [0], "extra": true }] }),
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ),
            (
                json!({ "targets": [{ "seq": -1, "imageIndexes": [0] }] }),
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ),
            (
                json!({ "targets": [{ "seq": 0.5, "imageIndexes": [0] }] }),
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [-1] }] }),
                "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [0.5] }] }),
                "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": ["0"] }] }),
                "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [1, 0] }] }),
                "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [0, 0] }] }),
                "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [2] }] }),
                "image/offload: image index 2 does not exist",
            ),
            (
                json!({ "targets": [{ "seq": 1, "imageIndexes": [0] }] }),
                "image/offload: target seq 1 is not a current surface node",
            ),
            (
                json!({ "targets": [{ "seq": 0, "imageIndexes": [0] }, { "seq": 0, "imageIndexes": [1] }] }),
                "image/offload: duplicate target seq 0",
            ),
        ];
        for (data, expected) in cases {
            let error =
                project_image_offload(&data, &context(&nodes, &events, &messages)).unwrap_err();
            assert_eq!(error.to_string(), expected, "case: {data}");
        }
    }

    #[test]
    fn rejects_assistant_and_out_of_window_targets() {
        let mut assistant = user_event(0, 1);
        assistant.kind = "assistant/message".into();
        let events = vec![assistant];
        let nodes = vec![seq(0)];
        let messages = HashMap::new();
        let data = json!({ "targets": [{ "seq": 0, "imageIndexes": [0] }] });
        let error = project_image_offload(&data, &context(&nodes, &events, &messages)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: target seq 0 must be user/message or tool/result"
        );

        // A node outside the contiguous window has no source event.
        let events = vec![user_event(1, 1)];
        let nodes = vec![seq(1), seq(5)];
        let data = json!({ "targets": [{ "seq": 5, "imageIndexes": [0] }] });
        let error = project_image_offload(&data, &context(&nodes, &events, &messages)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: target seq 5 must be user/message or tool/result"
        );
    }

    #[test]
    fn wire_shape_of_targets_is_exact() {
        let data = image_offload_event_data(&[ImageOffloadTarget {
            seq: seq(3),
            image_indexes: vec![0, 2],
        }]);
        assert_eq!(
            data,
            json!({ "targets": [{ "seq": 3, "imageIndexes": [0, 2] }] })
        );
    }
}
