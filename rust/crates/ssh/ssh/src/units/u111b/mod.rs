//! Migration unit `u111b`: private SSH helper protocol and wire schemas.
//!
//! The native port keeps the administrative channel small and explicit: JSON
//! frames with a four-byte big-endian length, strict protocol versioning,
//! bounded request classes, cancellation without rollback claims, and separate
//! TLS-PSK capabilities for high-volume process streams.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;

pub const SSH_PROTOCOL_VERSION: u32 = 3;
pub const SSH_MAX_PROCESS_HANDLES: usize = 128;
pub const SSH_MAX_TEXT_STREAMS: usize = 128;
pub const SSH_STREAM_CIPHER: &str = "PSK-AES256-GCM-SHA384";
pub const SSH_STREAM_TLS_VERSION: &str = "TLSv1.2";
pub const SSH_STREAM_IDENTITY: &str = "dsh-stream";
pub const SSH_ABSOLUTE_FRAME_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError(pub String);
impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ProtocolError {}
type PResult<T> = Result<T, ProtocolError>;
fn error(message: impl Into<String>) -> ProtocolError {
    ProtocolError(message.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestClass {
    Ordinary,
    Heartbeat,
    Close,
    ProcessTerminate,
    FsStreamClose,
}

pub fn request_class(method: &str) -> RequestClass {
    match method {
        "heartbeat" => RequestClass::Heartbeat,
        "close" => RequestClass::Close,
        "process.terminate" => RequestClass::ProcessTerminate,
        "fs.streamClose" => RequestClass::FsStreamClose,
        _ => RequestClass::Ordinary,
    }
}

pub fn request_class_limit(class: RequestClass, ordinary_limit: usize) -> usize {
    match class {
        RequestClass::Ordinary => ordinary_limit,
        RequestClass::Heartbeat | RequestClass::Close => 1,
        RequestClass::ProcessTerminate => SSH_MAX_PROCESS_HANDLES,
        RequestClass::FsStreamClose => SSH_MAX_TEXT_STREAMS,
    }
}

/// Capacity accounting shared by client pending calls and helper active
/// handlers. Management operations receive independent credits so a saturated
/// ordinary queue cannot prevent termination, stream close, heartbeat, or
/// helper shutdown.
#[derive(Debug, Clone)]
pub struct RequestBudget {
    ordinary_limit: usize,
    active: HashMap<RequestClass, usize>,
}

impl RequestBudget {
    pub fn new(ordinary_limit: usize) -> Self {
        Self {
            ordinary_limit,
            active: HashMap::new(),
        }
    }

    pub fn admit(&mut self, method: &str) -> PResult<RequestClass> {
        let class = request_class(method);
        let limit = request_class_limit(class, self.ordinary_limit);
        let count = self.active.get(&class).copied().unwrap_or(0);
        if count >= limit {
            return Err(error("SSH helper pending request limit reached"));
        }
        self.active.insert(class, count + 1);
        Ok(class)
    }

    pub fn release(&mut self, class: RequestClass) {
        if let Some(count) = self.active.get_mut(&class) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.active.remove(&class);
            }
        }
    }

    pub fn count(&self, class: RequestClass) -> usize {
        self.active.get(&class).copied().unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteErrorBody {
    pub name: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SshFrame {
    Request {
        id: String,
        method: String,
        params: Value,
    },
    Result {
        id: String,
        value: Value,
    },
    Error {
        id: String,
        error: RemoteErrorBody,
    },
    Cancel {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteOperationError {
    pub message: String,
    pub code: Option<String>,
}
impl fmt::Display for RemoteOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RemoteOperationError {}

fn valid_uuid(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    parts.len() == 5
        && parts[0].len() == 8
        && parts[1].len() == 4
        && parts[2].len() == 4
        && parts[3].len() == 4
        && parts[4].len() == 12
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn validate_frame(frame: &SshFrame) -> PResult<()> {
    let id = match frame {
        SshFrame::Request { id, .. }
        | SshFrame::Result { id, .. }
        | SshFrame::Error { id, .. }
        | SshFrame::Cancel { id } => id,
    };
    if !valid_uuid(id) {
        return Err(error("SSH helper frame id must be a UUID"));
    }
    if let SshFrame::Request { method, .. } = frame {
        if method.is_empty() || method.bytes().any(|byte| byte == 0) {
            return Err(error("SSH helper method must be non-empty and NUL-free"));
        }
    }
    Ok(())
}

/// Serialize one frame and prepend its exact big-endian byte length. A frame
/// over the peer's configured bound is rejected before any byte is emitted.
pub fn encode_frame(frame: &SshFrame, max_frame_bytes: usize) -> PResult<Vec<u8>> {
    validate_frame(frame)?;
    let body = serde_json::to_vec(frame)
        .map_err(|err| error(format!("SSH frame is not serializable: {err}")))?;
    if body.is_empty() || body.len() > max_frame_bytes {
        return Err(error("SSH helper frame exceeds its byte limit"));
    }
    let mut output = Vec::with_capacity(body.len() + 4);
    output.extend_from_slice(&(body.len() as u32).to_be_bytes());
    output.extend_from_slice(&body);
    Ok(output)
}

/// Incremental strict frame decoder. Bytes may arrive in arbitrary TCP chunks;
/// partial headers/payloads remain buffered while invalid zero/oversized sizes
/// fail the connection because continuation would be ambiguous.
#[derive(Debug, Clone)]
pub struct FrameDecoder {
    max_frame_bytes: usize,
    bytes: Vec<u8>,
}

impl FrameDecoder {
    pub fn new(max_frame_bytes: usize) -> Self {
        Self {
            max_frame_bytes,
            bytes: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> PResult<Vec<SshFrame>> {
        self.bytes.extend_from_slice(bytes);
        let mut frames = Vec::new();
        loop {
            if self.bytes.len() < 4 {
                break;
            }
            let size =
                u32::from_be_bytes([self.bytes[0], self.bytes[1], self.bytes[2], self.bytes[3]])
                    as usize;
            if size == 0 || size > self.max_frame_bytes {
                return Err(error("SSH helper sent an invalid frame length"));
            }
            if self.bytes.len() < size + 4 {
                break;
            }
            let payload: Vec<u8> = self.bytes.drain(..size + 4).skip(4).collect();
            let frame: SshFrame = serde_json::from_slice(&payload)
                .map_err(|_| error("SSH helper sent malformed frame JSON"))?;
            validate_frame(&frame)?;
            frames.push(frame);
        }
        Ok(frames)
    }

    pub fn finish(self) -> PResult<()> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(error(
                "SSH helper disconnected during a frame; outcome is unknown",
            ))
        }
    }
}

/// Interpret one response for a pending operation. A reply for an unknown id
/// is ignored because cancellation does not prove the remote mutation stopped.
pub fn response_outcome(frame: SshFrame) -> Option<Result<Value, RemoteOperationError>> {
    match frame {
        SshFrame::Result { value, .. } => Some(Ok(value)),
        SshFrame::Error { error, .. } => Some(Err(RemoteOperationError {
            message: error.message,
            code: error.code,
        })),
        _ => None,
    }
}

pub fn validate_remote_path(path: &str) -> PResult<()> {
    if path.len() < 1 || !path.starts_with('/') || path.contains('\0') {
        Err(error("expected an absolute POSIX path"))
    } else {
        Ok(())
    }
}

pub fn validate_hex_256(value: &str) -> PResult<()> {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(error("expected a lowercase hexadecimal SHA-256 value"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteEntryType {
    File,
    Directory,
    Symlink,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteTarget {
    #[serde(rename = "targetKey")]
    pub target_key: String,
    #[serde(rename = "displayPath")]
    pub display_path: String,
}
impl RemoteTarget {
    pub fn validate(&self) -> PResult<()> {
        validate_remote_path(&self.target_key)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteInfo {
    pub version: String,
    #[serde(rename = "type")]
    pub kind: RemoteEntryType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePolicy {
    pub mode: SandboxMode,
    #[serde(rename = "workspaceRoot")]
    pub workspace_root: String,
    #[serde(
        rename = "additionalWritableRoots",
        skip_serializing_if = "Option::is_none"
    )]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}
impl FilePolicy {
    pub fn validate(&self) -> PResult<()> {
        validate_remote_path(&self.workspace_root)?;
        if let Some(roots) = &self.additional_writable_roots {
            for root in roots {
                validate_remote_path(root)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WriteIntentWire {
    CreateIfAbsent,
    ReplaceIfVersion { version: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditWire {
    #[serde(rename = "oldString")]
    pub old_string: String,
    #[serde(rename = "newString")]
    pub new_string: String,
    #[serde(rename = "replaceAll")]
    pub replace_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteResultWire {
    pub operation: String,
    pub version: String,
    pub before: Option<String>,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditResultWire {
    pub version: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchHunkWire {
    #[serde(rename = "lineNumber")]
    pub line_number: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(rename = "oldLines")]
    pub old_lines: Vec<String>,
    #[serde(rename = "newLines")]
    pub new_lines: Vec<String>,
    #[serde(rename = "isEndOfFile")]
    pub is_end_of_file: bool,
}
impl PatchHunkWire {
    pub fn validate(&self) -> PResult<()> {
        if self.line_number == 0 {
            Err(error("patch hunk lineNumber must be positive"))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionGuard {
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveOptionsWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hunks: Option<Vec<PatchHunkWire>>,
    #[serde(rename = "expectedSource", skip_serializing_if = "Option::is_none")]
    pub expected_source: Option<VersionGuard>,
    #[serde(
        rename = "expectedDestination",
        skip_serializing_if = "Option::is_none"
    )]
    pub expected_destination: Option<WriteIntentWire>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MoveResultWire {
    Complete {
        #[serde(rename = "sourceBefore")]
        source_before: Option<String>,
        destination: WriteResultWire,
        #[serde(rename = "sourceDeleted")]
        source_deleted: bool,
    },
    Partial {
        #[serde(rename = "sourceBefore")]
        source_before: Option<String>,
        destination: WriteResultWire,
        #[serde(rename = "sourceDeleted")]
        source_deleted: bool,
        #[serde(rename = "sourceFailure")]
        source_failure: RemoteErrorBody,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionWire {
    #[serde(rename = "maxBytes")]
    pub max_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spill: Option<CollectionSpillWire>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionSpillWire {
    #[serde(rename = "maxBytes")]
    pub max_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StdinWire {
    Mode(String),
    Data { data: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OutputWire {
    Mode(String),
    Collection(CollectionWire),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StdioWire {
    pub stdin: StdinWire,
    pub stdout: OutputWire,
    pub stderr: OutputWire,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalWire {
    #[serde(rename = "terminalType")]
    pub terminal_type: String,
    pub rows: usize,
    pub cols: usize,
    #[serde(rename = "shellActivity", skip_serializing_if = "Option::is_none")]
    pub shell_activity: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpawnRequestWire {
    pub argv: Vec<String>,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, Option<String>>>,
    #[serde(rename = "graceMs")]
    pub grace_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdio: Option<StdioWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalWire>,
}
impl SpawnRequestWire {
    pub fn validate(&self) -> PResult<()> {
        if self.argv.is_empty() || self.argv.iter().any(|arg| arg.contains('\0')) {
            return Err(error("spawn argv must be non-empty and NUL-free"));
        }
        validate_remote_path(&self.cwd)?;
        if self.grace_ms == 0 {
            return Err(error("graceMs must be positive"));
        }
        if self.stdio.is_some() == self.terminal.is_some() {
            return Err(error("select ordinary or terminal execution"));
        }
        if let Some(terminal) = &self.terminal {
            if terminal.terminal_type.is_empty() || terminal.rows == 0 || terminal.cols == 0 {
                return Err(error(
                    "terminal type, rows, and cols must be non-empty positive values",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperHello {
    pub protocol: u32,
    pub hash: String,
    pub kind: String,
    pub platform: String,
    #[serde(rename = "nodeVersion")]
    pub node_version: String,
    pub executable: String,
    pub root: String,
    pub workspace: String,
    #[serde(rename = "bootstrapHash", skip_serializing_if = "Option::is_none")]
    pub bootstrap_hash: Option<String>,
}
impl HelperHello {
    pub fn validate(&self) -> PResult<()> {
        if self.protocol != SSH_PROTOCOL_VERSION {
            return Err(error("SSH helper protocol version mismatch"));
        }
        validate_hex_256(&self.hash)?;
        if let Some(hash) = &self.bootstrap_hash {
            validate_hex_256(hash)?;
        }
        if self.kind != "node-script" && self.kind != "executable" {
            return Err(error("unknown SSH helper kind"));
        }
        if self.platform != "linux" && self.platform != "darwin" {
            return Err(error("unsupported SSH helper platform"));
        }
        validate_remote_path(&self.executable)?;
        validate_remote_path(&self.root)?;
        validate_remote_path(&self.workspace)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamEndpoint {
    pub path: String,
    pub capability: String,
}
impl StreamEndpoint {
    pub fn validate(&self) -> PResult<()> {
        validate_remote_path(&self.path)?;
        validate_hex_256(&self.capability)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessOutcome {
    #[serde(rename = "exitCode")]
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSnapshot {
    /// Base64 text exactly as carried by the JSON protocol.
    pub tail: String,
    #[serde(rename = "totalBytes")]
    pub total_bytes: usize,
}

pub fn output_snapshot_frame_limit(max_bytes: usize) -> usize {
    SSH_ABSOLUTE_FRAME_LIMIT.min(max_bytes.saturating_mul(2).saturating_add(1024))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalForeground {
    #[serde(rename = "processGroupId")]
    pub process_group_id: u32,
    #[serde(rename = "inputWaiting")]
    pub input_waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalActivity {
    pub state: String,
    pub revision: u64,
}
impl TerminalActivity {
    pub fn validate(&self) -> PResult<()> {
        if !matches!(self.state.as_str(), "idle" | "busy" | "unknown") {
            return Err(error(
                "terminal activity state must be idle, busy, or unknown",
            ));
        }
        if self.revision > 9_007_199_254_740_991 {
            return Err(error(
                "terminal activity revision exceeds the safe integer range",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPskParameters {
    pub ciphers: &'static str,
    pub min_version: &'static str,
    pub max_version: &'static str,
    pub identity: &'static str,
    pub key_hex: String,
}

/// Construct the exact certificate-free PSK parameters for one forwarded
/// stream. The key is authentication material for TLS only and is never sent
/// as stream data; invalid capability shape fails before connecting.
pub fn stream_tls_parameters(capability: &str) -> PResult<TlsPskParameters> {
    validate_hex_256(capability)?;
    Ok(TlsPskParameters {
        ciphers: SSH_STREAM_CIPHER,
        min_version: SSH_STREAM_TLS_VERSION,
        max_version: SSH_STREAM_TLS_VERSION,
        identity: SSH_STREAM_IDENTITY,
        key_hex: capability.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id() -> String {
        "123e4567-e89b-42d3-a456-426614174000".into()
    }

    #[test]
    fn frames_round_trip_through_incremental_decoder() {
        let frame = SshFrame::Request {
            id: id(),
            method: "heartbeat".into(),
            params: json!(null),
        };
        let encoded = encode_frame(&frame, 1024).unwrap();
        let mut decoder = FrameDecoder::new(1024);
        assert!(decoder.push(&encoded[..3]).unwrap().is_empty());
        let frames = decoder.push(&encoded[3..]).unwrap();
        assert_eq!(frames, vec![frame]);
        decoder.finish().unwrap();
    }

    #[test]
    fn invalid_frame_size_fails_loudly() {
        let mut decoder = FrameDecoder::new(8);
        assert!(decoder.push(&0u32.to_be_bytes()).is_err());
    }

    #[test]
    fn management_budgets_are_independent() {
        let mut budget = RequestBudget::new(1);
        let ordinary = budget.admit("fs.read").unwrap();
        assert!(budget.admit("fs.write").is_err());
        assert!(budget.admit("heartbeat").is_ok());
        budget.release(ordinary);
        assert!(budget.admit("fs.write").is_ok());
    }

    #[test]
    fn spawn_requires_exactly_one_execution_kind() {
        let spawn = SpawnRequestWire {
            argv: vec!["/bin/sh".into()],
            cwd: "/tmp".into(),
            env: None,
            grace_ms: 1000,
            stdio: None,
            terminal: None,
        };
        assert!(spawn.validate().is_err());
    }

    #[test]
    fn stream_tls_uses_fixed_psk_aead_contract() {
        let capability = "a".repeat(64);
        let params = stream_tls_parameters(&capability).unwrap();
        assert_eq!(params.ciphers, "PSK-AES256-GCM-SHA384");
        assert_eq!(params.min_version, "TLSv1.2");
    }
}
