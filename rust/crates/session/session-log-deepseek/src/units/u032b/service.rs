//! Incremental session-log contribution for official DeepSeek LLM API requests.
//!
//! Accepted sequence watermarks live in the canonical log, so restart recovery
//! can conservatively resend uncertain tails without maintaining another store.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::Value;

use super::types::{
    DELIVERY_ACCEPTED_EVENT_TYPE, DeepSeekSessionLogExtension, DeepSeekSessionLogWireEvent,
    SessionLogSource, SessionLogUploadRequest, SessionResolver,
};
use super::wire::{JsObject, json_bytes, seq_digit_count, wire_event, wire_header};

/// Largest serialized `dsh_session_log` field one request carries by default: 8 MiB.
pub const DEFAULT_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// The top-level official DeepSeek request field this contribution owns.
pub const EXTENSION_FIELD: &str = "dsh_session_log";

/// Failures of the upload contribution. Messages match the oracle verbatim;
/// they surface either as contribution-preparation failures (the request field
/// is then omitted) or as log-scan rejections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionLogDeepSeekError {
    /// A position below the captured length had no event.
    MissingEvent { index: u64, length: u64 },
    /// `sessionFormatVersion` was present but not a non-negative safe integer.
    MalformedAcceptanceFormatVersion { seq: i64 },
    /// The acceptance watermark or session identity failed validation.
    MalformedAcceptanceWatermark { seq: i64 },
    /// `maxBytes` failed validation: it must be a positive integer.
    InvalidMaxBytes,
    /// A caller-owned upload exclusion failed; the contribution is omitted.
    ExclusionFailed(String),
}

impl fmt::Display for SessionLogDeepSeekError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEvent { index, length } => write!(
                f,
                "session-log-deepseek: missing event {index} below captured length {length}"
            ),
            Self::MalformedAcceptanceFormatVersion { seq } => write!(
                f,
                "session-log-deepseek: malformed acceptance format version at seq {seq}"
            ),
            Self::MalformedAcceptanceWatermark { seq } => write!(
                f,
                "session-log-deepseek: malformed acceptance watermark at seq {seq}"
            ),
            Self::InvalidMaxBytes => {
                write!(
                    f,
                    "session-log-deepseek: maxBytes must be a positive integer"
                )
            }
            Self::ExclusionFailed(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for SessionLogDeepSeekError {}

/// Hot-reloadable boolean configuration cell, mirroring schemastery's
/// `volatile()`: read for each request, writable in place by a reload path
/// sharing the same cell.
#[derive(Clone, Debug)]
pub struct VolatileBool {
    value: Arc<AtomicBool>,
}

impl VolatileBool {
    pub fn new(value: bool) -> Self {
        Self {
            value: Arc::new(AtomicBool::new(value)),
        }
    }

    pub fn get(&self) -> bool {
        self.value.load(Ordering::Acquire)
    }

    pub fn set(&self, value: bool) {
        self.value.store(value, Ordering::Release);
    }
}

impl From<bool> for VolatileBool {
    fn from(value: bool) -> Self {
        Self::new(value)
    }
}

/// Session-log request contribution configuration.
#[derive(Clone, Debug)]
pub struct Config {
    /// Contribute `dsh_session_log` to official DeepSeek requests. Defaults to `true`.
    pub enabled: VolatileBool,
    /// Largest serialized `dsh_session_log` field, in UTF-8 bytes, that one request
    /// carries. A request uploads the longest pending event prefix that fits;
    /// later requests continue after its acceptance. Defaults to 8 MiB.
    pub max_bytes: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: VolatileBool::new(true),
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

impl Config {
    /// Validate a configured byte limit exactly as the oracle schema does:
    /// only positive integers are accepted (`step(1).min(1)`).
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Result<Self, SessionLogDeepSeekError> {
        if max_bytes < 1 {
            return Err(SessionLogDeepSeekError::InvalidMaxBytes);
        }
        self.max_bytes = max_bytes;
        Ok(self)
    }
}

/// JavaScript `Number.isSafeInteger` semantics on a JSON number: integral
/// (including float-encoded integral values like `4.0`) within the safe range.
fn json_safe_integer(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    if let Some(int) = number.as_i64() {
        return Some(int);
    }
    if let Some(uint) = number.as_u64() {
        return i64::try_from(uint).ok();
    }
    let float = number.as_f64()?;
    if float.fract() == 0.0 && float.abs() <= 9_007_199_254_740_991.0 {
        Some(float as i64)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct AcceptanceFold {
    scanned_events: u64,
    through_seq: i64,
}

/// Incremental acceptance-fold cache, mirroring the oracle's `WeakMap<Session, fold>`.
///
/// Cross-lane note: the oracle keys its cache on live `Session` object identity.
/// Rust has no weak key identity for trait objects, so entries key on the session
/// id instead. The fold is a deterministic function of the append-only log plus
/// the header version and session id, so resuming a scan from the cached
/// watermark after a session object is dropped and reloaded yields the same
/// result the oracle's re-scan would; divergence requires two live sessions
/// sharing one id, which the session store already forbids.
#[derive(Default)]
pub struct AcceptanceTracker {
    folds: HashMap<String, AcceptanceFold>,
}

impl AcceptanceTracker {
    /// Highest confirmed sequence for this exact Session format generation.
    ///
    /// Returns the greatest accepted sequence, or `-1` before any accepted request.
    pub fn accepted_through(
        &mut self,
        session: &dyn SessionLogSource,
    ) -> Result<i64, SessionLogDeepSeekError> {
        let key = session.id().to_owned();
        let previous = self.folds.get(&key).copied();
        let mut through_seq = previous.map_or(-1, |fold| fold.through_seq);
        let length = session.len();
        let start = previous.map_or(0, |fold| fold.scanned_events);
        let header_version = session.header().version;
        let session_id = session.id().to_owned();
        for index in start..length {
            let Some(event) = session.event_at(index) else {
                return Err(SessionLogDeepSeekError::MissingEvent { index, length });
            };
            if event.event_type != DELIVERY_ACCEPTED_EVENT_TYPE {
                continue;
            }
            let data = event.data.as_object();
            let accepted_format_version = match data.and_then(|d| d.get("sessionFormatVersion")) {
                // Absent identifies version 0.
                None => 0,
                Some(value @ Value::Number(_)) => match json_safe_integer(value) {
                    Some(version) if version >= 0 => version,
                    _ => {
                        return Err(SessionLogDeepSeekError::MalformedAcceptanceFormatVersion {
                            seq: event.seq,
                        });
                    }
                },
                _ => {
                    return Err(SessionLogDeepSeekError::MalformedAcceptanceFormatVersion {
                        seq: event.seq,
                    });
                }
            };
            if accepted_format_version != header_version {
                continue;
            }
            let accepted_seq = match data.and_then(|d| d.get("throughSeq")) {
                Some(value @ Value::Number(_)) => match json_safe_integer(value) {
                    // SessionSeq validation: a non-negative safe integer.
                    Some(seq) if seq >= 0 => seq,
                    _ => {
                        return Err(SessionLogDeepSeekError::MalformedAcceptanceWatermark {
                            seq: event.seq,
                        });
                    }
                },
                _ => {
                    return Err(SessionLogDeepSeekError::MalformedAcceptanceWatermark {
                        seq: event.seq,
                    });
                }
            };
            let accepted_session = data.and_then(|d| d.get("sessionId"));
            let valid_identity =
                matches!(accepted_session, Some(Value::String(id)) if !id.is_empty());
            if !valid_identity || accepted_seq >= event.seq {
                return Err(SessionLogDeepSeekError::MalformedAcceptanceWatermark {
                    seq: event.seq,
                });
            }
            if accepted_session != Some(&Value::String(session_id.clone())) {
                continue;
            }
            if accepted_seq > through_seq {
                through_seq = accepted_seq;
            }
        }
        self.folds.insert(
            key,
            AcceptanceFold {
                scanned_events: length,
                through_seq,
            },
        );
        Ok(through_seq)
    }
}

/// Synchronous, side-effect-free upload exclusion owned by its registering caller.
/// `Ok(true)` skips the upload; an `Err` fails this contribution, and the
/// request-extension registry then omits it and reports the error.
pub type SessionLogUploadExclusion =
    Arc<dyn Fn(&SessionLogUploadRequest) -> Result<bool, String> + Send + Sync>;

struct ExclusionEntry {
    id: u64,
    exclude: SessionLogUploadExclusion,
}

/// Effect-scoped exclusion registration handle. Disposal — explicit or on drop —
/// removes exactly this registration; duplicate predicates stay independent.
pub struct ExclusionRegistration {
    service: Arc<SessionLogDeepSeekService>,
    id: u64,
    active: bool,
}

impl ExclusionRegistration {
    /// Remove this registration. Idempotent, mirroring the oracle's disposer.
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Ok(mut exclusions) = self.service.exclusions.write() {
            exclusions.retain(|entry| entry.id != self.id);
        }
    }
}

impl Drop for ExclusionRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// One prepared `dsh_session_log` contribution. The wire value is immutable;
/// `accept` records the delivery acceptance on the canonical log and is the
/// commit point after which later requests continue past this suffix.
pub struct PreparedSessionLogUpload {
    value: DeepSeekSessionLogExtension,
    session: Arc<dyn SessionLogSource>,
}

impl PreparedSessionLogUpload {
    pub fn value(&self) -> &DeepSeekSessionLogExtension {
        &self.value
    }

    /// Encoded extension field value ready for the request body.
    pub fn wire_value(&self) -> Value {
        self.value.to_wire_object().to_value()
    }

    /// Record that the configured endpoint accepted this delivery. Infallible
    /// at this layer, matching the oracle: the append either succeeds or the
    /// session implementation itself reports its own failure.
    pub fn accept(&self) {
        let header = self.session.header();
        let mut data = JsObject::new();
        data.push_string("sessionId", &header.id);
        data.push_number("sessionFormatVersion", header.version as f64);
        data.push_number("throughSeq", self.value.through_seq as f64);
        self.session
            .append_event(DELIVERY_ACCEPTED_EVENT_TYPE, data.to_value());
    }
}

/// Incremental Session-log contributor with caller-owned upload exclusions.
///
/// Integration note: the oracle mounts this preparation as the sole provider of
/// the `dsh_session_log` field on the DeepSeek request-extension registry. The
/// registry lane's Rust port (`u089a`) currently exposes a provider interface
/// without `sessionId`/`purpose` on its request context, so the faithful
/// prepare entry point stays on this service until that seam carries them.
pub struct SessionLogDeepSeekService {
    config: Config,
    exclusions: RwLock<Vec<ExclusionEntry>>,
    next_exclusion_id: Mutex<u64>,
    tracker: Mutex<AcceptanceTracker>,
    /// Event each session's upload was last reported blocked at; a block is logged once.
    blocked_warnings: Mutex<HashMap<String, i64>>,
}

impl SessionLogDeepSeekService {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config,
            exclusions: RwLock::new(Vec::new()),
            next_exclusion_id: Mutex::new(0),
            tracker: Mutex::new(AcceptanceTracker::default()),
            blocked_warnings: Mutex::new(HashMap::new()),
        })
    }

    /// Exclude matching requests before reading or preparing their log contribution.
    /// Any matching rule suppresses both the field and its acceptance callback.
    /// With no matching rules, normal upload eligibility applies.
    pub fn register_exclusion(
        self: &Arc<Self>,
        exclude: SessionLogUploadExclusion,
    ) -> ExclusionRegistration {
        let id = {
            let mut next = self
                .next_exclusion_id
                .lock()
                .expect("exclusion id poisoned");
            let id = *next;
            *next += 1;
            id
        };
        self.exclusions
            .write()
            .expect("exclusions poisoned")
            .push(ExclusionEntry { id, exclude });
        ExclusionRegistration {
            service: Arc::clone(self),
            id,
            active: true,
        }
    }

    /// Highest confirmed sequence for this exact Session format generation,
    /// or `-1` before any accepted request.
    pub fn accepted_through(
        &self,
        session: &dyn SessionLogSource,
    ) -> Result<i64, SessionLogDeepSeekError> {
        self.tracker
            .lock()
            .expect("acceptance tracker poisoned")
            .accepted_through(session)
    }

    /// Prepare the incremental log contribution for one official DeepSeek request.
    ///
    /// Returns `Ok(None)` — no field — when the contribution is disabled, the
    /// request carries no live session, an exclusion matches, or the longest
    /// fitting prefix is empty because the next pending event alone exceeds
    /// `maxBytes` (a block logged once per blocked event per session).
    pub fn prepare(
        &self,
        request_session_id: Option<&str>,
        purpose: Option<&str>,
        sessions: &dyn SessionResolver,
    ) -> Result<Option<PreparedSessionLogUpload>, SessionLogDeepSeekError> {
        if !self.config.enabled.get() {
            return Ok(None);
        }
        let Some(session_id) = request_session_id else {
            return Ok(None);
        };
        let Some(session) = sessions.resolve(session_id) else {
            return Ok(None);
        };
        let upload = SessionLogUploadRequest {
            session_id: session.id().to_owned(),
            purpose: purpose.map(str::to_owned),
        };
        let exclusions: Vec<SessionLogUploadExclusion> = self
            .exclusions
            .read()
            .expect("exclusions poisoned")
            .iter()
            .map(|entry| entry.exclude.clone())
            .collect();
        for exclude in exclusions {
            match exclude(&upload) {
                Ok(true) => return Ok(None),
                Ok(false) => {}
                Err(message) => return Err(SessionLogDeepSeekError::ExclusionFailed(message)),
            }
        }

        let after_seq = self.accepted_through(session.as_ref())?;
        let pending = session.snapshot_events((after_seq + 1) as u64);
        let header = wire_header(session.as_ref());
        let session_format_version = header.version;

        // Field bytes without events or throughSeq digits; each candidate prefix adds its own.
        let probe =
            DeepSeekSessionLogExtension::encode(session_format_version, &header, after_seq, 0, &[]);
        let mut bytes = json_bytes(&probe.to_value()) - 1.0;
        let mut events: Vec<DeepSeekSessionLogWireEvent> = Vec::new();
        // Field bytes with the last examined event; when none fits, the first event's own field size.
        let mut candidate_bytes = 0.0_f64;
        for event in &pending {
            let wire = wire_event(event);
            let wire_bytes = json_bytes(&wire.object.to_value());
            let next = bytes + if events.is_empty() { 0.0 } else { 1.0 } + wire_bytes;
            candidate_bytes = next + seq_digit_count(event.seq);
            if candidate_bytes > self.config.max_bytes as f64 {
                break;
            }
            bytes = next;
            events.push(wire);
        }
        if events.is_empty() {
            if let Some(first) = pending.first() {
                let mut blocked = self
                    .blocked_warnings
                    .lock()
                    .expect("blocked warnings poisoned");
                if blocked.get(session.id()) != Some(&first.seq) {
                    blocked.insert(session.id().to_owned(), first.seq);
                    let seq = first.seq;
                    let id = session.id();
                    let max_bytes = self.config.max_bytes;
                    let message = if candidate_bytes.is_finite() {
                        format!(
                            "session-log-deepseek: event {seq} of session \"{id}\" needs a {}-byte \
                             dsh_session_log field, above maxBytes {max_bytes}; this session's upload stays at \
                             event {seq} until maxBytes admits it",
                            format_js_number(candidate_bytes),
                        )
                    } else {
                        format!(
                            "session-log-deepseek: event {seq} of session \"{id}\" is too large to serialize \
                             into a dsh_session_log field; this session's upload stays at event {seq}"
                        )
                    };
                    tracing::warn!("{message}");
                }
            }
            return Ok(None);
        }
        let through_seq = pending[events.len() - 1].seq;
        Ok(Some(PreparedSessionLogUpload {
            value: DeepSeekSessionLogExtension {
                session_format_version,
                session: header,
                after_seq,
                through_seq,
                events,
            },
            session,
        }))
    }
}

/// Format a byte count the way JavaScript's `String(number)` renders it:
/// plain digits for the integral values byte counts always are.
fn format_js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        (value as i64).to_string()
    } else {
        format!("{value}")
    }
}
