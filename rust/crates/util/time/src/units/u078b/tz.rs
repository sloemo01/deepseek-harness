//! IANA time-zone lookup backed by the host platform's tzdata.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use crate::units::u078b::calendar::{Date, DateTime, days_in_month};

const ZONEINFO: &str = "/usr/share/zoneinfo";

#[derive(Debug, Clone)]
struct Tzif {
    transitions: Vec<i64>,
    type_indexes: Vec<u8>,
    offsets: Vec<(i32, bool)>,
    posix: Option<String>,
}

fn u32be(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn i32be(bytes: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn i64be(bytes: &[u8], offset: usize) -> Option<i64> {
    Some(i64::from_be_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn header(bytes: &[u8], base: usize) -> Option<(u8, [usize; 6], usize)> {
    if bytes.get(base..base + 4)? != b"TZif" {
        return None;
    }
    let version = *bytes.get(base + 4)?;
    let counts = [
        u32be(bytes, base + 20)? as usize,
        u32be(bytes, base + 24)? as usize,
        u32be(bytes, base + 28)? as usize,
        u32be(bytes, base + 32)? as usize,
        u32be(bytes, base + 36)? as usize,
        u32be(bytes, base + 40)? as usize,
    ];
    Some((version, counts, base + 44))
}

fn parse_tzif(bytes: &[u8]) -> Option<Tzif> {
    let (version, first_counts, first_data) = header(bytes, 0)?;
    let wide = version >= b'2';
    let (counts, mut at) = if wide {
        let first_size = first_counts[3] * 5
            + first_counts[4] * 6
            + first_counts[5]
            + first_counts[2] * 8
            + first_counts[1]
            + first_counts[0];
        let second_base = first_data + first_size;
        let (_, counts, data) = header(bytes, second_base)?;
        (counts, data)
    } else {
        (first_counts, first_data)
    };
    let time_count = counts[3];
    let type_count = counts[4];
    let char_count = counts[5];
    let step = if wide { 8 } else { 4 };
    let mut transitions = Vec::with_capacity(time_count);
    for _ in 0..time_count {
        transitions.push(if wide {
            i64be(bytes, at)?
        } else {
            i64::from(i32be(bytes, at)?)
        });
        at += step;
    }
    let mut type_indexes = Vec::with_capacity(time_count);
    for _ in 0..time_count {
        type_indexes.push(*bytes.get(at)?);
        at += 1;
    }
    let mut offsets = Vec::with_capacity(type_count);
    for _ in 0..type_count {
        let gmtoff = i32be(bytes, at)?;
        let isdst = *bytes.get(at + 4)? != 0;
        offsets.push((gmtoff, isdst));
        at += 6;
    }
    // The abbreviation bytes are not needed for occurrence arithmetic, but requiring
    // them keeps malformed truncated files from being accepted as valid zones.
    if bytes.len() < at + char_count {
        return None;
    }
    at += char_count;
    let leap_size = if wide { 12 } else { 8 };
    at += counts[2] * leap_size + counts[1] + counts[0];
    let posix = if wide && bytes.get(at) == Some(&b'\n') {
        let rest = &bytes[at + 1..];
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .unwrap_or(rest.len());
        std::str::from_utf8(&rest[..end]).ok().map(str::to_owned)
    } else {
        None
    };
    Some(Tzif {
        transitions,
        type_indexes,
        offsets,
        posix,
    })
}

#[derive(Debug, Clone, Copy)]
struct PosixRule {
    month: u8,
    week: u8,
    /// Sunday zero through Saturday six.
    weekday: u8,
    seconds: i64,
}

#[derive(Debug, Clone, Copy)]
struct PosixTimeZone {
    standard_offset: i32,
    daylight_offset: i32,
    start: PosixRule,
    end: PosixRule,
}

fn skip_posix_name(text: &str, mut at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(at) == Some(&b'<') {
        at += 1;
        while bytes.get(at).is_some_and(|byte| *byte != b'>') {
            at += 1;
        }
        return (bytes.get(at) == Some(&b'>')).then_some(at + 1);
    }
    let start = at;
    while bytes.get(at).is_some_and(|byte| byte.is_ascii_alphabetic()) {
        at += 1;
    }
    (at > start).then_some(at)
}

fn posix_clock(text: &str, at: usize) -> Option<(i64, usize)> {
    let bytes = text.as_bytes();
    let mut sign = 1_i64;
    let mut cursor = at;
    if bytes.get(cursor) == Some(&b'-') {
        sign = -1;
        cursor += 1;
    } else if bytes.get(cursor) == Some(&b'+') {
        cursor += 1;
    }
    let start = cursor;
    while bytes.get(cursor).is_some_and(|byte| byte.is_ascii_digit()) {
        cursor += 1;
    }
    if cursor == start {
        return None;
    }
    let mut parts = vec![text[start..cursor].parse::<i64>().ok()?];
    while bytes.get(cursor) == Some(&b':') {
        cursor += 1;
        let part_start = cursor;
        while bytes.get(cursor).is_some_and(|byte| byte.is_ascii_digit()) {
            cursor += 1;
        }
        if cursor == part_start || parts.len() == 2 {
            return None;
        }
        parts.push(text[part_start..cursor].parse::<i64>().ok()?);
    }
    let seconds = parts[0] * 3_600
        + parts.get(1).copied().unwrap_or(0) * 60
        + parts.get(2).copied().unwrap_or(0);
    Some((sign * seconds, cursor))
}

fn parse_posix_rule(text: &str, mut at: usize) -> Option<(PosixRule, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(at) != Some(&b'M') {
        return None;
    }
    at += 1;
    let read_number = |at: &mut usize| -> Option<i64> {
        let start = *at;
        while bytes.get(*at).is_some_and(|byte| byte.is_ascii_digit()) {
            *at += 1;
        }
        (*at > start).then(|| text[start..*at].parse().ok())?
    };
    let month = read_number(&mut at)?;
    if bytes.get(at) != Some(&b'.') {
        return None;
    }
    at += 1;
    let week = read_number(&mut at)?;
    if bytes.get(at) != Some(&b'.') {
        return None;
    }
    at += 1;
    let weekday = read_number(&mut at)?;
    let mut seconds = 2 * 3_600;
    if bytes.get(at) == Some(&b'/') {
        let (value, next) = posix_clock(text, at + 1)?;
        seconds = value;
        at = next;
    }
    if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
        return None;
    }
    Some((
        PosixRule {
            month: month as u8,
            week: week as u8,
            weekday: weekday as u8,
            seconds,
        },
        at,
    ))
}

fn parse_posix_time_zone(text: &str) -> Option<PosixTimeZone> {
    let mut at = skip_posix_name(text, 0)?;
    let (standard_value, next) = posix_clock(text, at)?;
    // POSIX offsets are positive west of Greenwich; arithmetic here uses east seconds.
    let standard_offset = (-standard_value) as i32;
    at = next;
    let daylight_name = skip_posix_name(text, at)?;
    if daylight_name == at {
        return None;
    }
    at = daylight_name;
    let mut daylight_offset = standard_offset + 3_600;
    if text
        .as_bytes()
        .get(at)
        .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-'))
    {
        let (daylight_value, next) = posix_clock(text, at)?;
        daylight_offset = (-daylight_value) as i32;
        at = next;
    }
    if text.as_bytes().get(at) != Some(&b',') {
        return None;
    }
    let (start, next) = parse_posix_rule(text, at + 1)?;
    if text.as_bytes().get(next) != Some(&b',') {
        return None;
    }
    let (end, next) = parse_posix_rule(text, next + 1)?;
    if next != text.len() {
        return None;
    }
    Some(PosixTimeZone {
        standard_offset,
        daylight_offset,
        start,
        end,
    })
}

fn posix_rule_date(year: i32, rule: PosixRule) -> i64 {
    let length = days_in_month(year, rule.month);
    let first = Date {
        year,
        month: rule.month,
        day: 1,
    };
    let first_weekday = i64::from(first.cron_weekday());
    let wanted = i64::from(rule.weekday);
    let first_match = 1 + (wanted - first_weekday).rem_euclid(7);
    let day = if rule.week == 5 {
        let mut candidate = first_match + 28;
        if candidate > i64::from(length) {
            candidate -= 7;
        }
        candidate
    } else {
        first_match + i64::from(rule.week - 1) * 7
    };
    first.days() + day - 1
}

fn posix_transition(year: i32, rule: PosixRule, before_offset: i32) -> i64 {
    posix_rule_date(year, rule) * 86_400 + rule.seconds - i64::from(before_offset)
}

fn posix_offset_at(zone: PosixTimeZone, epoch_seconds: i64) -> i32 {
    let days = epoch_seconds.div_euclid(86_400);
    let (year, _, _) = crate::units::u078b::calendar::civil_from_days(days);
    let start = posix_transition(year, zone.start, zone.standard_offset);
    let end = posix_transition(year, zone.end, zone.daylight_offset);
    let daylight = if start < end {
        epoch_seconds >= start && epoch_seconds < end
    } else {
        epoch_seconds >= start || epoch_seconds < end
    };
    if daylight {
        zone.daylight_offset
    } else {
        zone.standard_offset
    }
}

impl Tzif {
    fn type_index_at(&self, epoch_seconds: i64) -> usize {
        let index = match self.transitions.binary_search(&epoch_seconds) {
            Ok(index) => index,
            Err(0) => {
                return self
                    .offsets
                    .iter()
                    .position(|(_, isdst)| !isdst)
                    .unwrap_or(0);
            }
            Err(index) => index - 1,
        };
        usize::from(*self.type_indexes.get(index).unwrap_or(&0))
    }

    fn offset_at(&self, epoch_seconds: i64) -> i32 {
        if self
            .transitions
            .last()
            .is_some_and(|last| epoch_seconds >= *last)
        {
            if let Some(zone) = self.posix.as_deref().and_then(parse_posix_time_zone) {
                return posix_offset_at(zone, epoch_seconds);
            }
        }
        self.offsets
            .get(self.type_index_at(epoch_seconds))
            .map(|(offset, _)| *offset)
            .unwrap_or(0)
    }

    /// Resolve a wall time to the earlier matching instant, or refuse a gap.
    fn resolve_local(&self, wall_ms: i64) -> Option<i64> {
        let center = wall_ms.div_euclid(1_000);
        let mut probes = HashSet::new();
        for seconds in [
            center - 2 * 86_400,
            center - 86_400,
            center,
            center + 86_400,
            center + 2 * 86_400,
        ] {
            probes.insert(self.offset_at(seconds));
        }
        let lower = center - 2 * 86_400;
        let upper = center + 2 * 86_400;
        let start = self
            .transitions
            .partition_point(|transition| *transition < lower);
        for transition in self.transitions[start..]
            .iter()
            .copied()
            .take_while(|transition| *transition <= upper)
        {
            probes.insert(self.offset_at(transition.saturating_sub(1)));
            probes.insert(self.offset_at(transition));
        }
        let mut matches = Vec::new();
        for offset in probes {
            let candidate = wall_ms.checked_sub(i64::from(offset) * 1_000)?;
            if self.offset_at(candidate.div_euclid(1_000)) == offset {
                matches.push(candidate);
            }
        }
        matches.into_iter().min()
    }
}

/// ICU/CLDR canonical aliases observed through `Intl.DateTimeFormat`.
/// tzdata link targets intentionally do not define this canonicalization.
static ICU_ZONE_ALIASES: &[(&str, &str)] = &[
    ("Africa/Asmara", "Africa/Asmera"),
    ("Africa/Timbuktu", "Africa/Bamako"),
    ("America/Argentina/Buenos_Aires", "America/Buenos_Aires"),
    ("America/Argentina/Catamarca", "America/Catamarca"),
    ("America/Argentina/ComodRivadavia", "America/Catamarca"),
    ("America/Argentina/Cordoba", "America/Cordoba"),
    ("America/Argentina/Jujuy", "America/Jujuy"),
    ("America/Argentina/Mendoza", "America/Mendoza"),
    ("America/Atikokan", "America/Coral_Harbour"),
    ("America/Atka", "America/Adak"),
    ("America/Ensenada", "America/Tijuana"),
    ("America/Fort_Wayne", "America/Indianapolis"),
    ("America/Indiana/Indianapolis", "America/Indianapolis"),
    ("America/Kentucky/Louisville", "America/Louisville"),
    ("America/Knox_IN", "America/Indiana/Knox"),
    ("America/Montreal", "America/Toronto"),
    ("America/Nipigon", "America/Toronto"),
    ("America/Nuuk", "America/Godthab"),
    ("America/Pangnirtung", "America/Iqaluit"),
    ("America/Porto_Acre", "America/Rio_Branco"),
    ("America/Rainy_River", "America/Winnipeg"),
    ("America/Rosario", "America/Cordoba"),
    ("America/Santa_Isabel", "America/Tijuana"),
    ("America/Shiprock", "America/Denver"),
    ("America/Thunder_Bay", "America/Toronto"),
    ("America/Virgin", "America/St_Thomas"),
    ("America/Yellowknife", "America/Edmonton"),
    ("Antarctica/South_Pole", "Antarctica/McMurdo"),
    ("Asia/Ashkhabad", "Asia/Ashgabat"),
    ("Asia/Choibalsan", "Asia/Ulaanbaatar"),
    ("Asia/Chongqing", "Asia/Shanghai"),
    ("Asia/Chungking", "Asia/Shanghai"),
    ("Asia/Dacca", "Asia/Dhaka"),
    ("Asia/Harbin", "Asia/Shanghai"),
    ("Asia/Ho_Chi_Minh", "Asia/Saigon"),
    ("Asia/Istanbul", "Europe/Istanbul"),
    ("Asia/Kashgar", "Asia/Urumqi"),
    ("Asia/Kathmandu", "Asia/Katmandu"),
    ("Asia/Kolkata", "Asia/Calcutta"),
    ("Asia/Macao", "Asia/Macau"),
    ("Asia/Tel_Aviv", "Asia/Jerusalem"),
    ("Asia/Thimbu", "Asia/Thimphu"),
    ("Asia/Ujung_Pandang", "Asia/Makassar"),
    ("Asia/Ulan_Bator", "Asia/Ulaanbaatar"),
    ("Asia/Yangon", "Asia/Rangoon"),
    ("Atlantic/Faroe", "Atlantic/Faeroe"),
    ("Atlantic/Jan_Mayen", "Arctic/Longyearbyen"),
    ("Australia/ACT", "Australia/Sydney"),
    ("Australia/Canberra", "Australia/Sydney"),
    ("Australia/Currie", "Australia/Hobart"),
    ("Australia/LHI", "Australia/Lord_Howe"),
    ("Australia/NSW", "Australia/Sydney"),
    ("Australia/North", "Australia/Darwin"),
    ("Australia/Queensland", "Australia/Brisbane"),
    ("Australia/South", "Australia/Adelaide"),
    ("Australia/Tasmania", "Australia/Hobart"),
    ("Australia/Victoria", "Australia/Melbourne"),
    ("Australia/West", "Australia/Perth"),
    ("Australia/Yancowinna", "Australia/Broken_Hill"),
    ("Brazil/Acre", "America/Rio_Branco"),
    ("Brazil/DeNoronha", "America/Noronha"),
    ("Brazil/East", "America/Sao_Paulo"),
    ("Brazil/West", "America/Manaus"),
    ("Canada/Atlantic", "America/Halifax"),
    ("Canada/Central", "America/Winnipeg"),
    ("Canada/Eastern", "America/Toronto"),
    ("Canada/Mountain", "America/Edmonton"),
    ("Canada/Newfoundland", "America/St_Johns"),
    ("Canada/Pacific", "America/Vancouver"),
    ("Canada/Saskatchewan", "America/Regina"),
    ("Canada/Yukon", "America/Whitehorse"),
    ("Chile/Continental", "America/Santiago"),
    ("Chile/EasterIsland", "Pacific/Easter"),
    ("Etc/GMT", "UTC"),
    ("Etc/GMT+0", "UTC"),
    ("Etc/GMT-0", "UTC"),
    ("Etc/GMT0", "UTC"),
    ("Etc/Greenwich", "UTC"),
    ("Etc/UCT", "UTC"),
    ("Etc/UTC", "UTC"),
    ("Etc/Universal", "UTC"),
    ("Etc/Zulu", "UTC"),
    ("Europe/Belfast", "Europe/London"),
    ("Europe/Kyiv", "Europe/Kiev"),
    ("Europe/Nicosia", "Asia/Nicosia"),
    ("Europe/Tiraspol", "Europe/Chisinau"),
    ("Europe/Uzhgorod", "Europe/Kiev"),
    ("Europe/Zaporozhye", "Europe/Kiev"),
    ("Mexico/BajaNorte", "America/Tijuana"),
    ("Mexico/BajaSur", "America/Mazatlan"),
    ("Mexico/General", "America/Mexico_City"),
    ("Pacific/Chuuk", "Pacific/Truk"),
    ("Pacific/Johnston", "Pacific/Honolulu"),
    ("Pacific/Kanton", "Pacific/Enderbury"),
    ("Pacific/Pohnpei", "Pacific/Ponape"),
    ("Pacific/Samoa", "Pacific/Pago_Pago"),
    ("Pacific/Yap", "Pacific/Truk"),
    ("US/Alaska", "America/Anchorage"),
    ("US/Aleutian", "America/Adak"),
    ("US/Arizona", "America/Phoenix"),
    ("US/Central", "America/Chicago"),
    ("US/East-Indiana", "America/Indianapolis"),
    ("US/Eastern", "America/New_York"),
    ("US/Hawaii", "Pacific/Honolulu"),
    ("US/Indiana-Starke", "America/Indiana/Knox"),
    ("US/Michigan", "America/Detroit"),
    ("US/Mountain", "America/Denver"),
    ("US/Pacific", "America/Los_Angeles"),
    ("US/Samoa", "Pacific/Pago_Pago"),
];

pub fn valid_zone_shape(value: &str) -> bool {
    if value == "UTC" {
        return true;
    }
    let mut parts = value.split('/');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty()
        || !first
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        || !first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'.' | b'-'))
    {
        return false;
    }
    let mut count = 1;
    for part in parts {
        count += 1;
        if part.is_empty()
            || !part.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'.' | b'-')
            })
        {
            return false;
        }
    }
    count >= 2
}

fn read_zone_links() -> Option<(HashSet<String>, HashMap<String, String>)> {
    let text = fs::read_to_string(Path::new(ZONEINFO).join("tzdata.zi")).ok()?;
    let mut zones = HashSet::new();
    let mut links = HashMap::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.first() == Some(&"Z") && fields.len() > 1 {
            zones.insert(fields[1].to_owned());
        } else if fields.first() == Some(&"L") && fields.len() > 2 {
            links.insert(fields[2].to_owned(), fields[1].to_owned());
        }
    }
    Some((zones, links))
}

fn zone_links() -> Option<&'static (HashSet<String>, HashMap<String, String>)> {
    static LINKS: OnceLock<Option<(HashSet<String>, HashMap<String, String>)>> = OnceLock::new();
    LINKS.get_or_init(read_zone_links).as_ref()
}

fn icu_alias(name: &str) -> Option<&'static str> {
    ICU_ZONE_ALIASES
        .binary_search_by(|(key, _)| (*key).cmp(name))
        .ok()
        .map(|index| ICU_ZONE_ALIASES[index].1)
}

pub fn canonical_zone(value: &str) -> Option<String> {
    if value == "UTC" {
        return Some("UTC".into());
    }
    if !valid_zone_shape(value) {
        return None;
    }
    let (zones, links) = zone_links()?;
    let exact = if zones.contains(value) || links.contains_key(value) {
        Some(value.to_owned())
    } else {
        let folded = value.to_ascii_lowercase();
        zones
            .iter()
            .chain(links.keys())
            .find(|name| name.to_ascii_lowercase() == folded)
            .cloned()
    }?;
    if exact == "Factory" {
        return None;
    }
    Some(icu_alias(&exact).unwrap_or(&exact).to_owned())
}

fn tzdata_zone_name(zone: &str) -> Option<String> {
    let (zones, links) = zone_links()?;
    let mut name = zone.to_owned();
    for _ in 0..8 {
        if zones.contains(&name) {
            return Some(name);
        }
        name = links.get(&name).cloned()?;
    }
    None
}

fn load_zone(zone: &str) -> Option<Tzif> {
    if zone == "UTC" {
        return Some(Tzif {
            transitions: Vec::new(),
            type_indexes: Vec::new(),
            offsets: vec![(0, false)],
            posix: None,
        });
    }
    if !valid_zone_shape(zone) || zone.split('/').any(|part| part == "..") {
        return None;
    }
    let file_zone = tzdata_zone_name(zone).unwrap_or_else(|| zone.to_owned());
    let bytes = fs::read(Path::new(ZONEINFO).join(file_zone)).ok()?;
    parse_tzif(&bytes)
}

#[derive(Debug, Clone)]
pub(crate) struct ZoneData {
    tzif: Tzif,
}

impl ZoneData {
    pub(crate) fn resolve_local(&self, time: DateTime) -> Option<i64> {
        self.tzif.resolve_local(time.wall_epoch_ms())
    }

    pub(crate) fn offset_at(&self, epoch_ms: i64) -> i64 {
        i64::from(self.tzif.offset_at(epoch_ms.div_euclid(1_000))) * 1_000
    }
}

pub(crate) fn zone_data(zone: &str) -> Option<ZoneData> {
    let zone = canonical_zone(zone)?;
    Some(ZoneData {
        tzif: load_zone(&zone)?,
    })
}

/// Resolve local wall-clock fields in an already canonical zone.
pub fn resolve_local(time: DateTime, zone: &str) -> Option<i64> {
    let zone = canonical_zone(zone)?;
    let tzif = load_zone(&zone)?;
    tzif.resolve_local(time.wall_epoch_ms())
}
