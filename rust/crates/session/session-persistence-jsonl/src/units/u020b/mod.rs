//! JSONL durable Session persistence service (`u020b`).
//!
//! This is the Rust port of `packages/session/session-persistence-jsonl/src/index.ts`.
//! It implements lazy session materialization, atomic concatenated-frame writes,
//! torn-tail recovery, write ownership, stable-revision reads, header-only
//! listings, and legacy-layout / encoding-mismatch refusals. Historical logs
//! are consumed through the installed v0–v4 catalog migration chain, isolated
//! verification, immutable successor publication, and prepared-commit source
//! revalidation. Unsupported or competing historical input remains fail-closed.

use async_trait::async_trait;
use dsh_core::events::{EventEnvelope, SESSION_FORMAT_VERSION};
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::{RETIRED_HEADER_FIELDS, SessionHeader, SessionSeedEventState};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;
use dsh_session_session_format::SessionFormatRecovery;
use dsh_session_session_persistence::{
    ParentForkSource, SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult,
    SessionLocation, SessionPersistence, SessionPersistenceCreateOptions, SessionPersistenceError,
    SessionPersistenceRevision, SessionPersistenceSnapshot, assert_contiguous, assert_stored_id,
    session_format_version_refusal, validate_create_header, validate_stored_events,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::migration_generation::{
    JsonlGenerationError, JsonlGenerationFormatAdapter, PreparedJsonlMigration,
    prepare_jsonl_migration, read_decoded_jsonl_source,
};
use crate::{
    JsonlCompression, JsonlPhysicalIdentity, SessionLogScanner, encode_event_lines,
    encode_header_line, generation_log_filename, generation_log_path, log_path,
    parse_generation_log_filename, project_dir, scan_log, session_dir,
};
use dsh_session_session_format::generation::SessionFormatRecovery as CatalogRecovery;
use dsh_session_session_format::units::u034a::{
    SessionFormatHeaderReadResult, SessionFormatRestore, SessionFormatRestoreOptions,
    SessionFormatRestoreValidation,
};
use dsh_session_session_format_catalog::units::u030c::assembly::{
    create_session_format_catalog_with_children, historical_session_format_catalog,
    session_format_catalog,
};
use dsh_session_session_format_v3_to_v4::units::u034b::historical_child_catalog_source;

/// Backend plugin label exported by the TypeScript module.
pub const NAME: &str = "session-persistence-jsonl";
/// Default physical encoding.
pub const DEFAULT_COMPRESSION: JsonlCompression = JsonlCompression::Zstd;
/// Default maximum listing operations in flight in the TypeScript implementation.
pub const DEFAULT_LIST_CONCURRENCY: usize = 3;
const COLD_LOG_MEMO_MAX_ENTRIES: usize = 2;
const LEASE_FILENAME: &str = "session.lock";

/// Plugin configuration for the JSONL backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Root directory for all session files. Required; resolved once at construction.
    pub root: String,
    /// Physical encoding; defaults to checksummed concatenated Zstandard frames.
    #[serde(default)]
    pub compression: Option<JsonlCompression>,
    /// Listing concurrency retained as configuration surface. Rust filesystem
    /// operations are synchronous internally, so this does not alter correctness.
    #[serde(default)]
    pub list_concurrency: Option<usize>,
}

/// Logical JSONL history retained until its destination commits under write ownership.
#[derive(Debug, Clone)]
pub struct LegacySessionSnapshot {
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<EventEnvelope>,
}

/// Prepared legacy history. `commit` validates related historical sources again
/// before delegating publication.
pub struct PreparedLegacySession {
    snapshot: LegacySessionSnapshot,
    validate_related_sources:
        Option<Arc<dyn Fn() -> Result<(), SessionPersistenceError> + Send + Sync>>,
}

impl PreparedLegacySession {
    pub fn snapshot(&self) -> &LegacySessionSnapshot {
        &self.snapshot
    }

    /// Commit through the caller-owned destination publication operation.
    pub async fn commit<F, Fut>(self, publish: F) -> Result<(), SessionPersistenceError>
    where
        F: FnOnce(LegacySessionSnapshot) -> Fut,
        Fut: std::future::Future<Output = Result<(), SessionPersistenceError>>,
    {
        if let Some(validate_related_sources) = &self.validate_related_sources {
            validate_related_sources()?;
        }
        publish(self.snapshot).await
    }
}

/// One structurally complete Zstandard frame range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZstdFrameRange {
    pub start: usize,
    pub end: usize,
}

/// Structural scan of a concatenated Zstandard stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZstdFrameScan {
    pub frames: Vec<ZstdFrameRange>,
    pub torn_start: Option<usize>,
}

fn corruption(message: impl Into<String>) -> SessionPersistenceError {
    SessionPersistenceError::corruption(message)
}

fn unsupported(message: impl Into<String>, path: Option<PathBuf>) -> SessionPersistenceError {
    SessionPersistenceError::FormatUnsupported {
        message: message.into(),
        location: path.map(|path| SessionLocation {
            kind: "jsonl".into(),
            path,
        }),
    }
}

fn is_enoent(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

/// Locate complete frames without decompressing their blocks. Invalid complete
/// structure rejects; EOF inside the final frame returns its start for repair.
pub fn scan_zstd_frames(buffer: &[u8], max_frames: Option<usize>) -> Result<ZstdFrameScan, String> {
    const MAGIC: [u8; 4] = 0xFD2F_B528u32.to_le_bytes();
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset < buffer.len() {
        let start = offset;
        if buffer.len() - offset < 4 {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        if buffer[offset..offset + 4] != MAGIC {
            return Err(format!(
                "corrupt Zstandard session log: invalid frame magic at byte {offset}"
            ));
        }
        offset += 4;
        if offset == buffer.len() {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        let descriptor = buffer[offset];
        offset += 1;
        if (descriptor & 0x18) != 0 {
            return Err(format!(
                "corrupt Zstandard session log: reserved frame-header bit at byte {}",
                offset - 1
            ));
        }
        let content_size_flag = descriptor >> 6;
        let single_segment = (descriptor & 0x20) != 0;
        let checksum = (descriptor & 0x04) != 0;
        let dictionary_flag = usize::from(descriptor & 0x03);
        let dictionary_bytes = if dictionary_flag == 3 {
            4
        } else {
            dictionary_flag
        };
        let content_size_bytes = if content_size_flag == 0 {
            usize::from(single_segment)
        } else {
            1usize << content_size_flag
        };
        let remaining_header_bytes =
            usize::from(!single_segment) + dictionary_bytes + content_size_bytes;
        if buffer.len() - offset < remaining_header_bytes {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        offset += remaining_header_bytes;

        loop {
            if buffer.len() - offset < 3 {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            let block_header = u32::from(buffer[offset])
                | (u32::from(buffer[offset + 1]) << 8)
                | (u32::from(buffer[offset + 2]) << 16);
            offset += 3;
            let last_block = (block_header & 1) != 0;
            let block_type = (block_header >> 1) & 0x03;
            let block_size = usize::try_from(block_header >> 3).unwrap_or(usize::MAX);
            if block_type == 0x03 {
                return Err(format!(
                    "corrupt Zstandard session log: reserved block type at byte {}",
                    offset - 3
                ));
            }
            let payload_bytes = if block_type == 0x01 { 1 } else { block_size };
            if buffer.len() - offset < payload_bytes {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            offset += payload_bytes;
            if last_block {
                break;
            }
        }
        if checksum {
            if buffer.len() - offset < 4 {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            offset += 4;
        }
        frames.push(ZstdFrameRange { start, end: offset });
        if max_frames.is_some_and(|max| frames.len() == max) {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: None,
            });
        }
    }
    Ok(ZstdFrameScan {
        frames,
        torn_start: None,
    })
}

/// Compress one independently decodable, checksummed Zstandard frame.
pub fn compress_zstd_frame(input: &[u8]) -> Result<Vec<u8>, SessionPersistenceError> {
    let mut compressor = zstd::bulk::Compressor::new(3).map_err(|err| {
        SessionPersistenceError::storage("SESSION_STORAGE_COMPRESS", err.to_string())
    })?;
    compressor.include_checksum(true).map_err(|err| {
        SessionPersistenceError::storage("SESSION_STORAGE_COMPRESS", err.to_string())
    })?;
    compressor.compress(input).map_err(|err| {
        SessionPersistenceError::storage("SESSION_STORAGE_COMPRESS", err.to_string())
    })
}

/// Decompress one complete checksummed frame.
pub fn decompress_zstd_frame(input: &[u8]) -> Result<Vec<u8>, SessionPersistenceError> {
    zstd::stream::decode_all(input).map_err(|err| {
        corruption(format!(
            "corrupt Zstandard session log: frame failed validation: {err}"
        ))
    })
}

/// Recover plaintext emitted before the end of an incomplete final frame.
fn decompress_zstd_prefix(input: &[u8]) -> Result<Vec<u8>, SessionPersistenceError> {
    let mut decoder = zstd::stream::read::Decoder::new(input).map_err(|err| {
        corruption(format!(
            "corrupt Zstandard session log: torn frame failed validation: {err}"
        ))
    })?;
    let mut output = Vec::new();
    match decoder.read_to_end(&mut output) {
        Ok(_) => Ok(output),
        Err(err) if output.is_empty() => Err(corruption(format!(
            "corrupt Zstandard session log: torn frame failed validation: {err}"
        ))),
        Err(_) => Ok(output),
    }
}

fn assert_zstd_header_frame(plaintext: &[u8]) -> Result<(), SessionPersistenceError> {
    if plaintext.is_empty()
        || plaintext.iter().position(|byte| *byte == b'\n') != Some(plaintext.len() - 1)
    {
        return Err(corruption(
            "corrupt Zstandard session log: first frame is not exactly one header line",
        ));
    }
    Ok(())
}

fn identity_from_metadata(metadata: &fs::Metadata) -> JsonlPhysicalIdentity {
    JsonlPhysicalIdentity {
        dev: metadata.dev(),
        ino: metadata.ino(),
        size: metadata.size(),
        mtime_ns: i128::from(metadata.mtime_nsec()),
        ctime_ns: i128::from(metadata.ctime_nsec()),
    }
}

/// Build the stat-derived best-effort change token shared by full and lightweight reads.
pub fn file_revision(identity: &JsonlPhysicalIdentity) -> SessionPersistenceRevision {
    SessionPersistenceRevision::from(format!(
        "{}:{}:{}:{}:{}",
        identity.dev, identity.ino, identity.size, identity.mtime_ns, identity.ctime_ns
    ))
}

fn identity_equal(left: &JsonlPhysicalIdentity, right: &JsonlPhysicalIdentity) -> bool {
    left == right
}

/// Minimal SHA-256 implementation used for the historical corpus digest. The
/// digest is a cache-invalidation fingerprint, not a security primitive; this
/// keeps the crate free of a lockfile-changing dependency while matching the
/// TypeScript `createHash("sha256")` bytes exactly.
fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut data = input.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            let at = index * 4;
            *word = u32::from_be_bytes([chunk[at], chunk[at + 1], chunk[at + 2], chunk[at + 3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..64 {
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(sum1)
                .wrapping_add(choose)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = sum0.wrapping_add(majority);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// Fingerprint a generation corpus independently of listing order.
pub fn corpus_digest(revisions: &[(String, String)]) -> String {
    let by_path = revisions.iter().cloned().collect::<HashMap<_, _>>();
    let mut paths = by_path.keys().cloned().collect::<Vec<_>>();
    paths.sort();
    let mut bytes = Vec::new();
    for path in paths {
        let revision = by_path.get(&path).cloned().unwrap_or_default();
        let row = serde_json::to_string(&(path, revision))
            .unwrap_or_else(|_| "[\"<unserializable>\",\"<unserializable>\"]".into());
        bytes.extend_from_slice(row.as_bytes());
    }
    sha256_hex(&bytes)
}

fn read_stable_jsonl_file(
    path: &Path,
) -> Result<(Vec<u8>, JsonlPhysicalIdentity), SessionPersistenceError> {
    let mut before = identity_from_metadata(&fs::metadata(path)?);
    for attempt in 0.. {
        let bytes = fs::read(path)?;
        let after = identity_from_metadata(&fs::metadata(path)?);
        if identity_equal(&before, &after) {
            return Ok((bytes, after));
        }
        if attempt == 1 {
            let prefix_len = usize::try_from(before.size)
                .unwrap_or(bytes.len())
                .min(bytes.len());
            return Ok((bytes[..prefix_len].to_vec(), before));
        }
        before = after;
    }
    unreachable!()
}

fn create_dir_all_owner_only(path: &Path) -> Result<(), SessionPersistenceError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(path)?;
    Ok(())
}

fn sync_dir(path: &Path) -> Result<(), SessionPersistenceError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn normalize_lexically(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() && !out.is_absolute() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_root(root: &str) -> Result<PathBuf, SessionPersistenceError> {
    let path = PathBuf::from(root);
    let absolute = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalize_lexically(&absolute))
}

/// One authoritative immutable generation selected from a Session directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedJsonlGeneration {
    pub source_path: PathBuf,
    pub source_version: u64,
    pub current_path: PathBuf,
}

/// Logical header paired with the selected generation's format classification.
#[derive(Debug, Clone)]
pub struct GenerationHeader {
    pub header: SessionHeader,
    pub format_status: SessionFormatStatus,
}

#[derive(Debug, Clone)]
struct StoredEvents {
    event_state: SessionSeedEventState,
    events: Vec<EventEnvelope>,
}

#[derive(Debug, Clone)]
struct StoredLogBase {
    meta: SessionHeader,
    events: StoredEvents,
    torn_truncate_to: Option<usize>,
    recovered_tail: Vec<EventEnvelope>,
    inherited_event_count: SessionLogOffset,
    revision: SessionPersistenceRevision,
}

/// A decoded current generation that is already durable.
#[derive(Debug, Clone)]
pub struct CurrentStoredLog {
    pub meta: SessionHeader,
    pub event_state: SessionSeedEventState,
    pub events: Vec<EventEnvelope>,
    pub torn_truncate_to: Option<usize>,
    pub recovered_tail: Vec<EventEnvelope>,
    pub inherited_event_count: SessionLogOffset,
    pub revision: SessionPersistenceRevision,
}

impl From<StoredLogBase> for CurrentStoredLog {
    fn from(value: StoredLogBase) -> Self {
        Self {
            meta: value.meta,
            event_state: value.events.event_state,
            events: value.events.events,
            torn_truncate_to: value.torn_truncate_to,
            recovered_tail: value.recovered_tail,
            inherited_event_count: value.inherited_event_count,
            revision: value.revision,
        }
    }
}

/// A migrated historical generation retained until an explicit write open publishes it.
struct PreparedStoredLog {
    meta: SessionHeader,
    event_state: SessionSeedEventState,
    events: Vec<EventEnvelope>,
    inherited_event_count: SessionLogOffset,
    revision: SessionPersistenceRevision,
    validate_related_sources: Arc<dyn Fn() -> Result<(), JsonlGenerationError> + Send + Sync>,
    publication_source: ResolvedJsonlGeneration,
    prepared: PreparedJsonlMigration,
}

impl std::fmt::Debug for PreparedStoredLog {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("PreparedStoredLog")
            .field("meta", &self.meta)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
enum StoredLog {
    Current(CurrentStoredLog),
    Prepared(Arc<PreparedStoredLog>),
}

impl StoredLog {
    fn meta(&self) -> &SessionHeader {
        match self {
            Self::Current(current) => &current.meta,
            Self::Prepared(prepared) => &prepared.meta,
        }
    }

    fn event_state(&self) -> SessionSeedEventState {
        match self {
            Self::Current(current) => current.event_state,
            Self::Prepared(prepared) => prepared.event_state,
        }
    }

    fn events(&self) -> &[EventEnvelope] {
        match self {
            Self::Current(current) => &current.events,
            Self::Prepared(prepared) => &prepared.events,
        }
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        match self {
            Self::Current(current) => current.inherited_event_count,
            Self::Prepared(prepared) => prepared.inherited_event_count,
        }
    }
}

#[derive(Debug, Clone)]
struct ListedHeader {
    revision: SessionPersistenceRevision,
    metadata: Option<GenerationHeader>,
}

#[derive(Debug, Clone)]
struct PendingSession {
    header: SessionHeader,
    revision: SessionPersistenceRevision,
    inherited_event_count: SessionLogOffset,
}

#[derive(Debug)]
enum WriterEntry {
    Claimed,
    Open {
        state: Weak<AsyncMutex<HandleState>>,
        id: SessionId,
        header: SessionHeader,
    },
}

#[derive(Debug, Default)]
struct TrackerInner {
    writers: HashMap<String, WriterEntry>,
    pending: HashMap<String, PendingSession>,
    counter: u64,
}

/// Format adapter binding the first-party migration catalog, preloaded with one
/// parent's historical child facts, to generation preparation.
struct CatalogMigrationFormat {
    children: Vec<Value>,
}

impl JsonlGenerationFormatAdapter for CatalogMigrationFormat {
    fn current_version(&self) -> u64 {
        session_format_catalog().current_version()
    }

    fn create_restore(
        &self,
        header: &Value,
    ) -> Result<Box<dyn SessionFormatRestore>, dsh_session_session_format::SessionFormatError> {
        create_session_format_catalog_with_children(self.children.clone()).create_restore(
            header,
            SessionFormatRestoreOptions {
                recovery: CatalogRecovery::Recoverable,
                validation: SessionFormatRestoreValidation::Transformed,
            },
        )
    }

    fn encode_header(
        &self,
        header: &dsh_session_session_format::units::u034a::SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<Value, dsh_session_session_format::SessionFormatError> {
        session_format_catalog()
            .encode_current_header(header, inherited_event_count)
            .map(Value::Object)
    }

    fn encode_event(
        &self,
        event: &dsh_session_session_format::units::u034a::SessionFormatEvent,
    ) -> Result<Value, dsh_session_session_format::SessionFormatError> {
        session_format_catalog()
            .encode_current_event(event)
            .map(Value::Object)
    }
}

/// Format adapter for decoding related historical children without publication.
struct CatalogFactsFormat {
    historical: bool,
}

impl JsonlGenerationFormatAdapter for CatalogFactsFormat {
    fn current_version(&self) -> u64 {
        session_format_catalog().current_version()
    }

    fn create_restore(
        &self,
        header: &Value,
    ) -> Result<Box<dyn SessionFormatRestore>, dsh_session_session_format::SessionFormatError> {
        let catalog = if self.historical {
            historical_session_format_catalog()
        } else {
            session_format_catalog()
        };
        catalog.create_restore(
            header,
            SessionFormatRestoreOptions {
                recovery: CatalogRecovery::Recoverable,
                validation: SessionFormatRestoreValidation::Current,
            },
        )
    }

    fn encode_header(
        &self,
        header: &dsh_session_session_format::units::u034a::SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<Value, dsh_session_session_format::SessionFormatError> {
        session_format_catalog()
            .encode_current_header(header, inherited_event_count)
            .map(Value::Object)
    }

    fn encode_event(
        &self,
        event: &dsh_session_session_format::units::u034a::SessionFormatEvent,
    ) -> Result<Value, dsh_session_session_format::SessionFormatError> {
        session_format_catalog()
            .encode_current_event(event)
            .map(Value::Object)
    }
}

/// Per-parent supplemental facts and the source checks required before serving
/// or publishing them. Mirrors `catalog-migration.ts`.
struct PreparedCatalogFacts {
    facts: Vec<Value>,
    failures: Vec<(PathBuf, String)>,
    witnesses: Vec<(PathBuf, JsonlPhysicalIdentity)>,
}

impl PreparedCatalogFacts {
    /// Resolves while every inspected child still has the captured physical revision.
    fn validate(&self) -> Result<(), JsonlGenerationError> {
        for (path, identity) in &self.witnesses {
            let metadata = std::fs::metadata(path).map_err(JsonlGenerationError::Io)?;
            let current = identity_from_metadata(&metadata);
            if !identity_equal(&current, identity) {
                return Err(JsonlGenerationError::SourceChanged(
                    crate::migration_generation::JsonlGenerationSourceChangedError {
                        path: path.clone(),
                    },
                ));
            }
        }
        Ok(())
    }
}

/// Collect each related child's own descriptor through existing historical codecs.
fn prepare_catalog_facts(
    parent_id: &SessionId,
    sources: &[(SessionHeader, PathBuf)],
    compression: JsonlCompression,
) -> Result<PreparedCatalogFacts, SessionPersistenceError> {
    let mut facts = Vec::new();
    let mut failures = Vec::new();
    let mut witnesses = Vec::new();
    for (header, path) in sources {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Err(unsupported(
                format!(
                    "unrecognized historical child generation {}",
                    path.display()
                ),
                Some(path.clone()),
            ));
        };
        let Some(version) = parse_generation_log_filename(name, compression) else {
            return Err(unsupported(
                format!(
                    "unrecognized historical child generation {}",
                    path.display()
                ),
                Some(path.clone()),
            ));
        };
        let stat_identity = identity_from_metadata(&std::fs::metadata(path)?);
        witnesses.push((path.clone(), stat_identity));
        let unavailable = serde_json::json!({
            "childId": header.id.as_str(),
            "childCreatedAt": header.created_at,
            "descriptorCount": 0,
            "descriptor": Value::Null,
            "sourcePath": path.to_string_lossy(),
        });
        let format = CatalogFactsFormat {
            historical: version <= 3,
        };
        let restored = match read_decoded_jsonl_source(path, version, compression, &format, None) {
            Ok(restored) => restored,
            Err(error) => {
                failures.push((path.clone(), error.to_string()));
                facts.push(unavailable);
                continue;
            }
        };
        let (artifact, identity) = restored;
        if let Some(witness) = witnesses.last_mut() {
            witness.1 = identity;
        }
        // The restored artifact must still be the child the parent corpus listed.
        let artifact_header = &artifact.header;
        let identity_matches = artifact_header.get("id").and_then(Value::as_str)
            == Some(header.id.as_str())
            && artifact_header.get("createdAt").and_then(Value::as_u64) == Some(header.created_at)
            && artifact_header.get("parentSession").and_then(Value::as_str)
                == Some(parent_id.as_str())
            && artifact_header.get("origin").and_then(Value::as_str) == Some("subagent")
            && ["cwd", "isSeeded", "delegationDepth", "agentPreset"]
                .iter()
                .all(|key| {
                    let expected = match *key {
                        "cwd" => header.cwd.clone().map_or(Value::Null, Value::String),
                        "isSeeded" => Value::Bool(header.is_seeded),
                        "delegationDepth" => header
                            .delegation_depth
                            .map_or(Value::Null, |depth| Value::from(depth)),
                        "agentPreset" => header
                            .agent_preset
                            .clone()
                            .map_or(Value::Null, Value::String),
                        _ => Value::Null,
                    };
                    let actual = artifact_header.get(*key).cloned().unwrap_or(Value::Null);
                    actual == expected
                        || (!artifact_header.contains_key(*key) && expected == Value::Null)
                });
        if !identity_matches {
            return Err(generation_source_changed_error(path));
        }
        match historical_child_catalog_source(&artifact) {
            Ok(fact) => {
                let mut fact = Value::Object(fact);
                fact.as_object_mut().expect("fact object").insert(
                    "sourcePath".into(),
                    Value::String(path.to_string_lossy().into_owned()),
                );
                facts.push(fact);
            }
            Err(error) => {
                failures.push((path.clone(), error.to_string()));
                facts.push(unavailable);
            }
        }
    }
    Ok(PreparedCatalogFacts {
        facts,
        failures,
        witnesses,
    })
}

fn related_facts(facts: &Arc<PreparedCatalogFacts>) -> Vec<Value> {
    facts.facts.clone()
}

fn jsonl_io_error(error: SessionPersistenceError) -> JsonlGenerationError {
    JsonlGenerationError::Persistence(error)
}

fn generation_source_changed_error(path: &Path) -> SessionPersistenceError {
    corruption(format!(
        "historical session generation changed during migration: \"{}\"",
        path.display()
    ))
}

/// Convert format-catalog string identities to current branded Session metadata.
fn current_header(
    header: &dsh_session_session_format::units::u034a::SessionFormatHeader,
) -> Result<SessionHeader, SessionPersistenceError> {
    let version = header.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != u64::from(SESSION_FORMAT_VERSION) {
        return Err(corruption(format!(
            "format catalog returned non-current logical header v{version}"
        )));
    }
    let id = header
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| corruption("format catalog header id must be a string"))?;
    let created_at = header
        .get("createdAt")
        .and_then(Value::as_u64)
        .ok_or_else(|| corruption("format catalog header createdAt must be a count"))?;
    let is_seeded = header
        .get("isSeeded")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let origin = match header.get("origin").and_then(Value::as_str) {
        Some("subagent") => Some(dsh_core::session_header::SessionOrigin::Subagent),
        _ => None,
    };
    Ok(SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: SessionId::from(id),
        created_at,
        is_seeded,
        cwd: header.get("cwd").and_then(Value::as_str).map(str::to_owned),
        parent_session: header
            .get("parentSession")
            .and_then(Value::as_str)
            .map(SessionId::from),
        origin,
        delegation_depth: header
            .get("delegationDepth")
            .and_then(Value::as_u64)
            .or(Some(0)),
        agent_preset: header
            .get("agentPreset")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Convert one migrated format-catalog event row into a typed envelope.
fn current_event(
    event: &dsh_session_session_format::units::u034a::SessionFormatEvent,
) -> Result<EventEnvelope, SessionPersistenceError> {
    serde_json::from_value(Value::Object(event.clone())).map_err(|error| {
        corruption(format!(
            "format catalog returned an event outside the installed Session vocabulary: {error}"
        ))
    })
}

/// In-process bookkeeping: one writer claim and the created-but-unmaterialized
/// sessions visible before their first durable byte.
#[derive(Debug, Default)]
struct JsonlBackendTracker {
    inner: Mutex<TrackerInner>,
}

impl JsonlBackendTracker {
    fn register_created(
        &self,
        header: &SessionHeader,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError> {
        let mut inner = self.inner.lock().expect("jsonl tracker mutex poisoned");
        if inner.writers.contains_key(header.id.as_str())
            || inner.pending.contains_key(header.id.as_str())
        {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id.clone(),
            });
        }
        inner
            .writers
            .insert(header.id.as_str().to_owned(), WriterEntry::Claimed);
        inner.counter += 1;
        let counter = inner.counter;
        inner.pending.insert(
            header.id.as_str().to_owned(),
            PendingSession {
                header: header.clone(),
                revision: SessionPersistenceRevision::from(format!("memory:{NAME}:{}", counter)),
                inherited_event_count,
            },
        );
        Ok(())
    }

    fn claim_write(&self, id: &SessionId) -> Result<(), SessionPersistenceError> {
        let mut inner = self.inner.lock().expect("jsonl tracker mutex poisoned");
        if inner.writers.contains_key(id.as_str()) {
            return Err(SessionPersistenceError::AlreadyOwned {
                session_id: id.clone(),
            });
        }
        inner
            .writers
            .insert(id.as_str().to_owned(), WriterEntry::Claimed);
        Ok(())
    }

    fn release_claim(&self, id: &SessionId) {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .writers
            .remove(id.as_str());
    }

    fn pending_of(&self, id: &SessionId) -> Option<PendingSession> {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .pending
            .get(id.as_str())
            .cloned()
    }

    fn pending_entries(&self) -> Vec<(SessionId, PendingSession)> {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .pending
            .iter()
            .map(|(id, pending)| (SessionId::from(id.clone()), pending.clone()))
            .collect()
    }

    fn has_pending(&self, id: &SessionId) -> bool {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .pending
            .contains_key(id.as_str())
    }

    fn materialized(&self, id: &SessionId) {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .pending
            .remove(id.as_str());
    }

    fn adopt(&self, handle: &JsonlSessionHandle) {
        if handle.access != SessionAccess::Write {
            return;
        }
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .writers
            .insert(
                handle.id.as_str().to_owned(),
                WriterEntry::Open {
                    state: Arc::downgrade(&handle.state),
                    id: handle.id.clone(),
                    header: handle.header.clone(),
                },
            );
    }

    fn release(&self, handle: &JsonlSessionHandle, materialized: bool) {
        if handle.access != SessionAccess::Write {
            return;
        }
        let mut inner = self.inner.lock().expect("jsonl tracker mutex poisoned");
        inner.writers.remove(handle.id.as_str());
        if !materialized {
            inner.pending.remove(handle.id.as_str());
        }
    }

    fn writer_states(&self) -> Vec<(SessionId, SessionHeader, Arc<AsyncMutex<HandleState>>)> {
        self.inner
            .lock()
            .expect("jsonl tracker mutex poisoned")
            .writers
            .values()
            .filter_map(|entry| match entry {
                WriterEntry::Open { state, id, header } => state
                    .upgrade()
                    .map(|state| (id.clone(), header.clone(), state)),
                WriterEntry::Claimed => None,
            })
            .collect()
    }
}

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;
const LOCK_UN: i32 = 8;

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

/// Cross-process write-ownership lock on `session.lock` beside the log.
pub struct SessionWriteLease {
    file: File,
    session_id: SessionId,
}

impl std::fmt::Debug for SessionWriteLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionWriteLease")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

impl SessionWriteLease {
    /// Acquire the session directory's non-blocking kernel write lock.
    pub fn acquire(dir: &Path, id: &SessionId) -> Result<Self, SessionPersistenceError> {
        create_dir_all_owner_only(dir)?;
        let path = dir.join(LEASE_FILENAME);
        for _attempt in 0..3 {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&path)?;
            let result = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
            if result != 0 {
                return Err(SessionPersistenceError::AlreadyOwned {
                    session_id: id.clone(),
                });
            }
            let held = file.metadata()?;
            let current = match fs::metadata(&path) {
                Ok(metadata) => Some(metadata),
                Err(error) if is_enoent(&error) => None,
                Err(error) => return Err(error.into()),
            };
            if let Some(current) = current
                && current.ino() == held.ino()
                && current.dev() == held.dev()
            {
                return Ok(Self {
                    file,
                    session_id: id.clone(),
                });
            }
            unsafe { flock(file.as_raw_fd(), LOCK_UN) };
        }
        Err(SessionPersistenceError::AlreadyOwned {
            session_id: id.clone(),
        })
    }

    /// Verify that the locked inode is still the file at the lock path.
    pub fn verify(&self, dir: &Path) -> Result<(), SessionPersistenceError> {
        let held = self.file.metadata()?;
        let current = fs::metadata(dir.join(LEASE_FILENAME)).map_err(|_| {
            SessionPersistenceError::OwnershipLost {
                session_id: self.session_id.clone(),
            }
        })?;
        if current.ino() != held.ino() || current.dev() != held.dev() {
            return Err(SessionPersistenceError::OwnershipLost {
                session_id: self.session_id.clone(),
            });
        }
        Ok(())
    }
}

impl Drop for SessionWriteLease {
    fn drop(&mut self) {
        unsafe { flock(self.file.as_raw_fd(), LOCK_UN) };
    }
}

#[derive(Debug)]
struct HandleState {
    cursor: u64,
    materialized: bool,
    torn_truncate_to: Option<usize>,
    recovered_tail: Option<Vec<EventEnvelope>>,
    inherited_event_count: SessionLogOffset,
    primed: Option<StoredEvents>,
    lease: Option<SessionWriteLease>,
    closed: bool,
    observed_length: usize,
    buffered: Vec<EventEnvelope>,
    drain_paused: bool,
}

/// Concrete JSONL per-session handle. Mutations serialize through the async
/// state mutex; reads enforce a monotonic logical prefix on the same handle.
pub struct JsonlSessionHandle {
    service: JsonlSessionPersistence,
    id: SessionId,
    header: SessionHeader,
    access: SessionAccess,
    inherited_event_count: SessionLogOffset,
    state: Arc<AsyncMutex<HandleState>>,
}

impl std::fmt::Debug for JsonlSessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonlSessionHandle")
            .field("id", &self.id)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

impl JsonlSessionHandle {
    fn new(
        service: JsonlSessionPersistence,
        id: SessionId,
        header: SessionHeader,
        access: SessionAccess,
        state: HandleState,
        lease: Option<SessionWriteLease>,
    ) -> Self {
        let mut state = state;
        state.lease = lease;
        let inherited_event_count = state.inherited_event_count;
        Self {
            service,
            id,
            header,
            access,
            inherited_event_count,
            state: Arc::new(AsyncMutex::new(state)),
        }
    }

    /// Buffer one published live session event. The event is drained by
    /// `drain_live`, service close/flush integration, or handle close.
    pub async fn enqueue_live(&self, event: EventEnvelope) {
        self.state.lock().await.buffered.push(event);
    }

    /// Durably drain every currently buffered live event in order.
    pub async fn drain_live(&self) -> Result<(), SessionPersistenceError> {
        loop {
            let batch = {
                let mut state = self.state.lock().await;
                if state.closed || state.buffered.is_empty() {
                    Vec::new()
                } else {
                    std::mem::take(&mut state.buffered)
                }
            };
            if batch.is_empty() {
                return Ok(());
            }
            if let Err(error) = self.append(&batch).await {
                let mut state = self.state.lock().await;
                let mut restored = batch;
                restored.extend(std::mem::take(&mut state.buffered));
                state.buffered = restored;
                state.drain_paused = true;
                return Err(error);
            }
        }
    }

    fn ensure_open(
        state: &HandleState,
        id: &SessionId,
        operation: &'static str,
    ) -> Result<(), SessionPersistenceError> {
        if state.closed {
            return Err(SessionPersistenceError::HandleClosed {
                session_id: id.clone(),
                operation,
            });
        }
        Ok(())
    }

    async fn persist_contiguous(
        &self,
        state: &mut HandleState,
        batch: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        if self.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation: "append",
            });
        }
        if batch.is_empty() {
            return Ok(());
        }
        if state.lease.is_none() {
            state.lease = Some(self.service.acquire_write_lease(&self.header).await?);
        }
        if let Some(lease) = &state.lease {
            let dir = session_dir(&self.service.root(), self.header.cwd.as_deref(), &self.id)?;
            lease.verify(&dir)?;
        }
        let cursor = SessionLogOffset::try_from(state.cursor).unwrap_or(SessionLogOffset::ZERO);
        assert_contiguous(&self.id, batch, cursor)?;
        if let Some(truncate_to) = state.torn_truncate_to {
            self.service
                .truncate_torn_tail(&self.header, truncate_to)
                .await?;
            state.torn_truncate_to = None;
        }
        if let Some(recovered) = state.recovered_tail.clone() {
            if !recovered.is_empty() {
                self.service
                    .persist_batch(
                        &self.header,
                        &recovered,
                        state.materialized,
                        state.inherited_event_count,
                    )
                    .await?;
            }
            state.recovered_tail = None;
        }
        self.service
            .persist_batch(
                &self.header,
                batch,
                state.materialized,
                state.inherited_event_count,
            )
            .await?;
        state.materialized = true;
        state.cursor += batch.len() as u64;
        state.primed = None;
        state.observed_length = usize::try_from(state.cursor).unwrap_or(usize::MAX);
        Ok(())
    }

    fn slice_events(
        events: &[EventEnvelope],
        offset: u64,
        length: Option<usize>,
    ) -> Vec<EventEnvelope> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let iter = events.iter().skip(start).cloned();
        match length {
            Some(length) => iter.take(length).collect(),
            None => iter.collect(),
        }
    }
}

#[async_trait]
impl SessionHandle for JsonlSessionHandle {
    fn id(&self) -> &SessionId {
        &self.id
    }

    fn header(&self) -> &SessionHeader {
        &self.header
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        self.inherited_event_count
    }

    fn access(&self) -> SessionAccess {
        self.access
    }

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        let mut state = self.state.lock().await;
        Self::ensure_open(&state, &self.id, "read")?;
        let result = if let Some(primed) = state.primed.clone() {
            if self.access == SessionAccess::Write {
                state.observed_length = state.observed_length.max(primed.events.len());
                SessionHandleReadResult {
                    event_state: primed.event_state,
                    events: Self::slice_events(&primed.events, offset, length),
                }
            } else if let Some(current_path) = self.service.resolve_current_log(&self.id).await? {
                state.primed = None;
                let stored = self
                    .service
                    .read_stored_log(&current_path, &self.id)
                    .await?;
                if stored.events.len() < state.observed_length {
                    return Err(corruption(format!(
                        "session \"{}\": stored log shrank below a previously observed prefix ({} < {})",
                        self.id,
                        stored.events.len(),
                        state.observed_length
                    )));
                }
                state.observed_length = stored.events.len();
                SessionHandleReadResult {
                    event_state: stored.event_state,
                    events: Self::slice_events(&stored.events, offset, length),
                }
            } else {
                state.observed_length = state.observed_length.max(primed.events.len());
                SessionHandleReadResult {
                    event_state: primed.event_state,
                    events: Self::slice_events(&primed.events, offset, length),
                }
            }
        } else if self.access == SessionAccess::Write && !state.materialized {
            SessionHandleReadResult {
                event_state: SessionSeedEventState::Detached,
                events: Vec::new(),
            }
        } else if let Some(current_path) = self.service.resolve_current_log(&self.id).await? {
            let stored = self
                .service
                .read_stored_log(&current_path, &self.id)
                .await?;
            if stored.events.len() < state.observed_length {
                return Err(corruption(format!(
                    "session \"{}\": stored log shrank below a previously observed prefix ({} < {})",
                    self.id,
                    stored.events.len(),
                    state.observed_length
                )));
            }
            state.observed_length = stored.events.len();
            SessionHandleReadResult {
                event_state: stored.event_state,
                events: Self::slice_events(&stored.events, offset, length),
            }
        } else if self.service.has_pending_session(&self.id) {
            SessionHandleReadResult {
                event_state: SessionSeedEventState::Detached,
                events: Vec::new(),
            }
        } else {
            return Err(SessionPersistenceError::NotFound {
                session_id: self.id.clone(),
            });
        };
        Ok(result)
    }

    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        let batch = events.to_vec();
        let mut state = self.state.lock().await;
        Self::ensure_open(&state, &self.id, "append")?;
        self.persist_contiguous(&mut state, &batch).await
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        let mut state = self.state.lock().await;
        Self::ensure_open(&state, &self.id, "flush")?;
        if self.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation: "flush",
            });
        }
        if state.materialized {
            return Ok(());
        }
        if state.lease.is_none() {
            state.lease = Some(self.service.acquire_write_lease(&self.header).await?);
        }
        self.service
            .persist_header(&self.header, state.inherited_event_count)
            .await?;
        state.materialized = true;
        Ok(())
    }

    async fn close(&self) -> Result<(), SessionPersistenceError> {
        let mut state = self.state.lock().await;
        if state.closed {
            return Ok(());
        }
        let mut drain_failure = None;
        while !state.buffered.is_empty() {
            let batch = std::mem::take(&mut state.buffered);
            if let Err(error) = self.persist_contiguous(&mut state, &batch).await {
                let mut restored = batch;
                restored.extend(std::mem::take(&mut state.buffered));
                state.buffered = restored;
                state.drain_paused = true;
                drain_failure = Some(error);
                break;
            }
        }
        state.closed = true;
        let materialized = state.materialized;
        state.lease = None;
        self.service.release_handle(self, materialized);
        if let Some(error) = drain_failure {
            Err(error)
        } else {
            Ok(())
        }
    }
}

/// Durable JSONL Session persistence service with immutable generation files.
#[derive(Clone, Debug)]
pub struct JsonlSessionPersistence {
    inner: Arc<PersistenceInner>,
}

#[derive(Debug)]
struct PersistenceInner {
    root: PathBuf,
    compression: JsonlCompression,
    list_concurrency: usize,
    tracker: JsonlBackendTracker,
    cold_log_memo: Mutex<HashMap<String, StoredLog>>,
    cold_log_order: Mutex<VecDeque<String>>,
    listed_headers: Mutex<HashMap<PathBuf, ListedHeader>>,
    root_encoding_checked: Mutex<bool>,
}

impl JsonlSessionPersistence {
    /// Construct a backend from its loader-style configuration.
    pub fn new(config: Config) -> Result<Self, SessionPersistenceError> {
        let root = resolve_root(&config.root)?;
        if let Some(list_concurrency) = config.list_concurrency
            && list_concurrency == 0
        {
            return Err(SessionPersistenceError::InvalidArgument(
                "listConcurrency must be a positive natural number".into(),
            ));
        }
        if let Err(error) = fs::read_dir(&root)
            && !is_enoent(&error)
        {
            return Err(error.into());
        }
        let compression = config.compression.unwrap_or(DEFAULT_COMPRESSION);
        Ok(Self {
            inner: Arc::new(PersistenceInner {
                root,
                compression,
                list_concurrency: config.list_concurrency.unwrap_or(DEFAULT_LIST_CONCURRENCY),
                tracker: JsonlBackendTracker::default(),
                cold_log_memo: Mutex::new(HashMap::new()),
                cold_log_order: Mutex::new(VecDeque::new()),
                listed_headers: Mutex::new(HashMap::new()),
                root_encoding_checked: Mutex::new(false),
            }),
        })
    }

    /// Convenience constructor for direct embedding/tests.
    pub fn open_root(
        root: impl AsRef<Path>,
        compression: JsonlCompression,
    ) -> Result<Self, SessionPersistenceError> {
        Self::new(Config {
            root: root.as_ref().to_string_lossy().into_owned(),
            compression: Some(compression),
            list_concurrency: None,
        })
    }

    pub fn root(&self) -> PathBuf {
        self.inner.root.clone()
    }

    pub fn compression(&self) -> JsonlCompression {
        self.inner.compression
    }

    /// Configured listing concurrency bound retained for integration adapters.
    pub fn list_concurrency(&self) -> usize {
        self.inner.list_concurrency
    }

    fn locate(&self, meta: &SessionHeader) -> Result<SessionLocation, SessionPersistenceError> {
        Ok(SessionLocation {
            kind: "jsonl".into(),
            path: log_path(
                &self.inner.root,
                meta.cwd.as_deref(),
                &meta.id,
                self.inner.compression,
            )?,
        })
    }

    /// Prepare logical history while the caller retains Session write ownership.
    pub async fn prepare(
        &self,
        id: &SessionId,
    ) -> Result<PreparedLegacySession, SessionPersistenceError> {
        self.ensure_root_encoding().await?;
        let stored = self.require_stored_log(id).await?;
        let validate_related_sources = match &stored {
            StoredLog::Prepared(prepared) => {
                let validate = prepared.validate_related_sources.clone();
                let publication_source = prepared.publication_source.clone();
                let service = self.clone();
                let id = id.clone();
                Some(Arc::new(move || {
                    validate().map_err(|error| {
                        service.generation_failure(&id, &publication_source, error)
                    })
                })
                    as Arc<
                        dyn Fn() -> Result<(), SessionPersistenceError> + Send + Sync,
                    >)
            }
            StoredLog::Current(_) => None,
        };
        Ok(PreparedLegacySession {
            snapshot: LegacySessionSnapshot {
                header: stored.meta().clone(),
                inherited_event_count: stored.inherited_event_count(),
                events: stored.events().to_vec(),
            },
            validate_related_sources,
        })
    }

    /// Check whether a JSONL artifact occupies the Session identity.
    pub async fn has_stored_jsonl(&self, id: &SessionId) -> Result<bool, SessionPersistenceError> {
        self.ensure_root_encoding().await?;
        Ok(self.find_log(id)?.is_some())
    }

    fn target_path(&self, header: &SessionHeader) -> Result<PathBuf, SessionPersistenceError> {
        log_path(
            &self.inner.root,
            header.cwd.as_deref(),
            &header.id,
            self.inner.compression,
        )
    }

    async fn require_stored_log(
        &self,
        id: &SessionId,
    ) -> Result<StoredLog, SessionPersistenceError> {
        let selected = self
            .find_log(id)?
            .ok_or_else(|| SessionPersistenceError::NotFound {
                session_id: id.clone(),
            })?;
        if selected.source_version < u64::from(SESSION_FORMAT_VERSION) {
            let source_revision = file_revision(&identity_from_metadata(&fs::metadata(
                &selected.source_path,
            )?));
            let memoized = self
                .inner
                .cold_log_memo
                .lock()
                .expect("jsonl memo mutex poisoned")
                .get(id.as_str())
                .cloned();
            if let Some(StoredLog::Prepared(memoized)) = memoized
                && memoized.revision == source_revision
            {
                if let Err(error) = (memoized.validate_related_sources)() {
                    self.invalidate_stored_log(id);
                    return Err(self.generation_failure(id, &selected, error));
                }
                self.memoize_stored_log(id, StoredLog::Prepared(memoized.clone()));
                return Ok(StoredLog::Prepared(memoized));
            }
            return self.prepare_stored_migration(id, &selected).await;
        }
        if selected.source_version > u64::from(SESSION_FORMAT_VERSION) {
            return Err(unsupported(
                format!(
                    "{} (raw log: {})",
                    session_format_version_refusal(id.as_str(), selected.source_version),
                    selected.source_path.display()
                ),
                Some(selected.source_path),
            ));
        }
        let probe = file_revision(&identity_from_metadata(&fs::metadata(
            &selected.source_path,
        )?));
        let memoized = self
            .inner
            .cold_log_memo
            .lock()
            .expect("jsonl memo mutex poisoned")
            .get(id.as_str())
            .cloned();
        if let Some(StoredLog::Current(memoized)) = memoized
            && memoized.revision == probe
        {
            self.memoize_stored_log(id, StoredLog::Current(memoized.clone()));
            return Ok(StoredLog::Current(memoized));
        }
        let (bytes, identity) = read_stable_jsonl_file(&selected.source_path)?;
        self.decode_stored_log(&selected.source_path, id, &bytes, file_revision(&identity))
            .map(StoredLog::Current)
    }

    /// Decode one historical generation through the format catalog without
    /// publishing a successor. Mirrors `prepareStoredMigration`.
    async fn prepare_stored_migration(
        &self,
        id: &SessionId,
        selected: &ResolvedJsonlGeneration,
    ) -> Result<StoredLog, SessionPersistenceError> {
        let prepared_result = self.prepare_jsonl_migration_for(id, selected).await;
        let (prepared, validate_related_sources) = match prepared_result {
            Ok(value) => value,
            Err(error) => return Err(self.generation_failure(id, selected, error)),
        };
        let meta = current_header(&prepared.artifact.header)?;
        assert_stored_id(id, &meta)?;
        let mut events = Vec::with_capacity(prepared.artifact.events.len());
        for event in &prepared.artifact.events {
            events.push(current_event(event)?);
        }
        validate_stored_events(
            &meta,
            &events,
            Some(SessionLocation {
                kind: "jsonl".into(),
                path: selected.source_path.clone(),
            }),
        )?;
        let stored = Arc::new(PreparedStoredLog {
            meta,
            event_state: SessionSeedEventState::Frozen,
            events,
            inherited_event_count: SessionLogOffset::try_from(
                prepared.artifact.inherited_event_count,
            )
            .unwrap_or(SessionLogOffset::ZERO),
            revision: file_revision(&prepared.source_identity),
            validate_related_sources,
            publication_source: selected.clone(),
            prepared,
        });
        self.memoize_stored_log(id, StoredLog::Prepared(stored.clone()));
        Ok(StoredLog::Prepared(stored))
    }

    /// Collect child facts and prepare the catalog-bound migration, producing
    /// the revalidation closure shared by preparation and publication.
    async fn prepare_jsonl_migration_for(
        &self,
        id: &SessionId,
        selected: &ResolvedJsonlGeneration,
    ) -> Result<
        (
            PreparedJsonlMigration,
            Arc<dyn Fn() -> Result<(), JsonlGenerationError> + Send + Sync>,
        ),
        JsonlGenerationError,
    > {
        let compression = self.inner.compression;
        let sources: Vec<(SessionHeader, PathBuf)> = self
            .list_artifacts()
            .map_err(jsonl_io_error)?
            .0
            .into_iter()
            .filter(|artifact| {
                artifact.header.origin == Some(dsh_core::session_header::SessionOrigin::Subagent)
                    && artifact.header.parent_session.as_ref() == Some(id)
            })
            .map(|artifact| (artifact.header, artifact.path))
            .collect();
        let related = prepare_catalog_facts(id, &sources, compression)
            .map_err(|error| JsonlGenerationError::Persistence(error))?;
        for (path, failure) in &related.failures {
            eprintln!(
                "{NAME}: session \"{id}\" catalog retained a child with unknown descriptor (raw log: {}): {failure}",
                path.display()
            );
        }
        let mut membership: Vec<String> = sources
            .iter()
            .map(|(_, path)| path.to_string_lossy().into_owned())
            .collect();
        membership.sort();
        let witnesses = Arc::new(related);
        let witnesses_validate = witnesses.clone();
        let service = self.clone();
        let id_for_closure = id.clone();
        let validate_related_sources: Arc<
            dyn Fn() -> Result<(), JsonlGenerationError> + Send + Sync,
        > = Arc::new(move || {
            let current_sources: Vec<String> = service
                .list_artifacts()
                .map_err(|error| JsonlGenerationError::Persistence(error))?
                .0
                .into_iter()
                .filter(|artifact| {
                    artifact.header.origin
                        == Some(dsh_core::session_header::SessionOrigin::Subagent)
                        && artifact.header.parent_session.as_ref() == Some(&id_for_closure)
                })
                .map(|artifact| artifact.path.to_string_lossy().into_owned())
                .collect();
            let mut current = current_sources;
            current.sort();
            let before: HashSet<&String> = membership.iter().collect();
            let after: HashSet<&String> = current.iter().collect();
            let changed = current
                .iter()
                .find(|path| !before.contains(path))
                .or_else(|| membership.iter().find(|path| !after.contains(path)));
            if let Some(changed) = changed {
                return Err(JsonlGenerationError::SourceChanged(
                    crate::migration_generation::JsonlGenerationSourceChangedError {
                        path: PathBuf::from(changed),
                    },
                ));
            }
            let _ = &witnesses_validate;
            witnesses_validate.validate()
        });

        let format = Arc::new(CatalogMigrationFormat {
            children: related_facts(&witnesses),
        });
        let service_for_header = self.clone();
        let selected_for_header = selected.clone();
        let id_for_header = id.clone();
        let validate_historical_header: Arc<
            dyn Fn(&Value) -> Result<(), JsonlGenerationError> + Send + Sync,
        > = Arc::new(move |header_value| {
            service_for_header
                .validate_source_identity(&selected_for_header, header_value, &id_for_header)
                .map_err(JsonlGenerationError::Persistence)
        });
        let prepared =
            prepare_jsonl_migration(crate::migration_generation::PrepareJsonlMigrationOptions {
                source_path: selected.source_path.clone(),
                source_version: selected.source_version,
                current_path: selected.current_path.clone(),
                compression,
                format,
                validate_historical_header: Some(validate_historical_header),
                validate_related_sources: Some(validate_related_sources.clone()),
                signal: None,
            })?;
        Ok((prepared, validate_related_sources))
    }

    /// Validate one selected historical header's identity before any migration write.
    fn validate_source_identity(
        &self,
        selected: &ResolvedJsonlGeneration,
        header_value: &Value,
        expected_id: &SessionId,
    ) -> Result<(), SessionPersistenceError> {
        let result = session_format_catalog().read_header(header_value);
        let header = match result {
            SessionFormatHeaderReadResult::Current { header, .. }
            | SessionFormatHeaderReadResult::MigrationRequired { header, .. } => header,
            _ => return Ok(()),
        };
        let meta = current_header(&header)?;
        self.assert_stored_identity(
            &selected.source_path,
            selected.source_version,
            &meta,
            Some(expected_id),
        )
    }

    /// Publish a prepared historical log before granting write access.
    async fn publish_stored_migration(
        &self,
        id: &SessionId,
        stored: &Arc<PreparedStoredLog>,
    ) -> Result<CurrentStoredLog, SessionPersistenceError> {
        let identity = match stored.prepared.publish().await {
            Ok(identity) => identity,
            Err(error) => {
                let still_memoized = self
                    .inner
                    .cold_log_memo
                    .lock()
                    .expect("jsonl memo mutex poisoned")
                    .get(id.as_str())
                    .is_some_and(|memoized| match memoized {
                        StoredLog::Prepared(memoized) => Arc::ptr_eq(memoized, stored),
                        _ => false,
                    });
                if still_memoized {
                    self.invalidate_stored_log(id);
                }
                return Err(self.generation_failure(
                    id,
                    &stored.publication_source,
                    match Arc::try_unwrap(error) {
                        Ok(error) => error,
                        Err(shared) => {
                            JsonlGenerationError::Persistence(corruption(shared.to_string()))
                        }
                    },
                ));
            }
        };
        let published = CurrentStoredLog {
            meta: stored.meta.clone(),
            event_state: stored.event_state,
            events: stored.events.clone(),
            torn_truncate_to: None,
            recovered_tail: Vec::new(),
            inherited_event_count: stored.inherited_event_count,
            revision: file_revision(&identity),
        };
        self.memoize_stored_log(id, StoredLog::Current(published.clone()));
        Ok(published)
    }

    /// Translate generation-layer failures into the persistence seam's error vocabulary.
    fn generation_failure(
        &self,
        id: &SessionId,
        selected: &ResolvedJsonlGeneration,
        error: JsonlGenerationError,
    ) -> SessionPersistenceError {
        match error {
            JsonlGenerationError::UnsupportedMigration(unsupported_migration) => unsupported(
                format!(
                    "{}; source v{} artifact remains unchanged (raw log: {})",
                    unsupported_migration.reason,
                    unsupported_migration.from_version,
                    selected.source_path.display()
                ),
                Some(selected.source_path.clone()),
            ),
            JsonlGenerationError::SourceChanged(changed) => {
                corruption(format!("session \"{id}\": {}", changed))
            }
            JsonlGenerationError::Persistence(error) => error,
            JsonlGenerationError::Format(error) => corruption(format!(
                "session \"{id}\": stored log is corrupt: {error} (raw log: {})",
                selected.source_path.display()
            )),
            JsonlGenerationError::TargetConflict(conflict) => {
                corruption(format!("session \"{id}\": {conflict}"))
            }
            JsonlGenerationError::Io(error) => SessionPersistenceError::Io(error),
            JsonlGenerationError::Cancelled => {
                corruption(format!("session \"{id}\": migration preparation aborted"))
            }
        }
    }

    /// Read, parse, and validate one stored current-generation log.
    pub async fn read_stored_log(
        &self,
        path: &Path,
        expected_id: &SessionId,
    ) -> Result<CurrentStoredLog, SessionPersistenceError> {
        let probe = file_revision(&identity_from_metadata(&fs::metadata(path)?));
        let memoized = self
            .inner
            .cold_log_memo
            .lock()
            .expect("jsonl memo mutex poisoned")
            .get(expected_id.as_str())
            .cloned();
        if let Some(StoredLog::Current(memoized)) = memoized
            && memoized.revision == probe
        {
            self.memoize_stored_log(expected_id, StoredLog::Current(memoized.clone()));
            return Ok(memoized);
        }
        let (bytes, identity) = read_stable_jsonl_file(path)?;
        self.decode_stored_log(path, expected_id, &bytes, file_revision(&identity))
    }

    fn decode_stored_log(
        &self,
        path: &Path,
        expected_id: &SessionId,
        buffer: &[u8],
        revision: SessionPersistenceRevision,
    ) -> Result<CurrentStoredLog, SessionPersistenceError> {
        let parsed = if self.inner.compression == JsonlCompression::Zstd {
            self.decode_zstd_log(buffer)
        } else {
            let scan = scan_log(buffer)?;
            Ok::<_, SessionPersistenceError>((
                scan.meta,
                scan.inherited_event_count,
                scan.events,
                if scan.committed_bytes < buffer.len() {
                    Some(scan.committed_bytes)
                } else {
                    None
                },
                Vec::new(),
            ))
        }
        .map_err(|error| match error {
            SessionPersistenceError::FormatUnsupported { message, .. } => unsupported(
                format!("{message} (raw log: {})", path.display()),
                Some(path.to_path_buf()),
            ),
            other => corruption(format!(
                "session \"{expected_id}\": stored log is corrupt: {other} (raw log: {})",
                path.display()
            )),
        })?;
        let (meta, inherited_event_count, events, torn_truncate_to, recovered_tail) = parsed;
        self.assert_stored_identity(
            path,
            u64::from(SESSION_FORMAT_VERSION),
            &meta,
            Some(expected_id),
        )?;
        assert_stored_id(expected_id, &meta)?;
        let location = self.locate(&meta)?;
        validate_stored_events(&meta, &events, Some(location))?;
        let stored = CurrentStoredLog {
            meta,
            event_state: SessionSeedEventState::Frozen,
            events,
            torn_truncate_to,
            recovered_tail,
            inherited_event_count,
            revision,
        };
        self.memoize_stored_log(expected_id, StoredLog::Current(stored.clone()));
        Ok(stored)
    }

    fn decode_zstd_log(
        &self,
        buffer: &[u8],
    ) -> Result<
        (
            SessionHeader,
            SessionLogOffset,
            Vec<EventEnvelope>,
            Option<usize>,
            Vec<EventEnvelope>,
        ),
        SessionPersistenceError,
    > {
        let scan = scan_zstd_frames(buffer, None).map_err(corruption)?;
        if scan.frames.is_empty() {
            return Err(corruption("empty or header-less Zstandard session log"));
        }
        let first = scan.frames[0];
        let header_plaintext = decompress_zstd_frame(&buffer[first.start..first.end])?;
        assert_zstd_header_frame(&header_plaintext)?;
        let mut scanner =
            SessionLogScanner::new(&header_plaintext, SessionFormatRecovery::Recoverable)?;
        for frame in scan.frames.iter().skip(1) {
            let plaintext = decompress_zstd_frame(&buffer[frame.start..frame.end])?;
            scanner.write(&plaintext)?;
        }
        let complete = scanner.checkpoint();
        if complete.committed_bytes != complete.input_bytes {
            return Err(corruption(
                "corrupt Zstandard session log: complete frame contains a torn JSONL record",
            ));
        }
        if scan.torn_start.is_none() {
            let prefix = scanner.finish()?;
            return Ok((
                prefix.meta,
                prefix.inherited_event_count,
                prefix.events,
                None,
                Vec::new(),
            ));
        }
        let torn_start = scan.torn_start.unwrap_or(buffer.len());
        let recovered_plaintext = decompress_zstd_prefix(&buffer[torn_start..]).unwrap_or_default();
        scanner.write(&recovered_plaintext)?;
        let prefix = scanner.finish()?;
        let complete_count = usize::try_from(complete.event_count.get()).unwrap_or(usize::MAX);
        let recovered_tail = prefix.events.get(complete_count..).unwrap_or(&[]).to_vec();
        Ok((
            prefix.meta,
            prefix.inherited_event_count,
            prefix.events,
            Some(torn_start),
            recovered_tail,
        ))
    }

    fn invalidate_stored_log(&self, id: &SessionId) {
        self.inner
            .cold_log_memo
            .lock()
            .expect("jsonl memo mutex poisoned")
            .remove(id.as_str());
        self.inner
            .cold_log_order
            .lock()
            .expect("jsonl memo-order mutex poisoned")
            .retain(|key| key != id.as_str());
    }

    fn memoize_stored_log(&self, id: &SessionId, stored: StoredLog) {
        let mut memo = self
            .inner
            .cold_log_memo
            .lock()
            .expect("jsonl memo mutex poisoned");
        memo.remove(id.as_str());
        memo.insert(id.as_str().to_owned(), stored);
        let mut order = self
            .inner
            .cold_log_order
            .lock()
            .expect("jsonl memo-order mutex poisoned");
        order.retain(|key| key != id.as_str());
        order.push_back(id.as_str().to_owned());
        while order.len() > COLD_LOG_MEMO_MAX_ENTRIES {
            if let Some(oldest) = order.pop_front() {
                memo.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// Resolve the current-generation artifact path, or `None` while only a
    /// historical generation exists.
    pub async fn resolve_current_log(
        &self,
        id: &SessionId,
    ) -> Result<Option<PathBuf>, SessionPersistenceError> {
        self.ensure_root_encoding().await?;
        let Some(selected) = self.find_log(id)? else {
            return Ok(None);
        };
        if selected.source_version == u64::from(SESSION_FORMAT_VERSION) {
            return Ok(Some(selected.source_path));
        }
        if selected.source_version < u64::from(SESSION_FORMAT_VERSION) {
            return Ok(None);
        }
        Err(unsupported(
            format!(
                "{} (raw log: {})",
                session_format_version_refusal(id.as_str(), selected.source_version),
                selected.source_path.display()
            ),
            Some(selected.source_path),
        ))
    }

    /// Durably append one validated batch; lazily materializes on the first write.
    pub async fn persist_batch(
        &self,
        header: &SessionHeader,
        events: &[EventEnvelope],
        is_materialized: bool,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError> {
        self.invalidate_stored_log(&header.id);
        self.ensure_root_encoding().await?;
        if is_materialized {
            self.append_lines(header, events)?;
        } else {
            self.materialize(header, inherited_event_count, events)?;
            self.inner.tracker.materialized(&header.id);
        }
        Ok(())
    }

    /// Materialize a header-only artifact for an explicitly durable empty session.
    pub async fn persist_header(
        &self,
        header: &SessionHeader,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError> {
        self.invalidate_stored_log(&header.id);
        self.ensure_root_encoding().await?;
        self.materialize(header, inherited_event_count, &[])?;
        self.inner.tracker.materialized(&header.id);
        Ok(())
    }

    /// Truncate a torn physical tail durably before this session's first new append.
    pub async fn truncate_torn_tail(
        &self,
        header: &SessionHeader,
        truncate_to: usize,
    ) -> Result<(), SessionPersistenceError> {
        self.invalidate_stored_log(&header.id);
        self.repair(header, truncate_to)?;
        Ok(())
    }

    pub fn has_pending_session(&self, id: &SessionId) -> bool {
        self.inner.tracker.has_pending(id)
    }

    pub fn release_handle(&self, handle: &JsonlSessionHandle, materialized: bool) {
        self.inner.tracker.release(handle, materialized);
    }

    /// Acquire the cross-process write lock for a materializing created session.
    pub async fn acquire_write_lease(
        &self,
        header: &SessionHeader,
    ) -> Result<SessionWriteLease, SessionPersistenceError> {
        self.reject_opposite_artifact(header.cwd.as_deref(), &header.id)?;
        let dir = session_dir(&self.inner.root, header.cwd.as_deref(), &header.id)?;
        SessionWriteLease::acquire(&dir, &header.id)
    }

    fn materialize(
        &self,
        meta: &SessionHeader,
        inherited_event_count: SessionLogOffset,
        events: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        let project = project_dir(&self.inner.root, meta.cwd.as_deref())?;
        let dir = session_dir(&self.inner.root, meta.cwd.as_deref(), &meta.id)?;
        let final_path = self.target_path(meta)?;
        self.reject_opposite_artifact(meta.cwd.as_deref(), &meta.id)?;
        let content = self.encode_materialization(meta, inherited_event_count, events)?;
        create_dir_all_owner_only(&self.inner.root)?;
        if let Some(parent) = self.inner.root.parent() {
            sync_dir(parent)?;
        }
        create_dir_all_owner_only(&project)?;
        sync_dir(&self.inner.root)?;
        create_dir_all_owner_only(&dir)?;
        sync_dir(&project)?;
        self.reject_existing_log(&final_path, &meta.id)?;
        let tmp = self.write_synced_temp_file(&final_path, &content)?;
        let mut linked = false;
        let link_result = fs::hard_link(&tmp, &final_path);
        if link_result.is_ok() {
            linked = true;
        }
        if !linked {
            let _ = fs::remove_file(&tmp);
            link_result?;
        }
        sync_dir(&dir)?;
        let _ = fs::remove_file(&tmp);
        Ok(())
    }

    fn reject_existing_log(
        &self,
        final_path: &Path,
        id: &SessionId,
    ) -> Result<(), SessionPersistenceError> {
        if self
            .resolve_generation_in_directory(final_path.parent().unwrap_or_else(|| Path::new("")))?
            .is_some()
        {
            return Err(corruption(format!(
                "refusing to materialize \"{id}\": a log already exists on disk (open it instead)"
            )));
        }
        Ok(())
    }

    fn write_synced_temp_file(
        &self,
        final_path: &Path,
        content: &[u8],
    ) -> Result<PathBuf, SessionPersistenceError> {
        let random = dsh_prelude::uuid::Uuid::new_v4().simple().to_string();
        let tmp = final_path.with_extension(format!("{}.tmp", &random[..12.min(random.len())]));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        Ok(tmp)
    }

    fn encode_materialization(
        &self,
        meta: &SessionHeader,
        inherited_event_count: SessionLogOffset,
        events: &[EventEnvelope],
    ) -> Result<Vec<u8>, SessionPersistenceError> {
        let inherited = if meta.is_seeded {
            Some(inherited_event_count)
        } else {
            None
        };
        let mut header = encode_header_line(meta, inherited)?.into_bytes();
        header.push(b'\n');
        if events.is_empty() {
            return if self.inner.compression == JsonlCompression::None {
                Ok(header)
            } else {
                compress_zstd_frame(&header)
            };
        }
        let mut body = encode_event_lines(events)?.into_bytes();
        body.push(b'\n');
        if self.inner.compression == JsonlCompression::None {
            header.extend_from_slice(&body);
            Ok(header)
        } else {
            let mut out = compress_zstd_frame(&header)?;
            out.extend_from_slice(&compress_zstd_frame(&body)?);
            Ok(out)
        }
    }

    fn encode_event_batch(
        &self,
        events: &[EventEnvelope],
    ) -> Result<Vec<u8>, SessionPersistenceError> {
        let mut body = encode_event_lines(events)?.into_bytes();
        body.push(b'\n');
        if self.inner.compression == JsonlCompression::Zstd {
            compress_zstd_frame(&body)
        } else {
            Ok(body)
        }
    }

    fn append_lines(
        &self,
        meta: &SessionHeader,
        events: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        if events.is_empty() {
            return Ok(());
        }
        let content = self.encode_event_batch(events)?;
        let path = self.target_path(meta)?;
        let mut file = OpenOptions::new().append(true).open(&path)?;
        let before = file.metadata()?.len();
        let write_result = (|| -> std::io::Result<()> {
            file.write_all(&content)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(error) = write_result {
            drop(file);
            if let Err(rollback_error) = self.rollback_append(&path, before) {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_APPEND",
                    format!(
                        "failed to roll back append to \"{}\": write error: {error}; rollback error: {rollback_error}",
                        path.display()
                    ),
                ));
            }
            return Err(error.into());
        }
        Ok(())
    }

    fn rollback_append(&self, path: &Path, size: u64) -> Result<(), SessionPersistenceError> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        file.set_len(size)?;
        file.sync_all()?;
        Ok(())
    }

    fn repair(&self, meta: &SessionHeader, offset: usize) -> Result<(), SessionPersistenceError> {
        let path = self.target_path(meta)?;
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        file.set_len(u64::try_from(offset).map_err(|_| {
            SessionPersistenceError::InvalidArgument("torn-tail offset exceeds u64".into())
        })?)?;
        file.sync_all()?;
        Ok(())
    }

    fn read_first_line(&self, path: &Path) -> Result<Option<String>, SessionPersistenceError> {
        let mut file = File::open(path)?;
        let mut chunks = Vec::<u8>::new();
        let mut buf = [0u8; 8192];
        loop {
            let read = file.read(&mut buf)?;
            if read == 0 {
                return Ok(None);
            }
            if let Some(nl) = buf[..read].iter().position(|byte| *byte == b'\n') {
                chunks.extend_from_slice(&buf[..nl]);
                return Ok(Some(String::from_utf8_lossy(&chunks).into_owned()));
            }
            chunks.extend_from_slice(&buf[..read]);
        }
    }

    fn read_first_zstd_line(&self, path: &Path) -> Result<Option<String>, SessionPersistenceError> {
        let mut file = File::open(path)?;
        let mut content = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let read = file.read(&mut chunk)?;
            if read == 0 {
                return Ok(None);
            }
            content.extend_from_slice(&chunk[..read]);
            let scan = scan_zstd_frames(&content, Some(1)).map_err(|err| {
                corruption(format!(
                    "corrupt Zstandard session log: header frame failed validation: {err} (raw log: {})",
                    path.display()
                ))
            })?;
            let Some(first) = scan.frames.first() else {
                continue;
            };
            let plaintext = decompress_zstd_frame(&content[first.start..first.end])?;
            assert_zstd_header_frame(&plaintext)?;
            return Ok(Some(
                String::from_utf8_lossy(&plaintext[..plaintext.len() - 1]).into_owned(),
            ));
        }
    }

    fn resolve_generation_in_directory(
        &self,
        dir: &Path,
    ) -> Result<Option<ResolvedJsonlGeneration>, SessionPersistenceError> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if is_enoent(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut generations = Vec::new();
        let mut opposite = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(version) = parse_generation_log_filename(&name, self.inner.compression) {
                generations.push((dir.join(&name), version));
            } else if parse_generation_log_filename(&name, self.opposite_compression()).is_some() {
                opposite.push(dir.join(&name));
            }
        }
        if let Some(path) = opposite.into_iter().next() {
            return Err(self.encoding_mismatch(&path));
        }
        generations.sort_by(|left, right| right.1.cmp(&left.1));
        let Some((path, version)) = generations.into_iter().next() else {
            return Ok(None);
        };
        let current_name =
            generation_log_filename(u64::from(SESSION_FORMAT_VERSION), self.inner.compression)
                .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))?;
        Ok(Some(ResolvedJsonlGeneration {
            source_path: path,
            source_version: version,
            current_path: dir.join(current_name),
        }))
    }

    fn list_project_dirs(&self) -> Result<Vec<PathBuf>, SessionPersistenceError> {
        let entries = match fs::read_dir(&self.inner.root) {
            Ok(entries) => entries,
            Err(error) if is_enoent(&error) => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                out.push(entry.path());
            }
        }
        Ok(out)
    }

    fn list_session_dirs(&self, project: &Path) -> Result<Vec<PathBuf>, SessionPersistenceError> {
        let entries = fs::read_dir(project)?;
        let mut dirs = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if file_type.is_file() && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zstd")) {
                return Err(self.legacy_layout(&project.join(&name)));
            }
            if file_type.is_dir() {
                dirs.push(entry.path());
            }
        }
        Ok(dirs)
    }

    fn map_session_directories<R>(
        &self,
        mut task: impl FnMut(&Path) -> Result<R, SessionPersistenceError>,
    ) -> Result<Vec<R>, SessionPersistenceError> {
        let mut results = Vec::new();
        let mut first_project_failure = None;
        let mut dirs = Vec::new();
        for project in self.list_project_dirs()? {
            match self.list_session_dirs(&project) {
                Ok(mut project_dirs) => dirs.append(&mut project_dirs),
                Err(error) => {
                    first_project_failure = Some(error);
                    break;
                }
            }
        }
        for dir in dirs {
            results.push(task(&dir)?);
        }
        if let Some(error) = first_project_failure {
            return Err(error);
        }
        Ok(results)
    }

    fn list_generations(&self) -> Result<Vec<ResolvedJsonlGeneration>, SessionPersistenceError> {
        let selected =
            self.map_session_directories(|dir| self.resolve_generation_in_directory(dir))?;
        Ok(selected.into_iter().flatten().collect())
    }

    fn find_log(
        &self,
        id: &SessionId,
    ) -> Result<Option<ResolvedJsonlGeneration>, SessionPersistenceError> {
        let mut matches = Vec::new();
        let encoded = crate::encode_segment(id.as_str())?;
        for project in self.list_project_dirs()? {
            self.reject_legacy_flat_artifact(&project, id)?;
            let dir = project.join(&encoded);
            if let Some(selected) = self.resolve_generation_in_directory(&dir)? {
                matches.push(selected);
            }
        }
        if matches.len() > 1 {
            return Err(corruption(format!(
                "duplicate JSONL session id \"{id}\" appears in multiple project directories"
            )));
        }
        Ok(matches.into_iter().next())
    }

    fn read_generation_header(
        &self,
        selected: &ResolvedJsonlGeneration,
        expected_id: Option<&SessionId>,
    ) -> Result<Option<GenerationHeader>, SessionPersistenceError> {
        let first = match if self.inner.compression == JsonlCompression::Zstd {
            self.read_first_zstd_line(&selected.source_path)
        } else {
            self.read_first_line(&selected.source_path)
        } {
            Ok(first) => first,
            Err(error) => {
                if let SessionPersistenceError::Io(io) = &error
                    && is_enoent(io)
                {
                    return Ok(None);
                }
                return Err(error);
            }
        };
        let Some(first) = first else {
            return Ok(None);
        };
        let value: Value = match serde_json::from_str(&first) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        if let Some(map) = value.as_object() {
            for retired in RETIRED_HEADER_FIELDS {
                if map.contains_key(*retired) {
                    return Err(corruption(format!(
                        "session header uses retired field \"{retired}\""
                    )));
                }
            }
        }
        // All supported versions read through the first-party catalog: physical
        // header decoding, adjacent header migration, and installed-current
        // validation are catalog-owned behavior.
        let result = session_format_catalog().read_header(&value);
        let result_stored_version = match &result {
            SessionFormatHeaderReadResult::Current { stored_version, .. }
            | SessionFormatHeaderReadResult::MigrationRequired { stored_version, .. }
            | SessionFormatHeaderReadResult::Unsupported { stored_version, .. } => {
                Some(*stored_version)
            }
            SessionFormatHeaderReadResult::Malformed { stored_version, .. } => *stored_version,
        };
        if result_stored_version != Some(selected.source_version) {
            return Err(corruption(format!(
                "session generation filename identifies v{}, but its header identifies v{}",
                selected.source_version,
                result_stored_version
                    .map(|version| version.to_string())
                    .unwrap_or_else(|| "<missing>".into())
            )));
        }
        let (header, format_status) = match result {
            SessionFormatHeaderReadResult::Current { header, .. } => {
                (current_header(&header)?, SessionFormatStatus::Current)
            }
            SessionFormatHeaderReadResult::MigrationRequired { header, .. } => (
                current_header(&header)?,
                SessionFormatStatus::MigrationRequired,
            ),
            SessionFormatHeaderReadResult::Unsupported {
                stored_version,
                reason,
                ..
            } => {
                let physical_id = value
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("<unknown>");
                let reason = if stored_version > u64::from(SESSION_FORMAT_VERSION) {
                    session_format_version_refusal(physical_id, stored_version)
                } else {
                    reason
                };
                return Err(unsupported(
                    format!("{reason} (raw log: {})", selected.source_path.display()),
                    Some(selected.source_path.clone()),
                ));
            }
            SessionFormatHeaderReadResult::Malformed { .. } => return Ok(None),
        };
        self.assert_stored_identity(
            &selected.source_path,
            selected.source_version,
            &header,
            expected_id,
        )?;
        Ok(Some(GenerationHeader {
            header,
            format_status,
        }))
    }

    fn read_listed_header(
        &self,
        selected: &ResolvedJsonlGeneration,
    ) -> Result<Option<GenerationHeader>, SessionPersistenceError> {
        match self.read_generation_header(selected, None) {
            Ok(header) => Ok(header),
            Err(SessionPersistenceError::FormatUnsupported { .. })
            | Err(SessionPersistenceError::Corruption { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn list_artifacts(
        &self,
    ) -> Result<(Vec<ListedArtifact>, Vec<(String, String)>), SessionPersistenceError> {
        self.ensure_root_encoding_sync()?;
        let generations = self.list_generations()?;
        let previous = self
            .inner
            .listed_headers
            .lock()
            .expect("jsonl listed-header mutex poisoned")
            .clone();
        let mut listed = HashMap::new();
        let mut artifacts = Vec::new();
        let mut revisions = Vec::new();
        let mut ids = HashSet::new();
        for selected in generations {
            let identity = match fs::metadata(&selected.source_path) {
                Ok(metadata) => Some(identity_from_metadata(&metadata)),
                Err(error) if is_enoent(&error) => None,
                Err(error) => return Err(error.into()),
            };
            let Some(identity) = identity else {
                revisions.push((
                    selected.source_path.to_string_lossy().into_owned(),
                    "missing".into(),
                ));
                continue;
            };
            let revision = file_revision(&identity);
            let metadata = match previous.get(&selected.source_path) {
                Some(listed) if listed.revision == revision => listed.metadata.clone(),
                _ => self.read_listed_header(&selected)?,
            };
            listed.insert(
                selected.source_path.clone(),
                ListedHeader {
                    revision: revision.clone(),
                    metadata: metadata.clone(),
                },
            );
            revisions.push((
                selected.source_path.to_string_lossy().into_owned(),
                revision.as_str().to_owned(),
            ));
            let Some(metadata) = metadata else {
                continue;
            };
            if !ids.insert(metadata.header.id.as_str().to_owned()) {
                return Err(corruption(format!(
                    "duplicate JSONL session id \"{}\" appears in multiple project directories",
                    metadata.header.id
                )));
            }
            artifacts.push(ListedArtifact {
                header: metadata.header,
                format_status: metadata.format_status,
                path: selected.source_path,
                source_version: selected.source_version,
                identity,
            });
        }
        *self
            .inner
            .listed_headers
            .lock()
            .expect("jsonl listed-header mutex poisoned") = listed;
        Ok((artifacts, revisions))
    }

    fn historical_corpus_revision(&self) -> Result<String, SessionPersistenceError> {
        let paths = self
            .list_generations()?
            .into_iter()
            .map(|source| source.source_path)
            .collect::<Vec<_>>();
        let mut entries = Vec::new();
        for path in paths {
            let revision = match fs::metadata(&path) {
                Ok(metadata) => file_revision(&identity_from_metadata(&metadata))
                    .as_str()
                    .to_owned(),
                Err(error) if is_enoent(&error) => "missing".into(),
                Err(error) => return Err(error.into()),
            };
            entries.push((path.to_string_lossy().into_owned(), revision));
        }
        Ok(corpus_digest(&entries))
    }

    fn assert_stored_identity(
        &self,
        path: &Path,
        stored_version: u64,
        meta: &SessionHeader,
        expected_id: Option<&SessionId>,
    ) -> Result<(), SessionPersistenceError> {
        if let Some(expected) = expected_id
            && &meta.id != expected
        {
            return Err(corruption(format!(
                "corrupt session log \"{}\": requested id \"{expected}\" does not match header id \"{}\"",
                path.display(),
                meta.id
            )));
        }
        let expected_path = generation_log_path(
            &self.inner.root,
            meta.cwd.as_deref(),
            &meta.id,
            stored_version,
            self.inner.compression,
        )
        .map_err(|error| {
            corruption(format!(
                "corrupt session log \"{}\": header id cannot name a storage path: {error}",
                path.display()
            ))
        })?;
        if path != expected_path && !self.same_file(path, &expected_path)? {
            return Err(corruption(format!(
                "corrupt session log \"{}\": header id \"{}\" and cwd identify \"{}\"",
                path.display(),
                meta.id,
                expected_path.display()
            )));
        }
        Ok(())
    }

    fn same_file(
        &self,
        path: &Path,
        expected_path: &Path,
    ) -> Result<bool, SessionPersistenceError> {
        let actual = match fs::canonicalize(path) {
            Ok(path) => path,
            Err(error) if is_enoent(&error) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let expected = match fs::canonicalize(expected_path) {
            Ok(path) => path,
            Err(error) if is_enoent(&error) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        Ok(actual == expected)
    }

    async fn ensure_root_encoding(&self) -> Result<(), SessionPersistenceError> {
        self.ensure_root_encoding_sync()
    }

    fn ensure_root_encoding_sync(&self) -> Result<(), SessionPersistenceError> {
        if *self
            .inner
            .root_encoding_checked
            .lock()
            .expect("jsonl root-check mutex poisoned")
        {
            return Ok(());
        }
        self.map_session_directories(|dir| {
            if let Some(path) = self.find_opposite_generation_in_directory(dir)? {
                Err(self.encoding_mismatch(&path))
            } else {
                Ok(())
            }
        })?;
        *self
            .inner
            .root_encoding_checked
            .lock()
            .expect("jsonl root-check mutex poisoned") = true;
        Ok(())
    }

    fn reject_legacy_flat_artifact(
        &self,
        project: &Path,
        id: &SessionId,
    ) -> Result<(), SessionPersistenceError> {
        let encoded = crate::encode_segment(id.as_str())?;
        for compression in [JsonlCompression::Zstd, JsonlCompression::None] {
            let path = project.join(format!("{encoded}{}", compression.log_suffix()));
            match File::open(&path) {
                Ok(_) => return Err(self.legacy_layout(&path)),
                Err(error) if is_enoent(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn reject_opposite_artifact(
        &self,
        cwd: Option<&str>,
        id: &SessionId,
    ) -> Result<(), SessionPersistenceError> {
        let dir = session_dir(&self.inner.root, cwd, id)?;
        if let Some(path) = self.find_opposite_generation_in_directory(&dir)? {
            return Err(self.encoding_mismatch(&path));
        }
        Ok(())
    }

    fn find_opposite_generation_in_directory(
        &self,
        dir: &Path,
    ) -> Result<Option<PathBuf>, SessionPersistenceError> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if is_enoent(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut generations = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(version) = parse_generation_log_filename(&name, self.opposite_compression())
            {
                generations.push((dir.join(name), version));
            }
        }
        generations.sort_by(|left, right| right.1.cmp(&left.1));
        Ok(generations.into_iter().next().map(|(path, _)| path))
    }

    fn opposite_compression(&self) -> JsonlCompression {
        match self.inner.compression {
            JsonlCompression::Zstd => JsonlCompression::None,
            JsonlCompression::None => JsonlCompression::Zstd,
        }
    }

    fn encoding_mismatch(&self, path: &Path) -> SessionPersistenceError {
        SessionPersistenceError::InvalidArgument(format!(
            "session artifact {} uses {}, but this backend is configured for compression {}; use a separate root or select the matching compression mode",
            serde_json::to_string(&path.to_string_lossy()).unwrap_or_else(|_| "\"<path>\"".into()),
            serde_json::to_string(self.opposite_compression().log_suffix())
                .unwrap_or_else(|_| "\"<suffix>\"".into()),
            serde_json::to_string(&self.inner.compression)
                .unwrap_or_else(|_| "\"<compression>\"".into()),
        ))
    }

    fn legacy_layout(&self, path: &Path) -> SessionPersistenceError {
        SessionPersistenceError::InvalidArgument(format!(
            "session artifact {} uses the unsupported flat-file layout; use a separate root or move it into a project/session directory before loading",
            serde_json::to_string(&path.to_string_lossy()).unwrap_or_else(|_| "\"<path>\"".into()),
        ))
    }
}

#[derive(Debug, Clone)]
struct ListedArtifact {
    header: SessionHeader,
    format_status: SessionFormatStatus,
    path: PathBuf,
    source_version: u64,
    identity: JsonlPhysicalIdentity,
}

#[async_trait]
impl SessionPersistence for JsonlSessionPersistence {
    async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        validate_create_header(&header, options.inherited_event_count)?;
        encode_header_line(&header, options.inherited_event_count)?;
        let inherited_event_count = options.inherited_event_count.unwrap_or_default();
        self.ensure_root_encoding().await?;
        if self.inner.tracker.has_pending(&header.id) || self.find_log(&header.id)?.is_some() {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id,
            });
        }
        self.inner
            .tracker
            .register_created(&header, inherited_event_count)?;
        let handle = JsonlSessionHandle::new(
            self.clone(),
            header.id.clone(),
            header.clone(),
            SessionAccess::Write,
            HandleState {
                cursor: 0,
                materialized: false,
                torn_truncate_to: None,
                recovered_tail: None,
                inherited_event_count,
                primed: None,
                lease: None,
                closed: false,
                observed_length: 0,
                buffered: Vec::new(),
                drain_paused: false,
            },
            None,
        );
        self.inner.tracker.adopt(&handle);
        if let Some(ParentForkSource { events, .. }) = options.parent_source {
            let result = if events.is_empty() {
                handle.flush().await
            } else {
                handle.append(&events).await
            };
            if let Err(error) = result {
                let _ = handle.close().await;
                return Err(error);
            }
        }
        Ok(Box::new(handle))
    }

    async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        self.ensure_root_encoding().await?;
        if access == SessionAccess::Read {
            if let Some(pending) = self.inner.tracker.pending_of(id) {
                let handle = JsonlSessionHandle::new(
                    self.clone(),
                    id.clone(),
                    pending.header,
                    access,
                    HandleState {
                        cursor: 0,
                        materialized: false,
                        torn_truncate_to: None,
                        recovered_tail: None,
                        inherited_event_count: pending.inherited_event_count,
                        primed: None,
                        lease: None,
                        closed: false,
                        observed_length: 0,
                        buffered: Vec::new(),
                        drain_paused: false,
                    },
                    None,
                );
                self.inner.tracker.adopt(&handle);
                return Ok(Box::new(handle));
            }
            let stored = self.require_stored_log(id).await?;
            let primed = StoredEvents {
                event_state: stored.event_state(),
                events: stored.events().to_vec(),
            };
            let handle = JsonlSessionHandle::new(
                self.clone(),
                id.clone(),
                stored.meta().clone(),
                access,
                HandleState {
                    cursor: 0,
                    materialized: true,
                    torn_truncate_to: None,
                    recovered_tail: None,
                    inherited_event_count: stored.inherited_event_count(),
                    primed: Some(primed),
                    lease: None,
                    closed: false,
                    observed_length: 0,
                    buffered: Vec::new(),
                    drain_paused: false,
                },
                None,
            );
            self.inner.tracker.adopt(&handle);
            return Ok(Box::new(handle));
        }

        self.inner.tracker.claim_write(id)?;
        let mut lease = None;
        let result = async {
            let resolved = self
                .find_log(id)?
                .ok_or_else(|| SessionPersistenceError::NotFound {
                    session_id: id.clone(),
                })?;
            let dir = resolved
                .source_path
                .parent()
                .ok_or_else(|| corruption("session log has no parent directory"))?;
            lease = Some(SessionWriteLease::acquire(dir, id)?);
            let stored = self.require_stored_log(id).await?;
            // Historical migrations are published only now, under write ownership.
            let stored = match stored {
                StoredLog::Current(current) => current,
                StoredLog::Prepared(prepared) => {
                    self.publish_stored_migration(id, &prepared).await?
                }
            };
            let primed = StoredEvents {
                event_state: stored.event_state,
                events: stored.events.clone(),
            };
            let handle = JsonlSessionHandle::new(
                self.clone(),
                id.clone(),
                stored.meta.clone(),
                access,
                HandleState {
                    cursor: stored.events.len() as u64,
                    materialized: true,
                    torn_truncate_to: stored.torn_truncate_to,
                    recovered_tail: Some(stored.recovered_tail.clone()),
                    inherited_event_count: stored.inherited_event_count,
                    primed: Some(primed),
                    lease: None,
                    closed: false,
                    observed_length: stored.events.len(),
                    buffered: Vec::new(),
                    drain_paused: false,
                },
                lease.take(),
            );
            self.inner.tracker.adopt(&handle);
            Ok::<Box<dyn SessionHandle>, SessionPersistenceError>(Box::new(handle))
        }
        .await;
        if result.is_err() {
            drop(lease);
            self.inner.tracker.release_claim(id);
        }
        result
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        // Drain every live writer through the same handle mutation path. This
        // deliberately materializes a writer whose user-visible durability
        // barrier arrives before its first append, matching `handle.flush()`.
        let mut failures = Vec::new();
        for (id, header, state) in self.inner.tracker.writer_states() {
            let inherited_event_count = state.lock().await.inherited_event_count;
            let handle = JsonlSessionHandle {
                service: self.clone(),
                id,
                header,
                access: SessionAccess::Write,
                inherited_event_count,
                state,
            };
            if let Err(error) = handle.drain_live().await {
                failures.push(error.to_string());
                continue;
            }
            if let Err(error) = handle.flush().await {
                failures.push(error.to_string());
            }
        }
        if self.inner.root.exists() {
            sync_dir(&self.inner.root)?;
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FLUSH",
                format!("{NAME} flush failed: {}", failures.join("; ")),
            ))
        }
    }

    async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
        self.ensure_root_encoding().await?;
        if let Some(pending) = self.inner.tracker.pending_of(id) {
            return Ok(Some(SessionPersistenceSnapshot {
                header: pending.header,
                format_status: None,
                revision: pending.revision,
                event_count: None,
                size_bytes: None,
                location: None,
            }));
        }
        let Some(selected) = self.find_log(id)? else {
            return Ok(None);
        };
        let Some(metadata) = self.read_generation_header(&selected, Some(id))? else {
            return Ok(None);
        };
        let identity = match fs::metadata(&selected.source_path) {
            Ok(metadata) => identity_from_metadata(&metadata),
            Err(error) if is_enoent(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let physical_revision = file_revision(&identity);
        let revision = if selected.source_version < u64::from(SESSION_FORMAT_VERSION) {
            SessionPersistenceRevision::from(format!(
                "{}:{}",
                physical_revision.as_str(),
                self.historical_corpus_revision()?
            ))
        } else {
            physical_revision
        };
        Ok(Some(SessionPersistenceSnapshot {
            header: metadata.header,
            format_status: Some(metadata.format_status),
            revision,
            event_count: None,
            size_bytes: Some(identity.size),
            location: Some(SessionLocation {
                kind: "jsonl".into(),
                path: selected.source_path,
            }),
        }))
    }

    async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError> {
        let pending = self.inner.tracker.pending_entries();
        let (artifacts, revisions) = self.list_artifacts()?;
        let corpus_revision = artifacts
            .iter()
            .any(|artifact| artifact.source_version < u64::from(SESSION_FORMAT_VERSION))
            .then(|| corpus_digest(&revisions));
        let mut snapshots = Vec::new();
        let mut listed = HashSet::new();
        for artifact in artifacts {
            listed.insert(artifact.header.id.as_str().to_owned());
            let physical_revision = file_revision(&artifact.identity);
            let revision = if artifact.source_version < u64::from(SESSION_FORMAT_VERSION) {
                SessionPersistenceRevision::from(format!(
                    "{}:{}",
                    physical_revision.as_str(),
                    corpus_revision.clone().unwrap_or_default()
                ))
            } else {
                physical_revision
            };
            snapshots.push(SessionPersistenceSnapshot {
                header: artifact.header,
                format_status: Some(artifact.format_status),
                revision,
                event_count: None,
                size_bytes: Some(artifact.identity.size),
                location: Some(SessionLocation {
                    kind: "jsonl".into(),
                    path: artifact.path,
                }),
            });
        }
        for (id, entry) in pending {
            if !listed.contains(id.as_str()) {
                snapshots.push(SessionPersistenceSnapshot {
                    header: entry.header,
                    format_status: None,
                    revision: entry.revision,
                    event_count: None,
                    size_bytes: None,
                    location: None,
                });
            }
        }
        Ok(snapshots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use serde_json::json;

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-jsonl-u020b-{name}-{}-{}",
            std::process::id(),
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn event(seq: u64) -> EventEnvelope {
        EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 100 + seq as i64,
            data: json!({"turn": seq}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    #[test]
    fn scans_and_roundtrips_concatenated_zstd_frames() {
        let first = compress_zstd_frame(b"{}\n").unwrap();
        let second = compress_zstd_frame(b"{}\n").unwrap();
        let mut joined = first.clone();
        joined.extend_from_slice(&second);
        let scan = scan_zstd_frames(&joined, None).unwrap();
        assert_eq!(scan.frames.len(), 2);
        assert_eq!(scan.torn_start, None);
        assert_eq!(
            decompress_zstd_frame(&joined[scan.frames[0].start..scan.frames[0].end]).unwrap(),
            b"{}\n"
        );
        let torn = &joined[..joined.len() - 2];
        let scan = scan_zstd_frames(torn, None).unwrap();
        assert_eq!(scan.frames.len(), 1);
        assert_eq!(scan.torn_start, Some(first.len()));
    }

    #[test]
    fn sha256_hex_matches_the_reference_digest() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[tokio::test]
    async fn lazy_create_flush_append_read_and_reopen_uncompressed() {
        let root = tempdir("none-roundtrip");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let header = SessionHeader::new(SessionId::from("s1"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        assert!(service.stat(&header.id).await.unwrap().is_some());
        assert!(
            !log_path(&root, None, &header.id, JsonlCompression::None)
                .unwrap()
                .exists()
        );
        handle.flush().await.unwrap();
        assert!(
            log_path(&root, None, &header.id, JsonlCompression::None)
                .unwrap()
                .exists()
        );
        handle.append(&[event(0), event(1)]).await.unwrap();
        assert_eq!(handle.read(1, None).await.unwrap().events.len(), 1);
        handle.close().await.unwrap();

        let reopened = service.open(&header.id, SessionAccess::Read).await.unwrap();
        let read = reopened.read(0, None).await.unwrap();
        assert_eq!(read.events.len(), 2);
        assert_eq!(service.list().await.unwrap().len(), 1);
    }

    /// Build a physical v3 generation through the released V3 encoder.
    fn write_v3_generation(root: &Path, id: &SessionId, compression: JsonlCompression) -> PathBuf {
        write_v3_generation_with_header(root, id, compression, |_| {})
    }

    fn write_v3_generation_with_header(
        root: &Path,
        id: &SessionId,
        compression: JsonlCompression,
        configure: impl FnOnce(&mut serde_json::Map<String, Value>),
    ) -> PathBuf {
        use dsh_session_session_format::units::u034a::SessionFormatCurrentEncoder;
        use dsh_session_session_format_v2_to_v3::units::u027a::catalog::ReleasedV3SessionFormatCodec;
        let dir = session_dir(root, None, id).expect("session dir");
        std::fs::create_dir_all(&dir).expect("create session dir");
        let codec = ReleasedV3SessionFormatCodec;
        let mut header = serde_json::Map::new();
        header.insert("version".into(), json!(3));
        header.insert("id".into(), json!(id.as_str()));
        header.insert("createdAt".into(), json!(100));
        header.insert("isSeeded".into(), json!(false));
        header.insert("delegationDepth".into(), json!(0));
        configure(&mut header);
        let encoded = codec.encode_header(&header, 0).expect("encode v3 header");
        let header_line = format!(
            "{}\n",
            serde_json::to_string(&Value::Object(encoded)).unwrap()
        );
        let path = dir.join(generation_log_filename(3, compression).expect("v3 filename"));
        let bytes = if compression == JsonlCompression::Zstd {
            crate::units::u020c::zstd::compress_zstd_frame_sync(header_line.as_bytes())
                .expect("compress header frame")
        } else {
            header_line.into_bytes()
        };
        std::fs::write(&path, bytes).expect("write v3 generation");
        path
    }

    #[tokio::test]
    async fn historical_v3_generation_migrates_on_read_and_publishes_on_write() {
        for compression in [JsonlCompression::None, JsonlCompression::Zstd] {
            let root = tempdir(if compression == JsonlCompression::Zstd {
                "migrate-v3-zstd"
            } else {
                "migrate-v3-none"
            });
            let service = JsonlSessionPersistence::open_root(&root, compression).unwrap();
            let id = SessionId::from("historical1");
            let v3_path = write_v3_generation(&root, &id, compression);

            // Format classification surfaces migration-required in listings.
            let snapshot = service.stat(&id).await.unwrap().expect("stat");
            assert_eq!(
                snapshot.format_status,
                Some(SessionFormatStatus::MigrationRequired)
            );

            // Read access migrates in memory without publishing a successor.
            let reader = service.open(&id, SessionAccess::Read).await.unwrap();
            let read = reader.read(0, None).await.unwrap();
            assert_eq!(read.events.len(), 0);
            reader.close().await.unwrap();
            assert!(v3_path.exists(), "historical generation is immutable");
            let v4_path = generation_log_path(&root, None, &id, 4, compression).unwrap();
            assert!(
                !v4_path.exists(),
                "read access must not publish the successor"
            );

            // Write access publishes the immutable current successor.
            let writer = service.open(&id, SessionAccess::Write).await.unwrap();
            assert!(v4_path.exists(), "write open publishes the successor");
            assert!(v3_path.exists(), "the historical source is never rewritten");
            writer.close().await.unwrap();

            // The published generation is a complete current artifact.
            let bytes = if compression == JsonlCompression::Zstd {
                let raw = std::fs::read(&v4_path).unwrap();
                crate::units::u020c::zstd::decompress_zstd_frame_sync(&raw)
                    .expect("published v4 frame decodes")
            } else {
                std::fs::read(&v4_path).unwrap()
            };
            let text = String::from_utf8(bytes).unwrap();
            let header_line = text.lines().next().expect("header line");
            let header: Value = serde_json::from_str(header_line).unwrap();
            assert_eq!(header["version"], json!(4));
            assert_eq!(header["id"], json!(id.as_str()));

            // Reopening uses the published current generation.
            let reopened = service.open(&id, SessionAccess::Read).await.unwrap();
            assert_eq!(reopened.read(0, None).await.unwrap().events.len(), 0);
            reopened.close().await.unwrap();
            let snapshot = service.stat(&id).await.unwrap().expect("stat");
            assert_eq!(snapshot.format_status, Some(SessionFormatStatus::Current));
        }
    }

    #[tokio::test]
    async fn historical_v3_events_pass_through_the_migration_chain() {
        use dsh_session_session_format::units::u034a::SessionFormatCurrentEncoder;
        use dsh_session_session_format_v2_to_v3::units::u027a::catalog::ReleasedV3SessionFormatCodec;
        let compression = JsonlCompression::None;
        let root = tempdir("migrate-v3-events");
        let service = JsonlSessionPersistence::open_root(&root, compression).unwrap();
        let id = SessionId::from("historical-events");
        let dir = session_dir(&root, None, &id).expect("session dir");
        std::fs::create_dir_all(&dir).expect("create session dir");
        let codec = ReleasedV3SessionFormatCodec;
        let mut header = serde_json::Map::new();
        header.insert("version".into(), json!(3));
        header.insert("id".into(), json!(id.as_str()));
        header.insert("createdAt".into(), json!(100));
        header.insert("isSeeded".into(), json!(false));
        header.insert("delegationDepth".into(), json!(0));
        let encoded_header = codec.encode_header(&header, 0).expect("encode v3 header");
        let mut bytes = format!(
            "{}\n",
            serde_json::to_string(&Value::Object(encoded_header)).unwrap()
        );
        let events = [
            json!({"type":"turn/start","seq":0,"time":100,"data":{"turn":1}}),
            json!({"type":"step/start","seq":1,"time":101,"data":{"turn":1,"step":1}}),
            json!({"type":"step/end","seq":2,"time":102,"data":{"turn":1,"step":1}}),
            json!({"type":"turn/end","seq":3,"time":103,"data":{"turn":1}}),
        ];
        for event in events {
            let encoded = codec
                .encode_event(event.as_object().expect("object event"))
                .expect("encode v3 event");
            bytes.push_str(&format!(
                "{}\n",
                serde_json::to_string(&Value::Object(encoded)).unwrap()
            ));
        }
        let path = dir.join(generation_log_filename(3, compression).expect("v3 filename"));
        std::fs::write(&path, bytes).expect("write v3 generation");

        let writer = service.open(&id, SessionAccess::Write).await.unwrap();
        let read = writer.read(0, None).await.unwrap();
        assert_eq!(read.events.len(), 4, "all source events survive migration");
        assert_eq!(read.events[0].kind, "turn/start");
        assert_eq!(read.events[3].kind, "turn/end");
        writer.close().await.unwrap();
    }

    #[tokio::test]
    async fn prepared_legacy_commit_revalidates_related_child_sources() {
        let compression = JsonlCompression::None;
        let root = tempdir("prepare-revalidates-children");
        let service = JsonlSessionPersistence::open_root(&root, compression).unwrap();
        let parent = SessionId::from("historical-parent");
        let child = SessionId::from("historical-child");
        write_v3_generation(&root, &parent, compression);
        let child_path = write_v3_generation_with_header(&root, &child, compression, |header| {
            header.insert("parentSession".into(), json!(parent.as_str()));
            header.insert("origin".into(), json!("subagent"));
        });

        let prepared = service.prepare(&parent).await.unwrap();
        OpenOptions::new()
            .append(true)
            .open(&child_path)
            .unwrap()
            .write_all(b"{}\n")
            .unwrap();
        let result = prepared
            .commit(|_snapshot| async { Ok::<(), SessionPersistenceError>(()) })
            .await;
        let error = result.expect_err("child source replacement must refuse commit");
        assert!(
            error
                .to_string()
                .contains("historical session generation changed"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn future_generation_still_refuses_fail_closed() {
        let root = tempdir("future-refusal");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let id = SessionId::from("future1");
        let dir = session_dir(&root, None, &id).expect("session dir");
        std::fs::create_dir_all(&dir).expect("create session dir");
        let path = dir.join("session.v5.jsonl");
        std::fs::write(
            &path,
            "{\"version\":5,\"id\":\"future1\",\"createdAt\":1,\"isSeeded\":false,\"delegationDepth\":0}\n",
        )
        .unwrap();
        let error = match service.open(&id, SessionAccess::Read).await {
            Ok(_) => panic!("future generation must refuse"),
            Err(error) => error,
        };
        assert!(
            matches!(error, SessionPersistenceError::FormatUnsupported { .. }),
            "future versions refuse unsupported, got {error}"
        );
    }

    #[tokio::test]
    async fn zstd_append_uses_independent_frames_and_decodes_events() {
        let root = tempdir("zstd-roundtrip");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::Zstd).unwrap();
        let header = SessionHeader::new(SessionId::from("sz"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        handle.append(&[event(0)]).await.unwrap();
        handle.append(&[event(1)]).await.unwrap();
        handle.close().await.unwrap();
        let path = log_path(&root, None, &header.id, JsonlCompression::Zstd).unwrap();
        let bytes = fs::read(&path).unwrap();
        let scan = scan_zstd_frames(&bytes, None).unwrap();
        assert_eq!(scan.frames.len(), 3); // header + two independently appended batches
        let reopened = service.open(&header.id, SessionAccess::Read).await.unwrap();
        assert_eq!(reopened.read(0, None).await.unwrap().events.len(), 2);
    }

    #[tokio::test]
    async fn service_flush_materializes_a_lazy_empty_session() {
        let root = tempdir("service-flush");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let header = SessionHeader::new(SessionId::from("flush-me"), 100);
        let _handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        let path = log_path(&root, None, &header.id, JsonlCompression::None).unwrap();
        assert!(!path.exists());
        service.flush().await.unwrap();
        assert!(path.exists());
    }

    #[tokio::test]
    async fn write_open_repairs_an_uncompressed_torn_tail_before_appending() {
        let root = tempdir("torn-tail");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let header = SessionHeader::new(SessionId::from("torn"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        handle.append(&[event(0)]).await.unwrap();
        handle.close().await.unwrap();
        let path = log_path(&root, None, &header.id, JsonlCompression::None).unwrap();
        let committed_len = fs::metadata(&path).unwrap().len();
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"type\":\"turn/end\",\"seq\":1")
            .unwrap();

        let writer = service
            .open(&header.id, SessionAccess::Write)
            .await
            .unwrap();
        assert_eq!(writer.read(0, None).await.unwrap().events.len(), 1);
        writer.append(&[event(1)]).await.unwrap();
        writer.close().await.unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len() as u64 > committed_len, true);
        assert!(!bytes.windows(2).any(|window| window == b",1"));
        let scan = scan_log(&bytes).unwrap();
        assert_eq!(scan.events.len(), 2);
        assert_eq!(scan.committed_bytes, bytes.len());
    }

    #[tokio::test]
    async fn zstd_write_open_rewrites_recovered_tail_events() {
        let root = tempdir("zstd-torn-tail");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::Zstd).unwrap();
        let header = SessionHeader::new(SessionId::from("zt"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        handle.append(&[event(0)]).await.unwrap();
        handle.append(&[event(1)]).await.unwrap();
        handle.close().await.unwrap();
        let path = log_path(&root, None, &header.id, JsonlCompression::Zstd).unwrap();
        let bytes = fs::read(&path).unwrap();
        let scan = scan_zstd_frames(&bytes, None).unwrap();
        assert_eq!(scan.frames.len(), 3);
        let torn_len = scan.frames[2].end - 2;
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(torn_len as u64)
            .unwrap();

        let writer = service
            .open(&header.id, SessionAccess::Write)
            .await
            .unwrap();
        let observed = writer.read(0, None).await.unwrap().events.len();
        assert!(observed >= 1);
        let next = event(observed as u64);
        writer.append(&[next]).await.unwrap();
        writer.close().await.unwrap();
        let repaired = fs::read(&path).unwrap();
        let scan = scan_zstd_frames(&repaired, None).unwrap();
        assert_eq!(scan.torn_start, None);
        let stored = service.read_stored_log(&path, &header.id).await.unwrap();
        assert_eq!(stored.events.len(), observed + 1);
    }

    #[tokio::test]
    async fn write_ownership_excludes_a_second_writer_until_close() {
        let root = tempdir("ownership");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let header = SessionHeader::new(SessionId::from("owned"), 100);
        let writer = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        writer.flush().await.unwrap();
        assert!(matches!(
            service.open(&header.id, SessionAccess::Write).await,
            Err(SessionPersistenceError::AlreadyOwned { .. })
        ));
        writer.close().await.unwrap();
        let writer2 = service
            .open(&header.id, SessionAccess::Write)
            .await
            .unwrap();
        writer2.close().await.unwrap();
    }
}

/// Cordis provider for the JSONL backend. Construction resolves the durable
/// root eagerly; activation publishes `sessionPersistence` plus the native
/// lifecycle owner and closes all open writers during teardown.
pub struct JsonlSessionPersistencePlugin {
    config: Config,
}

impl JsonlSessionPersistencePlugin {
    pub const PACKAGE_NAME: &'static str = "@deepseek-ai/dsh-session-persistence-jsonl";

    pub fn new(config: Config) -> Self {
        Self { config }
    }

    pub fn from_value(config: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(config).map(Self::new)
    }
}

#[async_trait]
impl dsh_cordis::Plugin for JsonlSessionPersistencePlugin {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
        let backend = JsonlSessionPersistence::new(self.config.clone())?;
        dsh_session_session_persistence::runtime::install_in_context(ctx, Arc::new(backend))?;
        Ok(())
    }
}
