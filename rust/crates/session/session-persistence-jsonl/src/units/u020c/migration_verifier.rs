//! Isolated verification for staged or competing current JSONL generations.
//!
//! Ports `migration-verifier.ts` and the request validation half of
//! `worker.ts`. Rust has no Node Worker Thread; each verification runs on one
//! bounded blocking thread behind the same process-wide concurrency limit of
//! two. Successful work is never terminated after reporting: the join handle
//! is awaited for the worker's natural completion, exactly like the oracle's
//! zero-exit handshake.

use crate::codec::{JsonlCompression, SessionLogScanner};
use crate::generation::JsonlPhysicalIdentity;
use crate::units::u020c::cancellation::CancellationToken;
use crate::units::u020c::sha256::sha256_hex;
use crate::units::u020c::zstd::{create_zstd_frame_decoder, scan_zstd_frames};
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId};
use dsh_llm_llm::units::u085a::{AssistantStreamRecord, BlockAssembler, expand_assistant_stream};
use dsh_session_session_format::SessionFormatRecovery;
use dsh_session_session_format_catalog::units::u030c::{
    current::validate_installed_current_session_artifact,
    format::SessionFormatArtifact as InstalledSessionFormatArtifact,
};
use dsh_session_session_persistence::{
    SessionLocation, SessionPersistenceError, assert_stored_id, validate_stored_events,
};
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Process-wide memory bound for full-generation verification isolates.
pub const MAX_CONCURRENT_VERIFIERS: usize = 2;

/// Physical byte prefix already proven to be a valid complete generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonlExpectedPrefix {
    pub bytes: u64,
    pub digest: String,
}

/// Small physical identity returned by an isolated generation verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonlVerifiedGeneration {
    pub identity: VerifiedPhysicalIdentity,
    pub bytes: u64,
    pub digest: String,
}

/// Serializable stat identity used on the verifier wire. Numeric fields mirror
/// the bigint values in the TypeScript worker protocol; JavaScript consumers
/// must treat them as exact-safe filesystem identities, not event positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPhysicalIdentity {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
}

impl From<JsonlPhysicalIdentity> for VerifiedPhysicalIdentity {
    fn from(value: JsonlPhysicalIdentity) -> Self {
        Self {
            dev: value.dev,
            ino: value.ino,
            size: value.size,
            mtime_ns: value.mtime_ns,
            ctime_ns: value.ctime_ns,
        }
    }
}

impl From<VerifiedPhysicalIdentity> for JsonlPhysicalIdentity {
    fn from(value: VerifiedPhysicalIdentity) -> Self {
        Self {
            dev: value.dev,
            ino: value.ino,
            size: value.size,
            mtime_ns: value.mtime_ns,
            ctime_ns: value.ctime_ns,
        }
    }
}

/// Worker request payload, wire-compatible with `worker.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationRequest {
    pub path: String,
    pub compression: JsonlCompression,
    pub expected_id: String,
    pub expected_event_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_prefix: Option<JsonlExpectedPrefix>,
}

/// Worker response payload, wire-compatible with `worker.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VerificationResponse {
    Ok {
        ok: bool,
        result: JsonlVerifiedGeneration,
    },
    Err {
        ok: bool,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

/// Failure produced by scheduler cancellation or isolated verification.
#[derive(Debug, Clone)]
pub struct MigrationVerificationError {
    message: String,
}

impl MigrationVerificationError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for MigrationVerificationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MigrationVerificationError {}

impl From<SessionPersistenceError> for MigrationVerificationError {
    fn from(value: SessionPersistenceError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<std::io::Error> for MigrationVerificationError {
    fn from(value: std::io::Error) -> Self {
        Self::new(value.to_string())
    }
}

fn cancelled() -> MigrationVerificationError {
    MigrationVerificationError::new("migration verifier aborted")
}

fn verifier_semaphore() -> &'static tokio::sync::Semaphore {
    static SEMAPHORE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_VERIFIERS))
}

fn metadata_identity(metadata: &std::fs::Metadata) -> JsonlPhysicalIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return JsonlPhysicalIdentity {
            dev: metadata.dev(),
            ino: metadata.ino(),
            size: metadata.size(),
            mtime_ns: i128::from(metadata.mtime_nsec()),
            ctime_ns: i128::from(metadata.ctime_nsec()),
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        return JsonlPhysicalIdentity {
            dev: u64::from(metadata.volume_serial_number()),
            ino: metadata.file_index(),
            size: metadata.file_size(),
            mtime_ns: i128::from(metadata.last_write_time()),
            ctime_ns: i128::from(metadata.creation_time()),
        };
    }
    #[cfg(not(any(unix, windows)))]
    {
        JsonlPhysicalIdentity {
            dev: 0,
            ino: 0,
            size: metadata.len(),
            mtime_ns: 0,
            ctime_ns: 0,
        }
    }
}

fn identity_key(identity: &JsonlPhysicalIdentity) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        identity.dev, identity.ino, identity.size, identity.mtime_ns, identity.ctime_ns
    )
}

fn finish_current_generation_scan(
    scanner: SessionLogScanner,
) -> Result<crate::codec::SessionLogScan, SessionPersistenceError> {
    let input_bytes = scanner.checkpoint().input_bytes;
    let decoded = scanner.finish()?;
    if decoded.committed_bytes != input_bytes {
        return Err(SessionPersistenceError::corruption(
            "current session generation has a torn physical tail",
        ));
    }
    Ok(decoded)
}

fn assert_independent_header_frame(plaintext: &[u8]) -> Result<(), SessionPersistenceError> {
    if plaintext.is_empty()
        || plaintext.iter().position(|byte| *byte == b'\n') != Some(plaintext.len() - 1)
    {
        return Err(SessionPersistenceError::corruption(
            "corrupt Zstandard session log: first frame is not exactly one header line",
        ));
    }
    Ok(())
}

fn safe_integer(value: &serde_json::Value) -> Option<i64> {
    if let Some(value) = value.as_i64() {
        return (value.unsigned_abs() <= MAX_SAFE_INTEGER).then_some(value);
    }
    if let Some(value) = value.as_u64() {
        return i64::try_from(value)
            .ok()
            .filter(|value| value.unsigned_abs() <= MAX_SAFE_INTEGER);
    }
    value.as_f64().and_then(|value| {
        (value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER as f64).then_some(value as i64)
    })
}

fn exact_record_keys(
    record: &serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
    label: &str,
) -> Result<(), String> {
    if record.len() != keys.len() || !keys.iter().all(|key| record.contains_key(*key)) {
        return Err(format!(
            "{label} Assistant stream record must contain exactly {}",
            keys.join(", ")
        ));
    }
    Ok(())
}

fn string_array(value: Option<&serde_json::Value>, label: &str) -> Result<usize, String> {
    let Some(items) = value.and_then(serde_json::Value::as_array) else {
        return Err(format!("{label} must be a string array"));
    };
    if items.iter().any(|item| !item.is_string()) {
        return Err(format!("{label} must be a string array"));
    }
    Ok(items.len())
}

fn validate_stream_run(
    record: &serde_json::Map<String, serde_json::Value>,
    members: usize,
    label: &str,
) -> Result<(), String> {
    let Some(time0) = record.get("time0").and_then(safe_integer) else {
        return Err("Assistant stream time must be a safe integer".into());
    };
    match record.get("index").and_then(safe_integer) {
        Some(index) if index >= 0 => {}
        _ => return Err(format!("{label} index must be a non-negative safe integer")),
    }
    let Some(dt) = record.get("dt").and_then(serde_json::Value::as_array) else {
        return Err(format!("{label} dt must contain safe integers"));
    };
    if dt.iter().any(|gap| safe_integer(gap).is_none()) {
        return Err(format!("{label} dt must contain safe integers"));
    }
    if dt.len() + 1 != members {
        return Err(format!(
            "{label} dt length must be one less than its members"
        ));
    }
    let mut time = time0;
    for gap in dt {
        let gap = safe_integer(gap).expect("validated above");
        time = time
            .checked_add(gap)
            .filter(|time| time.unsigned_abs() <= MAX_SAFE_INTEGER)
            .ok_or_else(|| format!("{label} member times must stay safe integers"))?;
    }
    Ok(())
}

fn validate_assistant_stream_record(value: &serde_json::Value) -> Result<(), String> {
    let Some(record) = value.as_object() else {
        return Err("Assistant stream record must be an object".into());
    };
    match record.get("type").and_then(serde_json::Value::as_str) {
        Some(kind @ ("text-chunks" | "reasoning-chunks")) => {
            exact_record_keys(record, &["type", "time0", "index", "dt", "texts"], kind)?;
            let members = string_array(record.get("texts"), &format!("{kind} texts"))?;
            if members == 0 {
                return Err(format!("{kind} texts must be non-empty"));
            }
            validate_stream_run(record, members, kind)
        }
        Some("tool-call-chunks") => {
            let keys: &[&str] = if record.contains_key("name") {
                &["type", "time0", "index", "dt", "id", "name", "args"]
            } else {
                &["type", "time0", "index", "dt", "id", "args"]
            };
            exact_record_keys(record, keys, "tool-call-chunks")?;
            let members = string_array(record.get("args"), "tool-call-chunks args")?;
            if members == 0 {
                return Err("tool-call-chunks args must be non-empty".into());
            }
            if record
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_none_or(str::is_empty)
            {
                return Err("tool-call-chunks id must be a non-empty string".into());
            }
            if record
                .get("name")
                .is_some_and(|name| name.as_str().is_none_or(str::is_empty))
            {
                return Err("tool-call-chunks name must be a non-empty string".into());
            }
            validate_stream_run(record, members, "tool-call-chunks")
        }
        Some("chunk") => {
            exact_record_keys(record, &["type", "time", "chunk"], "chunk")?;
            if record.get("time").and_then(safe_integer).is_none() {
                return Err("Assistant stream time must be a safe integer".into());
            }
            if !record
                .get("chunk")
                .is_some_and(serde_json::Value::is_object)
            {
                return Err("Assistant stream raw chunk must be a lossless JSON object".into());
            }
            Ok(())
        }
        other => Err(format!(
            "Unsupported Assistant stream record {}",
            serde_json::to_string(&other.unwrap_or("<missing>")).unwrap_or_default()
        )),
    }
}

fn validated_assistant_stream(
    value: &serde_json::Value,
) -> Result<Vec<AssistantStreamRecord>, String> {
    let Some(records) = value.as_array() else {
        return Err("Assistant stream must be an array".into());
    };
    for record in records {
        validate_assistant_stream_record(record)?;
    }
    records
        .iter()
        .map(AssistantStreamRecord::deserialize)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn optional_json_equal(
    actual: Option<&serde_json::Value>,
    expected: Option<serde_json::Value>,
) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual == &expected,
        _ => false,
    }
}

/// Fully replay embedded streams only inside isolated current-generation verification.
fn assert_current_assistant_streams(
    events: &[dsh_core::events::EventEnvelope],
) -> Result<(), MigrationVerificationError> {
    for (index, event) in events.iter().enumerate() {
        if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
            continue;
        }
        let invalid = |reason: String| {
            MigrationVerificationError::new(format!(
                "seed {} at index {index} has an invalid embedded stream: {reason}",
                event.kind
            ))
        };
        let stream_value = event
            .data
            .get("stream")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let stream = validated_assistant_stream(&stream_value).map_err(invalid)?;
        let timed = expand_assistant_stream(&stream).map_err(invalid)?;
        let mut assembler = BlockAssembler::new();
        for member in &timed {
            assembler.push(&member.chunk);
        }
        if event.kind == "assistant/attempt" || timed.is_empty() {
            continue;
        }
        let interrupted = event.data.get("interrupted") == Some(&serde_json::Value::Bool(true));
        let content = if interrupted {
            assembler.interrupted_blocks()
        } else {
            assembler.try_blocks().map_err(invalid)?
        };
        let content = serde_json::to_value(content).map_err(|error| invalid(error.to_string()))?;
        let message = event
            .data
            .get("message")
            .and_then(serde_json::Value::as_object);
        if message.and_then(|message| message.get("content")) != Some(&content) {
            return Err(MigrationVerificationError::new(format!(
                "seed assistant/message at index {index} content disagrees with its embedded stream"
            )));
        }
        let usage = assembler
            .usage()
            .map(|usage| serde_json::to_value(usage).expect("usage serializes"));
        if !optional_json_equal(event.data.get("usage"), usage) {
            return Err(MigrationVerificationError::new(format!(
                "seed assistant/message at index {index} usage disagrees with its embedded stream"
            )));
        }
        let replay = assembler
            .replay_state()
            .map(|replay| serde_json::to_value(replay).expect("replay state serializes"));
        let actual_replay = message
            .and_then(|message| message.get("source"))
            .and_then(serde_json::Value::as_object)
            .and_then(|source| source.get("replayState"));
        if !optional_json_equal(actual_replay, replay) {
            return Err(MigrationVerificationError::new(format!(
                "seed assistant/message at index {index} replay state disagrees with its embedded stream"
            )));
        }
    }
    Ok(())
}

fn validate_current_session_log(
    generation: &crate::codec::SessionLogScan,
) -> Result<(), MigrationVerificationError> {
    let header = serde_json::to_value(&generation.meta)
        .map_err(|error| MigrationVerificationError::new(error.to_string()))?;
    let events = generation
        .events
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| MigrationVerificationError::new(error.to_string()))?;
    validate_installed_current_session_artifact(&InstalledSessionFormatArtifact {
        header,
        inherited_event_count: generation.inherited_event_count.get(),
        events,
    })
    .map_err(|error| MigrationVerificationError::new(error.to_string()))
}

/// Decode one complete current generation in strict mode.
pub fn decode_current_generation(
    bytes: &[u8],
    compression: JsonlCompression,
) -> Result<crate::codec::SessionLogScan, SessionPersistenceError> {
    if compression == JsonlCompression::None {
        let Some(header_end) = bytes.iter().position(|byte| *byte == b'\n') else {
            return Err(SessionPersistenceError::corruption(
                "empty or header-less session log",
            ));
        };
        let mut scanner =
            SessionLogScanner::new(&bytes[..=header_end], SessionFormatRecovery::Strict)?;
        scanner.write(&bytes[header_end + 1..])?;
        return finish_current_generation_scan(scanner);
    }

    let scan = scan_zstd_frames(bytes, None)
        .map_err(|err| SessionPersistenceError::corruption(err.message()))?;
    if scan.frames.is_empty() {
        return Err(SessionPersistenceError::corruption(
            "empty or header-less Zstandard session log",
        ));
    }
    if scan.torn_start.is_some() {
        return Err(SessionPersistenceError::corruption(
            "current session generation has a torn physical tail",
        ));
    }
    let mut decoder = create_zstd_frame_decoder();
    let plaintext =
        crate::units::u020c::zstd::ZstdFrameDecoder::decode(&mut decoder, bytes, &scan.frames)
            .map_err(|err| SessionPersistenceError::corruption(err.message()))?;
    let mut frames = plaintext.into_iter();
    let header = frames.next().ok_or_else(|| {
        SessionPersistenceError::corruption("empty or header-less Zstandard session log")
    })?;
    assert_independent_header_frame(&header)?;
    let mut scanner = SessionLogScanner::new(&header, SessionFormatRecovery::Strict)?;
    for chunk in frames {
        scanner.write(&chunk)?;
    }
    finish_current_generation_scan(scanner)
}

/// Read and validate one complete current generation for an isolated verifier.
pub fn verify_current_generation(
    path: impl AsRef<Path>,
    compression: JsonlCompression,
    expected_id: &str,
    expected_event_count: u64,
    expected_prefix: Option<&JsonlExpectedPrefix>,
) -> Result<JsonlVerifiedGeneration, MigrationVerificationError> {
    let path = path.as_ref();
    let before = metadata_identity(&std::fs::metadata(path)?);
    let bytes = std::fs::read(path)?;
    let after = metadata_identity(&std::fs::metadata(path)?);

    if let Some(expected_prefix) = expected_prefix {
        let expected_bytes = usize::try_from(expected_prefix.bytes).map_err(|_| {
            MigrationVerificationError::new("expected prefix byte count exceeds usize")
        })?;
        if bytes.len() < expected_bytes {
            return Err(MigrationVerificationError::new(
                "target bytes are shorter than the migrated generation",
            ));
        }
        let digest = sha256_hex(&bytes[..expected_bytes]);
        if digest != expected_prefix.digest {
            return Err(MigrationVerificationError::new(
                "target bytes do not begin with the migrated generation",
            ));
        }
        return Ok(JsonlVerifiedGeneration {
            identity: after.into(),
            bytes: expected_prefix.bytes,
            digest,
        });
    }

    if identity_key(&before) != identity_key(&after) {
        return Err(MigrationVerificationError::new(
            "current session generation changed during verification",
        ));
    }
    let generation = decode_current_generation(&bytes, compression)?;
    let location = Some(SessionLocation {
        kind: "jsonl".into(),
        path: path.to_path_buf(),
    });
    validate_stored_events(&generation.meta, &generation.events, location)?;
    let expected = SessionId::from(expected_id);
    assert_stored_id(&expected, &generation.meta).map_err(|err| match err {
        SessionPersistenceError::Corruption { .. } => MigrationVerificationError::new(format!(
            "current session generation contains id \"{}\", expected \"{expected_id}\"",
            generation.meta.id.as_str()
        )),
        other => MigrationVerificationError::new(other.to_string()),
    })?;
    if generation.events.len() as u64 != expected_event_count {
        return Err(MigrationVerificationError::new(format!(
            "current session generation contains {} events, expected {expected_event_count}",
            generation.events.len()
        )));
    }

    validate_current_session_log(&generation)?;
    assert_current_assistant_streams(&generation.events)?;
    Ok(JsonlVerifiedGeneration {
        identity: after.into(),
        bytes: bytes.len() as u64,
        digest: sha256_hex(&bytes),
    })
}

/// Verify one current generation on a bounded blocking verification thread.
///
/// The semaphore grants at most two concurrent isolates in FIFO order. A
/// cancellation while queued prevents the operation from starting; a
/// cancellation while running detaches the caller without waiting for the
/// CPU-bound verifier, while the native thread remains bounded by the same
/// permit until natural completion.
pub async fn verify_current_generation_in_worker(
    path: impl Into<PathBuf>,
    compression: JsonlCompression,
    expected_id: impl Into<String>,
    expected_event_count: u64,
    expected_prefix: Option<JsonlExpectedPrefix>,
    signal: Option<CancellationToken>,
) -> Result<JsonlVerifiedGeneration, MigrationVerificationError> {
    let acquire = verifier_semaphore().acquire();
    let permit = if let Some(signal) = signal.clone() {
        tokio::select! {
            () = signal.cancelled() => return Err(cancelled()),
            permit = acquire => permit.map_err(|_| MigrationVerificationError::new("migration verifier scheduler closed"))?,
        }
    } else {
        acquire
            .await
            .map_err(|_| MigrationVerificationError::new("migration verifier scheduler closed"))?
    };

    if let Some(signal) = &signal
        && signal.is_cancelled()
    {
        drop(permit);
        return Err(cancelled());
    }

    let path = path.into();
    let expected_id = expected_id.into();
    let worker = tokio::task::spawn_blocking(move || {
        verify_current_generation(
            path,
            compression,
            &expected_id,
            expected_event_count,
            expected_prefix.as_ref(),
        )
    });
    let result = if let Some(signal) = signal {
        tokio::select! {
            () = signal.cancelled() => Err(cancelled()),
            joined = worker => joined.map_err(|err| {
                MigrationVerificationError::new(format!("migration verifier exited before reporting a result (join error: {err})"))
            })?,
        }
    } else {
        worker.await.map_err(|err| {
            MigrationVerificationError::new(format!(
                "migration verifier exited before reporting a result (join error: {err})"
            ))
        })?
    };
    drop(permit);
    result
}

/// Parse one worker request with the exact malformed-input rules of `worker.ts`.
pub fn parse_verification_request(
    value: &serde_json::Value,
) -> Result<VerificationRequest, MigrationVerificationError> {
    let Some(object) = value.as_object() else {
        return Err(MigrationVerificationError::new(
            "migration verifier request must be an object",
        ));
    };
    let malformed = || MigrationVerificationError::new("migration verifier request is malformed");
    let path = object
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(malformed)?;
    let compression = match object.get("compression").and_then(|v| v.as_str()) {
        Some("none") => JsonlCompression::None,
        Some("zstd") => JsonlCompression::Zstd,
        _ => return Err(malformed()),
    };
    let expected_id = object
        .get("expectedId")
        .and_then(|v| v.as_str())
        .ok_or_else(malformed)?;
    let count_value = object
        .get("expectedEventCount")
        .and_then(|v| v.as_u64())
        .ok_or_else(malformed)?;
    if count_value > MAX_SAFE_INTEGER {
        return Err(malformed());
    }
    let expected_prefix = match object.get("expectedPrefix") {
        None | Some(serde_json::Value::Null) => None,
        Some(prefix) => {
            let bytes = prefix
                .get("bytes")
                .and_then(|v| v.as_u64())
                .ok_or_else(malformed)?;
            let digest = prefix
                .get("digest")
                .and_then(|v| v.as_str())
                .ok_or_else(malformed)?;
            if bytes > MAX_SAFE_INTEGER
                || digest.len() != 64
                || !digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(malformed());
            }
            Some(JsonlExpectedPrefix {
                bytes,
                digest: digest.to_owned(),
            })
        }
    };
    Ok(VerificationRequest {
        path: path.to_owned(),
        compression,
        expected_id: expected_id.to_owned(),
        expected_event_count: count_value,
        expected_prefix,
    })
}

/// Execute the worker body in-process and produce its wire-shaped response.
pub async fn verify_worker_request(value: serde_json::Value) -> VerificationResponse {
    match parse_verification_request(&value).and_then(|request| {
        verify_current_generation(
            &request.path,
            request.compression,
            &request.expected_id,
            request.expected_event_count,
            request.expected_prefix.as_ref(),
        )
    }) {
        Ok(result) => VerificationResponse::Ok { ok: true, result },
        Err(error) => VerificationResponse::Err {
            ok: false,
            message: error.message().to_owned(),
            stack: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{encode_event_line, encode_header_line};
    use crate::units::u020c::zstd::compress_zstd_frame;
    use dsh_core::events::EventEnvelope;
    use dsh_core::ids::{SessionId, SessionSeq};
    use dsh_core::session_header::SessionHeader;
    use serde_json::json;

    fn event() -> EventEnvelope {
        EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1,
            data: json!({"turn": 1}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dsh-jsonl-verifier-{name}-{}", std::process::id()))
    }

    #[tokio::test]
    async fn verifies_none_generation_and_prefix_digest() {
        let path = temp_path("none");
        let header = SessionHeader::new(SessionId::from("s-verify"), 1);
        let mut bytes = encode_header_line(&header, None).unwrap().into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(encode_event_line(&event()).unwrap().as_bytes());
        bytes.push(b'\n');
        std::fs::write(&path, &bytes).unwrap();
        let verified =
            verify_current_generation(&path, JsonlCompression::None, "s-verify", 1, None).unwrap();
        assert_eq!(verified.bytes, bytes.len() as u64);
        assert_eq!(verified.digest.len(), 64);

        let prefix = JsonlExpectedPrefix {
            bytes: bytes.len() as u64,
            digest: verified.digest.clone(),
        };
        let prefixed =
            verify_current_generation(&path, JsonlCompression::None, "ignored", 0, Some(&prefix))
                .unwrap();
        assert_eq!(prefixed.digest, verified.digest);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn verifies_zstd_generation_in_isolated_scheduler() {
        let path = temp_path("zstd");
        let header = SessionHeader::new(SessionId::from("s-zstd"), 1);
        let mut header_line = encode_header_line(&header, None).unwrap().into_bytes();
        header_line.push(b'\n');
        let mut event_line = encode_event_line(&event()).unwrap().into_bytes();
        event_line.push(b'\n');
        let mut bytes = compress_zstd_frame(header_line).await.unwrap();
        bytes.extend_from_slice(&compress_zstd_frame(event_line).await.unwrap());
        std::fs::write(&path, bytes).unwrap();
        let verified = verify_current_generation_in_worker(
            &path,
            JsonlCompression::Zstd,
            "s-zstd",
            1,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(verified.digest.len(), 64);
        let _ = std::fs::remove_file(path);
    }

    fn assistant_message_event(content: &str) -> EventEnvelope {
        EventEnvelope {
            kind: "assistant/message".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1,
            data: json!({
                "turn": 0,
                "step": 0,
                "stream": [
                    {"type":"chunk","time":1,"chunk":{"type":"block-start","index":0,"blockType":"text"}},
                    {"type":"text-chunks","time0":2,"index":0,"dt":[1],"texts":["hel","lo"]},
                    {"type":"chunk","time":4,"chunk":{"type":"usage","usage":{"inputTokens":2,"outputTokens":1}}},
                    {"type":"chunk","time":5,"chunk":{"type":"finish","reason":{"kind":"stop"},"replayState":{"response":{"id":"response-1"}}}},
                ],
                "message": {
                    "id": "assistant-1",
                    "role": "assistant",
                    "content": [{"type":"text","text":content}],
                    "source": {
                        "kind": "model",
                        "provider": "test",
                        "model": "test-model",
                        "replayState": {"response":{"id":"response-1"}},
                    },
                },
                "usage": {"inputTokens":2,"outputTokens":1},
                "interrupted": false,
            }),
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        }
    }

    fn write_assistant_generation(path: &Path, event: &EventEnvelope) {
        let header = SessionHeader::new(SessionId::from("assistant-verify"), 1);
        let mut bytes = encode_header_line(&header, None).unwrap().into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(encode_event_line(event).unwrap().as_bytes());
        bytes.push(b'\n');
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn verifier_replays_embedded_assistant_streams() {
        let path = temp_path("assistant-stream");
        write_assistant_generation(&path, &assistant_message_event("hello"));
        verify_current_generation(&path, JsonlCompression::None, "assistant-verify", 1, None)
            .unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn verifier_refuses_assistant_content_stream_mismatch() {
        let path = temp_path("assistant-stream-mismatch");
        write_assistant_generation(&path, &assistant_message_event("wrong"));
        let error =
            verify_current_generation(&path, JsonlCompression::None, "assistant-verify", 1, None)
                .unwrap_err();
        assert!(error.message().contains("content disagrees"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn parses_exact_worker_request_shape() {
        let value = json!({
            "path": "/stage",
            "compression": "none",
            "expectedId": "session",
            "expectedEventCount": 2,
            "expectedPrefix": {"bytes": 3, "digest": "a".repeat(64)},
        });
        let parsed = parse_verification_request(&value).unwrap();
        assert_eq!(parsed.path, "/stage");
        assert_eq!(parsed.expected_event_count, 2);
        assert_eq!(parsed.expected_prefix.unwrap().digest.len(), 64);

        assert!(
            parse_verification_request(&json!(null))
                .unwrap_err()
                .message()
                .contains("must be an object")
        );
        assert!(
            parse_verification_request(&json!({"path":"/stage"}))
                .unwrap_err()
                .message()
                .contains("malformed")
        );
    }
}
