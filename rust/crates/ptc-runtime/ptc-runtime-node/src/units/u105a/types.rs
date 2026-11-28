//! Shared PTC value types used by this unit.
//!
//! The canonical service-owned versions live in `dsh-ptc-runtime`; while that
//! cross-unit facade is being integrated these definitions keep the exact wire
//! shape and serde representation local to the Node runtime implementation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type PtcJsonValue = Value;

/// Program syntax accepted by the Node compatibility evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PtcProgramFormat {
    FunctionBody,
    Repl,
    Script,
    ScopedRepl,
}

/// One captured output entry, ordered exactly as the program emitted it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PtcOutput {
    Text { text: String },
    Image { attachment: PtcImageAttachment },
}

/// Image attachment metadata mirrored from the producing tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtcImageAttachment {
    pub attachment_id: String,
    pub media_type: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<PtcImageDimensions>,
}

/// Original-pixel dimensions of an image that was resized for model input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtcImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Orthogonal terminal failure classes of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PtcRunFailureKind {
    Exception,
    Timeout,
    Abort,
    WorkerExit,
    InvalidOutput,
    OutputLimit,
    Protocol,
    SandboxUnavailable,
}

/// Structured terminal failure returned to the tool caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtcRunFailure {
    pub kind: PtcRunFailureKind,
    pub message: String,
}

/// One bounded run outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtcRunResult {
    pub output: Vec<PtcOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<PtcJsonValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PtcRunFailure>,
}
