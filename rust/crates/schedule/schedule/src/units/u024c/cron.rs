//! Strict five-field Cron parsing and bounded, zone-aware occurrence arithmetic.
//!
//! Rust port of `packages/util/time/src/cron.ts` together with the instant and
//! local-calendar vocabulary of `instant.ts` that the schedule client needs.
//! The dialect, canonicalization, Vixie `DOM_STAR`/`DOW_STAR` day semantics and
//! the 400-year search horizon are preserved exactly; timezone arithmetic uses
//! the bundled IANA database through `jiff` in the same way the oracle uses
//! `Temporal` (gaps answer no instant, overlaps resolve to the earlier one).

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use std::fmt;

/// Inclusive lower epoch-millisecond bound of a four-digit-year RFC 3339 UTC instant.
pub const MIN_FOUR_DIGIT_YEAR_MS: i64 = -62_135_596_800_000;
/// Inclusive upper epoch-millisecond bound of a four-digit-year RFC 3339 UTC instant.
pub const MAX_FOUR_DIGIT_YEAR_MS: i64 = 253_402_300_799_999;

/// Gregorian calendar repetition bounds both forward and backward searches.
pub const CRON_SEARCH_HORIZON_YEARS: i32 = 400;

/// Whether an epoch is representable as a canonical four-digit-year RFC 3339 UTC instant.
pub fn is_four_digit_year_instant(epoch: i64) -> bool {
    (MIN_FOUR_DIGIT_YEAR_MS..=MAX_FOUR_DIGIT_YEAR_MS).contains(&epoch)
}

/// Format one epoch as the canonical four-digit-year RFC 3339 UTC instant with
/// mandatory milliseconds, or `undefined`'s analogue `None` when unrepresentable.
pub fn format_four_digit_year_instant(epoch: i64) -> Option<String> {
    if !is_four_digit_year_instant(epoch) {
        return None;
    }
    let ts = jiff::Timestamp::from_millisecond(epoch).ok()?;
    let dt = ts.to_zoned_datetime(TimeZone::UTC).datetime();
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
        dt.millisecond()
    ))
}

/// Parse a canonical RFC 3339 UTC instant (`YYYY-MM-DDTHH:mm:ss.sssZ`) or an
/// offset instant into epoch milliseconds. Lenient like `Date.parse` is not:
/// the schedule client only feeds canonical stored text or validated input.
pub fn parse_instant_ms(value: &str) -> Option<i64> {
    let ts: jiff::Timestamp = value.parse().ok()?;
    let ms = ts.as_millisecond();
    if is_four_digit_year_instant(ms) {
        Some(ms)
    } else {
        None
    }
}

/// Lenient instant parsing for comparisons: Date.parse semantics on canonical
/// stored text; out-of-range or malformed text compares as `i64::MIN` so a
/// missing floor never wins a later-than comparison.
pub fn parse_instant_ms_lenient(value: &str) -> i64 {
    parse_instant_ms(value).unwrap_or(i64::MIN)
}

/// Exact calendar fields of one local wall-clock value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalCalendarTime {
    pub year: i32,
    pub month: i8,
    pub day: i8,
    pub hour: i8,
    pub minute: i8,
    pub second: i8,
    pub millisecond: i16,
}

impl LocalCalendarTime {
    fn datetime(self) -> Option<DateTime> {
        DateTime::new(
            self.year as i16,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            i32::from(self.millisecond) * 1_000_000,
        )
        .ok()
    }
}

/// Strict browser-zone profile: UTC or an IANA Area/Location-style identifier.
fn area_location_shape(value: &str) -> bool {
    if value == "UTC" {
        return true;
    }
    let mut segments = value.split('/');
    let first = segments.next().unwrap_or("");
    let valid = |segment: &str| {
        !segment.is_empty()
            && segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-'))
    };
    first
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && valid(first)
        && segments.next().is_some()
        && value[first.len() + 1..]
            .split('/')
            .all(|segment| valid(segment))
}

/// Why one IANA zone selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZoneRejection {
    Blank,
    Padded,
    NotAreaLocation,
    Unsupported,
    NotCanonicalShape,
}

/// Validate and canonicalize one raw IANA zone selector.
///
/// The oracle canonicalizes through ICU, which resolves aliases to their
/// platform-canonical name; `jiff` accepts the same IANA names and links.
pub fn canonicalize_time_zone(value: &str) -> Result<String, TimeZoneRejection> {
    if value.is_empty() {
        return Err(TimeZoneRejection::Blank);
    }
    if value.trim() != value {
        return Err(TimeZoneRejection::Padded);
    }
    if !area_location_shape(value) {
        return Err(TimeZoneRejection::NotAreaLocation);
    }
    match TimeZone::get(value) {
        Ok(zone) => {
            let name = zone.iana_name().unwrap_or(value).to_owned();
            // jiff reports the lookup key's canonical target when the tzdb
            // knows the alias; an unmatched shape is still refused.
            if name != "UTC" && !area_location_shape(&name) {
                return Err(TimeZoneRejection::NotCanonicalShape);
            }
            Ok(name)
        }
        Err(_) => Err(TimeZoneRejection::Unsupported),
    }
}

/// Resolve one local wall-clock value in an explicit zone.
///
/// A value inside a forward transition's gap does not exist, so it answers
/// `None`; a value inside an overlap resolves to the earlier instant, the same
/// choice the maintained `Temporal` implementation makes.
pub fn resolve_local_instant(local: DateTime, zone: &TimeZone) -> Option<i64> {
    use jiff::tz::AmbiguousOffset;
    let ambiguous = zone.to_ambiguous_timestamp(local);
    match ambiguous.offset() {
        AmbiguousOffset::Gap { .. } => None,
        AmbiguousOffset::Unambiguous { .. } | AmbiguousOffset::Fold { .. } => {
            ambiguous.earlier().ok().map(|ts| ts.as_millisecond())
        }
    }
}

/// An input-validation failure carrying the oracle's stable diagnostic text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurrenceInputError {
    pub category: &'static str,
    pub message: String,
}

impl fmt::Display for RecurrenceInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RecurrenceInputError {}

fn syntax(message: impl Into<String>) -> RecurrenceInputError {
    RecurrenceInputError {
        category: "syntax",
        message: message.into(),
    }
}

/// Field bounds of the supported five-field cron dialect, in evaluation order.
#[derive(Clone, Copy)]
struct CronFieldSpec {
    name: &'static str,
    min: i32,
    max: i32,
    canonical_max: i32,
}

const CRON_FIELDS: [CronFieldSpec; 5] = [
    CronFieldSpec {
        name: "minute",
        min: 0,
        max: 59,
        canonical_max: 59,
    },
    CronFieldSpec {
        name: "hour",
        min: 0,
        max: 23,
        canonical_max: 23,
    },
    CronFieldSpec {
        name: "day-of-month",
        min: 1,
        max: 31,
        canonical_max: 31,
    },
    CronFieldSpec {
        name: "month",
        min: 1,
        max: 12,
        canonical_max: 12,
    },
    CronFieldSpec {
        name: "day-of-week",
        min: 0,
        max: 7,
        canonical_max: 6,
    },
];

fn invalid_cron_field(spec: &CronFieldSpec, element: &str) -> RecurrenceInputError {
    syntax(format!(
        "cron.expression {} field element {:?} must be *, a value, a-b, */n, a-b/n, \
         or a comma-separated list of those.",
        spec.name, element
    ))
}

fn cron_field_value(text: &str, spec: &CronFieldSpec) -> Result<i32, RecurrenceInputError> {
    let value: i32 = text.parse().map_err(|_| {
        syntax(format!(
            "cron.expression {} field value {} is outside {}-{}.",
            spec.name, text, spec.min, spec.max
        ))
    })?;
    if value < spec.min || value > spec.max {
        return Err(syntax(format!(
            "cron.expression {} field value {} is outside {}-{}.",
            spec.name, text, spec.min, spec.max
        )));
    }
    Ok(value)
}

fn cron_field_step(text: &str, spec: &CronFieldSpec) -> Result<i32, RecurrenceInputError> {
    let step: i32 = text.parse().map_err(|_| {
        syntax(format!(
            "cron.expression {} field step must be a positive integer.",
            spec.name
        ))
    })?;
    if step < 1 {
        return Err(syntax(format!(
            "cron.expression {} field step must be a positive integer.",
            spec.name
        )));
    }
    Ok(step)
}

/// Expand one comma-separated cron field into its matched value set.
fn cron_field_values(raw: &str, spec: &CronFieldSpec) -> Result<Vec<i32>, RecurrenceInputError> {
    let mut matched = std::collections::BTreeSet::new();
    for element in raw.split(',') {
        if element.is_empty() {
            return Err(syntax(format!(
                "cron.expression {} field must not contain an empty list element.",
                spec.name
            )));
        }
        if element == "*" {
            for value in spec.min..=spec.max {
                matched.insert(value);
            }
            continue;
        }
        if let Some(step_text) = element.strip_prefix("*/") {
            if step_text.is_empty() || !step_text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid_cron_field(spec, element));
            }
            let step = cron_field_step(step_text, spec)?;
            let mut value = spec.min;
            while value <= spec.max {
                matched.insert(value);
                value += step;
            }
            continue;
        }
        // `a`, `a-b`, `a-b/n`
        let bytes_are_digits =
            |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let (range_part, step_part) = match element.split_once('/') {
            Some((range, step)) => (range, Some(step)),
            None => (element, None),
        };
        let (start_text, end_text) = match range_part.split_once('-') {
            Some((start, end)) => (start, Some(end)),
            None => (range_part, None),
        };
        if !bytes_are_digits(start_text) {
            return Err(invalid_cron_field(spec, element));
        }
        if let Some(end) = end_text {
            if !bytes_are_digits(end) {
                return Err(invalid_cron_field(spec, element));
            }
        }
        if let Some(step) = step_part {
            if !bytes_are_digits(step) {
                return Err(invalid_cron_field(spec, element));
            }
        }
        let start = cron_field_value(start_text, spec)?;
        match end_text {
            None => {
                if step_part.is_some() {
                    return Err(invalid_cron_field(spec, element));
                }
                matched.insert(start);
            }
            Some(end) => {
                let last = cron_field_value(end, spec)?;
                if start > last {
                    return Err(syntax(format!(
                        "cron.expression {} field range {}-{} is inverted.",
                        spec.name, start, last
                    )));
                }
                let step = match step_part {
                    None => 1,
                    Some(text) => cron_field_step(text, spec)?,
                };
                let mut value = start;
                while value <= last {
                    matched.insert(value);
                    value += step;
                }
            }
        }
    }
    // Fold the canonical maximum: Sunday 7 onto 0.
    let folded: Vec<i32> = matched
        .into_iter()
        .map(|value| {
            if spec.canonical_max != spec.max && value == spec.max {
                spec.min
            } else {
                value
            }
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(folded)
}

/// Encode one matched value set as the shortest equivalent comma-separated cron
/// field, never spelled with a leading `*`.
fn encode_cron_field(values: &[i32]) -> String {
    let first = values[0];
    if values.len() == 1 {
        return first.to_string();
    }
    let last = values[values.len() - 1];
    let step = values[1] - first;
    let uniform = values.windows(2).all(|pair| pair[1] - pair[0] == step);
    if uniform {
        if step == 1 {
            return format!("{first}-{last}");
        }
        return format!("{first}-{last}/{step}");
    }
    let mut parts: Vec<String> = Vec::new();
    let mut run_start = first;
    for index in 1..values.len() {
        let current = values[index];
        let previous = values[index - 1];
        if current == previous + 1 {
            continue;
        }
        parts.push(if run_start == previous {
            run_start.to_string()
        } else {
            format!("{run_start}-{previous}")
        });
        run_start = current;
    }
    let final_value = values[values.len() - 1];
    parts.push(if run_start == final_value {
        run_start.to_string()
    } else {
        format!("{run_start}-{final_value}")
    });
    parts.join(",")
}

/// One uniform walk from a field's minimum, folded exactly as a parsed field folds.
fn star_walk(spec: &CronFieldSpec, step: i32) -> Vec<i32> {
    let mut walked = std::collections::BTreeSet::new();
    let mut value = spec.min;
    while value <= spec.max {
        walked.insert(if spec.canonical_max != spec.max && value == spec.max {
            spec.min
        } else {
            value
        });
        value += step;
    }
    walked.into_iter().collect()
}

/// Canonical spelling of a field whose text started with `*`: the bare star for
/// every value, otherwise the widest star-step walk plus remaining values.
fn encode_star_cron_field(values: &[i32], spec: &CronFieldSpec) -> String {
    if values.len() as i32 == spec.canonical_max - spec.min + 1 {
        return "*".to_owned();
    }
    let present: std::collections::BTreeSet<i32> = values.iter().copied().collect();
    let mut best_step = 0;
    let mut best_walk: Vec<i32> = Vec::new();
    for step in 1..=(spec.max - spec.min + 1) {
        let walk = star_walk(spec, step);
        if walk.len() > best_walk.len() && walk.iter().all(|value| present.contains(value)) {
            best_step = step;
            best_walk = walk;
        }
    }
    debug_assert!(best_step > 0, "the widest step yields at least the minimum");
    let walked: std::collections::BTreeSet<i32> = best_walk.into_iter().collect();
    let remaining: Vec<i32> = values
        .iter()
        .copied()
        .filter(|value| !walked.contains(value))
        .collect();
    let walk_text = format!("*/{best_step}");
    if remaining.is_empty() {
        walk_text
    } else {
        format!("{},{}", walk_text, encode_cron_field(&remaining))
    }
}

struct ParsedCronField {
    values: Vec<i32>,
    canonical: String,
    star: bool,
}

fn parse_cron_field(
    raw: &str,
    spec: &CronFieldSpec,
) -> Result<ParsedCronField, RecurrenceInputError> {
    let values = cron_field_values(raw, spec)?;
    let star = raw.starts_with('*');
    let canonical = if star {
        encode_star_cron_field(&values, spec)
    } else {
        encode_cron_field(&values)
    };
    Ok(ParsedCronField {
        values,
        canonical,
        star,
    })
}

/// Parsed five-field cron rule: canonical text plus every field's matched values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronFields {
    /// Canonical expression stored in the durable record.
    pub expression: String,
    /// Unique ascending matched minutes.
    pub minutes: Vec<i32>,
    /// Unique ascending matched hours.
    pub hours: Vec<i32>,
    /// Unique ascending matched days of the month.
    pub days_of_month: Vec<i32>,
    /// Unique ascending matched months.
    pub months: Vec<i32>,
    /// Unique ascending matched cron weekdays, Sunday 0 through Saturday 6.
    pub days_of_week: Vec<i32>,
    /// Whether the day-of-month field text starts with `*` (Vixie `DOM_STAR`).
    pub day_of_month_star: bool,
    /// Whether the day-of-week field text starts with `*` (Vixie `DOW_STAR`).
    pub day_of_week_star: bool,
}

/// Parse and canonicalize one strict five-field cron expression.
pub fn parse_cron_fields(expression: &str) -> Result<CronFields, RecurrenceInputError> {
    if expression.is_empty() || expression.trim() != expression {
        return Err(syntax(
            "cron.expression must be a non-empty trimmed string.",
        ));
    }
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(syntax(
            "cron.expression must contain exactly five whitespace-separated fields: \
             minute hour day-of-month month day-of-week.",
        ));
    }
    let mut parsed: Vec<ParsedCronField> = Vec::with_capacity(5);
    for (index, field) in fields.iter().enumerate() {
        parsed.push(parse_cron_field(field, &CRON_FIELDS[index])?);
    }
    let expression = parsed
        .iter()
        .map(|field| field.canonical.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(CronFields {
        expression,
        minutes: std::mem::take(&mut parsed[0].values),
        hours: std::mem::take(&mut parsed[1].values),
        days_of_month: std::mem::take(&mut parsed[2].values),
        months: std::mem::take(&mut parsed[3].values),
        days_of_week: std::mem::take(&mut parsed[4].values),
        day_of_month_star: parsed[2].star,
        day_of_week_star: parsed[4].star,
    })
}

/// Whether one local date matches the rule under Vixie day semantics.
///
/// When either field text starts with `*`, a local date must satisfy BOTH
/// fields; only when neither does does either field matching suffice.
fn cron_date_match(parsed: &CronFields, date: Date) -> bool {
    let month = date.month() as i32;
    if !parsed.months.contains(&month) {
        return false;
    }
    let dom = parsed.days_of_month.contains(&(date.day() as i32));
    // jiff: Monday 1 .. Sunday 7 (ISO); cron wants Sunday 0 .. Saturday 6.
    let dow = parsed.days_of_week.contains(&cron_weekday_of(date));
    let dom_restricted = !parsed.day_of_month_star;
    let dow_restricted = !parsed.day_of_week_star;
    if dom_restricted && dow_restricted {
        dom || dow
    } else {
        dom && dow
    }
}

/// Cron weekday (Sunday 0 .. Saturday 6) of one local date.
fn cron_weekday_of(date: Date) -> i32 {
    i32::from((date.weekday().to_monday_zero_offset() + 1) % 7)
}

/// Enumerate local minutes of day in forward or reverse order.
fn cron_times(parsed: &CronFields, reverse: bool) -> Vec<i32> {
    let mut out = Vec::new();
    let hours: Vec<i32> = if reverse {
        parsed.hours.iter().rev().copied().collect()
    } else {
        parsed.hours.clone()
    };
    let minutes: Vec<i32> = if reverse {
        parsed.minutes.iter().rev().copied().collect()
    } else {
        parsed.minutes.clone()
    };
    for hour in hours {
        for minute in &minutes {
            out.push(hour * 60 + minute);
        }
    }
    out
}

#[allow(dead_code)]
fn date_in_zone(epoch_ms: i64, zone: &TimeZone) -> Date {
    jiff::Timestamp::from_millisecond(epoch_ms)
        .map(|ts| ts.to_zoned_datetime(zone.clone()).date())
        .unwrap_or_else(|_| Date::constant(1970, 1, 1))
}

fn zoned_in_zone(epoch_ms: i64, zone: &TimeZone) -> Option<jiff::ZonedDateTime> {
    jiff::Timestamp::from_millisecond(epoch_ms)
        .ok()
        .map(|ts| ts.to_zoned_datetime(zone.clone()))
}

fn local_datetime(date: Date, minute_of_day: i32) -> Option<DateTime> {
    DateTime::new(
        date.year(),
        date.month(),
        date.day(),
        (minute_of_day / 60) as i8,
        (minute_of_day % 60) as i8,
        0,
        0,
    )
    .ok()
}

/// Find the first strictly future cron occurrence without leaving the
/// four-digit UTC year range, bounded by the 400-year horizon.
fn next_cron_target(parsed: &CronFields, zone: &TimeZone, floor: i64) -> Option<i64> {
    let months: std::collections::BTreeSet<i32> = parsed.months.iter().copied().collect();
    let local_floor = zoned_in_zone(floor, zone)?;
    let first_date = local_floor.date();
    let mut date = first_date;
    let floor_minute = local_floor.hour() as i32 * 60 + local_floor.minute() as i32;
    // The oracle adds one day to the maximum four-digit date, which only
    // Temporal's wider calendar range can represent; candidates on it would
    // exceed the four-digit instant ceiling anyway, so the maximum
    // representable date is the same inclusive bound.
    let ceiling = Date::MAX;
    let horizon = date
        .checked_add(jiff::Span::new().years(CRON_SEARCH_HORIZON_YEARS as i64))
        .ok()?;
    let last_date = if horizon < ceiling { horizon } else { ceiling };
    let times = cron_times(parsed, false);
    while date <= last_date {
        if !months.contains(&(date.month() as i32)) {
            date = date
                .checked_add(jiff::Span::new().months(1))
                .ok()?
                .first_of_month();
            continue;
        }
        if cron_date_match(parsed, date) {
            for &minute in &times {
                if date == first_date && minute < floor_minute {
                    continue;
                }
                let local = local_datetime(date, minute)?;
                let target = resolve_local_instant(local, zone);
                let Some(target) = target else { continue };
                if target > MAX_FOUR_DIGIT_YEAR_MS {
                    return None;
                }
                if target >= MIN_FOUR_DIGIT_YEAR_MS && target > floor {
                    return Some(target);
                }
            }
        }
        date = date.checked_add(jiff::Span::new().days(1)).ok()?;
    }
    None
}

/// Find the latest matching cron occurrence at or before a decision without
/// leaving the committed floor.
fn latest_cron_occurrence(
    parsed: &CronFields,
    zone: &TimeZone,
    decision: i64,
    saved_target: i64,
) -> i64 {
    let months: std::collections::BTreeSet<i32> = parsed.months.iter().copied().collect();
    let utc = TimeZone::UTC;
    let mut date = date_in_zone(decision, &utc)
        .checked_add(jiff::Span::new().days(1))
        .unwrap_or_else(|_| Date::constant(9999, 12, 31));
    let floor_date = date_in_zone(MIN_FOUR_DIGIT_YEAR_MS, zone);
    let horizon = date
        .checked_sub(jiff::Span::new().years(CRON_SEARCH_HORIZON_YEARS as i64))
        .unwrap_or(floor_date);
    let first_date = if horizon > floor_date {
        horizon
    } else {
        floor_date
    };
    let times = cron_times(parsed, false);
    let times_reverse = cron_times(parsed, true);
    while date >= first_date {
        if !months.contains(&(date.month() as i32)) {
            date = date
                .first_of_month()
                .checked_sub(jiff::Span::new().days(1))
                .unwrap_or(date);
            if date < first_date {
                break;
            }
            continue;
        }
        if cron_date_match(parsed, date) {
            // One conversion of the date's earliest wall clock decides whether
            // the whole date lies beyond the decision.
            let mut earliest: Option<i64> = None;
            for &minute in &times {
                if let Some(local) = local_datetime(date, minute) {
                    earliest = resolve_local_instant(local, zone);
                    if earliest.is_some() {
                        break;
                    }
                }
            }
            if let Some(earliest) = earliest {
                if earliest > decision {
                    date = date.checked_sub(jiff::Span::new().days(1)).unwrap_or(date);
                    continue;
                }
            }
            for &minute in &times_reverse {
                let Some(local) = local_datetime(date, minute) else {
                    continue;
                };
                let candidate = resolve_local_instant(local, zone);
                let Some(candidate) = candidate else { continue };
                if candidate > decision || candidate < MIN_FOUR_DIGIT_YEAR_MS {
                    continue;
                }
                // A committed target remains due even if current tzdata places
                // the rule before it.
                return candidate.max(saved_target);
            }
        }
        let previous = date.checked_sub(jiff::Span::new().days(1));
        match previous {
            Ok(previous) => date = previous,
            Err(_) => break,
        }
    }
    saved_target
}

/// Why parsing a cron rule failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CronRejection {
    Syntax(String),
    TimeZone,
}

/// Parsed Cron value; expression and zone stay authoritative independently of any task.
#[derive(Debug, Clone)]
pub struct Cron {
    parsed: CronFields,
    zone: TimeZone,
    zone_name: String,
}

impl Cron {
    /// Immutable matched fields and canonical text for consumers such as rule descriptions.
    pub fn fields(&self) -> &CronFields {
        &self.parsed
    }

    /// Canonical five-field expression, preserving Vixie star semantics.
    pub fn expression(&self) -> &str {
        &self.parsed.expression
    }

    /// The rule's canonical zone.
    pub fn time_zone(&self) -> &str {
        &self.zone_name
    }

    /// Parse one five-field expression and its explicit IANA zone.
    pub fn parse(expression: &str, time_zone: &str) -> Result<Cron, CronRejection> {
        let parsed =
            parse_cron_fields(expression).map_err(|error| CronRejection::Syntax(error.message))?;
        let zone_name = canonicalize_time_zone(time_zone).map_err(|_| CronRejection::TimeZone)?;
        let zone = TimeZone::get(&zone_name).map_err(|_| CronRejection::TimeZone)?;
        Ok(Cron {
            parsed,
            zone,
            zone_name,
        })
    }

    /// First strictly future occurrence, skipping gaps and choosing the earlier overlap.
    pub fn next(&self, after: i64) -> Option<String> {
        assert!(
            is_four_digit_year_instant(after),
            "Cron lower bound must be a four-digit-year instant"
        );
        next_cron_target(&self.parsed, &self.zone, after).and_then(format_four_digit_year_instant)
    }

    /// First strictly future occurrence as epoch milliseconds.
    pub fn next_ms(&self, after: i64) -> Option<i64> {
        next_cron_target(&self.parsed, &self.zone, after)
    }

    /// Latest due occurrence and first future occurrence, without replaying a backlog.
    ///
    /// Returns `(occurrence_at_ms, next_scheduled_at_ms)`.
    pub fn resolve(&self, scheduled_at: &str, accepted_at: i64) -> (i64, Option<i64>) {
        let saved_target = recurrence_decision(scheduled_at, accepted_at);
        let occurrence =
            latest_cron_occurrence(&self.parsed, &self.zone, accepted_at, saved_target);
        (occurrence, self.next_ms(accepted_at))
    }
}

/// Validate the decision inputs of `resolve`: the committed occurrence must be a
/// canonical instant at or before the decision time.
pub fn recurrence_decision(scheduled_at: &str, accepted_at: i64) -> i64 {
    let saved = parse_instant_ms(scheduled_at)
        .expect("recurrence scheduled occurrence must be a canonical four-digit-year instant");
    assert!(
        is_four_digit_year_instant(accepted_at),
        "recurrence decision time must be a four-digit-year instant"
    );
    assert!(
        accepted_at >= saved,
        "recurrence decision time must not precede the committed occurrence"
    );
    saved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_canonicalizes_plain_fields() {
        let fields = parse_cron_fields("0 9 * * 1-5").unwrap();
        assert_eq!(fields.expression, "0 9 * * 1-5");
        assert_eq!(fields.minutes, vec![0]);
        assert_eq!(fields.hours, vec![9]);
        assert!(fields.day_of_month_star);
        assert!(!fields.day_of_week_star);
    }

    #[test]
    fn folds_sunday_seven_onto_zero() {
        let fields = parse_cron_fields("0 0 * * 7").unwrap();
        assert_eq!(fields.days_of_week, vec![0]);
        assert_eq!(fields.expression, "0 0 * * 0");
    }

    #[test]
    fn stepped_star_keeps_star_flag() {
        let fields = parse_cron_fields("*/15 * * * *").unwrap();
        assert_eq!(fields.expression, "*/15 * * * *");
        assert_eq!(fields.minutes, vec![0, 15, 30, 45]);
    }

    #[test]
    fn range_with_step_encodes() {
        let fields = parse_cron_fields("0-10/2 1,2,3 * * *").unwrap();
        assert_eq!(fields.expression, "0-10/2 1-3 * * *");
    }

    #[test]
    fn rejects_inverted_range_and_bad_counts() {
        assert!(parse_cron_fields("5-2 * * * *").is_err());
        assert!(parse_cron_fields("* * * *").is_err());
        assert!(parse_cron_fields("").is_err());
        assert!(parse_cron_fields("0 0 * * * ").is_err());
        assert!(parse_cron_fields("60 * * * *").is_err());
    }

    #[test]
    fn vixie_and_or_day_semantics() {
        // Neither starred: either field matching suffices.
        let fields = parse_cron_fields("0 0 1 * 1").unwrap();
        // 2026-06-01 is a Monday and the first of the month.
        let date = Date::constant(2026, 6, 1);
        assert!(cron_date_match(&fields, date));
        // 2026-06-08 is a Monday but not the first.
        let date = Date::constant(2026, 6, 8);
        assert!(cron_date_match(&fields, date));
        // 2026-06-02 is neither.
        let date = Date::constant(2026, 6, 2);
        assert!(!cron_date_match(&fields, date));
        // Starred day-of-month: both must match.
        let fields = parse_cron_fields("0 0 * * 1").unwrap();
        let date = Date::constant(2026, 6, 8);
        assert!(cron_date_match(&fields, date));
        let date = Date::constant(2026, 6, 9);
        assert!(!cron_date_match(&fields, date));
    }

    #[test]
    fn next_occurrence_in_utc() {
        let cron = Cron::parse("0 9 * * 1-5", "UTC").unwrap();
        // Wednesday 2026-07-01 09:00 UTC.
        let after = parse_instant_ms("2026-07-01T09:00:00.000Z").unwrap();
        let next = cron.next(after).unwrap();
        assert_eq!(next, "2026-07-02T09:00:00.000Z");
    }

    #[test]
    fn next_occurrence_respects_zone() {
        let cron = Cron::parse("0 9 * * *", "America/New_York").unwrap();
        let after = parse_instant_ms("2026-07-01T00:00:00.000Z").unwrap();
        let next = cron.next(after).unwrap();
        // 09:00 in New York on July 1 is 13:00 UTC (EDT).
        assert_eq!(next, "2026-07-01T13:00:00.000Z");
    }

    #[test]
    fn gap_times_are_skipped() {
        // 2026-03-08 02:30 does not exist in America/New_York (spring forward).
        let cron = Cron::parse("30 2 * * *", "America/New_York").unwrap();
        let after = parse_instant_ms("2026-03-08T00:00:00.000Z").unwrap();
        let next = cron.next(after).unwrap();
        // The gap day is skipped; the next day 02:30 EDT is 06:30 UTC.
        assert_eq!(next, "2026-03-09T06:30:00.000Z");
    }

    #[test]
    fn canonicalize_zone() {
        assert_eq!(canonicalize_time_zone("UTC").unwrap(), "UTC");
        assert!(canonicalize_time_zone("Europe/Berlin").is_ok());
        assert!(canonicalize_time_zone("").is_err());
        assert!(canonicalize_time_zone(" padded").is_err());
        assert!(canonicalize_time_zone("NoSuch/Zone").is_err());
        assert!(canonicalize_time_zone("EST").is_err());
    }

    #[test]
    fn resolve_round_trip() {
        let cron = Cron::parse("0 9 * * *", "UTC").unwrap();
        let scheduled = "2026-07-01T09:00:00.000Z";
        let decision = parse_instant_ms("2026-07-02T10:00:00.000Z").unwrap();
        let (occurrence, next) = cron.resolve(scheduled, decision);
        assert_eq!(
            format_four_digit_year_instant(occurrence).unwrap(),
            "2026-07-02T09:00:00.000Z"
        );
        assert_eq!(
            format_four_digit_year_instant(next.unwrap()).unwrap(),
            "2026-07-03T09:00:00.000Z"
        );
    }
}
