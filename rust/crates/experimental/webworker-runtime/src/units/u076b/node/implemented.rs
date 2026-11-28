//! Implemented Node builtin faces owned by this migration unit.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_prelude::tokio;
use serde_json::Value;
use tokio::sync::watch;

use crate::units::u052a::posix_path;
use crate::units::u052b::memory_vfs::{MemoryVfs, VfsDirent, VfsStats};

use super::super::error::{NodeError, not_available_error, unavailable};
use super::super::storage::require_active_vfs;

// ---------------------------------------------------------------------------
// node:buffer

pub const BUFFER_MAX_LENGTH: u64 = 4_294_967_296;
pub const BUFFER_MAX_STRING_LENGTH: u64 = 536_870_888;

/// Whether an omitted or string encoding argument names UTF-8.
pub fn is_utf8(encoding: Option<&str>) -> bool {
    encoding.is_none_or(|encoding| {
        encoding.to_ascii_lowercase().replace('_', "-").eq("utf-8")
            || encoding.eq_ignore_ascii_case("utf8")
    })
}

/// Byte buffer with the conversion behavior the worker patches into the npm
/// Buffer implementation: whole-buffer UTF-8 conversion uses replacement with
/// the byte-order mark retained.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Buffer {
    bytes: Vec<u8>,
}

impl Buffer {
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
        }
    }

    pub fn from_string(text: &str, encoding: Option<&str>) -> Result<Self, NodeError> {
        if is_utf8(encoding) {
            return Ok(Self::from_bytes(text.as_bytes().to_vec()));
        }
        let encoding = encoding.unwrap_or("utf8").to_ascii_lowercase();
        match encoding.as_str() {
            "latin1" | "binary" => Ok(Self::from_bytes(
                text.chars().map(|c| c as u32 as u8).collect::<Vec<_>>(),
            )),
            "utf16le" | "ucs2" | "ucs-2" => Ok(Self::from_bytes(
                text.encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            )),
            "hex" => parse_hex(text)
                .map(Self::from_bytes)
                .ok_or_else(|| NodeError::new("Invalid hex string")),
            "base64" | "base64url" => parse_base64(text)
                .map(Self::from_bytes)
                .ok_or_else(|| NodeError::new("Invalid base64 string")),
            _ => Err(NodeError::new(format!("Unknown encoding: {encoding}"))),
        }
    }

    /// `Buffer.from(arrayBuffer, byteOffset, length)` for bytes already present
    /// in native memory.
    pub fn from_bytes_range(bytes: &[u8], byte_offset: usize, length: Option<usize>) -> Self {
        let start = byte_offset.min(bytes.len());
        let end = length
            .map(|length| start.saturating_add(length).min(bytes.len()))
            .unwrap_or(bytes.len());
        Self::from_bytes(bytes[start..end].to_vec())
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.bytes
    }

    /// Node/browser `TextDecoder('utf-8', { ignoreBOM: true })` behavior for a
    /// whole buffer: malformed input becomes U+FFFD and a leading BOM remains text.
    pub fn to_string_utf8(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    pub fn to_string_range(
        &self,
        encoding: Option<&str>,
        start: Option<usize>,
        end: Option<usize>,
    ) -> Result<String, NodeError> {
        let start = start.unwrap_or(0).min(self.bytes.len());
        let end = end
            .unwrap_or(self.bytes.len())
            .min(self.bytes.len())
            .max(start);
        let slice = &self.bytes[start..end];
        if is_utf8(encoding) {
            return Ok(String::from_utf8_lossy(slice).into_owned());
        }
        match encoding.unwrap_or("utf8").to_ascii_lowercase().as_str() {
            "latin1" | "binary" => Ok(slice.iter().map(|byte| char::from(*byte)).collect()),
            "utf16le" | "ucs2" | "ucs-2" => {
                let units = slice
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>();
                let mut text = String::from_utf16_lossy(&units);
                if slice.len() % 2 != 0 {
                    text.push('\u{fffd}');
                }
                Ok(text)
            }
            "hex" => Ok(slice.iter().map(|byte| format!("{byte:02x}")).collect()),
            "base64" => Ok(encode_base64(slice, false)),
            "base64url" => Ok(encode_base64(slice, true)),
            other => Err(NodeError::new(format!("Unknown encoding: {other}"))),
        }
    }
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok())
        .collect()
}

fn encode_base64(bytes: &[u8], url: bool) -> String {
    const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alphabet = if url { URL } else { STANDARD };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (a << 16) | (b << 8) | c;
        out.push(alphabet[((n >> 18) & 63) as usize] as char);
        out.push(alphabet[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            alphabet[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            alphabet[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    if url {
        out.trim_end_matches('=').to_owned()
    } else {
        out
    }
}

fn parse_base64(text: &str) -> Option<Vec<u8>> {
    let mut values = Vec::new();
    for byte in text.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        values.push(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => 64,
            _ => return None,
        });
    }
    let mut out = Vec::new();
    for chunk in values.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let a = chunk[0] as u32;
        let b = chunk[1] as u32;
        let c = chunk.get(2).copied().unwrap_or(64) as u32;
        let d = chunk.get(3).copied().unwrap_or(64) as u32;
        if a == 64 || b == 64 {
            return None;
        }
        let n = (a << 18) | (b << 12) | ((c.min(63)) << 6) | d.min(63);
        out.push((n >> 16) as u8);
        if c != 64 {
            out.push((n >> 8) as u8);
        }
        if d != 64 {
            out.push(n as u8);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// node:string_decoder

/// Decoder encoding supported by the npm `string_decoder` surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringDecoderEncoding {
    Utf8,
    Utf16Le,
}

impl Default for StringDecoderEncoding {
    fn default() -> Self {
        Self::Utf8
    }
}

/// Incremental string decoder with Node's U+FFFD malformed-input behavior.
/// UTF-8 holds incomplete byte sequences; UTF-16LE additionally holds an
/// unpaired high surrogate across chunk boundaries.
#[derive(Debug, Default)]
pub struct StringDecoder {
    encoding: StringDecoderEncoding,
    pending: Vec<u8>,
}

impl StringDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_encoding(encoding: &str) -> Self {
        let normalized = encoding.to_ascii_lowercase().replace('_', "-");
        Self {
            encoding: match normalized.as_str() {
                "utf16le" | "utf-16le" | "ucs2" | "ucs-2" => StringDecoderEncoding::Utf16Le,
                _ => StringDecoderEncoding::Utf8,
            },
            pending: Vec::new(),
        }
    }

    fn write_utf8(&mut self) -> String {
        let mut output = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(text) => {
                    output.push_str(text);
                    self.pending.clear();
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    output.push_str(std::str::from_utf8(&self.pending[..valid]).unwrap_or(""));
                    match error.error_len() {
                        Some(invalid_len) => {
                            output.push('\u{fffd}');
                            self.pending.drain(..valid + invalid_len);
                        }
                        None => {
                            self.pending.drain(..valid);
                            break;
                        }
                    }
                }
            }
        }
        output
    }

    fn write_utf16le(&mut self) -> String {
        let complete_len = self.pending.len() - self.pending.len() % 2;
        let units = self.pending[..complete_len]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        let mut output = String::new();
        let mut index = 0;
        let mut consumed_units = 0;
        while index < units.len() {
            let unit = units[index];
            if (0xd800..=0xdbff).contains(&unit) {
                if index + 1 == units.len() {
                    // Keep the high surrogate and every still-incomplete byte for
                    // the next write; it may become half of a surrogate pair.
                    consumed_units = index;
                    break;
                }
                let next = units[index + 1];
                if (0xdc00..=0xdfff).contains(&next) {
                    output.push_str(&String::from_utf16_lossy(&[unit, next]));
                    index += 2;
                    consumed_units = index;
                    continue;
                }
                output.push('\u{fffd}');
                index += 1;
                consumed_units = index;
                continue;
            }
            if (0xdc00..=0xdfff).contains(&unit) {
                output.push('\u{fffd}');
            } else {
                output.push_str(&String::from_utf16_lossy(&[unit]));
            }
            index += 1;
            consumed_units = index;
        }
        if consumed_units == units.len() {
            self.pending.drain(..complete_len);
        } else {
            self.pending.drain(..consumed_units * 2);
        }
        output
    }

    pub fn write(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        match self.encoding {
            StringDecoderEncoding::Utf8 => self.write_utf8(),
            StringDecoderEncoding::Utf16Le => self.write_utf16le(),
        }
    }

    pub fn end(&mut self, bytes: Option<&[u8]>) -> String {
        let mut output = bytes.map(|bytes| self.write(bytes)).unwrap_or_default();
        if !self.pending.is_empty() {
            match self.encoding {
                StringDecoderEncoding::Utf8 => {
                    output.push_str(&String::from_utf8_lossy(&self.pending));
                }
                StringDecoderEncoding::Utf16Le => {
                    let complete_len = self.pending.len() - self.pending.len() % 2;
                    let units = self.pending[..complete_len]
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect::<Vec<_>>();
                    output.push_str(&String::from_utf16_lossy(&units));
                    if self.pending.len() % 2 != 0 {
                        output.push('\u{fffd}');
                    }
                }
            }
            self.pending.clear();
        }
        output
    }
}

// ---------------------------------------------------------------------------
// node:assert/strict

pub use crate::units::u076b::error::assert_ok as ok;

// ---------------------------------------------------------------------------
// node:tty

pub fn isatty(_fd: u32) -> bool {
    false
}

// ---------------------------------------------------------------------------
// node:url

fn percent_decode(text: &str) -> Result<String, NodeError> {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(NodeError::new("URI malformed"));
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .map_err(|_| NodeError::new("URI malformed"))?;
            let value = u8::from_str_radix(hex, 16).map_err(|_| NodeError::new("URI malformed"))?;
            output.push(value);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| NodeError::new("URI malformed"))
}

fn percent_encode_url_path(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b'/'
            | b'@'
            | b':' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Filesystem path of a `file:` URL.
pub fn file_url_to_path(url: &str) -> Result<String, NodeError> {
    let scheme = url.split(':').next().unwrap_or("");
    if scheme != "file" {
        return Err(NodeError::type_error(format!(
            "The URL must be of scheme file (received {scheme}:)"
        )));
    }
    let rest = url.strip_prefix("file://").unwrap_or("");
    let without_suffix = rest.split(['?', '#']).next().unwrap_or("");
    // WHATWG file URLs carry an authority before the path. The empty authority
    // is the normal `file:///path` form; a nonempty host is still not part of
    // `URL.pathname`, which is what the oracle decodes.
    let path = if without_suffix.starts_with('/') {
        without_suffix
    } else {
        match without_suffix.find('/') {
            Some(index) => &without_suffix[index..],
            None => "",
        }
    };
    percent_decode(path)
}

/// `file:` URL of a filesystem path.
pub fn path_to_file_url(path: &str) -> String {
    let with_leading = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    format!("file://{}", percent_encode_url_path(&with_leading))
}

fn split_base(base: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = base.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

/// Absolute URL from a specifier and its base. This preserves URL-path dot
/// resolution and the exact string result for the hierarchical URLs the worker uses.
pub fn resolve_url(specifier: &str, base: &str) -> Result<String, NodeError> {
    if specifier.contains("://") || specifier.starts_with("file:") {
        return Ok(specifier.to_owned());
    }
    let Some((scheme, authority, base_rest)) = split_base(base) else {
        return Err(NodeError::type_error("Invalid URL"));
    };
    if specifier.starts_with("//") {
        return Ok(format!("{scheme}:{specifier}"));
    }
    if specifier.starts_with('/') {
        return Ok(format!(
            "{scheme}://{authority}{}",
            posix_path::normalize(specifier)
        ));
    }
    let base_path = base_rest.split(['?', '#']).next().unwrap_or("");
    let suffix_index = specifier.find(['?', '#']);
    let (specifier_path, specifier_suffix) = match suffix_index {
        Some(index) => (&specifier[..index], &specifier[index..]),
        None => (specifier, ""),
    };
    if specifier_path.is_empty() {
        let base_query = if specifier_suffix.starts_with('#') {
            base_rest
                .split_once('#')
                .map(|(before_fragment, _)| before_fragment)
                .unwrap_or(base_rest)
                .strip_prefix(base_path)
                .unwrap_or("")
        } else {
            ""
        };
        return Ok(format!(
            "{scheme}://{authority}{base_path}{base_query}{specifier_suffix}"
        ));
    }
    let directory = if base_path.is_empty() {
        "/".to_owned()
    } else if base_path.ends_with('/') {
        base_path.to_owned()
    } else {
        format!("{}/", posix_path::dirname(base_path))
    };
    let joined = posix_path::normalize(&format!("{directory}{specifier_path}"));
    Ok(format!("{scheme}://{authority}{joined}{specifier_suffix}"))
}

// ---------------------------------------------------------------------------
// node:module

/// Callable require face produced by the worker module loader.
pub trait WorkerRequire: Send + Sync {
    fn require(&self, specifier: &str) -> Result<Value, NodeError>;
    /// Resolve to a VFS path. Worker-provided static modules fail because they
    /// have no VFS path, exactly as the loader oracle specifies.
    fn resolve(&self, specifier: &str) -> Result<String, NodeError>;
    /// Module lookup paths; static and `node:` specifiers answer `None`.
    fn resolve_paths(&self, specifier: &str) -> Result<Option<Vec<String>>, NodeError>;
}

/// Narrow boundary `node:module.createRequire` needs from the separately owned
/// worker module loader.
pub trait WorkerModuleLoaderRequireFactory: Send + Sync {
    fn create_require(&self, base: &str) -> Arc<dyn WorkerRequire>;
}

static ACTIVE_MODULE_LOADER: std::sync::OnceLock<
    std::sync::RwLock<Option<Arc<dyn WorkerModuleLoaderRequireFactory>>>,
> = std::sync::OnceLock::new();

fn active_module_loader_slot()
-> &'static std::sync::RwLock<Option<Arc<dyn WorkerModuleLoaderRequireFactory>>> {
    ACTIVE_MODULE_LOADER.get_or_init(|| std::sync::RwLock::new(None))
}

/// Integration hook used by the worker entry's module-loader unit.
pub fn set_active_module_loader(loader: Arc<dyn WorkerModuleLoaderRequireFactory>) {
    *active_module_loader_slot()
        .write()
        .expect("active module loader slot poisoned") = Some(loader);
}

/// Read the mounted loader with the oracle's exact failure message.
pub fn require_active_module_loader() -> Result<Arc<dyn WorkerModuleLoaderRequireFactory>, NodeError>
{
    active_module_loader_slot()
        .read()
        .expect("active module loader slot poisoned")
        .clone()
        .ok_or_else(|| {
            NodeError::new(
                "webworker modules: no loader is mounted; the worker entry must call setActiveModuleLoader before any createRequire use",
            )
        })
}

/// Build a `require` bound to a base path or file URL through the mounted worker loader.
pub fn create_require(base: &str) -> Result<Arc<dyn WorkerRequire>, NodeError> {
    Ok(require_active_module_loader()?.create_require(base))
}

pub const BUILTIN_MODULES: [&str; 19] = [
    "assert",
    "assert/strict",
    "async_hooks",
    "buffer",
    "child_process",
    "crypto",
    "events",
    "fs",
    "http",
    "module",
    "net",
    "os",
    "path",
    "process",
    "stream",
    "tty",
    "url",
    "util",
    "worker_threads",
];

pub fn is_builtin(specifier: &str) -> bool {
    BUILTIN_MODULES.contains(&specifier.strip_prefix("node:").unwrap_or(specifier))
}

pub fn strip_type_script_types() -> NodeError {
    NodeError::new(
        "web-preview: node:module.stripTypeScriptTypes is not available in the worker host",
    )
}

pub fn register() -> NodeError {
    NodeError::new("web-preview: node:module.register is not available in the worker host")
}

pub fn register_loader_hooks() -> NodeError {
    register()
}

/// ESM/CJS export syncing is a no-op: every builtin is a plain module object.
pub fn sync_builtin_esm_exports() {}

// ---------------------------------------------------------------------------
// node:perf_hooks

fn performance_clock_start() -> &'static (std::time::Instant, SystemTime) {
    static START: std::sync::OnceLock<(std::time::Instant, SystemTime)> =
        std::sync::OnceLock::new();
    START.get_or_init(|| (std::time::Instant::now(), SystemTime::now()))
}

/// Milliseconds on the process clock, matching `performance.now()` numerically.
pub fn performance_now() -> f64 {
    performance_clock_start().0.elapsed().as_secs_f64() * 1000.0
}

/// Unix time in milliseconds (`performance.timeOrigin` analogue), fixed at clock creation.
pub fn performance_time_origin() -> f64 {
    performance_clock_start()
        .1
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn performance_observer_error() -> NodeError {
    not_available_error("node:perf_hooks", "PerformanceObserver")
}

// ---------------------------------------------------------------------------
// node:timers/promises and Node-shaped globals

/// Cooperative abort signal used by the promise timers.
#[derive(Debug, Clone)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
    sender: Arc<watch::Sender<bool>>,
    receiver: watch::Receiver<bool>,
}

impl Default for AbortSignal {
    fn default() -> Self {
        let (sender, receiver) = watch::channel(false);
        Self {
            aborted: Arc::new(AtomicBool::new(false)),
            sender: Arc::new(sender),
            receiver,
        }
    }
}

impl AbortSignal {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        let _ = self.sender.send(true);
    }
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

fn timer_abort_error() -> NodeError {
    let mut error = NodeError::new("The operation was aborted.");
    error.name = "AbortError".into();
    error
}

/// Resolve after a delay, or reject when the signal aborts. An already-aborted
/// signal rejects before the timer is armed, as Node does.
pub async fn timer_set_timeout<T: Send>(
    delay_ms: u64,
    value: T,
    signal: Option<AbortSignal>,
) -> Result<T, NodeError> {
    if signal.as_ref().is_some_and(AbortSignal::aborted) {
        return Err(timer_abort_error());
    }
    if let Some(signal) = signal {
        let mut receiver = signal.receiver.clone();
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(delay_ms)) => Ok(value),
            changed = receiver.changed() => {
                if changed.is_ok() && *receiver.borrow() { Err(timer_abort_error()) } else { Err(timer_abort_error()) }
            }
        }
    } else {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        Ok(value)
    }
}

pub async fn timer_set_immediate<T: Send>(value: T) -> Result<T, NodeError> {
    timer_set_timeout(0, value, None).await
}

pub async fn scheduler_wait(delay_ms: u64, signal: Option<AbortSignal>) -> Result<(), NodeError> {
    timer_set_timeout(delay_ms, (), signal).await
}

pub async fn scheduler_yield() {
    let _ = timer_set_timeout(0, (), None).await;
}

/// Node `Timeout`/`Immediate` face: numeric id plus ref/unref/hasRef behavior.
#[derive(Debug, Clone)]
pub struct TimerHandle {
    id: u64,
}

impl TimerHandle {
    pub fn new(id: u64) -> Self {
        Self { id }
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn reference(&self) -> Self {
        self.clone()
    }
    pub fn unref(&self) -> Self {
        // Browser timers cannot be unreferenced; the oracle method is a chainable
        // compatibility no-op and `hasRef` consequently remains true.
        self.clone()
    }
    pub fn has_ref(&self) -> bool {
        true
    }
}

static NEXT_TIMER_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_timer_id() -> TimerHandle {
    TimerHandle::new(NEXT_TIMER_ID.fetch_add(1, Ordering::SeqCst))
}

/// Installation is inherently a browser-global mutation in the oracle. In the
/// native runtime the typed timer constructors are already Node-shaped, so the
/// function intentionally has no global side effect.
pub fn install_timer_globals() {}

// ---------------------------------------------------------------------------
// node:zlib

pub const ZSTD_C_COMPRESSION_LEVEL: i32 = 100;
pub const ZSTD_C_CHECKSUM_FLAG: i32 = 201;
pub const ZSTD_E_CONTINUE: i32 = 0;
pub const ZSTD_E_FLUSH: i32 = 1;
pub const ZSTD_E_END: i32 = 2;
pub const ZSTD_CLEVEL_DEFAULT: i32 = 3;
pub const Z_NO_FLUSH: i32 = 0;
pub const Z_SYNC_FLUSH: i32 = 2;
pub const Z_FINISH: i32 = 4;

pub fn zlib_constants() -> BTreeMap<&'static str, i32> {
    BTreeMap::from([
        ("ZSTD_c_compressionLevel", ZSTD_C_COMPRESSION_LEVEL),
        ("ZSTD_c_checksumFlag", ZSTD_C_CHECKSUM_FLAG),
        ("ZSTD_e_continue", ZSTD_E_CONTINUE),
        ("ZSTD_e_flush", ZSTD_E_FLUSH),
        ("ZSTD_e_end", ZSTD_E_END),
        ("ZSTD_CLEVEL_DEFAULT", ZSTD_CLEVEL_DEFAULT),
        ("Z_NO_FLUSH", Z_NO_FLUSH),
        ("Z_SYNC_FLUSH", Z_SYNC_FLUSH),
        ("Z_FINISH", Z_FINISH),
    ])
}

pub fn zstd_compress_sync() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "zstdCompressSync")
}
pub fn zstd_decompress_sync() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "zstdDecompressSync")
}
pub fn zstd_compress() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "zstdCompress")
}
pub fn zstd_decompress() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "zstdDecompress")
}
pub fn create_zstd_compress() -> Result<(), NodeError> {
    unavailable("node:zlib", "createZstdCompress")
}
pub fn gzip() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "gzip")
}
pub fn gzip_sync() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "gzipSync")
}
pub fn gunzip() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "gunzip")
}
pub fn gunzip_sync() -> Result<Vec<u8>, NodeError> {
    unavailable("node:zlib", "gunzipSync")
}

/// Handle-less streaming decoder placeholder. The JSONL backend's private-shape
/// probe must decline this object and use its public one-shot path.
pub fn create_zstd_decompress() -> BTreeMap<&'static str, Value> {
    BTreeMap::from([("close", Value::Null)])
}

// ---------------------------------------------------------------------------
// node:stream compatibility state

static BYTE_HIGH_WATER_MARK: AtomicUsize = AtomicUsize::new(64 * 1024);
static OBJECT_HIGH_WATER_MARK: AtomicUsize = AtomicUsize::new(16);

pub fn get_default_high_water_mark(object_mode: bool) -> usize {
    if object_mode {
        OBJECT_HIGH_WATER_MARK.load(Ordering::SeqCst)
    } else {
        BYTE_HIGH_WATER_MARK.load(Ordering::SeqCst)
    }
}

pub fn set_default_high_water_mark(object_mode: bool, value: usize) {
    if object_mode {
        OBJECT_HIGH_WATER_MARK.store(value, Ordering::SeqCst)
    } else {
        BYTE_HIGH_WATER_MARK.store(value, Ordering::SeqCst)
    }
}

pub fn is_array_buffer_view(value: &Value) -> bool {
    // JSON cannot represent a typed array. Binary migration payloads use arrays
    // of byte numbers, which are array-buffer-view-shaped at this boundary.
    value.as_array().is_some_and(|items| {
        items
            .iter()
            .all(|item| item.as_u64().is_some_and(|n| n <= 255))
    })
}

/// In-memory byte stream used by native adapters while the generic Node stream
/// state machine is integrated by its owning surface.
#[derive(Debug, Default)]
pub struct MemoryStream {
    buffer: Vec<u8>,
    destroyed: bool,
    errored: Option<String>,
    writable: bool,
}

impl MemoryStream {
    pub fn new() -> Self {
        Self {
            writable: true,
            ..Self::default()
        }
    }
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), NodeError> {
        if self.destroyed || !self.writable {
            return Err(NodeError::new("write after destroy").with_code("ERR_STREAM_DESTROYED"));
        }
        self.buffer.extend_from_slice(bytes);
        Ok(())
    }
    pub fn end(&mut self) {
        self.writable = false;
    }
    pub fn destroy(&mut self, error: Option<NodeError>) {
        self.destroyed = true;
        self.writable = false;
        self.errored = error.map(|error| error.message);
    }
    pub fn bytes(&self) -> &[u8] {
        &self.buffer
    }
    pub fn is_destroyed(&self) -> bool {
        self.destroyed
    }
    pub fn is_writable(&self) -> bool {
        self.writable && !self.destroyed
    }
    pub fn is_errored(&self) -> bool {
        self.errored.is_some()
    }
    pub fn is_readable(&self) -> bool {
        !self.destroyed
    }
}

// ---------------------------------------------------------------------------
// node:fs/promises face over the mounted memory VFS

fn vfs_error(error: crate::units::u052b::memory_vfs::VfsError) -> NodeError {
    NodeError::new(error.message).with_code(error.code)
}

fn vfs_read<T>(
    operation: impl FnOnce(&MemoryVfs) -> crate::units::u052b::memory_vfs::VfsResult<T>,
) -> Result<T, NodeError> {
    let active = require_active_vfs()?;
    let vfs = active.read().expect("active vfs poisoned");
    operation(&vfs).map_err(vfs_error)
}

fn vfs_write<T>(
    operation: impl FnOnce(&mut MemoryVfs) -> crate::units::u052b::memory_vfs::VfsResult<T>,
) -> Result<T, NodeError> {
    let active = require_active_vfs()?;
    let mut vfs = active.write().expect("active vfs poisoned");
    operation(&mut vfs).map_err(vfs_error)
}

pub async fn fs_read_file(path: &str) -> Result<Vec<u8>, NodeError> {
    vfs_read(|vfs| vfs.read_file(path))
}
pub async fn fs_read_file_text(path: &str) -> Result<String, NodeError> {
    vfs_read(|vfs| vfs.read_to_string(path))
}
pub async fn fs_write_file(path: &str, bytes: &[u8]) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.write_file(path, bytes.to_vec()))
}

/// `writeFile` flag behavior: `x` refuses an existing path and `a` delegates to append.
pub async fn fs_write_file_with_flag(
    path: &str,
    bytes: &[u8],
    flag: Option<&str>,
    mode: Option<u32>,
) -> Result<(), NodeError> {
    if flag.is_some_and(|flag| flag.contains('x')) && vfs_read(|vfs| Ok(vfs.exists(path)))? {
        return Err(
            NodeError::new(format!("EEXIST: file already exists, open '{path}'"))
                .with_code("EEXIST"),
        );
    }
    if flag.is_some_and(|flag| flag.starts_with('a')) {
        return fs_append_file(path, bytes).await;
    }
    // MemoryVfs records modes only at creation. Its write path does not expose a
    // mode option; chmod a newly created file immediately after writing.
    let existed = vfs_read(|vfs| Ok(vfs.exists(path)))?;
    fs_write_file(path, bytes).await?;
    if !existed {
        if let Some(mode) = mode {
            fs_chmod(path, mode).await?;
        }
    }
    Ok(())
}

pub async fn fs_write_text(path: &str, text: &str) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.write_text(path, text))
}
pub async fn fs_append_file(path: &str, bytes: &[u8]) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.append_file(path, bytes))
}

/// Create a directory. Recursive creation returns the first path created, as
/// Node does; an existing recursive target and nonrecursive creation return `None`.
pub async fn fs_mkdir(path: &str, recursive: bool) -> Result<Option<String>, NodeError> {
    if !recursive {
        vfs_write(|vfs| vfs.mkdir(path, false, None))?;
        return Ok(None);
    }
    let normalized = posix_path::resolve(&[path]);
    if vfs_read(|vfs| Ok(vfs.exists(&normalized)))? {
        vfs_write(|vfs| vfs.mkdir(&normalized, true, None))?;
        return Ok(None);
    }
    let mut missing = Vec::new();
    let mut cursor = normalized.clone();
    while cursor != "/" && !vfs_read(|vfs| Ok(vfs.exists(&cursor)))? {
        missing.push(cursor.clone());
        let parent = posix_path::dirname(&cursor);
        if parent == cursor {
            break;
        }
        cursor = parent;
    }
    vfs_write(|vfs| vfs.mkdir(&normalized, true, None))?;
    Ok(missing.last().cloned().or(Some(normalized)))
}
pub async fn fs_mkdtemp(prefix: &str) -> Result<String, NodeError> {
    vfs_write(|vfs| vfs.mkdtemp(prefix))
}
pub async fn fs_readdir(path: &str) -> Result<Vec<String>, NodeError> {
    vfs_read(|vfs| vfs.readdir(path))
}
pub async fn fs_readdir_dirents(path: &str) -> Result<Vec<VfsDirent>, NodeError> {
    vfs_read(|vfs| vfs.readdir_dirents(path))
}
pub async fn fs_stat(path: &str) -> Result<VfsStats, NodeError> {
    vfs_read(|vfs| vfs.stat(path))
}
pub async fn fs_lstat(path: &str) -> Result<VfsStats, NodeError> {
    fs_stat(path).await
}
pub async fn fs_realpath(path: &str) -> Result<String, NodeError> {
    fs_stat(path).await?;
    Ok(posix_path::resolve(&[path]))
}
pub async fn fs_rm(path: &str, recursive: bool, force: bool) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.rm(path, recursive, force))
}
pub async fn fs_unlink(path: &str) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.unlink(path))
}
pub async fn fs_rename(from: &str, to: &str) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.rename(from, to))
}
pub async fn fs_access(path: &str) -> Result<(), NodeError> {
    if vfs_read(|vfs| Ok(vfs.exists(path)))? {
        Ok(())
    } else {
        Err(NodeError::new(format!(
            "ENOENT: no such file or directory, access '{path}'"
        ))
        .with_code("ENOENT"))
    }
}
pub async fn fs_chmod(path: &str, mode: u32) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.chmod(path, mode))
}
pub async fn fs_link(existing: &str, next: &str) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.link(existing, next))
}
pub async fn fs_truncate(path: &str, length: usize) -> Result<(), NodeError> {
    vfs_write(|vfs| vfs.truncate(path, length))
}

fn cp_recursive(
    vfs: &mut MemoryVfs,
    source: &str,
    target: &str,
) -> crate::units::u052b::memory_vfs::VfsResult<()> {
    let stats = vfs.stat(source)?;
    if stats.directory {
        vfs.mkdir(target, true, None)?;
        for name in vfs.readdir(source)? {
            cp_recursive(
                vfs,
                &format!("{source}/{name}"),
                &format!("{target}/{name}"),
            )?;
        }
        return Ok(());
    }
    vfs.mkdir(&posix_path::dirname(target), true, None)?;
    let bytes = vfs.read_file(source)?;
    vfs.write_file(target, bytes)
}

/// Recursive copy behavior of the oracle's worker promise face.
pub async fn fs_cp(from: &str, to: &str) -> Result<(), NodeError> {
    vfs_write(|vfs| cp_recursive(vfs, from, to))
}

/// Promise file-handle face over the mounted VFS. Descriptors are an internal
/// implementation detail in the worker, so `close` releases the handle object
/// rather than a kernel resource.
pub struct FileHandle {
    path: String,
    closed: bool,
}

impl FileHandle {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub async fn read_file(&self) -> Result<Vec<u8>, NodeError> {
        self.ensure_open()?;
        fs_read_file(&self.path).await
    }
    pub async fn write_file(&mut self, bytes: &[u8]) -> Result<(), NodeError> {
        self.ensure_open()?;
        fs_write_file(&self.path, bytes).await
    }
    pub async fn append_file(&mut self, bytes: &[u8]) -> Result<(), NodeError> {
        self.ensure_open()?;
        fs_append_file(&self.path, bytes).await
    }
    pub async fn stat(&self) -> Result<VfsStats, NodeError> {
        self.ensure_open()?;
        fs_stat(&self.path).await
    }
    pub async fn truncate(&mut self, length: usize) -> Result<(), NodeError> {
        self.ensure_open()?;
        fs_truncate(&self.path, length).await
    }
    pub async fn chmod(&mut self, mode: u32) -> Result<(), NodeError> {
        self.ensure_open()?;
        fs_chmod(&self.path, mode).await
    }
    pub async fn close(&mut self) -> Result<(), NodeError> {
        self.closed = true;
        Ok(())
    }
    fn ensure_open(&self) -> Result<(), NodeError> {
        if self.closed {
            Err(NodeError::new("filehandle closed").with_code("EBADF"))
        } else {
            Ok(())
        }
    }
}

/// Open one file. `flags` is accepted for surface compatibility; the backing
/// MemoryVfs owns flag enforcement in the neighboring full `node:fs` unit.
pub async fn fs_open(
    path: &str,
    _flags: Option<&str>,
    _mode: Option<u32>,
) -> Result<FileHandle, NodeError> {
    fs_stat(path).await?;
    Ok(FileHandle {
        path: posix_path::resolve(&[path]),
        closed: false,
    })
}

/// Node `Dir` subset: sequential reads followed by `null` are represented as
/// `Option<DirEntry>`.
pub struct Dir {
    entries: Vec<VfsDirent>,
    index: usize,
}

impl Dir {
    pub fn read_sync(&mut self) -> Option<VfsDirent> {
        let entry = self.entries.get(self.index).cloned();
        if entry.is_some() {
            self.index += 1;
        }
        entry
    }
    pub fn close_sync(&mut self) {
        self.index = self.entries.len();
    }
}

pub async fn fs_opendir(path: &str) -> Result<Dir, NodeError> {
    Ok(Dir {
        entries: fs_readdir_dirents(path).await?,
        index: 0,
    })
}

pub const FS_F_OK: u32 = 0;
pub const FS_R_OK: u32 = 4;
pub const FS_W_OK: u32 = 2;
pub const FS_X_OK: u32 = 1;
pub const FS_COPYFILE_EXCL: u32 = 1;
pub const FS_COPYFILE_FICLONE: u32 = 2;
pub const FS_COPYFILE_FICLONE_FORCE: u32 = 4;

// ---------------------------------------------------------------------------
// node:util/types JSON-domain predicates

pub fn is_promise(_value: &Value) -> bool {
    false
}
pub fn is_date(_value: &Value) -> bool {
    false
}
pub fn is_reg_exp(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.get("source").is_some_and(Value::is_string)
            && object.get("flags").is_some_and(Value::is_string)
    })
}
pub fn is_typed_array(value: &Value) -> bool {
    is_array_buffer_view(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_utf8_and_constants() {
        assert!(is_utf8(None));
        assert!(is_utf8(Some("UTF8")));
        assert!(is_utf8(Some("utf-8")));
        let buffer = Buffer::from_string("a\u{feff}é", None).unwrap();
        assert_eq!(buffer.to_string_utf8(), "a\u{feff}é");
        assert_eq!(BUFFER_MAX_STRING_LENGTH, 536_870_888);
    }

    #[test]
    fn decoder_waits_for_incomplete_sequences() {
        let mut decoder = StringDecoder::new();
        assert_eq!(decoder.write(&[0xc3]), "");
        assert_eq!(decoder.write(&[0xa9]), "é");
        assert_eq!(decoder.end(None), "");

        let mut decoder = StringDecoder::new();
        assert_eq!(decoder.write(&[0xe4, 0xbd]), "");
        assert_eq!(decoder.end(None), "�");
    }

    #[test]
    fn utf16_decoder_retains_split_surrogate_pairs() {
        let mut decoder = StringDecoder::with_encoding("utf16le");
        assert_eq!(decoder.write(&[0x3c, 0xd8]), "");
        assert_eq!(decoder.end(Some(&[0x0a, 0xdf])), "🌊");

        let mut decoder = StringDecoder::with_encoding("utf16le");
        assert_eq!(decoder.write(&[0x3c, 0xd8]), "");
        assert_eq!(decoder.end(None), "�");
    }

    #[test]
    fn url_file_round_trip() {
        let url = path_to_file_url("/a b/@scope/x:y~");
        assert_eq!(url, "file:///a%20b/@scope/x:y~");
        assert_eq!(file_url_to_path(&url).unwrap(), "/a b/@scope/x:y~");
    }

    #[test]
    fn builtin_names() {
        assert!(is_builtin("node:fs"));
        assert!(is_builtin("assert/strict"));
        assert!(!is_builtin("node:sqlite"));
    }

    #[test]
    fn aborted_timer_rejects_before_arming() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let signal = AbortSignal::default();
            signal.abort();
            let error = timer_set_timeout(1000, 7, Some(signal)).await.unwrap_err();
            assert_eq!(error.name, "AbortError");
            assert_eq!(error.message, "The operation was aborted.");
        });
    }
}
