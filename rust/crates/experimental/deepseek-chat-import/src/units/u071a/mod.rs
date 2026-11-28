//! DeepSeek website chat-export importer: bounded ZIP access, export format
//! validation, branch selection, and deterministic Session seed-log conversion.
//!
//! The implementation is browser-safe data logic compiled natively. It keeps
//! the TypeScript importer's important behavioral distinctions: unreadable
//! archives fail the whole import, malformed conversations are skipped
//! individually, content-filtered exchanges disappear completely, and unfinished
//! replies end their turn with stable error codes instead of entering model
//! history.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};

pub const UPLOAD_PATH: &str = "/api/deepseek-chat-import/archive";
pub const UPLOAD_ROUTE: &str = "api/deepseek-chat-import/archive";
pub const SUPPORTED_EXPORT_FORMAT_VERSION: u64 = 3;
pub const IMPORTED_PROVIDER: &str = "deepseek-chat-export";
pub const IMPORTED_MODEL: &str = "deepseek-chat-export";
const FETCH_OUTPUT_CHARS: usize = 4_000;
const SYNTHETIC_FILE_ID_PREFIX: &str = "deepseek-chat-export:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeepseekChatImportFailureReason {
    TooLarge,
    UnreadableArchive,
    MissingManifest,
    MissingIndex,
    UnsupportedVersion,
    NoConversations,
    WorkspaceNotFound,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportSkip {
    pub conversation_id: String,
    pub title: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportResult {
    pub workspace_id: String,
    pub workspace_path: String,
    pub session_ids: Vec<String>,
    pub conversation_count: usize,
    pub omitted_by_limit: usize,
    pub skipped: Vec<DeepseekChatImportSkip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportLimits {
    pub max_upload_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DeepseekChatImportLine {
    Progress { done: usize, total: usize },
    Outcome { outcome: DeepseekChatImportResponse },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ok", rename_all = "camelCase")]
pub enum DeepseekChatImportResponse {
    #[serde(rename = "true")]
    Ok { value: DeepseekChatImportResult },
    #[serde(rename = "false")]
    Err { error: DeepseekChatImportErrorBody },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportErrorBody {
    pub reason: DeepseekChatImportFailureReason,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSourceError {
    pub reason: DeepseekChatImportFailureReason,
    pub message: String,
}

impl ExportSourceError {
    fn new(reason: DeepseekChatImportFailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for ExportSourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ExportSourceError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportEntryError {
    pub message: String,
    pub oversized: bool,
}
impl std::fmt::Display for ExportEntryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ExportEntryError {}

/// One entry the archive central directory lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportEntryInfo {
    pub name: String,
    pub size: u64,
    pub original_size: u64,
    pub compression: u16,
    local_header_offset: u64,
}

fn u16le(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
fn u32le(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

/// Read-only in-memory view of one export ZIP archive.
pub struct ExportArchive<'a> {
    bytes: &'a [u8],
    entries: Vec<ExportEntryInfo>,
    max_entry_bytes: u64,
}

impl<'a> ExportArchive<'a> {
    /// Open an archive by reading only its central directory.
    pub fn open(bytes: &'a [u8], max_entry_bytes: u64) -> Result<Self, ExportSourceError> {
        let invalid = || {
            ExportSourceError::new(
                DeepseekChatImportFailureReason::UnreadableArchive,
                "The file is not a readable ZIP archive.",
            )
        };
        if bytes.len() < 22 {
            return Err(invalid());
        }
        let search_start = bytes.len().saturating_sub(22 + 65_535);
        let mut eocd = None;
        for offset in (search_start..=bytes.len() - 22).rev() {
            if bytes.get(offset..offset + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]) {
                eocd = Some(offset);
                break;
            }
        }
        let eocd = eocd.ok_or_else(invalid)?;
        let count = u16le(bytes, eocd + 10).ok_or_else(invalid)? as usize;
        let cd_size = u32le(bytes, eocd + 12).ok_or_else(invalid)? as usize;
        let cd_offset = u32le(bytes, eocd + 16).ok_or_else(invalid)? as usize;
        if cd_offset
            .checked_add(cd_size)
            .is_none_or(|end| end > bytes.len())
        {
            return Err(invalid());
        }
        let mut entries = Vec::with_capacity(count);
        let mut cursor = cd_offset;
        for _ in 0..count {
            if bytes.get(cursor..cursor + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
                return Err(invalid());
            }
            let compression = u16le(bytes, cursor + 10).ok_or_else(invalid)?;
            let size = u32le(bytes, cursor + 20).ok_or_else(invalid)? as u64;
            let original_size = u32le(bytes, cursor + 24).ok_or_else(invalid)? as u64;
            let name_len = u16le(bytes, cursor + 28).ok_or_else(invalid)? as usize;
            let extra_len = u16le(bytes, cursor + 30).ok_or_else(invalid)? as usize;
            let comment_len = u16le(bytes, cursor + 32).ok_or_else(invalid)? as usize;
            let local_header_offset = u32le(bytes, cursor + 42).ok_or_else(invalid)? as u64;
            let name_start = cursor + 46;
            let name_end = name_start.checked_add(name_len).ok_or_else(invalid)?;
            let name_bytes = bytes.get(name_start..name_end).ok_or_else(invalid)?;
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            entries.push(ExportEntryInfo {
                name,
                size,
                original_size,
                compression,
                local_header_offset,
            });
            cursor = name_end
                .checked_add(extra_len)
                .and_then(|x| x.checked_add(comment_len))
                .ok_or_else(invalid)?;
            if cursor > bytes.len() {
                return Err(invalid());
            }
        }
        Ok(Self {
            bytes,
            entries,
            max_entry_bytes,
        })
    }

    pub fn entries(&self) -> &[ExportEntryInfo] {
        &self.entries
    }

    fn entry_bytes(
        &self,
        entry: &ExportEntryInfo,
        enforce_exact_stream_size: bool,
    ) -> Result<Vec<u8>, ExportEntryError> {
        let failure = |message: String, oversized: bool| ExportEntryError { message, oversized };
        if entry.original_size > self.max_entry_bytes
            || entry.size > self.max_entry_bytes.max(entry.original_size)
        {
            return Err(failure(
                format!(
                    "archive entry {} exceeds the per-entry byte limit",
                    entry.name
                ),
                true,
            ));
        }
        let offset = entry.local_header_offset as usize;
        if self.bytes.get(offset..offset + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(failure(
                format!("archive entry {} has no data record", entry.name),
                false,
            ));
        }
        let name_len = u16le(self.bytes, offset + 26).unwrap_or(0) as usize;
        let extra_len = u16le(self.bytes, offset + 28).unwrap_or(0) as usize;
        let Some(data_start) = offset
            .checked_add(30)
            .and_then(|x| x.checked_add(name_len))
            .and_then(|x| x.checked_add(extra_len))
        else {
            return Err(failure(
                format!("archive entry {} is damaged", entry.name),
                false,
            ));
        };
        let compressed_size = entry.size as usize;
        let Some(data_end) = data_start.checked_add(compressed_size) else {
            return Err(failure(
                format!("archive entry {} is damaged", entry.name),
                false,
            ));
        };
        let Some(compressed) = self.bytes.get(data_start..data_end) else {
            return Err(failure(
                format!("archive entry {} is damaged", entry.name),
                false,
            ));
        };
        let mut data = Vec::new();
        match entry.compression {
            0 => {
                if compressed.len() as u64 != entry.original_size && enforce_exact_stream_size {
                    return Err(failure(
                        format!(
                            "archive entry {} declares a stored size other than the bytes it holds",
                            entry.name
                        ),
                        false,
                    ));
                }
                data.extend_from_slice(compressed);
            }
            8 => {
                let mut decoder = DeflateDecoder::new(compressed);
                decoder.read_to_end(&mut data).map_err(|error| {
                    failure(
                        format!("archive entry {} cannot be inflated: {error}", entry.name),
                        false,
                    )
                })?;
            }
            method => {
                return Err(failure(
                    format!(
                        "archive entry {} uses unsupported compression method {method}",
                        entry.name
                    ),
                    false,
                ));
            }
        }
        if data.len() as u64 > entry.original_size {
            if enforce_exact_stream_size {
                return Err(failure(
                    format!(
                        "archive entry {} inflates past its declared size",
                        entry.name
                    ),
                    true,
                ));
            }
            data.truncate(entry.original_size as usize);
        }
        if data.len() as u64 > self.max_entry_bytes {
            return Err(failure(
                format!(
                    "archive entry {} exceeds the per-entry byte limit",
                    entry.name
                ),
                true,
            ));
        }
        Ok(data)
    }

    /// Decompress one entry by name. Missing entries return `None`; damaged or
    /// oversized entries return precise entry errors.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, ExportEntryError> {
        let Some(entry) = self.entries.iter().find(|entry| entry.name == name) else {
            return Ok(None);
        };
        self.entry_bytes(entry, false).map(Some)
    }

    /// Run one streaming pass in archive order. Selected entries are inflated
    /// one at a time; rejected entries are reported and the pass continues.
    pub fn stream<Select, Entry, Reject>(
        &self,
        mut select: Select,
        mut entry: Entry,
        mut reject: Reject,
    ) -> Result<(), ExportSourceError>
    where
        Select: FnMut(&ExportEntryInfo) -> bool,
        Entry: FnMut(&ExportEntryInfo, Vec<u8>),
        Reject: FnMut(&ExportEntryInfo, ExportEntryError),
    {
        for info in &self.entries {
            if !select(info) {
                continue;
            }
            match self.entry_bytes(info, true) {
                Ok(data) => entry(info, data),
                Err(error) => reject(info, error),
            }
        }
        Ok(())
    }
}

/// One export timestamp, parsed as epoch milliseconds. RFC 3339 parsing is
/// intentionally delegated to a small strict parser shape: timestamps must be
/// nonnegative and interpretable by `chrono`.
pub fn parse_export_time(value: &str) -> Option<i64> {
    let time = dsh_prelude::chrono::DateTime::parse_from_rfc3339(value)
        .ok()?
        .timestamp_millis();
    (time >= 0).then_some(time)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportSessionIndexRow {
    pub id: String,
    pub inserted_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportMessage {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub role: String,
    pub status: String,
    pub inserted_at: String,
    pub fragments: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportSessionFile {
    pub id: String,
    pub title: Option<String>,
    pub current_message_id: Option<u64>,
    pub inserted_at: String,
    pub messages: Vec<ExportMessage>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum KnownFragment {
    Request {
        content: String,
    },
    Response {
        content: String,
    },
    Think {
        content: String,
        elapsed_secs: Option<f64>,
    },
    TemplateResponse {
        content: String,
    },
    ToolSearch {
        queries: Vec<String>,
        results: Vec<ExportSearchResult>,
        status: Option<String>,
        stage_id: Option<i64>,
    },
    ToolOpen {
        status: String,
        url: Option<String>,
        title: Option<String>,
        stage_id: Option<i64>,
    },
    ToolFind,
    ReadLink {
        results: Vec<ExportLinkResult>,
    },
    ToolImageSearch,
    PartialFileRead,
    Tip,
    File {
        files: Vec<ExportFileEntry>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportSearchResult {
    pub url: String,
    pub title: Option<String>,
    pub snippet: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportLinkResult {
    pub url: Option<String>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportFileEntry {
    pub id: String,
    pub file_name: String,
    pub file_size: u64,
    pub is_image: bool,
    pub export_path: Option<String>,
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value
        .get(key)
        .ok_or_else(|| format!("missing required field {key}"))
}

fn string(value: &Value, key: &str) -> Result<String, String> {
    required(value, key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("field {key} must be a string"))
}

fn optional_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Validate one fragment whose type the importer maps. Unknown fragment types
/// are ignored exactly as in the TypeScript importer, so exporter additions do
/// not reject otherwise importable conversations.
pub fn parse_known_fragment(fragment: &Value) -> Result<Option<KnownFragment>, String> {
    let Some(kind) = fragment.get("type").and_then(Value::as_str) else {
        return Err("fragment type must be a string".into());
    };
    let parsed = match kind {
        "REQUEST" => KnownFragment::Request {
            content: string(fragment, "content")?,
        },
        "RESPONSE" => KnownFragment::Response {
            content: string(fragment, "content")?,
        },
        "THINK" => KnownFragment::Think {
            content: string(fragment, "content")?,
            elapsed_secs: fragment.get("elapsed_secs").and_then(Value::as_f64),
        },
        "TEMPLATE_RESPONSE" => KnownFragment::TemplateResponse {
            content: string(fragment, "content")?,
        },
        "TOOL_SEARCH" => {
            let queries = fragment
                .get("queries")
                .and_then(Value::as_array)
                .ok_or("TOOL_SEARCH queries must be an array")?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let results = fragment
                .get("results")
                .and_then(Value::as_array)
                .ok_or("TOOL_SEARCH results must be an array")?
                .iter()
                .map(|result| {
                    Ok(ExportSearchResult {
                        url: string(result, "url")?,
                        title: optional_string(result, "title"),
                        snippet: optional_string(result, "snippet"),
                        published_at: optional_string(result, "published_at"),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            KnownFragment::ToolSearch {
                queries,
                results,
                status: optional_string(fragment, "status"),
                stage_id: fragment.get("stage_id").and_then(Value::as_i64),
            }
        }
        "TOOL_OPEN" => KnownFragment::ToolOpen {
            status: string(fragment, "status")?,
            url: optional_string(fragment, "url"),
            title: optional_string(fragment, "title"),
            stage_id: fragment.get("stage_id").and_then(Value::as_i64),
        },
        "TOOL_FIND" => KnownFragment::ToolFind,
        "READ_LINK" => {
            let results = fragment
                .get("results")
                .and_then(Value::as_array)
                .ok_or("READ_LINK results must be an array")?
                .iter()
                .map(|result| ExportLinkResult {
                    url: optional_string(result, "url"),
                    title: optional_string(result, "title"),
                })
                .collect();
            KnownFragment::ReadLink { results }
        }
        "TOOL_IMAGE_SEARCH" => KnownFragment::ToolImageSearch,
        "PARTIAL_FILE_READ" => KnownFragment::PartialFileRead,
        "TIP" => KnownFragment::Tip,
        "FILE" => {
            let files = fragment
                .get("files")
                .and_then(Value::as_array)
                .ok_or("FILE files must be an array")?
                .iter()
                .map(|file| {
                    Ok(ExportFileEntry {
                        id: string(file, "id")?,
                        file_name: string(file, "file_name")?,
                        file_size: file.get("file_size").and_then(Value::as_u64).unwrap_or(0),
                        is_image: file
                            .get("is_image")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        export_path: optional_string(file, "export_path"),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            KnownFragment::File { files }
        }
        _ => return Ok(None),
    };
    Ok(Some(parsed))
}

pub fn parse_manifest(data: &[u8]) -> Result<(), ExportSourceError> {
    let value: Value = serde_json::from_slice(data).map_err(|_| {
        ExportSourceError::new(
            DeepseekChatImportFailureReason::MissingManifest,
            "manifest.json is unreadable",
        )
    })?;
    let version = value
        .get("export_format_version")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if version != SUPPORTED_EXPORT_FORMAT_VERSION {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::UnsupportedVersion,
            "This export format version is not supported.",
        ));
    }
    Ok(())
}

pub fn parse_session_index(data: &[u8]) -> Result<Vec<ExportSessionIndexRow>, ExportSourceError> {
    let value: Value = serde_json::from_slice(data).map_err(|_| {
        ExportSourceError::new(
            DeepseekChatImportFailureReason::MissingIndex,
            "chat_session_index.json is unreadable",
        )
    })?;
    let rows = value.as_array().ok_or_else(|| {
        ExportSourceError::new(
            DeepseekChatImportFailureReason::MissingIndex,
            "chat_session_index.json is not an array",
        )
    })?;
    let mut parsed = Vec::new();
    for row in rows {
        let Some(id) = row
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let Some(inserted_at) = row
            .get("inserted_at")
            .and_then(Value::as_str)
            .and_then(parse_export_time)
        else {
            continue;
        };
        let Some(updated_at) = row
            .get("updated_at")
            .and_then(Value::as_str)
            .and_then(parse_export_time)
        else {
            continue;
        };
        parsed.push(ExportSessionIndexRow {
            id: id.into(),
            inserted_at,
            updated_at,
        });
    }
    if parsed.is_empty() {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::MissingIndex,
            "chat_session_index.json is missing or unreadable.",
        ));
    }
    Ok(parsed)
}

pub fn parse_session_file(data: &[u8]) -> Result<ExportSessionFile, String> {
    let value: Value = serde_json::from_slice(data)
        .map_err(|error| format!("conversation JSON is malformed: {error}"))?;
    let id = string(&value, "id")?;
    if id.is_empty() {
        return Err("conversation id must not be empty".into());
    }
    let messages = required(&value, "messages")?
        .as_array()
        .ok_or("messages must be an array")?
        .iter()
        .map(|message| {
            Ok(ExportMessage {
                id: required(message, "id")?
                    .as_u64()
                    .ok_or("message id must be a nonnegative integer")?,
                parent_id: message.get("parent_id").and_then(Value::as_u64),
                role: string(message, "role")?,
                status: string(message, "status")?,
                inserted_at: string(message, "inserted_at")?,
                fragments: message
                    .get("fragments")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(ExportSessionFile {
        id,
        title: value
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        current_message_id: value.get("current_message_id").and_then(Value::as_u64),
        inserted_at: string(&value, "inserted_at")?,
        messages,
    })
}

/// Select the imported branch of one conversation tree.
pub fn select_branch(file: &ExportSessionFile) -> Result<Vec<&ExportMessage>, String> {
    let mut by_id = HashMap::new();
    let mut newest: Option<&ExportMessage> = None;
    for message in &file.messages {
        if by_id.insert(message.id, message).is_some() {
            return Err(format!("duplicate message id {}", message.id));
        }
        if newest.is_none_or(|current| message.id > current.id) {
            newest = Some(message);
        }
    }
    let mut message = file
        .current_message_id
        .and_then(|id| by_id.get(&id))
        .copied()
        .or(newest)
        .ok_or("conversation has no messages")?;
    let mut chain = Vec::new();
    loop {
        if chain.len() == by_id.len() {
            return Err(format!("message {} is part of a parent cycle", message.id));
        }
        chain.push(message);
        let Some(parent_id) = message.parent_id else {
            chain.reverse();
            return Ok(chain);
        };
        message = *by_id
            .get(&parent_id)
            .ok_or_else(|| format!("message parent {parent_id} does not exist"))?;
    }
}

pub fn message_time(message: &ExportMessage) -> Result<i64, String> {
    parse_export_time(&message.inserted_at)
        .ok_or_else(|| format!("message {} has an invalid inserted_at", message.id))
}

fn fragments_of(message: &ExportMessage) -> Result<Vec<KnownFragment>, String> {
    let mut fragments = Vec::new();
    for (index, envelope) in message.fragments.iter().enumerate() {
        match parse_known_fragment(envelope) {
            Ok(Some(fragment)) => fragments.push(fragment),
            Ok(None) => {}
            Err(error) => {
                return Err(format!(
                    "message {} fragment {index} ({}) is malformed: {error}",
                    message.id,
                    envelope
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                ));
            }
        }
    }
    Ok(fragments)
}

/// Normalize a session title: collapse whitespace, trim it, and truncate to a
/// UTF-8 byte cap without splitting a scalar.
pub fn normalize_session_title(title: &str, max_bytes: usize) -> String {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= max_bytes {
        return collapsed;
    }
    let mut end = max_bytes;
    while end > 0 && !collapsed.is_char_boundary(end) {
        end -= 1;
    }
    collapsed[..end].trim_end().to_owned()
}

fn non_empty(value: &Option<String>) -> Option<String> {
    value
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .cloned()
}

fn file_display_name(name: &str) -> String {
    let leaf_start = name.rfind(['/', '\\']).map(|index| index + 1).unwrap_or(0);
    let clean: String = name[leaf_start..]
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        "file".into()
    } else {
        clean.into()
    }
}

fn synthetic_file_ref(file: &ExportFileEntry) -> Value {
    let digest = Sha256::digest(format!("{SYNTHETIC_FILE_ID_PREFIX}{}", file.id).as_bytes());
    json!({"attachmentId": format!("sha256:{digest:x}"), "name": file_display_name(&file.file_name), "bytes": file.file_size})
}

fn text_block(text: impl Into<String>) -> Value {
    json!({"type":"text","text":text.into()})
}

fn link_lines(results: &[ExportLinkResult]) -> Option<String> {
    let mut lines = Vec::new();
    for result in results {
        let url = non_empty(&result.url);
        let title = non_empty(&result.title);
        match (title, url) {
            (Some(title), Some(url)) => lines.push(format!("[{title}]({url})")),
            (None, Some(url)) => lines.push(url),
            (Some(title), None) => lines.push(title),
            (None, None) => {}
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn format_search_output(results: &[ExportSearchResult]) -> String {
    if results.is_empty() {
        return "No results found.".into();
    }
    let mut output = String::new();
    for (index, source) in results.iter().enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let title = non_empty(&source.title).unwrap_or_else(|| source.url.clone());
        output.push_str(&format!("{}. [{}]({})", index + 1, title, source.url));
        if let Some(snippet) = non_empty(&source.snippet) {
            output.push_str(&format!("\n   {snippet}"));
        }
        if let Some(published) = non_empty(&source.published_at) {
            output.push_str(&format!("\n   Published: {published}"));
        }
        output.push('\n');
    }
    output.trim_end().to_owned()
}

fn format_fetch_output(url: &str, title: Option<String>) -> String {
    let notice = "The page content is not included in the DeepSeek chat export.";
    let body = title
        .map(|title| format!("{title}\n\n{notice}"))
        .unwrap_or_else(|| notice.into());
    let truncated = body.chars().take(FETCH_OUTPUT_CHARS).collect::<String>();
    format!("URL: {url}\nStatus: 200\n\n{truncated}")
}

#[derive(Clone, Debug)]
pub struct ConvertConversationOptions {
    pub max_title_bytes: usize,
    /// Saved image attachment references keyed by export file id. Values are
    /// already serialized attachment references owned by the attachment crate.
    pub images: HashMap<String, Value>,
    /// Deterministic id source. Production passes UUID minting; tests pass a counter.
    pub create_id: fn(usize) -> String,
}

impl Default for ConvertConversationOptions {
    fn default() -> Self {
        Self {
            max_title_bytes: 200,
            images: HashMap::new(),
            create_id: default_id,
        }
    }
}

fn default_id(index: usize) -> String {
    format!("deepseek-import-{index:08x}")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvertedConversation {
    pub title: Option<String>,
    pub created_at: i64,
    /// Seed events contiguous from seq 0, without `session/end-seed`.
    pub events: Vec<Value>,
}

#[derive(Default)]
struct ReplyStep {
    content: Vec<Value>,
    calls: Vec<PendingCall>,
    elapsed_ms: i64,
    stage: Option<i64>,
}

struct PendingCall {
    block: Value,
    result: Vec<Value>,
    is_error: bool,
    meta: Option<Value>,
}

struct LogBuilder<'a> {
    options: &'a ConvertConversationOptions,
    events: Vec<Value>,
    time: i64,
    next_id: usize,
}

impl<'a> LogBuilder<'a> {
    fn new(options: &'a ConvertConversationOptions) -> Self {
        Self {
            options,
            events: Vec::new(),
            time: 0,
            next_id: 0,
        }
    }
    fn id(&mut self) -> String {
        self.next_id += 1;
        (self.options.create_id)(self.next_id)
    }
    fn at(&mut self, time: i64) {
        self.time = self.time.max(time);
    }
    fn add(
        &mut self,
        kind: &str,
        data: Value,
        surface_op: Option<&str>,
        source_event_seqs: Option<Vec<u64>>,
    ) -> u64 {
        let seq = self.events.len() as u64;
        let mut event = json!({"type":kind,"seq":seq,"time":self.time,"data":data});
        if let Some(surface_op) = surface_op {
            event["surfaceOp"] = json!(surface_op);
        }
        if let Some(source_event_seqs) = source_event_seqs {
            event["sourceEventSeqs"] = json!(source_event_seqs);
        }
        self.events.push(event);
        seq
    }

    fn user_message(&mut self, message: &ExportMessage) -> Result<Value, String> {
        let mut attachments = Vec::new();
        let mut lines = Vec::new();
        for fragment in fragments_of(message)? {
            match fragment {
                KnownFragment::Request { content } => lines.push(content),
                KnownFragment::File { files } => {
                    for file in files {
                        if file.is_image {
                            if let Some(image) = self.options.images.get(&file.id) {
                                attachments.push(json!({"type":"image","attachment":image}));
                                continue;
                            }
                        }
                        attachments
                            .push(json!({"type":"file","attachment":synthetic_file_ref(&file)}));
                    }
                }
                _ => {}
            }
        }
        let text = lines.join("\n");
        let mut content = attachments;
        if !text.trim().is_empty() {
            content.push(text_block(text));
        } else if content.is_empty() {
            content.push(text_block(""));
        }
        Ok(json!({"id":self.id(),"role":"user","content":content,"source":{"kind":"user"}}))
    }

    fn reply_steps(
        &mut self,
        reply: &ExportMessage,
    ) -> Result<(Vec<ReplyStep>, Option<String>), String> {
        let mut steps = Vec::new();
        let mut template = None;
        let mut current = ReplyStep::default();
        macro_rules! push_step {
            () => {
                if !current.content.is_empty() || !current.calls.is_empty() {
                    steps.push(std::mem::take(&mut current));
                }
            };
        }
        for fragment in fragments_of(reply)? {
            match fragment {
                KnownFragment::Think {
                    content,
                    elapsed_secs,
                } => {
                    if !content.is_empty() {
                        if !current.calls.is_empty() {
                            push_step!();
                        }
                        current
                            .content
                            .push(json!({"type":"reasoning","text":content}));
                    }
                    current.elapsed_ms += (elapsed_secs.unwrap_or(0.0) * 1000.0).round() as i64;
                }
                KnownFragment::Response { content } => {
                    if !content.is_empty() {
                        if !current.calls.is_empty() {
                            push_step!();
                        }
                        current.content.push(text_block(content));
                    }
                }
                KnownFragment::ToolSearch {
                    queries,
                    results,
                    status,
                    stage_id,
                } => {
                    if status.as_deref() == Some("WIP") {
                        continue;
                    }
                    let queries = queries
                        .into_iter()
                        .filter(|query| !query.trim().is_empty())
                        .collect::<Vec<_>>();
                    if status.as_deref() != Some("FAILED") && queries.is_empty() {
                        continue;
                    }
                    let id = self.id();
                    let block = json!({"type":"tool-call","id":id,"name":"web_search","arguments":json!({"queries":queries}).to_string()});
                    let call = if status.as_deref() == Some("FAILED") {
                        PendingCall {
                            block,
                            result: vec![text_block(
                                "Error: the export records this search as failed.",
                            )],
                            is_error: true,
                            meta: None,
                        }
                    } else {
                        let text = format_search_output(&results);
                        PendingCall {
                            block,
                            result: vec![text_block(text)],
                            is_error: false,
                            meta: Some(
                                json!({"kind":"web-search","sources":results,"truncated":false}),
                            ),
                        }
                    };
                    if let Some(stage) = stage_id {
                        if current
                            .stage
                            .is_some_and(|current_stage| stage != current_stage)
                        {
                            push_step!();
                        }
                        current.stage = Some(stage);
                    }
                    current.calls.push(call);
                }
                KnownFragment::ToolOpen {
                    status,
                    url,
                    title,
                    stage_id,
                } => {
                    let Some(url) = non_empty(&url) else { continue };
                    if status == "WIP" {
                        continue;
                    }
                    let id = self.id();
                    let block = json!({"type":"tool-call","id":id,"name":"web_fetch","arguments":json!({"url":url}).to_string()});
                    let call = if status != "FINISHED" {
                        PendingCall {
                            block,
                            result: vec![text_block("Error: the page could not be opened.")],
                            is_error: true,
                            meta: None,
                        }
                    } else {
                        PendingCall {
                            block,
                            result: vec![text_block(format_fetch_output(&url, non_empty(&title)))],
                            is_error: false,
                            meta: Some(
                                json!({"kind":"web-fetch","url":url,"statusCode":200,"truncated":false}),
                            ),
                        }
                    };
                    if let Some(stage) = stage_id {
                        if current
                            .stage
                            .is_some_and(|current_stage| stage != current_stage)
                        {
                            push_step!();
                        }
                        current.stage = Some(stage);
                    }
                    current.calls.push(call);
                }
                KnownFragment::ReadLink { results } => {
                    if let Some(text) = link_lines(&results) {
                        if !current.calls.is_empty() {
                            push_step!();
                        }
                        current.content.push(text_block(text));
                    }
                }
                KnownFragment::TemplateResponse { content } => {
                    if template.is_none() {
                        template = Some(content);
                    }
                }
                KnownFragment::ToolFind
                | KnownFragment::ToolImageSearch
                | KnownFragment::PartialFileRead
                | KnownFragment::Tip
                | KnownFragment::Request { .. }
                | KnownFragment::File { .. } => {}
            }
        }
        push_step!();
        Ok((steps, template))
    }

    fn close_turn(&mut self, turn: u64, step: u64, reason: Value) {
        self.add("step/end", json!({"turn":turn,"step":step}), None, None);
        self.add("turn/end", json!({"turn":turn,"reason":reason}), None, None);
    }

    fn turn(
        &mut self,
        turn: u64,
        user: &ExportMessage,
        reply: Option<&ExportMessage>,
    ) -> Result<(), String> {
        self.at(message_time(user)?);
        self.add("turn/start", json!({"turn":turn}), None, None);
        let mut step = 1;
        self.add("step/start", json!({"turn":turn,"step":step}), None, None);
        if turn == 1 {
            let head = json!({"id":self.id(),"role":"system","content":[],"source":{"kind":"system-prompt"}});
            self.add(
                "system/message",
                json!({"turn":turn,"step":step,"message":head}),
                Some("append"),
                None,
            );
        }
        let user_message = self.user_message(user)?;
        self.add("user/message", user_message, Some("append"), None);
        let Some(reply) = reply else {
            self.close_turn(turn, step, json!({"kind":"error","error":{"code":"DEEPSEEK_EXPORT_NO_REPLY","message":"The export contains no reply to this message."}}));
            return Ok(());
        };
        self.at(message_time(reply)?);
        let (steps, template) = self.reply_steps(reply)?;
        if let Some(excluded) = excluded_reply(reply, template, steps.len()) {
            self.close_turn(turn, step, json!({"kind":"error","error":excluded}));
            return Ok(());
        }
        let step_count = steps.len();
        for (position, reply_step) in steps.into_iter().enumerate() {
            if position > 0 {
                step += 1;
                self.add("step/start", json!({"turn":turn,"step":step}), None, None);
            }
            self.time += reply_step.elapsed_ms;
            let mut content = reply_step.content;
            content.extend(reply_step.calls.iter().map(|call| call.block.clone()));
            let message = json!({"id":self.id(),"role":"assistant","content":content,"source":{"kind":"assistant","provider":IMPORTED_PROVIDER,"model":IMPORTED_MODEL}});
            self.add(
                "assistant/message",
                json!({"turn":turn,"step":step,"message":message,"stream":[]}),
                Some("append"),
                None,
            );
            let call_seqs = reply_step.calls.iter().map(|call| {
                let block = &call.block;
                self.add("tool/call", json!({"turn":turn,"step":step,"callId":block["id"],"name":block["name"],"arguments":block["arguments"]}), None, None)
            }).collect::<Vec<_>>();
            for (index, call) in reply_step.calls.iter().enumerate() {
                let tool_message = json!({
                    "id":self.id(),"role":"tool","content":call.result,"isError":call.is_error,
                    "source":{"kind":"tool","callId":call.block["id"]},"toolCallId":call.block["id"]
                });
                let mut data = json!({"turn":turn,"step":step,"message":tool_message});
                if let Some(meta) = &call.meta {
                    data["meta"] = meta.clone();
                }
                self.add(
                    "tool/result",
                    data,
                    Some("append"),
                    Some(vec![call_seqs[index]]),
                );
            }
            if position + 1 < step_count {
                self.add("step/end", json!({"turn":turn,"step":step}), None, None);
            }
        }
        self.close_turn(turn, step, json!({"kind":"completed"}));
        Ok(())
    }
}

fn excluded_reply(
    reply: &ExportMessage,
    template: Option<String>,
    step_count: usize,
) -> Option<Value> {
    if let Some(template) = template {
        return Some(json!({"code":"DEEPSEEK_EXPORT_TEMPLATE_RESPONSE","message":template}));
    }
    if reply.status != "FINISHED" {
        let code = match reply.status.as_str() {
            "FAILED" => "DEEPSEEK_EXPORT_FAILED",
            "TIMEOUT" => "DEEPSEEK_EXPORT_TIMEOUT",
            "CONTEXT_LENGTH_EXCEEDED" => "DEEPSEEK_EXPORT_CONTEXT_LENGTH_EXCEEDED",
            "INCOMPLETE" => "DEEPSEEK_EXPORT_INCOMPLETE",
            "WIP" => "DEEPSEEK_EXPORT_WIP",
            _ => "DEEPSEEK_EXPORT_UNFINISHED_REPLY",
        };
        return Some(
            json!({"code":code,"message":format!("The original reply ended with status {:?} and is excluded from the model context.", reply.status)}),
        );
    }
    (step_count == 0).then(|| json!({"code":"DEEPSEEK_EXPORT_EMPTY_REPLY","message":"The original reply has no importable content."}))
}

/// Convert one conversation into the seed log of a DSH Session.
pub fn convert_conversation(
    file: &ExportSessionFile,
    options: &ConvertConversationOptions,
) -> Result<ConvertedConversation, String> {
    let chain = select_branch(file)?;
    let normalized = file
        .title
        .as_deref()
        .map(|title| normalize_session_title(title, options.max_title_bytes))
        .unwrap_or_default();
    let title = (!normalized.is_empty()).then_some(normalized);
    let mut log = LogBuilder::new(options);
    let mut turn = 0_u64;
    let mut withdrawn = 0_usize;
    let mut index = 0_usize;
    while index < chain.len() {
        let user = chain[index];
        if user.role != "USER" {
            index += 1;
            continue;
        }
        let next = chain.get(index + 1).copied();
        let reply = next.filter(|message| message.role == "ASSISTANT");
        if reply.is_some() {
            index += 1;
        }
        if reply.is_some_and(|reply| reply.status == "CONTENT_FILTER") {
            withdrawn += 1;
            index += 1;
            continue;
        }
        turn += 1;
        log.turn(turn, user, reply)?;
        if turn == 1 {
            if let Some(title) = &title {
                log.add(
                    "session/title",
                    json!({"title":title,"messageSeqs":[],"source":{"kind":"user"}}),
                    None,
                    None,
                );
            }
        }
        index += 1;
    }
    if turn == 0 {
        return Err(if withdrawn == 0 {
            "conversation has no user message".into()
        } else {
            "every question of the conversation was withdrawn by content filtering".into()
        });
    }
    let created_at = log
        .events
        .first()
        .and_then(|event| event.get("time"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Ok(ConvertedConversation {
        title,
        created_at,
        events: log.events,
    })
}

/// A durable Session sink the host implements. The importer stays pure and
/// deterministic while this narrow seam owns workspace/session persistence.
pub trait ImportSessionSink {
    fn workspace_exists(&mut self, workspace_id: &str) -> bool;
    fn workspace_path(&mut self, workspace_id: &str) -> Option<String>;
    fn write_session(
        &mut self,
        workspace_id: &str,
        created_at: i64,
        title: Option<&str>,
        events: &[Value],
    ) -> Result<String, String>;
}

/// Import a complete archive through a sink, newest conversations first. The
/// progress callback receives `(done,total)` after each successfully written session.
pub fn import_archive<S: ImportSessionSink>(
    archive_bytes: &[u8],
    workspace_id: &str,
    sink: &mut S,
    max_upload_bytes: u64,
    max_entry_bytes: u64,
    max_conversations: usize,
    mut progress: impl FnMut(usize, usize),
) -> Result<DeepseekChatImportResult, ExportSourceError> {
    if archive_bytes.len() as u64 > max_upload_bytes {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::TooLarge,
            format!("The file is too large: the limit is {max_upload_bytes} bytes."),
        ));
    }
    if !sink.workspace_exists(workspace_id) {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::WorkspaceNotFound,
            "The chosen workspace no longer exists.",
        ));
    }
    let archive = ExportArchive::open(archive_bytes, max_entry_bytes)?;
    let manifest = archive
        .read("manifest.json")
        .map_err(|error| {
            ExportSourceError::new(
                DeepseekChatImportFailureReason::UnreadableArchive,
                error.message,
            )
        })?
        .ok_or_else(|| {
            ExportSourceError::new(
                DeepseekChatImportFailureReason::MissingManifest,
                "manifest.json is missing",
            )
        })?;
    parse_manifest(&manifest)?;
    let index_bytes = archive
        .read("chat_session_index.json")
        .map_err(|error| {
            ExportSourceError::new(DeepseekChatImportFailureReason::MissingIndex, error.message)
        })?
        .ok_or_else(|| {
            ExportSourceError::new(
                DeepseekChatImportFailureReason::MissingIndex,
                "chat_session_index.json is missing",
            )
        })?;
    let mut rows = parse_session_index(&index_bytes)?;
    rows.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.inserted_at.cmp(&a.inserted_at))
    });
    let conversation_count = rows.len();
    let chosen = rows.into_iter().take(max_conversations).collect::<Vec<_>>();
    let omitted_by_limit = conversation_count.saturating_sub(chosen.len());
    if chosen.is_empty() {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::NoConversations,
            "The export contains no conversations that can be imported.",
        ));
    }
    let total = chosen.len();
    let mut session_ids = Vec::new();
    let mut skipped = Vec::new();
    let workspace_path = sink.workspace_path(workspace_id).unwrap_or_default();
    for row in chosen {
        let entry = format!("chat_sessions/{}.json", row.id);
        let imported = (|| -> Result<(Option<String>, i64, Vec<Value>), String> {
            let bytes = archive
                .read(&entry)
                .map_err(|error| error.message)?
                .ok_or_else(|| format!("archive entry {entry} is missing"))?;
            let file = parse_session_file(&bytes)?;
            let converted = convert_conversation(&file, &ConvertConversationOptions::default())?;
            Ok((converted.title, converted.created_at, converted.events))
        })();
        match imported {
            Ok((title, created_at, events)) => {
                match sink.write_session(workspace_id, created_at, title.as_deref(), &events) {
                    Ok(id) => {
                        session_ids.push(id);
                        progress(session_ids.len(), total);
                    }
                    Err(reason) => skipped.push(DeepseekChatImportSkip {
                        conversation_id: row.id.clone(),
                        title: None,
                        reason,
                    }),
                }
            }
            Err(reason) => {
                let title = archive
                    .read(&entry)
                    .ok()
                    .flatten()
                    .and_then(|bytes| parse_session_file(&bytes).ok())
                    .and_then(|file| file.title);
                skipped.push(DeepseekChatImportSkip {
                    conversation_id: row.id,
                    title,
                    reason,
                });
            }
        }
    }
    if session_ids.is_empty() && skipped.is_empty() {
        return Err(ExportSourceError::new(
            DeepseekChatImportFailureReason::NoConversations,
            "The export contains no conversations that can be imported.",
        ));
    }
    Ok(DeepseekChatImportResult {
        workspace_id: workspace_id.into(),
        workspace_path,
        session_ids,
        conversation_count,
        omitted_by_limit,
        skipped,
    })
}

/// Encode one NDJSON upload-progress line exactly as the Host route emits it.
pub fn encode_ndjson_line(line: &DeepseekChatImportLine) -> String {
    let mut encoded = serde_json::to_string(line).unwrap_or_else(|_| "{}".into());
    encoded.push('\n');
    encoded
}

/// Validate that a converted seed log has contiguous sequence numbers and non-decreasing times.
pub fn validate_seed_events(events: &[Value]) -> Result<(), String> {
    let mut last_time = None;
    let mut seen_turns = HashSet::new();
    for (index, event) in events.iter().enumerate() {
        if event.get("seq").and_then(Value::as_u64) != Some(index as u64) {
            return Err(format!("event at index {index} has a non-contiguous seq"));
        }
        let time = event
            .get("time")
            .and_then(Value::as_i64)
            .ok_or("event time must be an integer")?;
        if last_time.is_some_and(|last| time < last) {
            return Err("event times decrease".into());
        }
        last_time = Some(time);
        if event.get("type").and_then(Value::as_str) == Some("turn/start") {
            if let Some(turn) = event
                .get("data")
                .and_then(|x| x.get("turn"))
                .and_then(Value::as_u64)
            {
                if !seen_turns.insert(turn) {
                    return Err(format!("turn {turn} starts twice"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(
        id: u64,
        parent: Option<u64>,
        role: &str,
        status: &str,
        fragments: Vec<Value>,
    ) -> ExportMessage {
        ExportMessage {
            id,
            parent_id: parent,
            role: role.into(),
            status: status.into(),
            inserted_at: "2026-01-01T00:00:00Z".into(),
            fragments,
        }
    }

    #[test]
    fn branch_selection_follows_current_message() {
        let file = ExportSessionFile {
            id: "c".into(),
            title: None,
            current_message_id: Some(2),
            inserted_at: "2026-01-01T00:00:00Z".into(),
            messages: vec![
                message(1, None, "USER", "FINISHED", vec![]),
                message(2, Some(1), "ASSISTANT", "FINISHED", vec![]),
                message(3, Some(1), "ASSISTANT", "FINISHED", vec![]),
            ],
        };
        let chain = select_branch(&file).unwrap();
        assert_eq!(
            chain.iter().map(|message| message.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn title_normalization_collapses_whitespace_and_respects_utf8() {
        assert_eq!(
            normalize_session_title(" hello\n\tworld  ", 100),
            "hello world"
        );
        assert_eq!(normalize_session_title("ééé", 3), "é");
    }

    #[test]
    fn content_filter_removes_entire_exchange() {
        let file = ExportSessionFile {
            id: "c".into(),
            title: Some("x".into()),
            current_message_id: None,
            inserted_at: "2026-01-01T00:00:00Z".into(),
            messages: vec![
                message(
                    1,
                    None,
                    "USER",
                    "FINISHED",
                    vec![json!({"type":"REQUEST","content":"q"})],
                ),
                message(
                    2,
                    Some(1),
                    "ASSISTANT",
                    "CONTENT_FILTER",
                    vec![json!({"type":"RESPONSE","content":"hidden"})],
                ),
            ],
        };
        assert!(
            convert_conversation(&file, &ConvertConversationOptions::default())
                .unwrap_err()
                .contains("content filtering")
        );
    }

    #[test]
    fn conversion_builds_contiguous_seed_events() {
        let file = ExportSessionFile {
            id: "c".into(),
            title: Some("Title".into()),
            current_message_id: None,
            inserted_at: "2026-01-01T00:00:00Z".into(),
            messages: vec![
                message(
                    1,
                    None,
                    "USER",
                    "FINISHED",
                    vec![json!({"type":"REQUEST","content":"q"})],
                ),
                message(
                    2,
                    Some(1),
                    "ASSISTANT",
                    "FINISHED",
                    vec![json!({"type":"RESPONSE","content":"a"})],
                ),
            ],
        };
        let converted =
            convert_conversation(&file, &ConvertConversationOptions::default()).unwrap();
        assert_eq!(converted.title.as_deref(), Some("Title"));
        validate_seed_events(&converted.events).unwrap();
        assert!(converted.events.iter().any(|event| event.get("type").and_then(Value::as_str) == Some("assistant/message")));
    }
}
