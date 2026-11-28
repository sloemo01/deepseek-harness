//! IANA time-zone resolution reading the system tzdb (`/usr/share/zoneinfo`)
//! through a self-contained TZif parser, mirroring the semantics the
//! TypeScript implementation obtains from `Temporal`:
//!
//! - a wall-clock value inside a forward transition's gap does not exist, so
//!   resolution answers `None`;
//! - a value inside an overlap resolves to the earlier instant;
//! - zone validation accepts `UTC` or an IANA `Area/Location` shape whose
//!   tzdb entry exists.
//!
//! Alias canonicalization (for example `US/Eastern` to `America/New_York`)
//! requires CLDR backward data the compiled tzdb does not ship; names are
//! accepted in their stored spelling.

use crate::units::u024a::instant::{DAY_MS, LocalCalendarTime, PlainDate, wall_epoch};

use std::sync::OnceLock;

/// Why one IANA zone selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZoneRejection {
    Blank,
    Padded,
    NotAreaLocation,
    Unsupported,
    NotCanonicalShape,
}

/// Discriminated result of resolving one raw IANA zone selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeZoneResult {
    Accepted { time_zone: String },
    Rejected { reason: TimeZoneRejection },
}

fn iana_shape(value: &str) -> bool {
    if value == "UTC" {
        return true;
    }
    let mut split = value.split('/');
    let first = match split.next() {
        Some(first) => first,
        None => return false,
    };
    if value.split('/').count() < 2 {
        return false;
    }
    let first_ok = !first.is_empty()
        && first
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && first
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '.'));
    if !first_ok {
        return false;
    }
    value.split('/').skip(1).all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '.'))
    })
}

fn zoneinfo_path(name: &str) -> Option<std::path::PathBuf> {
    // Reject traversal-shaped components even though the lexical shape admits dots.
    if name.split('/').any(|part| part == "." || part == "..") {
        return None;
    }
    let base = std::path::Path::new("/usr/share/zoneinfo");
    let path = base.join(name);
    if path.is_file() { Some(path) } else { None }
}

/// Validate and canonicalize one raw IANA zone selector.
pub fn canonicalize_time_zone(value: &str) -> TimeZoneResult {
    if value.is_empty() {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Blank,
        };
    }
    if value.trim() != value {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Padded,
        };
    }
    if value != "UTC" && !iana_shape(value) {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::NotAreaLocation,
        };
    }
    if value == "UTC" {
        return TimeZoneResult::Accepted {
            time_zone: "UTC".to_owned(),
        };
    }
    match zoneinfo_path(value) {
        Some(_) => TimeZoneResult::Accepted {
            time_zone: value.to_owned(),
        },
        None => TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Unsupported,
        },
    }
}

#[derive(Debug, Clone, Copy)]
struct TtInfo {
    utoff_seconds: i32,
    #[allow(dead_code)]
    is_dst: bool,
}

/// One parsed zone: sorted transition instants in milliseconds with the
/// ttinfo index each transition activates, the ttinfo table, and an optional
/// POSIX footer rule for instants beyond the last transition.
#[derive(Debug)]
struct ZoneData {
    transitions: Vec<(i64, u8)>,
    types: Vec<TtInfo>,
    footer: Option<PosixRule>,
}

/// POSIX footer DST rule in the `Mmonth.week.day[/time]` form used by every
/// modern tzdb entry, with standard and daylight offsets in milliseconds.
#[derive(Debug, Clone, Copy)]
struct PosixRule {
    std_offset_ms: i64,
    dst_offset_ms: i64,
    start: RuleDay,
    end: RuleDay,
}

/// One `M`-form transition day: month 1-12, week 1-5 (5 = last), weekday 0 = Sunday.
#[derive(Debug, Clone, Copy)]
struct RuleDay {
    month: u8,
    week: u8,
    weekday: u8,
    time_ms: i64,
}

fn read_u32_be(data: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn read_i32_be(data: &[u8], offset: usize) -> Option<i32> {
    Some(read_u32_be(data, offset)? as i32)
}

fn read_i64_be(data: &[u8], offset: usize) -> Option<i64> {
    let bytes: [u8; 8] = data.get(offset..offset + 8)?.try_into().ok()?;
    Some(i64::from_be_bytes(bytes))
}

struct TzifBlock {
    times: Vec<i64>,
    indices: Vec<u8>,
    types: Vec<TtInfo>,
    end: usize,
}

fn parse_block(data: &[u8], start: usize, wide: bool) -> Option<TzifBlock> {
    // Header: magic(4) version(1) reserved(15) counts(24)
    if data.get(start..start + 4)? != b"TZif" {
        return None;
    }
    let counts = start + 20;
    let isutcnt = read_u32_be(data, counts)? as usize;
    let isstdcnt = read_u32_be(data, counts + 4)? as usize;
    let leapcnt = read_u32_be(data, counts + 8)? as usize;
    let timecnt = read_u32_be(data, counts + 12)? as usize;
    let typecnt = read_u32_be(data, counts + 16)? as usize;
    let charcnt = read_u32_be(data, counts + 20)? as usize;
    let mut cursor = counts + 24;
    let time_size = if wide { 8 } else { 4 };
    let mut times = Vec::with_capacity(timecnt);
    for _ in 0..timecnt {
        let seconds = if wide {
            read_i64_be(data, cursor)?
        } else {
            i64::from(read_i32_be(data, cursor)?)
        };
        times.push(seconds.saturating_mul(1_000));
        cursor += time_size;
    }
    let indices: Vec<u8> = data.get(cursor..cursor + timecnt)?.to_vec();
    cursor += timecnt;
    let mut types = Vec::with_capacity(typecnt);
    for _ in 0..typecnt {
        let utoff = read_i32_be(data, cursor)?;
        let is_dst = data.get(cursor + 4).copied().unwrap_or(0) != 0;
        types.push(TtInfo {
            utoff_seconds: utoff,
            is_dst,
        });
        cursor += 6;
    }
    cursor += charcnt;
    // Leap second records, std/wall and UT/local indicators.
    cursor += leapcnt * (time_size + 4) + isstdcnt + isutcnt;
    Some(TzifBlock {
        times,
        indices,
        types,
        end: cursor,
    })
}

fn parse_posix_offset(text: &str) -> Option<(i64, usize)> {
    // Forms: h, h:mm, h:mm:ss, optionally signed; value is time added to local
    // wall time to obtain UT, so positive means west of Greenwich.
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut sign = 1i64;
    if bytes.first() == Some(&b'-') {
        sign = -1;
        index = 1;
    } else if bytes.first() == Some(&b'+') {
        index = 1;
    }
    let mut parts = [0i64; 3];
    for part in parts.iter_mut() {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if start == index {
            return None;
        }
        *part = text[start..index].parse().ok()?;
        if index < bytes.len() && bytes[index] == b':' {
            index += 1;
        } else {
            break;
        }
    }
    let seconds = sign * (parts[0] * 3_600 + parts[1] * 60 + parts[2]);
    Some((seconds * 1_000, index))
}

fn parse_rule_day(text: &str) -> Option<(RuleDay, usize)> {
    // Mm.w.d[/time] — only the M form is generated by modern tzdata footers.
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'M') {
        return None;
    }
    let mut index = 1usize;
    let mut numbers = [0u8; 3];
    for (position, slot) in numbers.iter_mut().enumerate() {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if start == index {
            return None;
        }
        *slot = text[start..index].parse().ok()?;
        if position < 2 {
            if index >= bytes.len() || bytes[index] != b'.' {
                return None;
            }
            index += 1;
        }
    }
    let (month, week, weekday) = (numbers[0], numbers[1], numbers[2]);
    if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
        return None;
    }
    let mut time_ms = 2 * 3_600_000i64; // POSIX default transition time is 02:00.
    if index < bytes.len() && bytes[index] == b'/' {
        let parsed = parse_posix_offset(&text[index + 1..])?;
        // In rule position the value is a wall-clock time of day, not negated.
        time_ms = parsed.0;
        index += 1 + parsed.1;
    }
    Some((
        RuleDay {
            month,
            week,
            weekday,
            time_ms,
        },
        index,
    ))
}

fn parse_posix_footer(text: &str) -> Option<PosixRule> {
    // std offset [dst offset ,start[/time],end[/time]]; the offset sign is inverted
    // (time to add to local time to get UT), so the UTC offset is its negative.
    let text = text.trim_matches('\n');
    let name_end = text.find(|c: char| c.is_ascii_digit() || c == '+' || c == '-')?;
    let rest = &text[name_end..];
    let (std_shift, used) = parse_posix_offset(rest)?;
    let std_offset_ms = -std_shift;
    let after = &rest[used..];
    if after.is_empty() {
        return None;
    }
    if !after.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let dst_name_end =
        after.find(|c: char| c.is_ascii_digit() || c == '+' || c == '-' || c == ',')?;
    let mut tail = &after[dst_name_end..];
    let mut dst_offset_ms = std_offset_ms + 3_600_000;
    if !tail.starts_with(',') {
        let (dst_shift, used) = parse_posix_offset(tail)?;
        dst_offset_ms = -dst_shift;
        tail = &tail[used..];
    }
    let tail = tail.strip_prefix(',')?;
    let (start, used) = parse_rule_day(tail)?;
    let tail = tail[used..].strip_prefix(',')?;
    let (end, _) = parse_rule_day(tail)?;
    Some(PosixRule {
        std_offset_ms,
        dst_offset_ms,
        start,
        end,
    })
}

fn rule_day_epoch(year: i32, rule: RuleDay) -> i64 {
    // Day 0 = Sunday in POSIX rule numbering; convert to a concrete date.
    let first = PlainDate {
        year,
        month: rule.month,
        day: 1,
    };
    // ISO weekday Monday 1..Sunday 7 → POSIX Sunday 0..Saturday 6.
    let first_posix = first.day_of_week() % 7;
    let mut day =
        1 + i64::from((rule.weekday + 7 - first_posix) % 7) + i64::from(rule.week - 1) * 7;
    if rule.week == 5 {
        // The last matching weekday of the month.
        let month_len = crate::units::u024a::instant::days_in_month(year, rule.month);
        while day + 7 <= i64::from(month_len) {
            day += 7;
        }
    }
    days_from_civil_pub(year, rule.month, day as u8) * DAY_MS + rule.time_ms
}

fn days_from_civil_pub(year: i32, month: u8, day: u8) -> i64 {
    crate::units::u024a::instant::days_from_civil(year, month, day)
}

impl ZoneData {
    fn load(name: &str) -> Option<ZoneData> {
        let path = zoneinfo_path(name)?;
        let data = std::fs::read(path).ok()?;
        let version = data.get(4).copied().unwrap_or(0);
        let block = if version >= 2 {
            let first = parse_block(&data, 0, false)?;
            parse_block(&data, first.end, true)?
        } else {
            parse_block(&data, 0, false)?
        };
        let mut transitions = Vec::with_capacity(block.times.len());
        for (index, time) in block.times.iter().enumerate() {
            transitions.push((*time, block.indices.get(index).copied().unwrap_or(0)));
        }
        // POSIX footer text follows the second data block as \nTEXT\n.
        let mut footer = None;
        if version >= 2 {
            let tail = &data[block.end..];
            if tail.first() == Some(&b'\n') {
                if let Some(close) = tail[1..].iter().position(|byte| *byte == b'\n') {
                    let text = std::str::from_utf8(&tail[1..1 + close]).unwrap_or("");
                    footer = parse_posix_footer(text);
                }
            }
        }
        Some(ZoneData {
            transitions,
            types: block.types,
            footer,
        })
    }

    fn type_offset_ms(&self, index: u8) -> i64 {
        self.types
            .get(index as usize)
            .map(|info| i64::from(info.utoff_seconds) * 1_000)
            .unwrap_or(0)
    }

    /// UTC offset in milliseconds at one epoch instant.
    fn offset_at(&self, epoch: i64) -> i64 {
        if self.transitions.is_empty() {
            return self
                .types
                .first()
                .map(|info| i64::from(info.utoff_seconds) * 1_000)
                .unwrap_or(0);
        }
        if epoch < self.transitions[0].0 {
            // Before the first transition prefer the first standard-time entry.
            let index = self.types.iter().position(|info| !info.is_dst).unwrap_or(0);
            return self.type_offset_ms(index as u8);
        }
        if epoch >= self.transitions[self.transitions.len() - 1].0 {
            if let Some(footer) = self.footer {
                if let Some(offset) = footer.offset_at(epoch) {
                    return offset;
                }
            }
        }
        let position = match self
            .transitions
            .binary_search_by(|probe| probe.0.cmp(&epoch))
        {
            Ok(position) => position,
            Err(position) => position - 1,
        };
        self.type_offset_ms(self.transitions[position].1)
    }
}

impl PosixRule {
    /// The transition instant of one rule day in a year, interpreted in the
    /// offset in force before the transition.
    fn transition_epoch(&self, year: i32, rule: RuleDay, before_offset_ms: i64) -> i64 {
        rule_day_epoch(year, rule) - before_offset_ms
    }

    /// UTC offset of the footer rule at one instant beyond explicit transitions.
    fn offset_at(&self, epoch: i64) -> Option<i64> {
        // Evaluate against a generous year window around the instant read as UTC.
        let approximate = crate::units::u024a::instant::calendar_of(epoch);
        for year in [approximate.year - 1, approximate.year, approximate.year + 1] {
            let start = self.transition_epoch(year, self.start, self.std_offset_ms);
            let end = self.transition_epoch(year, self.end, self.dst_offset_ms);
            if start < end {
                if epoch >= start && epoch < end {
                    return Some(self.dst_offset_ms);
                }
            } else {
                // Southern hemisphere: DST spans the year boundary.
                if epoch >= start || epoch < end {
                    return Some(self.dst_offset_ms);
                }
            }
        }
        Some(self.std_offset_ms)
    }
}

fn zone_cache()
-> &'static std::sync::Mutex<std::collections::HashMap<String, Option<std::sync::Arc<ZoneData>>>> {
    static CACHE: OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Option<std::sync::Arc<ZoneData>>>>,
    > = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn load_zone(name: &str) -> Option<std::sync::Arc<ZoneData>> {
    let mut cache = zone_cache().lock().ok()?;
    if let Some(entry) = cache.get(name) {
        return entry.clone();
    }
    let loaded = ZoneData::load(name).map(std::sync::Arc::new);
    cache.insert(name.to_owned(), loaded.clone());
    loaded
}

/// UTC offset in milliseconds of one canonical zone at one epoch instant.
/// Returns `None` for an unknown zone.
pub fn offset_at(epoch: i64, time_zone: &str) -> Option<i64> {
    if time_zone == "UTC" {
        return Some(0);
    }
    load_zone(time_zone).map(|zone| zone.offset_at(epoch))
}

/// Resolve one local wall-clock value in an explicit zone, mirroring
/// `resolveLocalInstant` with Temporal's `earlier` disambiguation:
///
/// - overlap: the earlier of the two valid instants;
/// - gap: `None`;
/// - otherwise the unique instant.
pub fn resolve_local_instant(time: LocalCalendarTime, time_zone: &str) -> Option<i64> {
    if time_zone == "UTC" {
        return Some(wall_epoch(time));
    }
    let zone = load_zone(time_zone)?;
    let wall = wall_epoch(time);
    // Collect the distinct offsets in force across a two-day window around the
    // wall time; offsets are always smaller than one day, so this covers every
    // segment the local value can fall into.
    let mut offsets: Vec<i64> = Vec::new();
    let mut probe = wall - 2 * DAY_MS;
    while probe <= wall + 2 * DAY_MS {
        let offset = zone.offset_at(probe);
        if !offsets.contains(&offset) {
            offsets.push(offset);
        }
        probe += 3_600_000;
    }
    // Also include the exact boundary offsets near the wall time itself.
    for extra in [wall - DAY_MS, wall, wall + DAY_MS] {
        let offset = zone.offset_at(extra);
        if !offsets.contains(&offset) {
            offsets.push(offset);
        }
    }
    // A candidate instant is valid exactly when reading its own offset back
    // reproduces the requested wall time (Temporal's round-trip test).
    let mut valid: Vec<i64> = offsets
        .iter()
        .map(|offset| wall - offset)
        .filter(|instant| {
            let back = zone.offset_at(*instant);
            wall == *instant + back
        })
        .collect();
    valid.sort_unstable();
    valid.dedup();
    valid.first().copied()
}

/// Project an explicit instant into its local calendar fields in one zone.
pub fn calendar_in_zone(epoch: i64, time_zone: &str) -> Option<LocalCalendarTime> {
    let offset = offset_at(epoch, time_zone)?;
    Some(crate::units::u024a::instant::calendar_of(epoch + offset))
}

/// Project an explicit instant into a calendar date in the zone.
pub fn local_date(epoch: i64, time_zone: &str) -> PlainDate {
    let offset = offset_at(epoch, time_zone).unwrap_or(0);
    crate::units::u024a::instant::date_in_offset(epoch, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> LocalCalendarTime {
        LocalCalendarTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            millisecond: 0,
        }
    }

    #[test]
    fn utc_resolves_directly() {
        let time = wall(2024, 1, 1, 0, 0, 0);
        assert_eq!(resolve_local_instant(time, "UTC"), Some(wall_epoch(time)));
    }

    #[test]
    fn new_york_overlap_picks_earlier() {
        // 2024-11-03 01:30 occurs twice in America/New_York; the earlier instant is EDT (UTC-4).
        if zoneinfo_path("America/New_York").is_none() {
            return;
        }
        let time = wall(2024, 11, 3, 1, 30, 0);
        let resolved = resolve_local_instant(time, "America/New_York");
        assert_eq!(resolved, Some(1_730_611_800_000));
    }

    #[test]
    fn new_york_gap_does_not_exist() {
        // 2024-03-10 02:30 never occurs in America/New_York.
        if zoneinfo_path("America/New_York").is_none() {
            return;
        }
        let time = wall(2024, 3, 10, 2, 30, 0);
        assert_eq!(resolve_local_instant(time, "America/New_York"), None);
    }

    #[test]
    fn validates_iana_shapes() {
        assert!(matches!(
            canonicalize_time_zone("UTC"),
            TimeZoneResult::Accepted { .. }
        ));
        assert!(matches!(
            canonicalize_time_zone("  UTC"),
            TimeZoneResult::Rejected {
                reason: TimeZoneRejection::Padded
            }
        ));
        assert!(matches!(
            canonicalize_time_zone("NYC"),
            TimeZoneResult::Rejected {
                reason: TimeZoneRejection::NotAreaLocation
            }
        ));
    }
}
