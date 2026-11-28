//! Rust port of `packages/experimental/tool-session-query` (unit `u080b`).
//!
//! Five model-facing session-query tools. The session-query service and tool
//! registry are cross-lane; this crate implements the complete portable
//! logic — argument validation including exact ISO 8601 sub-millisecond
//! timestamp handling with float bit manipulation, query normalization,
//! filter construction, page collection with cursor-repeat detection,
//! model-safe error sanitization, and all presentation formatting — behind
//! narrow documented facades.

use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Error types.
// ---------------------------------------------------------------------------

/// Error codes used by this package.
pub const INVALID_QUERY: &str = "SESSION_QUERY_INVALID_QUERY";
/// Filter rejection code.
pub const INVALID_FILTER: &str = "SESSION_QUERY_INVALID_FILTER";
/// Invalid cursor code.
pub const INVALID_CURSOR: &str = "SESSION_QUERY_INVALID_CURSOR";
/// Generic tool failure code.
pub const TOOL_FAILED: &str = "SESSION_QUERY_TOOL_FAILED";
/// Unauthorized target code.
pub const TOOL_UNAUTHORIZED: &str = "SESSION_QUERY_TOOL_UNAUTHORIZED";
/// Missing caller agent code.
pub const TOOL_MISSING_AGENT: &str = "SESSION_QUERY_TOOL_MISSING_AGENT";

/// A coded session-query failure, mirroring `SessionQueryError`/`HarnessError`.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionQueryError {
    /// Human-readable message.
    pub message: String,
    /// Stable machine code.
    pub code: String,
}

impl SessionQueryError {
    /// Construct one coded failure.
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }
}

impl std::fmt::Display for SessionQueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for SessionQueryError {}

fn invalid_range(name: &str, detail: &str) -> SessionQueryError {
    SessionQueryError::new(format!("session {name} range {detail}"), INVALID_FILTER)
}

/// `assertNonNegativeSafeInteger`: rejects non-integers, negatives, and
/// magnitudes beyond 2^53 - 1.
pub fn assert_non_negative_safe_integer(name: &str, value: f64) -> Result<(), SessionQueryError> {
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value > MAX_SAFE {
        return Err(SessionQueryError::new(
            format!("{name} must be a non-negative safe integer"),
            INVALID_FILTER,
        ));
    }
    Ok(())
}

/// `assertNonEmptyArray`: arrays supplied by the model must not be empty.
pub fn assert_non_empty_array<T>(name: &str, values: &[T]) -> Result<(), SessionQueryError> {
    if values.is_empty() {
        return Err(SessionQueryError::new(
            format!("{name} must contain at least one value when supplied"),
            INVALID_FILTER,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// input.ts — query normalization.
// ---------------------------------------------------------------------------

/// `normalizeQuery`: trim, collapse whitespace runs to single spaces, reject
/// empty and NUL-containing queries.
pub fn normalize_query(value: &str) -> Result<String, SessionQueryError> {
    // JS: value.trim().replace(/\s+/gu, ' ') — trim handles unicode whitespace;
    // the regex collapses remaining interior runs.
    let trimmed = value.trim();
    let mut query = String::new();
    let mut in_ws = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                query.push(' ');
                in_ws = true;
            }
        } else {
            query.push(ch);
            in_ws = false;
        }
    }
    if query.is_empty() {
        return Err(SessionQueryError::new(
            "session-search query must contain non-whitespace text",
            INVALID_QUERY,
        ));
    }
    if query.contains('\0') {
        return Err(SessionQueryError::new(
            "session-search query must not contain NUL",
            INVALID_QUERY,
        ));
    }
    Ok(query)
}

// ---------------------------------------------------------------------------
// input.ts — sequence ranges.
// ---------------------------------------------------------------------------

/// One inclusive bound pair.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range {
    /// Inclusive lower bound.
    pub from: Option<f64>,
    /// Inclusive upper bound.
    pub to: Option<f64>,
}

/// `sequenceRange`: validates safe non-negative integers and ordering.
pub fn sequence_range(from: Option<f64>, to: Option<f64>) -> Result<Range, SessionQueryError> {
    if let Some(value) = from {
        assert_non_negative_safe_integer("sequence lower bound", value)?;
    }
    if let Some(value) = to {
        assert_non_negative_safe_integer("sequence upper bound", value)?;
    }
    if let (Some(f), Some(t)) = (from, to) {
        if f > t {
            return Err(invalid_range(
                "sequence",
                "from must be less than or equal to to",
            ));
        }
    }
    Ok(Range { from, to })
}

// ---------------------------------------------------------------------------
// input.ts — ISO 8601 timestamps with sub-millisecond precision.
// ---------------------------------------------------------------------------

/// An exact parsed timestamp: the whole-millisecond instant plus canonical
/// decimal digits strictly below one millisecond (no trailing zeroes).
#[derive(Debug, Clone, PartialEq)]
pub struct ExactTimestamp {
    /// Millisecond instant as a float (matching JS Date.parse semantics).
    pub millisecond: f64,
    /// Sub-millisecond decimal digits, trailing zeroes stripped.
    pub remainder: String,
}

fn days_in_month(year: i64, month: i64) -> i64 {
    if month == 2 {
        return if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
            29
        } else {
            28
        };
    }
    if [4, 6, 9, 11].contains(&month) {
        30
    } else {
        31
    }
}

/// Days from civil epoch conversion (Howard Hinnant's algorithm), returning
/// days since 1970-01-01.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m + 9) % 12; // [0,11]
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parse an ISO 8601 timestamp requiring `Z` or a numeric offset, mirroring
/// `parseIsoTimestamp` including sub-millisecond remainder capture.
pub fn parse_iso_timestamp(name: &str, value: &str) -> Result<ExactTimestamp, SessionQueryError> {
    let invalid = || {
        invalid_range(
            name,
            "must be an ISO 8601 timestamp with Z or a numeric offset",
        )
    };
    let invalid_valid = || invalid_range(name, "must be a valid ISO 8601 timestamp");

    // Shape: YYYY-MM-DDTHH:MM[:SS[.fff...]](Z|±HH:MM)
    let bytes = value.as_bytes();
    if bytes.len() < 17 {
        return Err(invalid());
    }
    let digit = |i: usize| -> Option<i64> {
        let b = *bytes.get(i)?;
        if b.is_ascii_digit() {
            Some((b - b'0') as i64)
        } else {
            None
        }
    };
    let number = |start: usize, len: usize| -> Option<i64> {
        let mut n = 0i64;
        for i in start..start + len {
            n = n * 10 + digit(i)?;
        }
        Some(n)
    };
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || bytes.get(10) != Some(&b'T')
        || bytes.get(13) != Some(&b':')
    {
        return Err(invalid());
    }
    let year = number(0, 4).ok_or_else(invalid)?;
    let month = number(5, 2).ok_or_else(invalid)?;
    let day = number(8, 2).ok_or_else(invalid)?;
    let hour = number(11, 2).ok_or_else(invalid)?;
    let minute = number(14, 2).ok_or_else(invalid)?;

    let mut index = 16;
    let mut second = 0i64;
    let mut fraction = String::new();
    if bytes.get(index) == Some(&b':') {
        second = number(index + 1, 2).ok_or_else(invalid)?;
        index += 3;
        if bytes.get(index) == Some(&b'.') {
            index += 1;
            let start = index;
            while let Some(b) = bytes.get(index) {
                if b.is_ascii_digit() {
                    fraction.push(*b as char);
                    index += 1;
                } else {
                    break;
                }
            }
            if index == start {
                return Err(invalid());
            }
        }
    }
    // Offset: Z or ±HH:MM
    let (offset_sign, offset_hour, offset_minute) = match bytes.get(index) {
        Some(b'Z') => {
            if index + 1 != bytes.len() {
                return Err(invalid());
            }
            (0i64, 0i64, 0i64)
        }
        Some(sign @ (b'+' | b'-')) => {
            if index + 6 != bytes.len() || bytes.get(index + 3) != Some(&b':') {
                return Err(invalid());
            }
            let oh = number(index + 1, 2).ok_or_else(invalid)?;
            let om = number(index + 4, 2).ok_or_else(invalid)?;
            (if *sign == b'+' { 1 } else { -1 }, oh, om)
        }
        _ => return Err(invalid()),
    };

    if month < 1
        || month > 12
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
        || offset_hour > 23
        || offset_minute > 59
    {
        return Err(invalid_valid());
    }

    // Whole-millisecond digits: first three fraction digits padded right.
    let mut ms_digits = String::new();
    for i in 0..3 {
        ms_digits.push(fraction.chars().nth(i).unwrap_or('0'));
    }
    let millisecond_part: i64 = ms_digits.parse().unwrap_or(0);

    let days = days_from_civil(year, month, day);
    let mut epoch_ms = days as f64 * 86_400_000.0
        + hour as f64 * 3_600_000.0
        + minute as f64 * 60_000.0
        + second as f64 * 1_000.0
        + millisecond_part as f64;
    if offset_sign != 0 {
        let offset_ms = (offset_hour * 60 + offset_minute) as f64 * 60_000.0;
        epoch_ms -= offset_sign as f64 * offset_ms;
    }
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    if !epoch_ms.is_finite() || epoch_ms.abs() > MAX_SAFE {
        return Err(invalid_valid());
    }
    // Remainder: digits past the third, trailing zeroes stripped.
    let remainder: String = fraction
        .chars()
        .skip(3)
        .collect::<String>()
        .trim_end_matches('0')
        .to_string();
    Ok(ExactTimestamp {
        millisecond: epoch_ms,
        remainder,
    })
}

/// Compare exact timestamps: millisecond first, then remainder digits
/// zero-padded to equal length.
pub fn compare_timestamps(left: &ExactTimestamp, right: &ExactTimestamp) -> std::cmp::Ordering {
    if left.millisecond != right.millisecond {
        return if left.millisecond < right.millisecond {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
    }
    let length = left.remainder.len().max(right.remainder.len());
    let ld: Vec<char> = left.remainder.chars().collect();
    let rd: Vec<char> = right.remainder.chars().collect();
    for i in 0..length {
        let l = ld.get(i).copied().unwrap_or('0');
        let r = rd.get(i).copied().unwrap_or('0');
        if l != r {
            return l.cmp(&r);
        }
    }
    std::cmp::Ordering::Equal
}

/// IEEE-754 bit-manipulation float step, mirroring the TypeScript DataView
/// implementation exactly.
pub fn next_up_finite(value: f64) -> f64 {
    if value == 0.0 {
        return f64::from_bits(1); // Number.MIN_VALUE (min positive denormal)
    }
    let bits = value.to_bits();
    let next = if value > 0.0 {
        bits.wrapping_add(1)
    } else {
        bits.wrapping_sub(1)
    };
    f64::from_bits(next)
}

/// Step one representable float downward, mirroring `nextDownFinite`.
pub fn next_down_finite(value: f64) -> f64 {
    if value == 0.0 {
        return -f64::from_bits(1);
    }
    let bits = value.to_bits();
    let next = if value > 0.0 {
        bits.wrapping_sub(1)
    } else {
        bits.wrapping_add(1)
    };
    f64::from_bits(next)
}

/// Inclusive lower bound: exact millisecond, or the next float up when
/// sub-millisecond digits exist.
pub fn timestamp_lower_bound(timestamp: &ExactTimestamp) -> f64 {
    if timestamp.remainder.is_empty() {
        timestamp.millisecond
    } else {
        next_up_finite(timestamp.millisecond)
    }
}

/// Inclusive upper bound: exact millisecond, or the float just below the
/// next millisecond when sub-millisecond digits exist.
pub fn timestamp_upper_bound(timestamp: &ExactTimestamp) -> f64 {
    if timestamp.remainder.is_empty() {
        timestamp.millisecond
    } else {
        next_down_finite(timestamp.millisecond + 1.0)
    }
}

/// `timestampRange`: parse and order-check one optional bound pair.
pub fn timestamp_range(
    name: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Option<Range>, SessionQueryError> {
    if from.is_none() && to.is_none() {
        return Ok(None);
    }
    let from_ts = from
        .map(|value| parse_iso_timestamp(&format!("{name}_from"), value))
        .transpose()?;
    let to_ts = to
        .map(|value| parse_iso_timestamp(&format!("{name}_to"), value))
        .transpose()?;
    if let (Some(f), Some(t)) = (&from_ts, &to_ts) {
        if compare_timestamps(f, t) == std::cmp::Ordering::Greater {
            return Err(invalid_range(name, "from must be less than or equal to to"));
        }
    }
    Ok(Some(Range {
        from: from_ts.as_ref().map(timestamp_lower_bound),
        to: to_ts.as_ref().map(timestamp_upper_bound),
    }))
}

// ---------------------------------------------------------------------------
// input.ts — filter construction.
// ---------------------------------------------------------------------------

/// One session-result filter as the service consumes it.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionResultFilter {
    /// Session id inclusion.
    Id(Vec<String>),
    /// Creation-time range.
    CreatedAt(Range),
    /// Availability requirement.
    Availability(Vec<String>),
    /// Direct parent inclusion; `None` inside values denotes root sessions.
    Parent(Vec<Option<String>>),
    /// Working-directory scope.
    Cwd(Vec<String>),
}

/// One event-metadata filter as the service consumes it.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEventMetadataFilter {
    /// Sequence range.
    Seq(Range),
    /// Time range.
    Time(Range),
    /// Event-type inclusion.
    Type(Vec<String>),
    /// Surface inclusion.
    Surface(Vec<String>),
}

/// Loose mirror of the model arguments for session search.
#[derive(Debug, Clone, Default)]
pub struct SessionSearchArgs {
    /// Literal query.
    pub query: String,
    /// Optional session ids.
    pub session_ids: Option<Vec<String>>,
    /// Inclusive creation-time lower bound.
    pub created_at_from: Option<String>,
    /// Inclusive creation-time upper bound.
    pub created_at_to: Option<String>,
    /// Optional parent ids.
    pub parent_session_ids: Option<Vec<String>>,
    /// Include root sessions in the parent filter.
    pub include_root_sessions: Option<bool>,
    /// Availability values (`live`/`persisted`).
    pub availability: Option<Vec<String>>,
    /// Event sequence lower bound.
    pub event_seq_from: Option<f64>,
    /// Event sequence upper bound.
    pub event_seq_to: Option<f64>,
    /// Event time lower bound.
    pub event_time_from: Option<String>,
    /// Event time upper bound.
    pub event_time_to: Option<String>,
    /// Event types.
    pub event_types: Option<Vec<String>>,
    /// Event surfaces.
    pub event_surfaces: Option<Vec<String>>,
}

/// `buildSessionFilters`.
pub fn build_session_filters(
    args: &SessionSearchArgs,
) -> Result<Vec<SessionResultFilter>, SessionQueryError> {
    let mut filters = Vec::new();
    if let Some(ids) = &args.session_ids {
        assert_non_empty_array("session_ids", ids)?;
        filters.push(SessionResultFilter::Id(ids.clone()));
    }
    if let Some(range) = timestamp_range(
        "created_at",
        args.created_at_from.as_deref(),
        args.created_at_to.as_deref(),
    )? {
        filters.push(SessionResultFilter::CreatedAt(range));
    }
    if let Some(availability) = &args.availability {
        assert_non_empty_array("availability", availability)?;
        filters.push(SessionResultFilter::Availability(availability.clone()));
    }
    Ok(filters)
}

/// `materializeParentSessionIds`: validates non-empty and dedupes.
pub fn materialize_parent_session_ids(
    values: Option<&[String]>,
) -> Result<Option<Vec<String>>, SessionQueryError> {
    match values {
        None => Ok(None),
        Some(values) => {
            assert_non_empty_array("parent_session_ids", values)?;
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for value in values {
                if seen.insert(value.clone()) {
                    out.push(value.clone());
                }
            }
            Ok(Some(out))
        }
    }
}

/// Inputs for `buildEventFilters`.
#[derive(Debug, Clone, Default)]
pub struct EventFilterInput {
    /// Sequence lower bound.
    pub seq_from: Option<f64>,
    /// Sequence upper bound.
    pub seq_to: Option<f64>,
    /// Time lower bound.
    pub time_from: Option<String>,
    /// Time upper bound.
    pub time_to: Option<String>,
    /// Event types.
    pub event_types: Option<Vec<String>>,
    /// Surfaces.
    pub surfaces: Option<Vec<String>>,
}

/// `buildEventFilters`.
pub fn build_event_filters(
    input: &EventFilterInput,
) -> Result<Vec<SessionEventMetadataFilter>, SessionQueryError> {
    let mut filters = Vec::new();
    let seq = sequence_range(input.seq_from, input.seq_to)?;
    if seq.from.is_some() || seq.to.is_some() {
        filters.push(SessionEventMetadataFilter::Seq(seq));
    }
    if let Some(range) =
        timestamp_range("time", input.time_from.as_deref(), input.time_to.as_deref())?
    {
        filters.push(SessionEventMetadataFilter::Time(range));
    }
    if let Some(types) = &input.event_types {
        assert_non_empty_array("event_types", types)?;
        filters.push(SessionEventMetadataFilter::Type(types.clone()));
    }
    if let Some(surfaces) = &input.surfaces {
        assert_non_empty_array("surfaces", surfaces)?;
        filters.push(SessionEventMetadataFilter::Surface(surfaces.clone()));
    }
    Ok(filters)
}

// ---------------------------------------------------------------------------
// operations.ts — page collection.
// ---------------------------------------------------------------------------

/// The collected result of paginated search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchCollection<T> {
    /// Accepted items in page order.
    pub items: Vec<T>,
    /// Whether the result cap was reached mid-page.
    pub capped: bool,
}

/// One page shape consumed by `collect_pages`.
pub struct SearchPage<T, C> {
    /// Page items.
    pub items: Vec<T>,
    /// Continuation cursor; `None` ends paging.
    pub next_cursor: Option<C>,
}

/// `collectPages`: pull pages until exhaustion or cap, skipping unaccepted
/// items, and reject a repeated continuation cursor.
pub fn collect_pages<T, C: std::hash::Hash + Eq + Clone, F, A>(
    max_results: usize,
    mut request: F,
    mut accept: A,
) -> Result<SearchCollection<T>, SessionQueryError>
where
    F: FnMut(Option<C>) -> SearchPage<T, C>,
    A: FnMut(&T) -> bool,
{
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<C> = None;
    loop {
        let page = request(cursor.clone());
        for item in page.items {
            if !accept(&item) {
                continue;
            }
            if items.len() == max_results {
                return Ok(SearchCollection {
                    items,
                    capped: true,
                });
            }
            items.push(item);
        }
        match page.next_cursor {
            None => {
                return Ok(SearchCollection {
                    items,
                    capped: false,
                });
            }
            Some(next) => {
                if !seen.insert(next.clone()) {
                    return Err(SessionQueryError::new(
                        "session-search provider repeated a continuation cursor",
                        INVALID_CURSOR,
                    ));
                }
                cursor = Some(next);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// service-boundary.ts — model-safe error translation.
// ---------------------------------------------------------------------------

/// The safe translation table: internal service code → (model-facing code,
/// model-facing message). Codes mapping to `SESSION_QUERY_TOOL_FAILED` are
/// deliberately indistinguishable from unknown failures.
pub fn safe_session_query_failure(internal_code: &str) -> Option<(&'static str, &'static str)> {
    let entry: (&'static str, &'static str) = match internal_code {
        "SESSION_QUERY_ABORTED" => ("SESSION_QUERY_ABORTED", "session query was cancelled"),
        "SESSION_QUERY_CORRUPT_SESSION" => (
            "SESSION_QUERY_CORRUPT_SESSION",
            "session event history is corrupt",
        ),
        "SESSION_QUERY_EVENT_NOT_FOUND" => (
            "SESSION_QUERY_EVENT_NOT_FOUND",
            "session event was not found",
        ),
        "SESSION_QUERY_INDEX_FAILED" => (
            "SESSION_QUERY_INDEX_FAILED",
            "session search index is unavailable",
        ),
        "SESSION_QUERY_INVALID_CONFIG" => (
            "SESSION_QUERY_TOOL_FAILED",
            "session query operation failed",
        ),
        "SESSION_QUERY_INVALID_CURSOR" => (
            "SESSION_QUERY_INVALID_CURSOR",
            "session search continuation is invalid",
        ),
        "SESSION_QUERY_INVALID_FILTER" => (
            "SESSION_QUERY_INVALID_FILTER",
            "session query filters were rejected",
        ),
        "SESSION_QUERY_INVALID_LIMIT" => (
            "SESSION_QUERY_INVALID_LIMIT",
            "session query result limit was rejected",
        ),
        "SESSION_QUERY_INVALID_QUERY" => {
            ("SESSION_QUERY_INVALID_QUERY", "session query was rejected")
        }
        "SESSION_QUERY_INVALID_LINEAGE" => (
            "SESSION_QUERY_INVALID_LINEAGE",
            "session lineage is invalid",
        ),
        "SESSION_QUERY_INVALID_SURFACE" => (
            "SESSION_QUERY_INVALID_SURFACE",
            "session event history is invalid",
        ),
        "SESSION_QUERY_INVALID_WINDOW" => (
            "SESSION_QUERY_INVALID_WINDOW",
            "session event window is invalid",
        ),
        "SESSION_QUERY_PERSISTENCE_FAILED" => (
            "SESSION_QUERY_PERSISTENCE_FAILED",
            "session history storage is unavailable",
        ),
        "SESSION_QUERY_SEARCH_DISABLED" => (
            "SESSION_QUERY_SEARCH_DISABLED",
            "session search is disabled in this deployment",
        ),
        "SESSION_QUERY_SESSION_NOT_FOUND" => {
            ("SESSION_QUERY_SESSION_NOT_FOUND", "session was not found")
        }
        "SESSION_QUERY_STALE_CURSOR" => (
            "SESSION_QUERY_STALE_CURSOR",
            "session history changed while paging; retry the complete search call",
        ),
        "SESSION_QUERY_SOURCE_CONFLICT" => (
            "SESSION_QUERY_TOOL_FAILED",
            "session query operation failed",
        ),
        _ => return None,
    };
    Some(entry)
}

/// `sanitizeError`: map a service error to its model-safe form. Safe codes
/// pass through with generic messages; unauthorized passes through as-is;
/// everything else collapses to the generic failure.
pub fn sanitize_error(error_code: Option<&str>) -> SessionQueryError {
    if let Some(code) = error_code {
        if let Some((safe_code, message)) = safe_session_query_failure(code) {
            if safe_code != "SESSION_QUERY_TOOL_FAILED" {
                return SessionQueryError::new(message, safe_code);
            }
        }
        if code == "SESSION_QUERY_TOOL_UNAUTHORIZED" {
            return unauthorized_target();
        }
    }
    generic_failure()
}

/// `unauthorizedTarget`.
pub fn unauthorized_target() -> SessionQueryError {
    SessionQueryError::new(
        "session target is outside the caller workspace",
        TOOL_UNAUTHORIZED,
    )
}

/// The generic failure.
pub fn generic_failure() -> SessionQueryError {
    SessionQueryError::new("session query operation failed", TOOL_FAILED)
}

/// The missing-agent failure of `callerOf`.
pub fn missing_agent_error() -> SessionQueryError {
    SessionQueryError::new(
        "session query tools require an agent-bound caller",
        TOOL_MISSING_AGENT,
    )
}

/// The cross-session search unavailability failure.
pub fn no_workspace_error() -> SessionQueryError {
    SessionQueryError::new(
        "cross-session search is unavailable because the caller session has no workspace",
        TOOL_UNAUTHORIZED,
    )
}

// ---------------------------------------------------------------------------
// presentation.ts — model-facing formatting.
// ---------------------------------------------------------------------------

/// Format milliseconds since epoch as an ISO 8601 UTC string,
/// `new Date(value).toISOString()`: `YYYY-MM-DDTHH:MM:SS.sssZ`.
pub fn format_time(value: f64) -> String {
    let ms = value as i64;
    let seconds = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Joined availability text.
pub fn availability_text(live: bool, persisted: bool) -> String {
    let mut parts = Vec::new();
    if live {
        parts.push("live");
    }
    if persisted {
        parts.push("persisted");
    }
    if parts.is_empty() {
        "unavailable".to_string()
    } else {
        parts.join(", ")
    }
}

/// `seqList`.
pub fn seq_list(values: &[u64]) -> String {
    if values.is_empty() {
        "none".to_string()
    } else {
        values
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// `formatEmptySessionSearch`, verbatim.
pub const EMPTY_SESSION_SEARCH: &str = "No prior session matches found.";

/// The result-cap hint line, verbatim.
pub const CAP_HINT: &str =
    "Result cap reached. Narrow the query or add filters to find additional matches.";

/// One session-search hit projection for formatting.
#[derive(Debug, Clone)]
pub struct SessionSearchHitView {
    /// Session id.
    pub id: String,
    /// Parent session id when present.
    pub parent_session: Option<String>,
    /// Creation time in ms.
    pub created_at: f64,
    /// Live availability.
    pub live: bool,
    /// Persisted availability.
    pub persisted: bool,
    /// Best match seq.
    pub best_seq: u64,
    /// Best match type.
    pub best_type: String,
    /// Best match surface.
    pub best_surface: String,
    /// Best match time.
    pub best_time: f64,
    /// Best match snippet.
    pub best_snippet: String,
}

/// `formatSessionSearch`.
pub fn format_session_search(
    collected: &SearchCollection<SessionSearchHitView>,
    titles: &dyn Fn(&str) -> String,
    authorized_parents: &HashSet<String>,
) -> String {
    if collected.items.is_empty() {
        return EMPTY_SESSION_SEARCH.to_string();
    }
    let mut lines = vec![format!(
        "Session search results ({}):",
        collected.items.len()
    )];
    for (index, hit) in collected.items.iter().enumerate() {
        let parent = match &hit.parent_session {
            None => "root".to_string(),
            Some(id) => {
                if authorized_parents.contains(id) {
                    id.clone()
                } else {
                    "[outside workspace]".to_string()
                }
            }
        };
        let availability = availability_text(hit.live, hit.persisted);
        lines.push(String::new());
        lines.push(format!(
            "{}. Session {} — {}",
            index + 1,
            hit.id,
            titles(&hit.id)
        ));
        lines.push(format!("   Created: {}", format_time(hit.created_at)));
        lines.push(format!("   Parent: {parent}"));
        lines.push(format!("   Availability: {availability}"));
        lines.push(format!(
            "   Best match: seq {} | {} | {} | {}",
            hit.best_seq,
            hit.best_type,
            hit.best_surface,
            format_time(hit.best_time)
        ));
        lines.push(format!("   Snippet: {}", hit.best_snippet));
    }
    if collected.capped {
        lines.push(String::new());
        lines.push(CAP_HINT.to_string());
    }
    lines.join("\n")
}

/// One event-search hit projection.
#[derive(Debug, Clone)]
pub struct EventSearchHitView {
    /// Event sequence.
    pub seq: u64,
    /// Event type.
    pub type_: String,
    /// Event surface.
    pub surface: String,
    /// Event time in ms.
    pub time: f64,
    /// Match snippet.
    pub snippet: String,
}

/// `formatEventSearch`.
pub fn format_event_search(
    session_id: &str,
    title: &str,
    collected: &SearchCollection<EventSearchHitView>,
) -> String {
    let mut lines = vec![format!("Session {session_id} — {title}")];
    if collected.items.is_empty() {
        lines.push(String::new());
        lines.push("No prior event matches found.".to_string());
        return lines.join("\n");
    }
    lines.push(String::new());
    lines.push(format!("Event search results ({}):", collected.items.len()));
    for (index, hit) in collected.items.iter().enumerate() {
        lines.push(format!(
            "{}. seq {} | {} | {} | {}",
            index + 1,
            hit.seq,
            hit.type_,
            hit.surface,
            format_time(hit.time)
        ));
        lines.push(format!("   Snippet: {}", hit.snippet));
    }
    if collected.capped {
        lines.push(String::new());
        lines.push(CAP_HINT.to_string());
    }
    lines.join("\n")
}

/// One event-trace observation projection.
#[derive(Debug, Clone)]
pub struct EventTraceView {
    /// Target seq.
    pub target_seq: u64,
    /// Target type.
    pub target_type: String,
    /// Target surface.
    pub target_surface: String,
    /// Target time.
    pub target_time: f64,
    /// Replacing seq when replaced.
    pub replaced_by: Option<u64>,
    /// Full replacement chain.
    pub replacement_chain: Vec<u64>,
    /// Events the target replaced.
    pub replaced_event_seqs: Vec<u64>,
    /// Direct source citations.
    pub source_event_seqs: Vec<u64>,
    /// Direct derived events.
    pub derived_event_seqs: Vec<u64>,
}

/// `formatEventTrace`.
pub fn format_event_trace(session_id: &str, title: &str, trace: &EventTraceView) -> String {
    [
        format!("Session {session_id} — {title}"),
        format!(
            "Target: seq {} | {} | {} | {}",
            trace.target_seq,
            trace.target_type,
            trace.target_surface,
            format_time(trace.target_time)
        ),
        format!(
            "Replaced by: {}",
            trace
                .replaced_by
                .map(|s| s.to_string())
                .unwrap_or_else(|| "none".into())
        ),
        format!("Replacement chain: {}", seq_list(&trace.replacement_chain)),
        format!(
            "Events replaced by target: {}",
            seq_list(&trace.replaced_event_seqs)
        ),
        format!(
            "Events cited directly as sources: {}",
            seq_list(&trace.source_event_seqs)
        ),
        format!(
            "Direct derived events: {}",
            seq_list(&trace.derived_event_seqs)
        ),
    ]
    .join("\n")
}

/// One neighbor event line of `formatEventRead` (`formatNeighbor`).
pub fn format_neighbor(seq: u64, type_: &str, time: f64, text: &str) -> String {
    let base = format!("- seq {seq} | {type_} | {}", format_time(time));
    if text.is_empty() {
        format!("{base} | (no semantic text)")
    } else {
        format!("{base}\n  {}", text.replace('\n', "\n  "))
    }
}

/// `formatEventRead`: target JSON plus before/after neighbor sections.
pub fn format_event_read(
    session_id: &str,
    title: &str,
    target_seq: u64,
    target_json: &str,
    before: &[(u64, String, f64, String)],
    after: &[(u64, String, f64, String)],
) -> String {
    let mut lines = vec![
        format!("Session {session_id} — {title}"),
        format!("Target event seq {target_seq}:"),
        "```json".to_string(),
        target_json.to_string(),
        "```".to_string(),
    ];
    if !before.is_empty() {
        lines.push(String::new());
        lines.push("Before:".to_string());
        for (seq, type_, time, text) in before {
            lines.push(format_neighbor(*seq, type_, *time, text));
        }
    }
    if !after.is_empty() {
        lines.push(String::new());
        lines.push("After:".to_string());
        for (seq, type_, time, text) in after {
            lines.push(format_neighbor(*seq, type_, *time, text));
        }
    }
    lines.join("\n")
}

/// `formatSessionTrace` lineage section lines (target header lines are
/// produced by the caller since they need the full trace record).
pub fn format_trace_ancestors(
    ancestors: &[(String, String, f64, bool, bool)],
    ancestor_boundary: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    if ancestors.is_empty() && !ancestor_boundary {
        lines.push("- none (target is a root session)".to_string());
    }
    for (id, title, created_at, live, persisted) in ancestors {
        lines.push(format!(
            "- {id} — {title} | {} | {}",
            format_time(*created_at),
            availability_text(*live, *persisted)
        ));
    }
    if ancestor_boundary {
        lines.push("- [outside workspace boundary]".to_string());
    }
    lines
}

// ---------------------------------------------------------------------------
// operations.ts — self-session step capping.
// ---------------------------------------------------------------------------

/// Cap the sequence range when the target is the caller's own session:
/// events at or after the current step start are invisible. `None` (no step
/// started yet) caps the range to a degenerate `to` the filter validation
/// rejects — the loop never runs tools outside a step.
pub fn cap_self_session_range(range: &mut Range, last_step_start_seq: Option<f64>) {
    let cap = last_step_start_seq.unwrap_or(0.0) - 1.0;
    range.to = Some(range.to.map_or(cap, |to| to.min(cap)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_normalization_trims_collapses_and_rejects() {
        assert_eq!(normalize_query("  hello   world  ").unwrap(), "hello world");
        assert!(normalize_query("   ").is_err());
        assert!(normalize_query("").is_err());
        let nul = normalize_query("a\0b").expect_err("nul");
        assert!(nul.message.contains("NUL"));
    }

    #[test]
    fn sequence_ranges_validate_ordering_and_integers() {
        assert!(sequence_range(Some(1.0), Some(5.0)).is_ok());
        assert!(sequence_range(Some(5.0), Some(1.0)).is_err());
        assert!(sequence_range(Some(-1.0), None).is_err());
        assert!(sequence_range(Some(1.5), None).is_err());
        assert!(sequence_range(Some(f64::NAN), None).is_err());
        assert!(sequence_range(Some(9_007_199_254_740_991.0), None).is_ok());
        assert!(sequence_range(Some(9_007_199_254_740_992.0), None).is_err());
    }

    #[test]
    fn iso_timestamps_parse_with_offsets_and_fractions() {
        let ts = parse_iso_timestamp("time_from", "2024-01-15T10:30:00Z").unwrap();
        assert_eq!(ts.millisecond, 1_705_314_600_000.0);
        assert_eq!(ts.remainder, "");
        let offset = parse_iso_timestamp("t", "2024-01-15T10:30:00+02:00").unwrap();
        assert_eq!(offset.millisecond, 1_705_314_600_000.0 - 7_200_000.0);
        let negative = parse_iso_timestamp("t", "2024-01-15T10:30:00-05:30").unwrap();
        assert_eq!(negative.millisecond, 1_705_314_600_000.0 + 19_800_000.0);
        let frac = parse_iso_timestamp("t", "2024-01-15T10:30:00.123456Z").unwrap();
        assert_eq!(frac.millisecond, 1_705_314_600_123.0);
        assert_eq!(frac.remainder, "456");
        let trailing = parse_iso_timestamp("t", "2024-01-15T10:30:00.1234000Z").unwrap();
        assert_eq!(trailing.remainder, "4");
    }

    #[test]
    fn iso_timestamps_reject_invalid_shapes() {
        assert!(parse_iso_timestamp("t", "2024-01-15").is_err());
        assert!(parse_iso_timestamp("t", "2024-13-15T10:30:00Z").is_err());
        assert!(parse_iso_timestamp("t", "2024-02-30T10:30:00Z").is_err());
        assert!(parse_iso_timestamp("t", "2024-01-15T25:30:00Z").is_err());
        assert!(parse_iso_timestamp("t", "2024-01-15T10:30:00").is_err()); // no offset
        // Leap year validity.
        assert!(parse_iso_timestamp("t", "2024-02-29T10:30:00Z").is_ok());
        assert!(parse_iso_timestamp("t", "2023-02-29T10:30:00Z").is_err());
        assert!(parse_iso_timestamp("t", "2000-02-29T10:30:00Z").is_ok());
        assert!(parse_iso_timestamp("t", "1900-02-29T10:30:00Z").is_err());
    }

    #[test]
    fn submillisecond_bounds_step_floats() {
        let ts = parse_iso_timestamp("t", "2024-01-15T10:30:00.1235Z").unwrap();
        let lower = timestamp_lower_bound(&ts);
        assert!(lower > ts.millisecond);
        let upper = timestamp_upper_bound(&ts);
        assert!(upper < ts.millisecond + 1.0);
        assert!(upper > ts.millisecond);
        // Exact millisecond: no stepping.
        let exact = parse_iso_timestamp("t", "2024-01-15T10:30:00.123Z").unwrap();
        assert_eq!(timestamp_lower_bound(&exact), exact.millisecond);
        assert_eq!(timestamp_upper_bound(&exact), exact.millisecond);
    }

    #[test]
    fn float_steps_match_ieee_bit_semantics() {
        assert_eq!(next_up_finite(0.0), f64::from_bits(1));
        assert_eq!(next_down_finite(0.0), -f64::from_bits(1));
        assert!(next_up_finite(1.0) > 1.0);
        assert!(next_down_finite(1.0) < 1.0);
        assert_eq!(next_up_finite(1.0), f64::from_bits(1.0f64.to_bits() + 1));
        // Negative numbers step away from zero going up in value.
        assert!(next_up_finite(-1.0) > -1.0);
    }

    #[test]
    fn timestamp_range_validates_ordering_with_remainders() {
        assert!(
            timestamp_range(
                "time",
                Some("2024-01-15T10:30:00Z"),
                Some("2024-01-15T10:30:01Z")
            )
            .unwrap()
            .is_some()
        );
        assert!(
            timestamp_range(
                "time",
                Some("2024-01-15T10:30:01Z"),
                Some("2024-01-15T10:30:00Z")
            )
            .is_err()
        );
        // Same millisecond, remainder decides.
        assert!(
            timestamp_range(
                "time",
                Some("2024-01-15T10:30:00.1234Z"),
                Some("2024-01-15T10:30:00.1235Z")
            )
            .is_ok()
        );
        assert!(
            timestamp_range(
                "time",
                Some("2024-01-15T10:30:00.1235Z"),
                Some("2024-01-15T10:30:00.1234Z")
            )
            .is_err()
        );
        assert!(timestamp_range("time", None, None).unwrap().is_none());
    }

    #[test]
    fn filters_reject_empty_arrays() {
        let args = SessionSearchArgs {
            session_ids: Some(vec![]),
            ..Default::default()
        };
        assert!(build_session_filters(&args).is_err());
        let input = EventFilterInput {
            event_types: Some(vec![]),
            ..Default::default()
        };
        assert!(build_event_filters(&input).is_err());
    }

    #[test]
    fn parent_ids_dedupe_preserving_order() {
        let values = vec!["a".to_string(), "b".to_string(), "a".to_string()];
        let out = materialize_parent_session_ids(Some(&values))
            .unwrap()
            .unwrap();
        assert_eq!(out, vec!["a", "b"]);
    }

    #[test]
    fn collect_pages_caps_and_detects_cursor_repeats() {
        let mut calls = 0;
        let result = collect_pages(
            2,
            |_cursor| {
                calls += 1;
                SearchPage {
                    items: vec![1, 2, 3],
                    next_cursor: None::<u64>,
                }
            },
            |_| true,
        )
        .unwrap();
        assert_eq!(result.items, vec![1, 2]);
        assert!(result.capped);

        // Cursor repetition is an error.
        let result = collect_pages(
            100,
            |_cursor: Option<u64>| SearchPage {
                items: vec![1],
                next_cursor: Some(7u64),
            },
            |_| true,
        );
        let error = result.expect_err("repeated cursor");
        assert_eq!(error.code, INVALID_CURSOR);

        // Unaccepted items do not count against the cap.
        let result = collect_pages(
            1,
            |_cursor| SearchPage {
                items: vec![1, 2],
                next_cursor: None::<u64>,
            },
            |item| *item == 2,
        )
        .unwrap();
        assert_eq!(result.items, vec![2]);
    }

    #[test]
    fn sanitize_error_translates_only_safe_codes() {
        let safe = sanitize_error(Some("SESSION_QUERY_SESSION_NOT_FOUND"));
        assert_eq!(safe.code, "SESSION_QUERY_SESSION_NOT_FOUND");
        assert_eq!(safe.message, "session was not found");
        // Deliberately-generic entries collapse.
        let conflicted = sanitize_error(Some("SESSION_QUERY_SOURCE_CONFLICT"));
        assert_eq!(conflicted.code, TOOL_FAILED);
        // Unknown codes collapse.
        assert_eq!(sanitize_error(Some("WHATEVER")).code, TOOL_FAILED);
        assert_eq!(sanitize_error(None).code, TOOL_FAILED);
        // Unauthorized passes through distinctly.
        assert_eq!(
            sanitize_error(Some(TOOL_UNAUTHORIZED)).code,
            TOOL_UNAUTHORIZED
        );
    }

    #[test]
    fn format_time_matches_iso_string() {
        assert_eq!(format_time(1_705_314_600_000.0), "2024-01-15T10:30:00.000Z");
        assert_eq!(format_time(0.0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn session_search_formatting_matches_the_contract() {
        let hit = SessionSearchHitView {
            id: "s1".into(),
            parent_session: Some("p1".into()),
            created_at: 1_705_314_600_000.0,
            live: true,
            persisted: false,
            best_seq: 7,
            best_type: "message".into(),
            best_surface: "current".into(),
            best_time: 1_705_314_600_000.0,
            best_snippet: "hello".into(),
        };
        let collected = SearchCollection {
            items: vec![hit],
            capped: true,
        };
        let titles = |_: &str| "A title".to_string();
        let mut parents = HashSet::new();
        parents.insert("p1".to_string());
        let text = format_session_search(&collected, &titles, &parents);
        assert!(text.starts_with("Session search results (1):"));
        assert!(text.contains("1. Session s1 — A title"));
        assert!(text.contains("   Parent: p1"));
        assert!(text.contains("   Availability: live"));
        assert!(
            text.contains("   Best match: seq 7 | message | current | 2024-01-15T10:30:00.000Z")
        );
        assert!(text.ends_with(CAP_HINT));
        // Unauthorized parent.
        let text = format_session_search(&collected, &titles, &HashSet::new());
        assert!(text.contains("   Parent: [outside workspace]"));
        // Empty.
        let empty: SearchCollection<SessionSearchHitView> = SearchCollection {
            items: vec![],
            capped: false,
        };
        assert_eq!(
            format_session_search(&empty, &titles, &parents),
            EMPTY_SESSION_SEARCH
        );
    }

    #[test]
    fn event_search_and_trace_formatting() {
        let hit = EventSearchHitView {
            seq: 3,
            type_: "message".into(),
            surface: "current".into(),
            time: 0.0,
            snippet: "snip".into(),
        };
        let collected = SearchCollection {
            items: vec![hit],
            capped: false,
        };
        let text = format_event_search("s1", "T", &collected);
        assert!(text.contains("1. seq 3 | message | current | 1970-01-01T00:00:00.000Z"));
        let empty: SearchCollection<EventSearchHitView> = SearchCollection {
            items: vec![],
            capped: false,
        };
        assert!(format_event_search("s1", "T", &empty).contains("No prior event matches found."));

        let trace = EventTraceView {
            target_seq: 5,
            target_type: "compaction".into(),
            target_surface: "current".into(),
            target_time: 0.0,
            replaced_by: None,
            replacement_chain: vec![],
            replaced_event_seqs: vec![1, 2],
            source_event_seqs: vec![],
            derived_event_seqs: vec![9],
        };
        let text = format_event_trace("s1", "T", &trace);
        assert!(text.contains("Target: seq 5 | compaction | current"));
        assert!(text.contains("Replaced by: none"));
        assert!(text.contains("Replacement chain: none"));
        assert!(text.contains("Events replaced by target: 1, 2"));
        assert!(text.contains("Direct derived events: 9"));
    }

    #[test]
    fn neighbor_formatting_indents_multiline_text() {
        let line = format_neighbor(3, "message", 0.0, "line1\nline2");
        assert!(line.starts_with("- seq 3 | message | 1970-01-01T00:00:00.000Z\n  line1\n  line2"));
        assert!(format_neighbor(3, "x", 0.0, "").ends_with("| (no semantic text)"));
    }

    #[test]
    fn self_session_capping_uses_step_boundary() {
        let mut range = Range {
            from: Some(0.0),
            to: Some(100.0),
        };
        cap_self_session_range(&mut range, Some(50.0));
        assert_eq!(range.to, Some(49.0));
        // No step yet: degenerate cap.
        let mut range = Range {
            from: None,
            to: None,
        };
        cap_self_session_range(&mut range, None);
        assert_eq!(range.to, Some(-1.0));
    }
}
