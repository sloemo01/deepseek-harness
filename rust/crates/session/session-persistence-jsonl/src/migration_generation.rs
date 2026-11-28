//! Durable whole-generation publication for JSONL Session artifacts.
//!
//! Ports the migration runtime of
//! `packages/session/session-persistence-jsonl/src/generation.ts`: stable
//! physical reads, streaming historical decode through the format catalog,
//! synced stage encoding, isolated verification, and exclusive immutable
//! successor publication. Format packages transform parsed JSON values; this
//! module owns the physical encoding, exact source identity, immutable
//! generation files, and exclusive current-generation publication.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsh_prelude::serde_json::Value;
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{
    SessionFormatArtifact, SessionFormatEvent, SessionFormatHeader, SessionFormatRestore,
};
use dsh_session_session_persistence::SessionPersistenceError;

use crate::codec::{JsonlCompression, generation_log_filename};
use crate::generation::JsonlPhysicalIdentity;
use crate::units::u020c::cancellation::CancellationToken;
use crate::units::u020c::migration_verifier::{
    JsonlExpectedPrefix, verify_current_generation_in_worker,
};
use crate::units::u020c::zstd::{
    compress_zstd_frame_sync, create_zstd_frame_decoder, scan_zstd_frames,
};

/// Cap each synchronous encode slice; matches the oracle's migration work chunk.
pub const MIGRATION_WORK_CHUNK_BYTES: usize = 1024 * 1024;
/// Cap each durable write behind the encode chunking; matches the oracle.
pub const MIGRATION_WRITE_CHUNK_BYTES: usize = 4 * 1024 * 1024;

fn corruption(message: impl Into<String>) -> SessionPersistenceError {
    SessionPersistenceError::corruption(message)
}

/// A historical source changed after its single decode and migration pass.
#[derive(Debug, Clone)]
pub struct JsonlGenerationSourceChangedError {
    pub path: PathBuf,
}

impl std::fmt::Display for JsonlGenerationSourceChangedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "historical session generation changed during migration: \"{}\"",
            self.path.display()
        )
    }
}

/// A historical artifact is intact, but the format edge refuses its contents.
#[derive(Debug, Clone)]
pub struct JsonlGenerationUnsupportedMigrationError {
    pub from_version: u64,
    pub reason: String,
}

impl std::fmt::Display for JsonlGenerationUnsupportedMigrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

/// A current-generation filename already names different or invalid bytes.
#[derive(Debug, Clone)]
pub struct JsonlGenerationTargetConflictError {
    pub path: PathBuf,
    pub reason: String,
}

impl std::fmt::Display for JsonlGenerationTargetConflictError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "current session generation already exists at \"{}\": {}",
            self.path.display(),
            self.reason
        )
    }
}

/// Failures produced by the generation migration runtime before seam translation.
#[derive(Debug)]
pub enum JsonlGenerationError {
    Persistence(SessionPersistenceError),
    Format(SessionFormatError),
    SourceChanged(JsonlGenerationSourceChangedError),
    UnsupportedMigration(JsonlGenerationUnsupportedMigrationError),
    TargetConflict(JsonlGenerationTargetConflictError),
    Io(std::io::Error),
    Cancelled,
}

impl std::fmt::Display for JsonlGenerationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Persistence(error) => write!(f, "{error}"),
            Self::Format(error) => write!(f, "{error}"),
            Self::SourceChanged(error) => write!(f, "{error}"),
            Self::UnsupportedMigration(error) => write!(f, "{error}"),
            Self::TargetConflict(error) => write!(f, "{error}"),
            Self::Io(error) => write!(f, "{error}"),
            Self::Cancelled => f.write_str("migration preparation aborted"),
        }
    }
}

impl std::error::Error for JsonlGenerationError {}

impl From<SessionPersistenceError> for JsonlGenerationError {
    fn from(value: SessionPersistenceError) -> Self {
        Self::Persistence(value)
    }
}

impl From<std::io::Error> for JsonlGenerationError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<SessionFormatError> for JsonlGenerationError {
    fn from(value: SessionFormatError) -> Self {
        Self::Format(value)
    }
}

/// Pure adapter between backend-owned JSONL framing and the format catalog.
pub trait JsonlGenerationFormatAdapter: Send + Sync {
    fn current_version(&self) -> u64;
    /// Create the single-pass codec and migration state for a historical header.
    fn create_restore(
        &self,
        header: &Value,
    ) -> Result<Box<dyn SessionFormatRestore>, SessionFormatError>;
    /// Encode one current header record without materializing body rows.
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<Value, SessionFormatError>;
    /// Encode one current event record.
    fn encode_event(&self, event: &SessionFormatEvent) -> Result<Value, SessionFormatError>;
}

/// Exact bytes of one stable file revision with the stat identity that proved it stable.
pub struct StablePhysicalFile {
    pub bytes: Vec<u8>,
    pub identity: JsonlPhysicalIdentity,
}

fn metadata_identity(metadata: &fs::Metadata) -> JsonlPhysicalIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        JsonlPhysicalIdentity {
            dev: metadata.dev(),
            ino: metadata.ino(),
            size: metadata.size(),
            mtime_ns: i128::from(metadata.mtime_nsec()),
            ctime_ns: i128::from(metadata.ctime_nsec()),
        }
    }
    #[cfg(not(unix))]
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

fn throw_if_aborted(signal: Option<&CancellationToken>) -> Result<(), JsonlGenerationError> {
    if let Some(signal) = signal
        && signal.is_cancelled()
    {
        return Err(JsonlGenerationError::Cancelled);
    }
    Ok(())
}

/// Read one stable revision of a JSONL file with a single retry. If an append
/// overlaps both reads, return the second read's committed pre-read prefix
/// instead of starving behind a continuous writer.
pub fn read_stable_jsonl_file(
    path: &Path,
    signal: Option<&CancellationToken>,
) -> Result<StablePhysicalFile, JsonlGenerationError> {
    throw_if_aborted(signal)?;
    let mut before = metadata_identity(&fs::metadata(path)?);
    for attempt in 0.. {
        let bytes = fs::read(path)?;
        throw_if_aborted(signal)?;
        let after = metadata_identity(&fs::metadata(path)?);
        if identity_key(&before) == identity_key(&after) {
            throw_if_aborted(signal)?;
            return Ok(StablePhysicalFile {
                bytes,
                identity: after,
            });
        }
        if attempt == 1 {
            let prefix_len = usize::try_from(before.size)
                .unwrap_or(bytes.len())
                .min(bytes.len());
            return Ok(StablePhysicalFile {
                bytes: bytes[..prefix_len].to_vec(),
                identity: before,
            });
        }
        before = after;
    }
    unreachable!("the retry loop always returns")
}

fn parse_json(text: &str, subject: &str) -> Result<Value, JsonlGenerationError> {
    serde_json::from_str(text).map_err(|error| {
        corruption(format!(
            "corrupt session log: {subject} is not valid JSON: {error}"
        ))
        .into()
    })
}

/// Parse the version discriminator without validating any version-specific field.
fn stored_version(header: &Value) -> Result<u64, JsonlGenerationError> {
    let Some(object) = header.as_object() else {
        return Err(corruption("corrupt session log: first line is not a JSON object").into());
    };
    let version = object.get("version");
    let valid = version
        .and_then(Value::as_u64)
        .filter(|v| *v <= dsh_core::ids::MAX_SAFE_INTEGER);
    // Reject negative or non-integral numeric versions explicitly.
    let valid = valid.or_else(|| {
        version
            .and_then(Value::as_i64)
            .and_then(|v| if v >= 0 { u64::try_from(v).ok() } else { None })
            .filter(|v| *v <= dsh_core::ids::MAX_SAFE_INTEGER)
    });
    valid.ok_or_else(|| {
        corruption("corrupt session log: header version is not a non-negative safe integer").into()
    })
}

/// Incremental JSONL parser that retains only one cross-frame record fragment.
struct MigratingJsonlRows {
    fragments: Vec<Vec<u8>>,
    fragment_bytes: usize,
    row_index: u64,
    issue: Option<SessionFormatError>,
    restore: Box<dyn SessionFormatRestore>,
}

impl MigratingJsonlRows {
    fn new(restore: Box<dyn SessionFormatRestore>) -> Self {
        Self {
            fragments: Vec::new(),
            fragment_bytes: 0,
            row_index: 0,
            issue: None,
            restore,
        }
    }

    /// Consume plaintext bytes following the independently decoded header.
    fn write(&mut self, chunk: &[u8]) -> Result<(), JsonlGenerationError> {
        let mut line_start = 0usize;
        while let Some(relative) = chunk[line_start..].iter().position(|byte| *byte == b'\n') {
            let newline = line_start + relative;
            let fragment = &chunk[line_start..newline];
            let line: Vec<u8> = if self.fragments.is_empty() {
                fragment.to_vec()
            } else {
                let mut line = Vec::with_capacity(self.fragment_bytes + fragment.len());
                for part in self.fragments.drain(..) {
                    line.extend_from_slice(&part);
                }
                self.fragment_bytes = 0;
                line.extend_from_slice(fragment);
                line
            };
            self.consume(&line)?;
            line_start = newline + 1;
        }
        if line_start < chunk.len() {
            let fragment = chunk[line_start..].to_vec();
            self.fragment_bytes += fragment.len();
            self.fragments.push(fragment);
        }
        Ok(())
    }

    /// Refuse a record fragment left by structurally complete Zstandard frames.
    fn assert_complete_frames_end_on_record(&self) -> Result<(), JsonlGenerationError> {
        if !self.fragments.is_empty() {
            return Err(corruption(
                "corrupt Zstandard session log: complete frame contains a torn JSONL record",
            )
            .into());
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<SessionFormatArtifact, JsonlGenerationError> {
        self.restore.finish().map_err(JsonlGenerationError::Format)
    }

    fn consume(&mut self, line: &[u8]) -> Result<(), JsonlGenerationError> {
        let index = self.row_index;
        self.row_index += 1;
        let text = String::from_utf8_lossy(line);
        let row: Value = match parse_json(&text, &format!("row {}", index + 1)) {
            Ok(row) => row,
            Err(JsonlGenerationError::Persistence(error)) => {
                if self.issue.is_none() {
                    self.issue = Some(SessionFormatError::Format(error.to_string()));
                }
                return Ok(());
            }
            Err(other) => return Err(other),
        };
        if self.issue.is_some() {
            if row.get("type").and_then(Value::as_str) == Some("turn/end") {
                let issue = self.issue.take().expect("checked");
                return Err(JsonlGenerationError::Format(issue));
            }
            return Ok(());
        }
        self.restore
            .decode_row(row)
            .map_err(JsonlGenerationError::Format)
    }
}

fn start_migration_stream(
    header_record: &[u8],
    source_version: u64,
    format: &dyn JsonlGenerationFormatAdapter,
    validate_historical_header: Option<&dyn Fn(&Value) -> Result<(), JsonlGenerationError>>,
) -> Result<MigratingJsonlRows, JsonlGenerationError> {
    let record = if header_record.ends_with(b"\n") {
        &header_record[..header_record.len() - 1]
    } else {
        header_record
    };
    let text = String::from_utf8_lossy(record);
    let value = parse_json(&text, "header line")?;
    let version = stored_version(&value)?;
    if version != source_version {
        return Err(corruption(format!(
            "resolved JSONL source filename identifies v{source_version}, but its header identifies v{version}"
        ))
        .into());
    }
    if let Some(validate) = validate_historical_header {
        validate(&value)?;
    }
    let stream = format.create_restore(&value)?;
    Ok(MigratingJsonlRows::new(stream))
}

fn consume_migration_bytes(
    rows: &mut MigratingJsonlRows,
    chunks: &[&[u8]],
    signal: Option<&CancellationToken>,
) -> Result<(), JsonlGenerationError> {
    throw_if_aborted(signal)?;
    for bytes in chunks {
        let mut offset = 0;
        while offset < bytes.len() {
            let end = (offset + MIGRATION_WORK_CHUNK_BYTES).min(bytes.len());
            rows.write(&bytes[offset..end])?;
            throw_if_aborted(signal)?;
            offset = end;
        }
    }
    Ok(())
}

fn assert_independent_header_frame(plaintext: &[u8]) -> Result<(), JsonlGenerationError> {
    if plaintext.is_empty()
        || plaintext.iter().position(|byte| *byte == b'\n') != Some(plaintext.len() - 1)
    {
        return Err(corruption(
            "corrupt Zstandard session log: first frame is not exactly one header line",
        )
        .into());
    }
    Ok(())
}

/// Streaming historical decode through the catalog restore, including
/// torn-tail recovery for Zstandard sources.
pub fn decode_streaming_migration(
    bytes: &[u8],
    compression: JsonlCompression,
    source_version: u64,
    format: &dyn JsonlGenerationFormatAdapter,
    validate_historical_header: Option<&dyn Fn(&Value) -> Result<(), JsonlGenerationError>>,
    signal: Option<&CancellationToken>,
) -> Result<SessionFormatArtifact, JsonlGenerationError> {
    throw_if_aborted(signal)?;
    if compression == JsonlCompression::None {
        let Some(header_end) = bytes.iter().position(|byte| *byte == b'\n') else {
            return Err(corruption("empty or header-less session log").into());
        };
        let mut stream = start_migration_stream(
            &bytes[..=header_end],
            source_version,
            format,
            validate_historical_header,
        )?;
        throw_if_aborted(signal)?;
        let body_end = bytes.iter().rposition(|byte| *byte == b'\n');
        if let Some(body_end) = body_end
            && body_end > header_end
        {
            consume_migration_bytes(&mut stream, &[&bytes[header_end + 1..=body_end]], signal)?;
        }
        return stream.finish();
    }

    let scan =
        scan_zstd_frames(bytes, None).map_err(|error| corruption(error.message().to_owned()))?;
    if scan.frames.is_empty() {
        return Err(corruption("empty or header-less Zstandard session log").into());
    }
    let mut decoder = create_zstd_frame_decoder();
    let decoded = {
        use crate::units::u020c::zstd::ZstdFrameDecoder;
        decoder
            .decode(bytes, &scan.frames)
            .map_err(|error| corruption(error.message().to_owned()))?
    };
    let mut frames = decoded.iter();
    let first = frames
        .next()
        .ok_or_else(|| corruption("empty or header-less Zstandard session log"))?;
    assert_independent_header_frame(first)?;
    let mut stream =
        start_migration_stream(first, source_version, format, validate_historical_header)?;
    throw_if_aborted(signal)?;
    let chunks: Vec<&[u8]> = frames.map(|frame| frame.as_slice()).collect();
    consume_migration_bytes(&mut stream, &chunks, signal)?;
    stream.assert_complete_frames_end_on_record()?;
    if let Some(torn_start) = scan.torn_start {
        let recovered = decompress_zstd_prefix_sync(&bytes[torn_start..]).unwrap_or_default();
        throw_if_aborted(signal)?;
        if let Some(newline) = recovered.iter().rposition(|byte| *byte == b'\n') {
            consume_migration_bytes(&mut stream, &[&recovered[..=newline]], signal)?;
        }
    }
    stream.finish()
}

fn decompress_zstd_prefix_sync(input: &[u8]) -> Option<Vec<u8>> {
    // Reuse the reusable-context decoder directly; the async wrapper shares this path.
    let mut context = zstd::stream::raw::Decoder::new().ok()?;
    use zstd::stream::raw::Operation;
    context.reinit().ok()?;
    let mut input_buffer = zstd::stream::raw::InBuffer::around(input);
    let mut plaintext = Vec::new();
    loop {
        let output_before = plaintext.len();
        let mut chunk = vec![0u8; 128 * 1024];
        let hint = {
            let mut output_buffer = zstd::stream::raw::OutBuffer::around(&mut chunk);
            match context.run(&mut input_buffer, &mut output_buffer) {
                Ok(hint) => {
                    let produced = output_buffer.pos();
                    plaintext.extend_from_slice(&chunk[..produced]);
                    hint
                }
                Err(_) => return None,
            }
        };
        if hint == 0 {
            return Some(plaintext);
        }
        let progress = plaintext.len() != output_before || input_buffer.pos() > 0;
        if !progress {
            return Some(plaintext);
        }
    }
}

/// Assert canonical filenames and one shared Session directory; return the suffix.
fn assert_generation_paths(
    source_path: &Path,
    source_version: u64,
    current_path: &Path,
    current_version: u64,
    compression: JsonlCompression,
) -> Result<&'static str, JsonlGenerationError> {
    let expected_source = generation_log_filename(source_version, compression)
        .map_err(|error| corruption(error.to_string()))?;
    let expected_current = generation_log_filename(current_version, compression)
        .map_err(|error| corruption(error.to_string()))?;
    if source_path.file_name().and_then(|name| name.to_str()) != Some(expected_source.as_str()) {
        return Err(corruption(format!(
            "resolved JSONL source path must end with \"{expected_source}\": {}",
            source_path.display()
        ))
        .into());
    }
    if current_path.file_name().and_then(|name| name.to_str()) != Some(expected_current.as_str()) {
        return Err(corruption(format!(
            "current JSONL generation path must end with \"{expected_current}\": {}",
            current_path.display()
        ))
        .into());
    }
    if source_path.parent() != current_path.parent() {
        return Err(corruption(
            "source and current JSONL generations must share one Session directory",
        )
        .into());
    }
    Ok(compression.log_suffix())
}

fn random_token() -> String {
    let mut bytes = [0u8; 8];
    if let Ok(mut random) = File::open("/dev/urandom") {
        if random.read_exact(&mut bytes).is_ok() {
            return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        }
    }
    // Non-cryptographic uniqueness fallback: time and process entropy only name
    // a best-effort temporary path retried on collision.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{:016x}", nanos ^ u128::from(std::process::id()))
}

fn stringify_json(value: &Value, subject: &str) -> Result<String, JsonlGenerationError> {
    serde_json::to_string(value)
        .map_err(|error| corruption(format!("{subject} is not lossless JSON: {error}")).into())
}

struct StreamedMigrationStage {
    path: PathBuf,
    bytes: u64,
    digest: String,
}

/// Produce bounded JSONL chunks for migrated body rows.
///
/// Rows are encoded one at a time and appended to the output at chunk
/// boundaries; the returned buffer is written through the streaming encoder
/// and released immediately after publication staging completes.
fn encode_migration_rows(
    artifact: &SessionFormatArtifact,
    format: &dyn JsonlGenerationFormatAdapter,
    signal: Option<&CancellationToken>,
    mut flush: impl FnMut(&[u8]) -> Result<(), JsonlGenerationError>,
) -> Result<(), JsonlGenerationError> {
    throw_if_aborted(signal)?;
    let mut lines = String::new();
    let mut bytes = 0usize;
    for (index, value) in artifact.events.iter().enumerate() {
        let seq = value
            .get("seq")
            .and_then(Value::as_u64)
            .unwrap_or(index as u64);
        let encoded = format.encode_event(value)?;
        let line = format!(
            "{}\n",
            stringify_json(&encoded, &format!("migrated Session event {seq}"))?
        );
        let line_bytes = line.len();
        if bytes > 0 && bytes + line_bytes > MIGRATION_WORK_CHUNK_BYTES {
            flush(lines.as_bytes())?;
            throw_if_aborted(signal)?;
            lines.clear();
            bytes = 0;
        }
        lines.push_str(&line);
        bytes += line_bytes;
    }
    flush(lines.as_bytes())?;
    Ok(())
}

struct StageDigest {
    hasher: crate::units::u020c::sha256::Sha256,
    bytes: u64,
}

impl StageDigest {
    fn new() -> Self {
        Self {
            hasher: crate::units::u020c::sha256::Sha256::new(),
            bytes: 0,
        }
    }

    fn write(&mut self, chunk: &[u8]) {
        self.hasher.update(chunk);
        self.bytes += chunk.len() as u64;
    }
}

/// Encode directly into one synced stage without a whole-artifact row buffer.
fn write_synced_temp(
    current_path: &Path,
    suffix: &str,
    compression: JsonlCompression,
    artifact: &SessionFormatArtifact,
    format: &dyn JsonlGenerationFormatAdapter,
    signal: Option<&CancellationToken>,
) -> Result<StreamedMigrationStage, JsonlGenerationError> {
    throw_if_aborted(signal)?;
    let directory = current_path
        .parent()
        .ok_or_else(|| corruption("current JSONL generation path has no parent directory"))?;
    let (path, mut file) = loop {
        let token = random_token();
        let path = directory.join(format!(
            "session.migration.{}{suffix}.tmp",
            &token[..12.min(token.len())]
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => break (path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };

    let write_result = write_synced_temp_contents(&mut file, compression, artifact, format, signal);
    let sync_result = file.sync_all().map_err(JsonlGenerationError::Io);
    drop(file);
    match (write_result, sync_result) {
        (Ok(digest), Ok(())) => Ok(StreamedMigrationStage {
            path,
            bytes: digest.bytes,
            digest: digest.hasher.finish_hex(),
        }),
        (Err(primary), _) => {
            remove_temporary(&path, &primary)?;
            Err(primary)
        }
        (Ok(_), Err(close_error)) => {
            remove_temporary(&path, &close_error)?;
            Err(close_error)
        }
    }
}

fn write_synced_temp_contents(
    file: &mut File,
    compression: JsonlCompression,
    artifact: &SessionFormatArtifact,
    format: &dyn JsonlGenerationFormatAdapter,
    signal: Option<&CancellationToken>,
) -> Result<StageDigest, JsonlGenerationError> {
    // Stage bytes pass through one pending buffer bounded by
    // MIGRATION_WRITE_CHUNK_BYTES; the digest accumulates incrementally.
    let mut digest = StageDigest::new();
    let mut pending: Vec<u8> = Vec::new();
    let write = |chunk: &[u8],
                 pending: &mut Vec<u8>,
                 digest: &mut StageDigest,
                 file: &mut File|
     -> Result<(), JsonlGenerationError> {
        pending.extend_from_slice(chunk);
        if pending.len() >= MIGRATION_WRITE_CHUNK_BYTES {
            let drained = std::mem::take(pending);
            file.write_all(&drained)?;
            digest.write(&drained);
        }
        Ok(())
    };

    let header_value = format.encode_header(&artifact.header, artifact.inherited_event_count)?;
    let header = format!(
        "{}\n",
        stringify_json(&header_value, "migrated session header")?
    );
    if compression == JsonlCompression::Zstd {
        let frame = compress_zstd_frame_sync(header.as_bytes())
            .map_err(|error| corruption(error.message().to_owned()))?;
        write(&frame, &mut pending, &mut digest, file)?;
    } else {
        write(header.as_bytes(), &mut pending, &mut digest, file)?;
    }
    if !artifact.events.is_empty() {
        if compression == JsonlCompression::Zstd {
            // One streaming checksummed compressor over bounded row chunks,
            // matching the oracle's single ZSTD_c_checksumFlag stream.
            let mut encoder =
                zstd::stream::write::Encoder::new(Vec::new(), 3).map_err(|error| {
                    corruption(format!("cannot create Zstandard compressor: {error}"))
                })?;
            encoder.include_checksum(true).map_err(|error| {
                corruption(format!("cannot enable Zstandard checksum: {error}"))
            })?;
            let mut compressed = Vec::new();
            encode_migration_rows(artifact, format, signal, |chunk| {
                use std::io::Write as _;
                encoder.write_all(chunk).map_err(|error| {
                    corruption(format!("cannot compress migrated rows: {error}"))
                })?;
                // Pull whatever the encoder has buffered into bounded output.
                let inner = encoder.get_mut();
                compressed.append(inner);
                if !compressed.is_empty() {
                    write(&compressed, &mut pending, &mut digest, file)?;
                    compressed.clear();
                }
                Ok(())
            })?;
            use std::io::Write as _;
            encoder
                .flush()
                .map_err(|error| corruption(format!("cannot flush Zstandard stream: {error}")))?;
            let mut trailer = encoder
                .finish()
                .map_err(|error| corruption(format!("cannot finish Zstandard stream: {error}")))?;
            compressed.append(&mut trailer);
            if !compressed.is_empty() {
                write(&compressed, &mut pending, &mut digest, file)?;
            }
        } else {
            encode_migration_rows(artifact, format, signal, |chunk| {
                write(chunk, &mut pending, &mut digest, file)
            })?;
        }
    }
    throw_if_aborted(signal)?;
    if !pending.is_empty() {
        let drained = std::mem::take(&mut pending);
        file.write_all(&drained)?;
        digest.write(&drained);
    }
    file.flush()?;
    Ok(digest)
}

/// Remove one temporary file without hiding the failure that made it disposable.
fn remove_temporary(
    path: &Path,
    primary_failure: &JsonlGenerationError,
) -> Result<(), JsonlGenerationError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(cleanup) if cleanup.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(cleanup) => Err(JsonlGenerationError::Persistence(corruption(format!(
            "failed to clean migration temporary \"{}\" after an earlier failure ({primary_failure}): {cleanup}",
            path.display()
        )))),
    }
}

/// Remove a redundant stage after the target has been validated as committed.
fn remove_committed_temporary(path: &Path) {
    // The validated target owns the committed bytes; a redundant link cannot
    // turn success into failure.
    let _redundant_stage_remove_failed = fs::remove_file(path);
}

fn sync_directory(path: &Path) -> Result<(), JsonlGenerationError> {
    #[cfg(windows)]
    {
        let _ = path;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        File::open(path)?.sync_all()?;
        Ok(())
    }
}

/// Exclusive publication through a hard link, mirroring the oracle's POSIX path.
fn publish_current_exclusive(
    staged: &Path,
    current_path: &Path,
) -> Result<bool, JsonlGenerationError> {
    #[cfg(windows)]
    {
        return crate::units::u020c::win32::publish_new_file_win32(staged, current_path)
            .map(|()| true)
            .or_else(|error| {
                if crate::units::u020c::win32::errno_code(&error) == Some("EEXIST") {
                    Ok(false)
                } else {
                    Err(JsonlGenerationError::Io(std::io::Error::other(
                        error.to_string(),
                    )))
                }
            });
    }
    #[cfg(not(windows))]
    {
        match fs::hard_link(staged, current_path) {
            Ok(()) => {
                if let Some(parent) = current_path.parent() {
                    sync_directory(parent)?;
                }
                Ok(true)
            }
            Err(error) if is_eexist(&error) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

fn is_eexist(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::AlreadyExists || error.raw_os_error() == Some(17)
}

/// Reject noncanonical entries, symbolic links, and non-regular files as target conflicts.
fn assert_expected_current_target(current_path: &Path) -> Result<(), JsonlGenerationError> {
    let conflict = |reason: String| {
        JsonlGenerationError::TargetConflict(JsonlGenerationTargetConflictError {
            path: current_path.to_path_buf(),
            reason,
        })
    };
    let expected_name = current_path.file_name().and_then(|name| name.to_str());
    if let (Some(parent), Some(expected_name)) = (current_path.parent(), expected_name) {
        let names = fs::read_dir(parent)?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect::<Vec<_>>();
        if !names.iter().any(|name| name == expected_name) {
            let lowercase = expected_name.to_lowercase();
            if let Some(noncanonical) = names.iter().find(|name| name.to_lowercase() == lowercase) {
                return Err(conflict(format!(
                    "target resolves to noncanonical directory entry \"{noncanonical}\""
                )));
            }
        }
    }
    let info = fs::symlink_metadata(current_path)?;
    if info.file_type().is_symlink() || !info.file_type().is_file() {
        return Err(conflict(format!(
            "target is a {}",
            if info.file_type().is_symlink() {
                "symbolic link"
            } else {
                "non-regular file"
            }
        )));
    }
    Ok(())
}

/// Inputs for preparing one historical generation and publishing its current successor later.
pub struct PrepareJsonlMigrationOptions {
    /// Immutable generation selected by the backend resolver.
    pub source_path: PathBuf,
    /// Version selected from the source filename and independently checked against its header.
    pub source_version: u64,
    /// Canonical filename for `format.current_version()` in the same Session directory.
    pub current_path: PathBuf,
    pub compression: JsonlCompression,
    pub format: Arc<dyn JsonlGenerationFormatAdapter>,
    /// Validate one selected historical header's identity before any migration write.
    pub validate_historical_header:
        Option<Arc<dyn Fn(&Value) -> Result<(), JsonlGenerationError> + Send + Sync>>,
    /// Revalidate related source facts before preparation returns and immediately before publication.
    pub validate_related_sources:
        Option<Arc<dyn Fn() -> Result<(), JsonlGenerationError> + Send + Sync>>,
    pub signal: Option<CancellationToken>,
}

struct PublishInputs {
    source_path: PathBuf,
    current_path: PathBuf,
    compression: JsonlCompression,
    suffix: &'static str,
    format: Arc<dyn JsonlGenerationFormatAdapter>,
    validate_related_sources:
        Option<Arc<dyn Fn() -> Result<(), JsonlGenerationError> + Send + Sync>>,
}

/// Current logical state prepared independently from durable publication.
pub struct PreparedJsonlMigration {
    pub source_identity: JsonlPhysicalIdentity,
    pub artifact: SessionFormatArtifact,
    inputs: PublishInputs,
    publication: tokio::sync::OnceCell<Result<JsonlPhysicalIdentity, Arc<JsonlGenerationError>>>,
}

impl PreparedJsonlMigration {
    /// Encode, verify, and exclusively publish once; every call shares the same success or failure.
    pub async fn publish(&self) -> Result<JsonlPhysicalIdentity, Arc<JsonlGenerationError>> {
        self.publication
            .get_or_init(|| publish_prepared_migration(self))
            .await
            .clone()
    }
}

async fn publish_prepared_migration(
    prepared: &PreparedJsonlMigration,
) -> Result<JsonlPhysicalIdentity, Arc<JsonlGenerationError>> {
    publish_pipeline(prepared).await.map_err(Arc::new)
}

async fn publish_pipeline(
    prepared: &PreparedJsonlMigration,
) -> Result<JsonlPhysicalIdentity, JsonlGenerationError> {
    let inputs = &prepared.inputs;
    let artifact = prepared.artifact.clone();
    let compression = inputs.compression;
    let current_path = inputs.current_path.clone();
    let format = inputs.format.clone();
    let suffix = inputs.suffix;

    // Stage the complete migrated generation through bounded streaming writes.
    let staged = {
        let current_path = current_path.clone();
        tokio::task::spawn_blocking(move || {
            write_synced_temp(
                &current_path,
                suffix,
                compression,
                &artifact,
                format.as_ref(),
                None,
            )
        })
        .await
        .map_err(|error| {
            JsonlGenerationError::Persistence(corruption(format!(
                "migration stage write task failed: {error}"
            )))
        })??
    };

    let outcome = publish_with_verification(prepared, staged).await;
    outcome
}

async fn publish_with_verification(
    prepared: &PreparedJsonlMigration,
    staged: StreamedMigrationStage,
) -> Result<JsonlPhysicalIdentity, JsonlGenerationError> {
    let inputs = &prepared.inputs;
    let compression = inputs.compression;
    let current_path = inputs.current_path.clone();
    let source_path = inputs.source_path.clone();
    let event_count = prepared.artifact.events.len() as u64;
    let header_id = prepared
        .artifact
        .header
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let result: Result<JsonlPhysicalIdentity, JsonlGenerationError> = async {
        // Verify the staged file in the bounded isolated verifier before publication.
        let verified_stage = verify_current_generation_in_worker(
            staged.path.clone(),
            compression,
            header_id.clone(),
            event_count,
            None,
            None,
        )
        .await
        .map_err(|error| {
            JsonlGenerationError::Persistence(corruption(error.message().to_owned()))
        })?;
        if verified_stage.bytes != staged.bytes || verified_stage.digest != staged.digest {
            return Err(JsonlGenerationError::Persistence(corruption(
                "staged session generation changed during verification",
            )));
        }
        if let Some(validate_related) = &inputs.validate_related_sources {
            validate_related()?;
        }

        // The source-revalidation and exclusive publication form one critical section.
        let source_path_check = source_path.clone();
        let current_path_link = current_path.clone();
        let staged_path = staged.path.clone();
        let source_identity = prepared.source_identity;
        let published = tokio::task::spawn_blocking(move || {
            let before_publish = metadata_identity(&fs::metadata(&source_path_check)?);
            if identity_key(&before_publish) != identity_key(&source_identity) {
                return Err(JsonlGenerationError::SourceChanged(
                    JsonlGenerationSourceChangedError {
                        path: source_path_check.clone(),
                    },
                ));
            }
            publish_current_exclusive(&staged_path, &current_path_link)
        })
        .await
        .map_err(|error| {
            JsonlGenerationError::Persistence(corruption(format!(
                "migration publication task failed: {error}"
            )))
        })??;

        if published {
            remove_committed_temporary(&staged.path);
            let identity = metadata_identity(&fs::metadata(&current_path)?);
            return Ok(identity);
        }

        // A competing publication won: accept it only when its bytes begin with
        // exactly the staged migrated generation. Canonical-entry and file-type
        // inspection owns target-conflict classification before verification.
        assert_expected_current_target(&current_path)?;
        let candidate = verify_current_generation_in_worker(
            current_path.clone(),
            compression,
            header_id.clone(),
            event_count,
            Some(JsonlExpectedPrefix {
                bytes: staged.bytes,
                digest: staged.digest.clone(),
            }),
            None,
        )
        .await
        .map_err(|error| match error {
            err => JsonlGenerationError::TargetConflict(JsonlGenerationTargetConflictError {
                path: current_path.clone(),
                reason: err.message().to_owned(),
            }),
        })?;
        if candidate.bytes != staged.bytes || candidate.digest != staged.digest {
            return Err(JsonlGenerationError::TargetConflict(
                JsonlGenerationTargetConflictError {
                    path: current_path.clone(),
                    reason: "target bytes differ from the migrated generation".into(),
                },
            ));
        }
        remove_committed_temporary(&staged.path);
        Ok(candidate.identity.into())
    }
    .await;

    if let Err(error) = &result {
        // A successful publication already removed the redundant stage; every
        // failure path removes the still-private temporary.
        if staged.path.exists() {
            remove_temporary(&staged.path, error)?;
        }
    }
    result
}

/// Decode and migrate one historical generation without writing its successor.
pub fn prepare_jsonl_migration(
    options: PrepareJsonlMigrationOptions,
) -> Result<PreparedJsonlMigration, JsonlGenerationError> {
    let suffix = assert_generation_paths(
        &options.source_path,
        options.source_version,
        &options.current_path,
        options.format.current_version(),
        options.compression,
    )?;
    if options.source_version >= options.format.current_version() {
        return Err(corruption(format!(
            "migration preparation requires a historical source, got v{}",
            options.source_version
        ))
        .into());
    }
    let signal = options.signal.clone();
    let source = read_stable_jsonl_file(&options.source_path, signal.as_ref())?;
    let validate_historical = options.validate_historical_header.clone();
    let validate_ref: Option<&dyn Fn(&Value) -> Result<(), JsonlGenerationError>> =
        validate_historical.as_ref().map(|hook| {
            let hook: &dyn Fn(&Value) -> Result<(), JsonlGenerationError> = hook.as_ref();
            hook
        });
    let artifact = match decode_streaming_migration(
        &source.bytes,
        options.compression,
        options.source_version,
        options.format.as_ref(),
        validate_ref,
        signal.as_ref(),
    ) {
        Ok(artifact) => artifact,
        Err(JsonlGenerationError::Format(SessionFormatError::UnsupportedMigration(reason))) => {
            return Err(JsonlGenerationError::UnsupportedMigration(
                JsonlGenerationUnsupportedMigrationError {
                    from_version: options.source_version,
                    reason,
                },
            ));
        }
        Err(error) => return Err(error),
    };
    let header_version = artifact
        .header
        .get("version")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if header_version != options.format.current_version() {
        return Err(corruption(format!(
            "format migration returned v{header_version}, expected v{}",
            options.format.current_version()
        ))
        .into());
    }
    if let Some(validate_related) = &options.validate_related_sources {
        validate_related()?;
    }
    let source_identity = source.identity;
    Ok(PreparedJsonlMigration {
        source_identity,
        artifact,
        inputs: PublishInputs {
            source_path: options.source_path.clone(),
            current_path: options.current_path.clone(),
            compression: options.compression,
            suffix,
            format: options.format.clone(),
            validate_related_sources: options.validate_related_sources.clone(),
        },
        publication: tokio::sync::OnceCell::new(),
    })
}

/// Read one stable source through the shared streaming parser without publishing a generation.
pub fn read_decoded_jsonl_source(
    path: &Path,
    version: u64,
    compression: JsonlCompression,
    format: &dyn JsonlGenerationFormatAdapter,
    signal: Option<&CancellationToken>,
) -> Result<(SessionFormatArtifact, JsonlPhysicalIdentity), JsonlGenerationError> {
    let source = read_stable_jsonl_file(path, signal)?;
    let artifact =
        match decode_streaming_migration(&source.bytes, compression, version, format, None, signal)
        {
            Ok(artifact) => artifact,
            Err(error) => {
                if matches!(error, JsonlGenerationError::Cancelled)
                    || matches!(error, JsonlGenerationError::Format(_))
                {
                    return Err(error);
                }
                return Err(JsonlGenerationError::Format(SessionFormatError::Format(
                    error.to_string(),
                )));
            }
        };
    Ok((artifact, source.identity))
}
