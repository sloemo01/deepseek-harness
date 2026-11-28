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

use super::super::error::{NodeError, abort_error, not_available_error, unavailable};
use super::super::storage::require_active_vfs;

// ---------------------------------------------------------------------------
// node:buffer

pub const BUFFER_MAX_LENGTH: u64 = 0x7fff_ffff;
pub const BUFFER_MAX_STRING_LENGTH: u64 = 536_870_888;

/// Whether an omitted or string encoding argument names UTF-8.
pub fn is_utf8(encoding: Option<&str>) -> bool {
    encoding.is_none_or(|encoding| {
        encoding.eq_ignore_ascii_case("utf8") || encoding.eq_ignore_ascii_case("utf-8")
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
    // Mirror the oracle exactly: first preserve literal percent, backslash,
    // and line whitespace as valid percent escapes, then apply the path
    // percent-encode set a WHATWG URL pathname setter applies. Valid `%XX`
    // sequences are not encoded a second time.
    let escaped = path
        .replace('%', "%25")
        .replace('\\', "%5C")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
        .replace('\t', "%09");
    escaped
        .bytes()
        .map(|byte| match byte {
            0x00..=0x20
            | b'"'
            | b'#'
            | b'<'
            | b'>'
            | b'?'
            | b'`'
            | b'{'
            | b'}'
            | 0x7f..=u8::MAX => {
                format!("%{byte:02X}")
            }
            _ => (byte as char).to_string(),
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
        // WHATWG empty and fragment-only references keep the base query but
        // drop/replace the fragment; a query reference replaces the base query.
        let base_without_fragment = base_rest.split('#').next().unwrap_or(base_rest);
        let inherited_query = base_without_fragment
            .strip_prefix(base_path)
            .unwrap_or("")
            .split('?')
            .nth(1)
            .map(|query| format!("?{query}"))
            .unwrap_or_default();
        let base_query = if specifier_suffix.starts_with('?') {
            String::new()
        } else {
            inherited_query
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
static ACTIVE_TIMERS: std::sync::Mutex<BTreeMap<u64, Arc<std::sync::atomic::AtomicBool>>> =
    std::sync::Mutex::new(BTreeMap::new());

fn allocate_timer() -> (TimerHandle, Arc<std::sync::atomic::AtomicBool>) {
    let handle = TimerHandle::new(NEXT_TIMER_ID.fetch_add(1, Ordering::SeqCst));
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    ACTIVE_TIMERS
        .lock()
        .expect("timer registry poisoned")
        .insert(handle.id(), cancelled.clone());
    (handle, cancelled)
}

pub fn next_timer_id() -> TimerHandle {
    allocate_timer().0
}

/// Schedule a one-shot timer. Cancellation removes its registry entry and the
/// callback fires in the async-context snapshot captured at registration.
pub fn set_timeout<F>(delay_ms: u64, handler: F) -> TimerHandle
where
    F: FnOnce() + Send + 'static,
{
    let (handle, cancelled) = allocate_timer();
    let id = handle.id();
    let snapshot = super::super::polyfill::capture_async_context();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let delay = std::time::Duration::from_millis(delay_ms);
        while started.elapsed() < delay {
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1).min(delay - started.elapsed()));
        }
        if cancelled.load(Ordering::SeqCst) {
            return;
        }
        super::super::polyfill::run_with_async_context(snapshot, handler);
        ACTIVE_TIMERS
            .lock()
            .expect("timer registry poisoned")
            .remove(&id);
    });
    handle
}

/// Schedule a repeating timer until cleared.
pub fn set_interval<F>(delay_ms: u64, handler: F) -> TimerHandle
where
    F: Fn() + Send + 'static,
{
    let (handle, cancelled) = allocate_timer();
    let snapshot = super::super::polyfill::capture_async_context();
    std::thread::spawn(move || {
        let delay = std::time::Duration::from_millis(delay_ms);
        loop {
            let started = std::time::Instant::now();
            while started.elapsed() < delay {
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(
                    std::time::Duration::from_millis(1).min(delay - started.elapsed()),
                );
            }
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            super::super::polyfill::run_with_async_context(snapshot.clone(), &handler);
        }
    });
    handle
}

pub fn set_immediate<F>(handler: F) -> TimerHandle
where
    F: FnOnce() + Send + 'static,
{
    set_timeout(0, handler)
}

fn clear_timer(handle: &TimerHandle) {
    if let Some(cancelled) = ACTIVE_TIMERS
        .lock()
        .expect("timer registry poisoned")
        .remove(&handle.id())
    {
        cancelled.store(true, Ordering::SeqCst);
    }
}

pub fn clear_timeout(handle: &TimerHandle) {
    clear_timer(handle)
}
pub fn clear_interval(handle: &TimerHandle) {
    clear_timer(handle)
}
pub fn clear_immediate(handle: &TimerHandle) {
    clear_timer(handle)
}

/// Installation is inherently a browser-global mutation in the oracle. In the
/// native runtime the typed constructors above provide the same Node-shaped
/// behavior without replacing ambient host APIs.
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

/// Handle-less streaming decoder placeholder. It deliberately has no private
/// Node stream handle, but `close` is callable and idempotently records the
/// close exactly like the oracle's no-op method.
#[derive(Debug, Default)]
pub struct ZstdDecompressPlaceholder {
    closed: std::sync::atomic::AtomicBool,
}

impl ZstdDecompressPlaceholder {
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

pub fn create_zstd_decompress() -> ZstdDecompressPlaceholder {
    ZstdDecompressPlaceholder::default()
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

#[derive(Debug, Default)]
struct ReadableState {
    chunks: std::collections::VecDeque<Vec<u8>>,
    ended: bool,
    destroyed: bool,
    error: Option<NodeError>,
    disturbed: bool,
}

/// In-memory `Readable` byte stream. It implements the resource state,
/// backpressure-independent chunk ordering, destruction, and error visibility
/// that worker platform adapters need; event subscription belongs to the wider
/// event-emitter integration.
#[derive(Debug, Clone, Default)]
pub struct Readable {
    state: Arc<std::sync::Mutex<ReadableState>>,
}

impl Readable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, bytes: impl Into<Vec<u8>>) -> Result<(), NodeError> {
        let mut state = self.state.lock().expect("readable stream poisoned");
        if state.destroyed {
            return Err(NodeError::new("push after destroy").with_code("ERR_STREAM_DESTROYED"));
        }
        if state.ended {
            return Err(NodeError::new("push after EOF").with_code("ERR_STREAM_PUSH_AFTER_EOF"));
        }
        state.chunks.push_back(bytes.into());
        Ok(())
    }

    pub fn end(&self) {
        self.state.lock().expect("readable stream poisoned").ended = true;
    }

    pub fn read(&self, length: Option<usize>) -> Option<Vec<u8>> {
        let mut state = self.state.lock().expect("readable stream poisoned");
        let mut out = Vec::new();
        let wanted = length.unwrap_or(usize::MAX);
        while out.len() < wanted {
            let Some(mut chunk) = state.chunks.pop_front() else {
                break;
            };
            let remaining = wanted - out.len();
            if chunk.len() > remaining {
                let rest = chunk.split_off(remaining);
                state.chunks.push_front(rest);
            }
            out.extend_from_slice(&chunk);
        }
        if out.is_empty() {
            None
        } else {
            state.disturbed = true;
            Some(out)
        }
    }

    pub fn read_to_end(&self) -> Vec<u8> {
        let mut all = Vec::new();
        while let Some(chunk) = self.read(None) {
            all.extend_from_slice(&chunk);
        }
        all
    }

    pub fn destroy(&self, error: Option<NodeError>) {
        let mut state = self.state.lock().expect("readable stream poisoned");
        state.destroyed = true;
        state.error = error;
    }

    pub fn is_destroyed(&self) -> bool {
        self.state
            .lock()
            .expect("readable stream poisoned")
            .destroyed
    }
    pub fn is_disturbed(&self) -> bool {
        self.state
            .lock()
            .expect("readable stream poisoned")
            .disturbed
    }
    pub fn is_errored(&self) -> bool {
        self.state
            .lock()
            .expect("readable stream poisoned")
            .error
            .is_some()
    }
    pub fn error(&self) -> Option<NodeError> {
        self.state
            .lock()
            .expect("readable stream poisoned")
            .error
            .clone()
    }
    pub fn is_readable(&self) -> bool {
        let state = self.state.lock().expect("readable stream poisoned");
        !state.destroyed && (!state.ended || !state.chunks.is_empty())
    }
    pub fn is_ended(&self) -> bool {
        self.state.lock().expect("readable stream poisoned").ended
    }
}

#[derive(Debug)]
struct WritableState {
    bytes: Vec<u8>,
    ended: bool,
    destroyed: bool,
    error: Option<NodeError>,
    high_water_mark: usize,
}

/// In-memory `Writable` byte stream with Node's write-after-end,
/// write-after-destroy, high-water-mark boolean, finish, and error state.
#[derive(Debug, Clone)]
pub struct Writable {
    state: Arc<std::sync::Mutex<WritableState>>,
}

impl Default for Writable {
    fn default() -> Self {
        Self::new()
    }
}

impl Writable {
    pub fn new() -> Self {
        Self {
            state: Arc::new(std::sync::Mutex::new(WritableState {
                bytes: Vec::new(),
                ended: false,
                destroyed: false,
                error: None,
                high_water_mark: get_default_high_water_mark(false),
            })),
        }
    }

    /// Returns Node's backpressure boolean: false once buffered bytes reach the
    /// high-water mark, not a write failure.
    pub fn write(&self, bytes: &[u8]) -> Result<bool, NodeError> {
        let mut state = self.state.lock().expect("writable stream poisoned");
        if state.destroyed {
            return Err(NodeError::new("write after destroy").with_code("ERR_STREAM_DESTROYED"));
        }
        if state.ended {
            return Err(NodeError::new("write after end").with_code("ERR_STREAM_WRITE_AFTER_END"));
        }
        state.bytes.extend_from_slice(bytes);
        Ok(state.bytes.len() < state.high_water_mark)
    }

    pub fn end(&self) {
        self.state.lock().expect("writable stream poisoned").ended = true;
    }

    pub fn destroy(&self, error: Option<NodeError>) {
        let mut state = self.state.lock().expect("writable stream poisoned");
        state.destroyed = true;
        state.error = error;
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.state
            .lock()
            .expect("writable stream poisoned")
            .bytes
            .clone()
    }
    pub fn is_destroyed(&self) -> bool {
        self.state
            .lock()
            .expect("writable stream poisoned")
            .destroyed
    }
    pub fn is_writable(&self) -> bool {
        let state = self.state.lock().expect("writable stream poisoned");
        !state.destroyed && !state.ended
    }
    pub fn is_errored(&self) -> bool {
        self.state
            .lock()
            .expect("writable stream poisoned")
            .error
            .is_some()
    }
    pub fn error(&self) -> Option<NodeError> {
        self.state
            .lock()
            .expect("writable stream poisoned")
            .error
            .clone()
    }
    pub fn is_ended(&self) -> bool {
        self.state.lock().expect("writable stream poisoned").ended
    }
}

/// Duplex in-memory stream with independent read and write sides.
#[derive(Debug, Clone, Default)]
pub struct Duplex {
    pub readable: Readable,
    pub writable: Writable,
}

pub type PassThrough = Duplex;

/// Transform applying one synchronous byte transform as chunks pass through.
pub struct Transform {
    pub duplex: Duplex,
    transform: Arc<dyn Fn(Vec<u8>) -> Vec<u8> + Send + Sync>,
}

impl Transform {
    pub fn new(transform: impl Fn(Vec<u8>) -> Vec<u8> + Send + Sync + 'static) -> Self {
        Self {
            duplex: Duplex::default(),
            transform: Arc::new(transform),
        }
    }

    pub fn write(&self, bytes: &[u8]) -> Result<bool, NodeError> {
        let transformed = (self.transform)(bytes.to_vec());
        self.duplex.readable.push(transformed)?;
        self.duplex.writable.write(bytes)
    }
}

/// Base stream namespace in the oracle. In this native implementation the
/// dynamic handle is the base object statics operate on.
pub type Stream = StreamHandle;

/// Dynamic handle for the static stream helpers Node exposes.
#[derive(Clone)]
pub enum StreamHandle {
    Readable(Readable),
    Writable(Writable),
    Duplex(Duplex),
}

impl StreamHandle {
    pub fn is_destroyed(&self) -> bool {
        match self {
            Self::Readable(stream) => stream.is_destroyed(),
            Self::Writable(stream) => stream.is_destroyed(),
            Self::Duplex(stream) => {
                stream.readable.is_destroyed() || stream.writable.is_destroyed()
            }
        }
    }
    pub fn is_writable(&self) -> Option<bool> {
        match self {
            Self::Readable(_) => None,
            Self::Writable(stream) => Some(stream.is_writable()),
            Self::Duplex(stream) => Some(stream.writable.is_writable()),
        }
    }
    pub fn is_errored(&self) -> Option<bool> {
        match self {
            Self::Readable(stream) => Some(stream.is_errored()),
            Self::Writable(stream) => Some(stream.is_errored()),
            Self::Duplex(stream) => {
                Some(stream.readable.is_errored() || stream.writable.is_errored())
            }
        }
    }
    pub fn is_disturbed(&self) -> bool {
        match self {
            Self::Readable(stream) => stream.is_disturbed(),
            Self::Writable(_) => false,
            Self::Duplex(stream) => stream.readable.is_disturbed(),
        }
    }
    pub fn destroy(&self, error: Option<NodeError>) {
        match self {
            Self::Readable(stream) => stream.destroy(error),
            Self::Writable(stream) => stream.destroy(error),
            Self::Duplex(stream) => {
                stream.readable.destroy(error.clone());
                stream.writable.destroy(error);
            }
        }
    }
}

pub fn stream_is_destroyed(stream: &StreamHandle) -> Option<bool> {
    Some(stream.is_destroyed())
}
pub fn stream_is_writable(stream: &StreamHandle) -> Option<bool> {
    stream.is_writable()
}
pub fn stream_is_disturbed(stream: &StreamHandle) -> bool {
    stream.is_disturbed()
}
pub fn stream_is_errored(stream: &StreamHandle) -> Option<bool> {
    stream.is_errored()
}
pub fn stream_destroy(stream: &StreamHandle, error: Option<NodeError>) {
    stream.destroy(error)
}

/// Promise pipeline over the in-memory streams: propagate FIFO chunks as they
/// arrive, wait for source EOF, end the destination, and destroy it when the
/// source fails.
pub async fn stream_pipeline(readable: &Readable, writable: &Writable) -> Result<(), NodeError> {
    loop {
        if let Some(error) = readable.error() {
            writable.destroy(Some(error.clone()));
            return Err(error);
        }
        while let Some(chunk) = readable.read(None) {
            if let Err(error) = writable.write(&chunk) {
                readable.destroy(Some(error.clone()));
                return Err(error);
            }
        }
        if readable.is_ended() {
            while let Some(chunk) = readable.read(None) {
                writable.write(&chunk)?;
            }
            writable.end();
            return Ok(());
        }
        if readable.is_destroyed() {
            let error = NodeError::new("premature close").with_code("ERR_STREAM_PREMATURE_CLOSE");
            writable.destroy(Some(error.clone()));
            return Err(error);
        }
        tokio::task::yield_now().await;
    }
}

/// Promise `finished`: wait for the terminal state and reject with the stored
/// stream error when one caused destruction.
pub async fn stream_finished(stream: &StreamHandle) -> Result<(), NodeError> {
    loop {
        let (terminal, error) = match stream {
            StreamHandle::Readable(readable) => (
                readable.is_ended() || readable.is_destroyed(),
                readable.error(),
            ),
            StreamHandle::Writable(writable) => (
                writable.is_ended() || writable.is_destroyed(),
                writable.error(),
            ),
            StreamHandle::Duplex(duplex) => (
                (duplex.readable.is_ended() || duplex.readable.is_destroyed())
                    && (duplex.writable.is_ended() || duplex.writable.is_destroyed()),
                duplex.readable.error().or_else(|| duplex.writable.error()),
            ),
        };
        if let Some(error) = error {
            return Err(error);
        }
        if terminal {
            return Ok(());
        }
        tokio::task::yield_now().await;
    }
}

/// Node-name alias for the promise pipeline.
pub async fn pipeline(readable: &Readable, writable: &Writable) -> Result<(), NodeError> {
    stream_pipeline(readable, writable).await
}

/// Node-name alias for promise completion.
pub async fn finished(stream: &StreamHandle) -> Result<(), NodeError> {
    stream_finished(stream).await
}

/// Attach abort semantics. An already-aborted signal destroys immediately;
/// otherwise a runtime task observes the signal and destroys on transition.
pub fn stream_add_abort_signal(signal: AbortSignal, stream: StreamHandle) -> StreamHandle {
    if signal.aborted() {
        stream.destroy(Some(abort_error(None)));
        return stream;
    }
    let mut receiver = signal.receiver.clone();
    let target = stream.clone();
    tokio::spawn(async move {
        if receiver.changed().await.is_ok() && *receiver.borrow() {
            target.destroy(Some(abort_error(None)));
        }
    });
    stream
}

/// Node-name alias for abort attachment.
pub fn add_abort_signal(signal: AbortSignal, stream: StreamHandle) -> StreamHandle {
    stream_add_abort_signal(signal, stream)
}

/// Node's `destroy` static over the dynamic in-memory stream handle.
pub fn destroy(stream: &StreamHandle, error: Option<NodeError>) {
    stream_destroy(stream, error)
}
pub fn is_destroyed(stream: &StreamHandle) -> Option<bool> {
    stream_is_destroyed(stream)
}
pub fn is_writable(stream: &StreamHandle) -> Option<bool> {
    stream_is_writable(stream)
}
pub fn is_disturbed(stream: &StreamHandle) -> bool {
    stream_is_disturbed(stream)
}
pub fn is_errored(stream: &StreamHandle) -> Option<bool> {
    stream_is_errored(stream)
}
pub fn is_readable(stream: &StreamHandle) -> Option<bool> {
    match stream {
        StreamHandle::Readable(readable) => Some(readable.is_readable()),
        StreamHandle::Writable(_) => None,
        StreamHandle::Duplex(duplex) => Some(duplex.readable.is_readable()),
    }
}

/// Compose the currently buffered memory streams into one duplex. Streaming
/// consumers still use the asynchronous pipeline; this constructor preserves
/// FIFO bytes for adapters that already hold their complete in-memory input.
pub fn compose(streams: &[StreamHandle]) -> Result<Duplex, NodeError> {
    let duplex = Duplex::default();
    for stream in streams {
        match stream {
            StreamHandle::Readable(readable) => {
                while let Some(chunk) = readable.read(None) {
                    duplex.readable.push(chunk)?;
                }
            }
            StreamHandle::Duplex(inner) => {
                while let Some(chunk) = inner.readable.read(None) {
                    duplex.readable.push(chunk)?;
                }
            }
            StreamHandle::Writable(_) => {
                return Err(NodeError::new("compose expects a readable input")
                    .with_code("ERR_STREAM_NULL_VALUES"));
            }
        }
    }
    Ok(duplex)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenKind {
    Read,
    ReadWrite,
    Write,
    WriteRead,
    Append,
    AppendRead,
}

#[derive(Debug)]
struct FileHandleState {
    position: usize,
    closed: bool,
}

/// Promise file-handle face over the mounted VFS. It preserves descriptor
/// position, write permission, append behavior, truncate-on-open, exclusive
/// creation, and idempotent close from the oracle's `openHandleSync`.
pub struct FileHandle {
    vfs: super::super::storage::ActiveVfs,
    path: String,
    kind: OpenKind,
    state: std::sync::Mutex<FileHandleState>,
}

impl FileHandle {
    pub fn path(&self) -> &str {
        &self.path
    }

    fn ensure_open(&self) -> Result<(), NodeError> {
        if self.state.lock().expect("file handle poisoned").closed {
            Err(NodeError::new("filehandle closed").with_code("EBADF"))
        } else {
            Ok(())
        }
    }

    fn ensure_writable(&self) -> Result<(), NodeError> {
        if self.kind == OpenKind::Read {
            Err(NodeError::new("EBADF: bad file descriptor, write").with_code("EBADF"))
        } else {
            Ok(())
        }
    }

    /// Read from the current descriptor position to EOF and advance the position.
    pub async fn read_file(&self) -> Result<Vec<u8>, NodeError> {
        self.ensure_open()?;
        if matches!(self.kind, OpenKind::Write | OpenKind::Append) {
            return Err(NodeError::new("EBADF: bad file descriptor, read").with_code("EBADF"));
        }
        let bytes = {
            let vfs = self.vfs.read().expect("active vfs poisoned");
            vfs.read_file(&self.path).map_err(vfs_error)?
        };
        let mut state = self.state.lock().expect("file handle poisoned");
        let start = state.position.min(bytes.len());
        state.position = bytes.len();
        Ok(bytes[start..].to_vec())
    }

    /// Write at the current descriptor position, extending holes with zero bytes.
    pub async fn write_file(&mut self, bytes: &[u8]) -> Result<(), NodeError> {
        self.ensure_open()?;
        self.ensure_writable()?;
        let mut vfs = self.vfs.write().expect("active vfs poisoned");
        let mut contents = vfs.read_file(&self.path).map_err(vfs_error)?;
        let mut state = self.state.lock().expect("file handle poisoned");
        if matches!(self.kind, OpenKind::Append | OpenKind::AppendRead) {
            state.position = contents.len();
        }
        if contents.len() < state.position {
            contents.resize(state.position, 0);
        }
        let end = state.position.saturating_add(bytes.len());
        if contents.len() < end {
            contents.resize(end, 0);
        }
        contents[state.position..end].copy_from_slice(bytes);
        state.position = end;
        vfs.write_file(&self.path, contents).map_err(vfs_error)
    }

    pub async fn append_file(&mut self, bytes: &[u8]) -> Result<(), NodeError> {
        self.ensure_open()?;
        self.ensure_writable()?;
        {
            let mut state = self.state.lock().expect("file handle poisoned");
            let size = {
                let vfs = self.vfs.read().expect("active vfs poisoned");
                vfs.stat(&self.path).map_err(vfs_error)?.size as usize
            };
            state.position = size;
        }
        self.write_file(bytes).await
    }

    pub async fn stat(&self) -> Result<VfsStats, NodeError> {
        self.ensure_open()?;
        let vfs = self.vfs.read().expect("active vfs poisoned");
        vfs.stat(&self.path).map_err(vfs_error)
    }

    pub async fn truncate(&mut self, length: usize) -> Result<(), NodeError> {
        self.ensure_open()?;
        self.ensure_writable()?;
        let mut vfs = self.vfs.write().expect("active vfs poisoned");
        vfs.truncate(&self.path, length).map_err(vfs_error)
    }

    pub async fn chmod(&mut self, mode: u32) -> Result<(), NodeError> {
        self.ensure_open()?;
        let mut vfs = self.vfs.write().expect("active vfs poisoned");
        vfs.chmod(&self.path, mode).map_err(vfs_error)
    }

    /// Close is idempotent exactly as the oracle handle.
    pub async fn close(&mut self) -> Result<(), NodeError> {
        self.state.lock().expect("file handle poisoned").closed = true;
        Ok(())
    }
}

/// Open one file with Node's common flag letters (`r`, `r+`, `w`, `wx`, `a`,
/// `ax`, and `+` variants). Unsupported flag spellings fail loudly instead of
/// being silently reinterpreted.
pub async fn fs_open(
    path: &str,
    flags: Option<&str>,
    mode: Option<u32>,
) -> Result<FileHandle, NodeError> {
    let flags = flags.unwrap_or("r");
    let plus = flags.contains('+');
    let exclusive = flags.contains('x');
    let kind = match flags.chars().next().unwrap_or('r') {
        'r' if plus => OpenKind::ReadWrite,
        'r' => OpenKind::Read,
        'w' if plus => OpenKind::WriteRead,
        'w' => OpenKind::Write,
        'a' if plus => OpenKind::AppendRead,
        'a' => OpenKind::Append,
        other => {
            return Err(
                NodeError::new(format!("Unknown file open flag: {other}")).with_code("EINVAL")
            );
        }
    };
    let target = posix_path::resolve(&[path]);
    let vfs_handle = require_active_vfs()?;
    let (exists, mut position) = {
        let vfs = vfs_handle.read().expect("active vfs poisoned");
        (
            vfs.exists(&target),
            vfs.stat(&target)
                .map(|stats| stats.size as usize)
                .unwrap_or(0),
        )
    };
    if exists && exclusive {
        return Err(
            NodeError::new(format!("EEXIST: file already exists, open '{target}'"))
                .with_code("EEXIST"),
        );
    }
    if !exists {
        if matches!(
            kind,
            OpenKind::Write | OpenKind::WriteRead | OpenKind::Append | OpenKind::AppendRead
        ) {
            let mut vfs = vfs_handle.write().expect("active vfs poisoned");
            vfs.write_file(&target, Vec::new()).map_err(vfs_error)?;
            if let Some(mode) = mode {
                vfs.chmod(&target, mode).map_err(vfs_error)?;
            }
        } else {
            // Read the path once so MemoryVfs produces its exact ENOENT shape.
            let vfs = vfs_handle.read().expect("active vfs poisoned");
            vfs.read_file(&target).map_err(vfs_error)?;
        }
    } else if matches!(kind, OpenKind::Write | OpenKind::WriteRead) {
        let mut vfs = vfs_handle.write().expect("active vfs poisoned");
        vfs.truncate(&target, 0).map_err(vfs_error)?;
    }
    if !matches!(kind, OpenKind::Append | OpenKind::AppendRead) {
        position = 0;
    }
    Ok(FileHandle {
        vfs: vfs_handle,
        path: target,
        kind,
        state: std::sync::Mutex::new(FileHandleState {
            position,
            closed: false,
        }),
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
        assert_eq!(BUFFER_MAX_LENGTH, 2_147_483_647);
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
        let escaped = path_to_file_url("/100%\\a\nb");
        assert_eq!(escaped, "file:///100%25%5Ca%0Ab");
        assert_eq!(file_url_to_path(&escaped).unwrap(), "/100%\\a\nb");
        assert_eq!(
            resolve_url("", "https://example.test/a/b?x=1#frag").unwrap(),
            "https://example.test/a/b?x=1"
        );
        assert_eq!(
            resolve_url("#next", "https://example.test/a/b?x=1#frag").unwrap(),
            "https://example.test/a/b?x=1#next"
        );
        assert_eq!(
            resolve_url("?y=2", "https://example.test/a/b?x=1#frag").unwrap(),
            "https://example.test/a/b?y=2"
        );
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

    #[test]
    fn node_timer_fires_and_clear_cancels() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = set_timeout(1, move || sender.send(()).unwrap());
        receiver
            .recv_timeout(std::time::Duration::from_millis(500))
            .unwrap();
        assert!(handle.has_ref());

        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = set_timeout(50, move || sender.send(()).unwrap());
        clear_timeout(&handle);
        assert!(
            receiver
                .recv_timeout(std::time::Duration::from_millis(100))
                .is_err()
        );
    }

    #[test]
    fn memory_streams_apply_order_and_end_errors() {
        let readable = Readable::new();
        readable.push(b"he".to_vec()).unwrap();
        readable.push(b"llo".to_vec()).unwrap();
        readable.end();
        assert_eq!(readable.read(Some(3)).unwrap(), b"hel");
        assert_eq!(readable.read_to_end(), b"lo");
        assert!(readable.push(b"x".to_vec()).is_err());

        let writable = Writable::new();
        writable.write(b"abc").unwrap();
        writable.end();
        let error = writable.write(b"x").unwrap_err();
        assert_eq!(error.code.as_deref(), Some("ERR_STREAM_WRITE_AFTER_END"));
    }
}
