//! Migration unit `u006a` for `packages/acp/acp`.
//!
//! Implements the automation-only ACP bridge's pure protocol semantics: turn
//! stop-reason mapping, strict content admission/projection, MCP declaration
//! validation/normalization, committed-event update conversion, prompt
//! correlation state, and teardown decisions behind narrow core facades.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use base64::Engine;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use sha2::Digest;

/// Map a harness turn ending to ACP's terminal reason vocabulary.
pub fn turn_end_to_stop_reason(kind: &str) -> &'static str {
    match kind {
        "interrupted" => "cancelled",
        "max-tokens" => "max_tokens",
        // Aborted/blocked/error quiesce without explicit client cancellation;
        // the ACP bridge settles explicit cancellation out of band.
        _ => "end_turn",
    }
}

/// Content-admission failure category used by the protocol handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpContentFailureKind {
    Invalid,
    Internal,
}

/// Error with a stable ACP request-failure category and no raw binary payload.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct AcpContentError {
    pub message: String,
    pub kind: AcpContentFailureKind,
}
impl AcpContentError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: AcpContentFailureKind::Invalid,
        }
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: AcpContentFailureKind::Internal,
        }
    }
}

pub const IMAGE_MEDIA_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

fn canonical_base64(value: &str) -> bool {
    if value.len() % 4 != 0
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        return false;
    }
    if let Some(first) = value.find('=') {
        if !value[first..].chars().all(|c| c == '=') || value.len() - first > 2 {
            return false;
        }
    }
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .is_ok()
}

/// One ACP wire content block, represented losslessly for the stable subset and
/// preserving extension fields for forward-compatible rejection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpContentBlock {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
    ResourceLink {
        uri: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
    },
    Audio {
        #[serde(flatten)]
        data: Map<String, Value>,
    },
    Resource {
        #[serde(flatten)]
        data: Map<String, Value>,
    },
}

/// Core content block vocabulary needed by the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum CoreContentBlock {
    Text {
        text: String,
    },
    Image {
        attachment: ImageAttachmentRef,
    },
    Reasoning {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub id: String,
    pub media_type: String,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveImageAttachment {
    pub data: Vec<u8>,
    pub media_type: String,
}

fn decode_image(data: &str, mime_type: &str) -> Result<SaveImageAttachment, AcpContentError> {
    if !IMAGE_MEDIA_TYPES.contains(&mime_type) {
        return Err(AcpContentError::invalid(
            "image mimeType must be image/png, image/jpeg, image/webp, or image/gif",
        ));
    }
    if !canonical_base64(data) {
        return Err(AcpContentError::invalid(
            "image data must be canonical base64",
        ));
    }
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| AcpContentError::invalid("image data must be canonical base64"))?;
    Ok(SaveImageAttachment {
        data,
        media_type: mime_type.into(),
    })
}

/// Render one baseline resource link into the core's current text vocabulary.
pub fn resource_link_text(uri: &str, name: Option<&str>, description: Option<&str>) -> String {
    let label = name.filter(|value| !value.is_empty()).unwrap_or(uri);
    let mut text = format!("[{label}]({uri})");
    if let Some(description) = description.filter(|value| !value.is_empty()) {
        text.push_str("\n");
        text.push_str(description);
    }
    text
}

/// Admission result: text/image core blocks plus the image batch to persist.
#[derive(Debug, Clone, PartialEq)]
pub struct AcpPromptAdmission {
    /// Reconstructed ordered content after the image references are saved.
    pub items: Vec<AcpPromptItem>,
    pub images: Vec<SaveImageAttachment>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AcpPromptItem {
    Text(String),
    ImageIndex(usize),
}

/// Validate and stage ACP prompt blocks. Audio and embedded resources are
/// rejected; adjacent text/resource-link content coalesces; images keep order.
pub fn admit_acp_prompt_blocks(
    prompt: &[AcpContentBlock],
    image_enabled: bool,
) -> Result<AcpPromptAdmission, AcpContentError> {
    let mut images = Vec::new();
    let mut staged = Vec::new();
    for block in prompt {
        match block {
            AcpContentBlock::Text { text } => staged.push(AcpPromptItem::Text(text.clone())),
            AcpContentBlock::ResourceLink {
                uri,
                name,
                description,
            } => {
                staged.push(AcpPromptItem::Text(resource_link_text(
                    uri,
                    name.as_deref(),
                    description.as_deref(),
                )));
            }
            AcpContentBlock::Image { data, mime_type } => {
                if !image_enabled {
                    return Err(AcpContentError::invalid(
                        "image prompt content is not enabled for this connection",
                    ));
                }
                images.push(decode_image(data, mime_type)?);
                staged.push(AcpPromptItem::ImageIndex(images.len() - 1));
            }
            AcpContentBlock::Audio { .. } => {
                return Err(AcpContentError::invalid(
                    "audio prompt content is not supported",
                ));
            }
            AcpContentBlock::Resource { .. } => {
                return Err(AcpContentError::invalid(
                    "embedded resource prompt content is not supported",
                ));
            }
        }
    }
    let mut items: Vec<AcpPromptItem> = Vec::new();
    for item in staged {
        match (items.last_mut(), &item) {
            (Some(AcpPromptItem::Text(prefix)), AcpPromptItem::Text(text)) => prefix.push_str(text),
            _ => items.push(item),
        }
    }
    let nonempty = items.iter().any(|item| match item {
        AcpPromptItem::ImageIndex(_) => true,
        AcpPromptItem::Text(text) => !text.trim().is_empty(),
    });
    if !nonempty {
        return Err(AcpContentError::invalid("empty prompt"));
    }
    Ok(AcpPromptAdmission { items, images })
}

/// Convert one committed assistant block to ACP wire content. `read_image` is
/// the attachment-store facade and must return verified bytes for the ref.
pub async fn assistant_block_to_acp(
    block: &CoreContentBlock,
    read_image: impl futures::Future<Output = Result<(ImageAttachmentRef, Vec<u8>), String>>,
) -> Result<Option<AcpContentBlock>, AcpContentError> {
    match block {
        CoreContentBlock::Text { text } if !text.is_empty() => {
            Ok(Some(AcpContentBlock::Text { text: text.clone() }))
        }
        CoreContentBlock::Text { .. }
        | CoreContentBlock::Reasoning { .. }
        | CoreContentBlock::Other => Ok(None),
        CoreContentBlock::Image { .. } => {
            let (reference, bytes) = read_image.await.map_err(|_| {
                AcpContentError::internal(
                    "cannot deliver assistant image: the attachment is unavailable or corrupt",
                )
            })?;
            Ok(Some(AcpContentBlock::Image {
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
                mime_type: reference.media_type,
            }))
        }
    }
}

/// Convert committed assistant content to ordered standard updates.
pub fn assistant_updates(
    message_id: &str,
    content: &[CoreContentBlock],
    converted: Vec<Option<AcpContentBlock>>,
    usage: Option<(u64, u64)>,
) -> Vec<Value> {
    let mut updates = Vec::new();
    let mut converted = converted.into_iter();
    for block in content {
        match block {
            CoreContentBlock::Reasoning { text } if !text.is_empty() => updates.push(dsh_prelude::serde_json::json!({
                "sessionUpdate":"agent_thought_chunk","messageId":message_id,"content":{"type":"text","text":text}
            })),
            CoreContentBlock::Reasoning { .. } => {}
            _ => if let Ok(value) = dsh_prelude::serde_json::to_value(converted.next().flatten()) {
                if !value.is_null() {
                    updates.push(dsh_prelude::serde_json::json!({
                        "sessionUpdate":"agent_message_chunk","messageId":message_id,"content":value
                    }));
                }
            },
        }
    }
    if let Some((used, size)) = usage {
        updates.push(dsh_prelude::serde_json::json!({"sessionUpdate":"usage_update","used":used,"size":size}));
    }
    updates
}

/// Start one generic ACP tool lifecycle from the durable call fact. Malformed
/// model JSON stays an opaque string rather than dropping the update.
pub fn tool_call_update(call_id: &str, name: &str, arguments: &str) -> Value {
    let raw_input = dsh_prelude::serde_json::from_str::<Value>(arguments)
        .unwrap_or_else(|_| Value::String(arguments.into()));
    dsh_prelude::serde_json::json!({
        "sessionUpdate":"tool_call","toolCallId":call_id,"title":name,"kind":"other","status":"in_progress","rawInput":raw_input
    })
}

/// Finish one generic ACP tool lifecycle.
pub fn tool_result_update(call_id: &str, is_error: bool, content: Vec<AcpContentBlock>) -> Value {
    dsh_prelude::serde_json::json!({
        "sessionUpdate":"tool_call_update","toolCallId":call_id,"status":if is_error{"failed"}else{"completed"},
        "content":content.into_iter().map(|content| dsh_prelude::serde_json::json!({"type":"content","content":content})).collect::<Vec<_>>()
    })
}

/// Caller-correctable MCP declaration failure.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct AcpMcpConfigError(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpMcpServer {
    Stdio {
        name: String,
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    Http {
        name: String,
        url: String,
        headers: Vec<(String, String)>,
    },
    Other {
        name: String,
        transport: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpClientConfig {
    Stdio {
        server_name: String,
        command: String,
        args: Vec<String>,
        env: HashMap<String, String>,
        cwd: String,
    },
    StreamableHttp {
        server_name: String,
        url: String,
        headers: HashMap<String, String>,
    },
}

/// Produce a stable DSH tool namespace from ACP's human-readable server name.
pub fn normalize_server_name(name: &str) -> Result<String, AcpMcpConfigError> {
    if name.trim().is_empty() || name.chars().any(|c| c.is_control()) {
        return Err(AcpMcpConfigError(
            "mcpServers contains an invalid server name".into(),
        ));
    }
    if name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Ok(name.into());
    }
    let mut slug = String::new();
    let mut last_separator = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            slug.push(c);
            last_separator = false;
        } else if !last_separator {
            slug.push('_');
            last_separator = true;
        }
    }
    let slug = slug.trim_matches('_').chars().take(20).collect::<String>();
    let slug = if slug.is_empty() {
        "server".into()
    } else {
        slug
    };
    let digest = format!("{:x}", sha2::Sha256::digest(name.as_bytes()));
    Ok(format!("{slug}_{}", &digest[..8])
        .chars()
        .take(32)
        .collect())
}

fn entries_to_record(
    entries: &[(String, String)],
    field: &str,
    header: bool,
) -> Result<HashMap<String, String>, AcpMcpConfigError> {
    let mut result = HashMap::new();
    let mut names = HashSet::new();
    for (name, value) in entries {
        if header {
            if name.is_empty()
                || name.bytes().any(|b| {
                    b < 33
                        || b == 127
                        || matches!(
                            b,
                            b'(' | b')'
                                | b'<'
                                | b'>'
                                | b'@'
                                | b','
                                | b';'
                                | b':'
                                | b'\\'
                                | b'"'
                                | b'/'
                                | b'['
                                | b']'
                                | b'?'
                                | b'='
                                | b'{'
                                | b'}'
                        )
                })
                || value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
            {
                return Err(AcpMcpConfigError(format!(
                    "{field} contains an invalid header entry"
                )));
            }
        } else if name.is_empty()
            || name.contains('=')
            || name.contains('\0')
            || value.contains('\0')
        {
            return Err(AcpMcpConfigError(format!(
                "{field} contains an invalid environment entry"
            )));
        }
        let identity = if header {
            name.to_ascii_lowercase()
        } else {
            name.clone()
        };
        if !names.insert(identity) {
            return Err(AcpMcpConfigError(format!(
                "{field} contains duplicate name: {name}"
            )));
        }
        result.insert(name.clone(), value.clone());
    }
    Ok(result)
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') || path.starts_with("\\\\")
}

fn http_url(value: &str) -> bool {
    (value.starts_with("http://") || value.starts_with("https://"))
        && value.len() > 7
        && !value.chars().any(char::is_whitespace)
}

/// Validate one session's complete stdio/HTTP MCP server list. Normalized
/// duplicate names, duplicate env/header keys, relative commands, non-HTTP
/// URLs, and unsupported transports are invalid params.
pub fn resolve_mcp_configs(
    servers: &[AcpMcpServer],
    session_cwd: &str,
) -> Result<Vec<McpClientConfig>, AcpMcpConfigError> {
    let mut names = HashSet::new();
    let mut out = Vec::new();
    for (index, server) in servers.iter().enumerate() {
        let raw_name = match server {
            AcpMcpServer::Stdio { name, .. }
            | AcpMcpServer::Http { name, .. }
            | AcpMcpServer::Other { name, .. } => name,
        };
        let server_name = normalize_server_name(raw_name)?;
        if !names.insert(server_name.clone()) {
            return Err(AcpMcpConfigError(format!(
                "mcpServers contains duplicate normalized name: {server_name}"
            )));
        }
        match server {
            AcpMcpServer::Stdio {
                command, args, env, ..
            } => {
                if !absolute(command) {
                    return Err(AcpMcpConfigError(format!(
                        "mcpServers[{index}].command must be an absolute path"
                    )));
                }
                out.push(McpClientConfig::Stdio {
                    server_name,
                    command: command.clone(),
                    args: args.clone(),
                    env: entries_to_record(env, &format!("mcpServers[{index}].env"), false)?,
                    cwd: session_cwd.into(),
                });
            }
            AcpMcpServer::Http { url, headers, .. } => {
                if !http_url(url) {
                    return Err(AcpMcpConfigError(format!(
                        "mcpServers[{index}].url must be an absolute HTTP(S) URL"
                    )));
                }
                out.push(McpClientConfig::StreamableHttp {
                    server_name,
                    url: url.clone(),
                    headers: entries_to_record(
                        headers,
                        &format!("mcpServers[{index}].headers"),
                        true,
                    )?,
                });
            }
            AcpMcpServer::Other { transport, .. } => {
                return Err(AcpMcpConfigError(format!(
                    "mcpServers[{index}] transport {transport} is not supported"
                )));
            }
        }
    }
    Ok(out)
}

/// One in-flight prompt's correlation/settlement state. This is the semantic
/// core of `AcpSession`; the transport adapter owns actual Agent calls.
#[derive(Debug, Default)]
pub struct AcpPromptState {
    pub message_id: Option<String>,
    pub message_queued: bool,
    pub turn: Option<u64>,
    pub end_reason: Option<String>,
    pub output_error: Option<String>,
    pub agent_error: Option<String>,
    pub settlement_started: bool,
}

impl AcpPromptState {
    /// Process turn correlation. A new turn clears a previous end reason.
    pub fn turn_started(&mut self, turn: u64) {
        if self.turn.is_some() {
            self.turn = Some(turn);
            self.end_reason = None;
        }
    }
    pub fn turn_claimed(&mut self, turn: u64) {
        self.turn = Some(turn);
    }
    pub fn turn_ended(&mut self, turn: u64, reason: String) {
        if self.turn == Some(turn) {
            self.end_reason = Some(reason);
        }
    }
    pub fn stop_reason(&self) -> Option<&'static str> {
        self.end_reason.as_deref().map(turn_end_to_stop_reason)
    }
}

/// Bridge-owned session registry. Same-id impostors are rejected by exact
/// opaque agent token equality rather than by id alone.
#[derive(Default)]
pub struct AcpSessionRegistry {
    sessions: Mutex<HashMap<String, Arc<str>>>,
}

impl AcpSessionRegistry {
    pub fn insert(&self, session_id: impl Into<String>, agent_token: Arc<str>) {
        self.sessions
            .lock()
            .expect("acp sessions poisoned")
            .insert(session_id.into(), agent_token);
    }
    pub fn owned_record(&self, session_id: &str, agent_token: &Arc<str>) -> Option<Arc<str>> {
        let owned = self
            .sessions
            .lock()
            .expect("acp sessions poisoned")
            .get(session_id)?
            .clone();
        (Arc::ptr_eq(&owned, agent_token) || owned == *agent_token).then_some(owned)
    }
    pub fn remove(&self, session_id: &str) {
        self.sessions
            .lock()
            .expect("acp sessions poisoned")
            .remove(session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_reason_mapping() {
        assert_eq!(turn_end_to_stop_reason("completed"), "end_turn");
        assert_eq!(turn_end_to_stop_reason("max-tokens"), "max_tokens");
        assert_eq!(turn_end_to_stop_reason("interrupted"), "cancelled");
        assert_eq!(turn_end_to_stop_reason("aborted"), "end_turn");
    }
    #[test]
    fn server_names_are_stable() {
        assert_eq!(
            normalize_server_name("valid_Name-1").unwrap(),
            "valid_Name-1"
        );
        let normalized = normalize_server_name("My Server!").unwrap();
        assert!(normalized.starts_with("My_Server_"));
        assert!(normalized.len() <= 32);
    }
    #[test]
    fn empty_prompt_is_invalid() {
        assert!(
            admit_acp_prompt_blocks(&[AcpContentBlock::Text { text: "  ".into() }], false).is_err()
        );
    }
}
