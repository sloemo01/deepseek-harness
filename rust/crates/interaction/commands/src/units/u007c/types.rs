//! Durable command event vocabulary and descriptor types. Mirrors
//! `packages/interaction/commands/src/types.ts`, plus the attachment and
//! content-block wire types the executor exchanges.
//!
//! Cross-lane facades: [`ImageAttachmentRef`], [`FileAttachmentRef`],
//! [`EncodedImageAttachment`], [`ImageMediaType`], [`ImageBlock`] and
//! [`FileBlock`] are owned by the `dsh-attachment` / `dsh-llm` migration
//! lanes. They are duplicated here in exact wire form so this unit compiles
//! independently; the integration pass should replace them with the owning
//! crates' types once those lanes land. `SessionSeq` is likewise a local
//! alias for the session lane's branded non-negative safe integer.

use serde::{Deserialize, Serialize};

use super::brand::{CommandDefinitionId, CommandId};

/// Session event sequence number (safe-integer, non-negative).
pub type SessionSeq = u64;

/// Raster image formats accepted by the version-one attachment path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/gif")]
    Gif,
}

impl ImageMediaType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

/// Durable, serializable reference to one immutable normalized image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    /// Opaque storage identifier; never a filesystem path or bearer URL.
    pub attachment_id: String,
    /// Media type verified from the stored bytes.
    pub media_type: ImageMediaType,
    /// Exact encoded byte length.
    pub bytes: u64,
    /// Intrinsic encoded width in pixels.
    pub width: u32,
    /// Intrinsic encoded height in pixels.
    pub height: u32,
    /// Optional display name stripped of local path information.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// Input dimensions after EXIF orientation and before normalization
    /// scaling; present only when normalization reduced the image.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub original_dimensions: Option<OriginalDimensions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginalDimensions {
    pub width: u32,
    pub height: u32,
}

/// Durable, serializable reference to one verbatim stored file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    /// Opaque content-addressed storage identifier.
    pub attachment_id: String,
    /// Sanitized display filename, also the stored object's leaf name.
    pub name: String,
    /// Exact byte length.
    pub bytes: u64,
}

/// Base64-encoded image upload accompanying one wire request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodedImageAttachment {
    /// Declared media type, verified against the decoded bytes during admission.
    pub media_type: ImageMediaType,
    /// Canonical base64 encoding of the image bytes.
    pub data: String,
    /// Optional display name; it is never interpreted as a path.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
}

/// One browser-submitted command attachment: encoded image input or a staged
/// file receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CommandSubmitAttachment {
    #[serde(rename = "image")]
    Image {
        #[serde(rename = "mediaType")]
        media_type: ImageMediaType,
        data: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        name: Option<String>,
    },
    #[serde(rename = "file")]
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
}

/// One admitted invocation attachment content block, in submission order.
/// Mirrors the `ImageBlock`/`FileBlock` union of `dsh-llm`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CommandAttachmentBlock {
    #[serde(rename = "image")]
    Image {
        attachment: ImageAttachmentRef,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        offloaded: Option<bool>,
    },
    #[serde(rename = "file")]
    File { attachment: FileAttachmentRef },
}

/// Immutable metadata for a command's optional unstructured input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInputDescriptor {
    /// Placeholder shown before the user supplies free-form input.
    pub hint: String,
    /// Whether composer attachments may accompany an invocation. Absent or
    /// false means the executor rejects an invocation carrying attachments.
    /// Normalized definitions only ever carry `Some(true)`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub attachments: Option<bool>,
}

/// Expected command outcome rendered directly by the dispatching UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CommandResult {
    #[serde(rename = "success")]
    Success {
        #[serde(skip_serializing_if = "Option::is_none", default)]
        text: Option<String>,
        /// Earlier authoritative domain event that owns a richer presentation.
        #[serde(
            rename = "sourceEventSeq",
            skip_serializing_if = "Option::is_none",
            default
        )]
        source_event_seq: Option<SessionSeq>,
    },
    #[serde(rename = "error")]
    Error { text: String },
}

/// One settled command execution: the handler's normalized result plus the
/// lifecycle pairing id minted for its `command/run`/`command/done` records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandExecution {
    /// Pairing id carried by this execution's lifecycle events.
    pub command_id: CommandId,
    /// The handler's normalized outcome.
    pub result: CommandResult,
}

/// Handler-free immutable command view returned to UI adapters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandDescriptor {
    /// Stable plugin-owned identity; absent for definitions without
    /// identity-based client behavior.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub definition_id: Option<CommandDefinitionId>,
    /// Lowercase command name without the leading slash.
    pub name: String,
    /// Human-readable summary used in discovery UI.
    pub description: String,
    /// Optional free-form input hint advertised to capable clients.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub input: Option<CommandInputDescriptor>,
}

/// Producer record for one command invocation (the `command/run` event's
/// source slot). Every executor caller is a human-facing UI surface
/// dispatching a human-typed line, so the sole variant is `user`; the wire
/// shape is `{"kind": "user"}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CommandSource {
    #[serde(rename = "user")]
    User,
}

/// Payload of the log-only `command/run` session event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRunEvent {
    pub command_id: CommandId,
    pub name: String,
    /// Verbatim raw input, separator whitespace included. Absent when the
    /// definition sets `recordInput: false`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub args: Option<String>,
    pub source: CommandSource,
}

/// Payload of the log-only `command/done` session event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandDoneEvent {
    pub command_id: CommandId,
    pub kind: CommandDoneKind,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source_event_seq: Option<SessionSeq>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandDoneKind {
    #[serde(rename = "success")]
    Success,
    #[serde(rename = "error")]
    Error,
}

/// Result of parsing one candidate command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommand {
    /// Command name without the leading slash.
    pub name: String,
    /// Exact text following the name, separator whitespace included.
    pub raw_input: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submit_attachment_wire_shape() {
        let image = CommandSubmitAttachment::Image {
            media_type: ImageMediaType::Png,
            data: "aGVsbG8=".into(),
            name: None,
        };
        assert_eq!(
            serde_json::to_value(&image).unwrap(),
            serde_json::json!({"type": "image", "mediaType": "image/png", "data": "aGVsbG8="})
        );
        let file = CommandSubmitAttachment::File {
            receipt_id: "r1".into(),
        };
        assert_eq!(
            serde_json::to_value(&file).unwrap(),
            serde_json::json!({"type": "file", "receiptId": "r1"})
        );
    }

    #[test]
    fn result_wire_shape() {
        let success = CommandResult::Success {
            text: None,
            source_event_seq: Some(3),
        };
        assert_eq!(
            serde_json::to_value(&success).unwrap(),
            serde_json::json!({"kind": "success", "sourceEventSeq": 3})
        );
        let error = CommandResult::Error {
            text: "nope".into(),
        };
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({"kind": "error", "text": "nope"})
        );
    }
}
