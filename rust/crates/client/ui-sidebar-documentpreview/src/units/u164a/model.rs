//! Shared document-preview data types and configured limits.

use dsh_prelude::serde::{Deserialize, Serialize};

pub type TabId = String;
pub type SessionId = String;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionFile {
    pub session_id: SessionId,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    pub details: dsh_prelude::serde_json::Value,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: dsh_prelude::serde_json::json!({}),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceFileStat {
    pub absolute_path: String,
    pub version: String,
    pub size: u64,
    pub binary: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentFileBytes {
    pub absolute_path: String,
    pub version: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeFileBytes {
    pub bytes: DocumentFileBytes,
    pub missing_fonts: Vec<String>,
    pub generation: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OfficeLimits {
    pub max_cached_entries: usize,
    pub max_cached_bytes: usize,
    pub max_pending: usize,
    pub max_readers: usize,
}

impl Default for OfficeLimits {
    fn default() -> Self {
        Self {
            max_cached_entries: 8,
            max_cached_bytes: 64 * 1024 * 1024,
            max_pending: 8,
            max_readers: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ExcelLimits {
    pub max_bytes: usize,
    pub max_cells: usize,
    pub timeout_ms: u64,
}

impl Default for ExcelLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
            max_cells: 250_000,
            timeout_ms: 15_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct DocumentPreviewConfig {
    pub office: OfficeLimits,
    pub excel: ExcelLimits,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceFileText {
    pub offset: usize,
    pub text: String,
    pub lines: usize,
    pub eof: bool,
    pub version: String,
}
