//! Browser-safe formatting shared by Session and Host reminder catalogs.
//!
//! This is the Rust port of `schedule-format.ts`. ICU/CLDR behavior is supplied
//! by ICU4X, IANA arithmetic by `jiff`, and cron/RRULE interpretation by the
//! neighboring migration units that own those modules. The public behavior —
//! including fallback shapes, key names, ordering, rounding and zone omission —
//! follows the TypeScript oracle rather than a simplified native approximation.

use std::collections::BTreeSet;

use icu_datetime::fieldbag::DateTimeFieldBag;
use icu_datetime::fieldbag::field::{Day, Hour, HourKind, Minute, Month, Second, Year};
use icu_datetime::input::{Date as IcuDate, DateTime as IcuDateTime, Time as IcuTime};
use icu_datetime::input::{TimeZone as IcuTimeZone, UtcOffset};
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter, fieldsets};
use icu_locale_core::Locale;
use icu_time::zone::ZoneNameTimestamp;
use icu_time::zone::iana::IanaParserExtended;
use jiff::tz::TimeZone;

use crate::units::u148a::cron::{parse_instant_ms, parse_instant_ms_lenient};
use crate::units::u148a::model::{ScheduleCatalogEntry, ScheduleRecord};
use crate::units::u148a::task_cron::{cron_preview, parse_cron_expression};
use crate::units::u148a::task_record::{
    HostFrequencyKind, host_frequency_kind, record_time_zone as record_stored_time_zone,
    task_next_run_at,
};
use crate::units::u148a::text::{Translate, rrule_rule_fields};

/// Universal fallback when a runtime cannot enumerate its ICU time-zone data.
pub const FALLBACK_ZONES: [&str; 1] = ["UTC"];

const SECOND_MS: i64 = 1_000;
const UNIT_SECONDS: [(&str, u64); 4] = [
    ("day", 86_400),
    ("hour", 3_600),
    ("minute", 60),
    ("second", 1),
];

/// Host-zone context a frequency line uses to omit or name a rule's stored zone.
pub struct FrequencyZone<'a> {
    /// Host's current IANA zone; a rule storing this zone shows no zone.
    pub system: &'a str,
    /// ICU-localized name and offset of one zone.
    pub label: &'a dyn Fn(&str) -> String,
}

/// One next-run line as its two texts: the device-zone stamp and the distance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextRunParts {
    pub absolute: String,
    /// Already wrapped in parentheses, exactly as the oracle composes it.
    pub relative: String,
}

/// Current epoch milliseconds; `Date.now()` at the formatting boundary.
pub fn crate_now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Name one task from its stored title.
pub fn task_name(record: &ScheduleRecord) -> &str {
    record.title()
}

/// Localized clock text that omits fractional seconds and zero seconds.
fn clock_label(time: &str) -> String {
    let no_fraction = match time.split_once('.') {
        Some((head, fraction))
            if !fraction.is_empty() && fraction.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => time,
    };
    no_fraction
        .strip_suffix(":00")
        .unwrap_or(no_fraction)
        .to_owned()
}

/// Localized unit word for one integral magnitude.
fn unit_label(unit: &str, value: u64, t: &dyn Translate) -> String {
    t.t(
        &format!("unit.{unit}.{}", if value == 1 { "one" } else { "other" }),
        &[("count", value.to_string())],
    )
}

/// Render the stored ISO weekday set with localized names joined in locale order.
pub fn format_weekdays(weekdays: &[u32], t: &dyn Translate) -> String {
    const WEEKDAY_KEYS: [&str; 7] = [
        "frequency.weekday.1",
        "frequency.weekday.2",
        "frequency.weekday.3",
        "frequency.weekday.4",
        "frequency.weekday.5",
        "frequency.weekday.6",
        "frequency.weekday.7",
    ];
    weekdays
        .iter()
        .map(|&weekday| {
            t.t0(WEEKDAY_KEYS[if (1..=7).contains(&weekday) {
                (weekday - 1) as usize
            } else {
                0
            }])
        })
        .collect::<Vec<_>>()
        .join(&t.t0("frequency.weekday.join"))
}

/// UTC offset, in minutes, of one IANA zone at one instant.
pub fn zone_offset(zone: &str, at: i64) -> Option<i64> {
    let zone = TimeZone::get(zone).ok()?;
    let ts = jiff::Timestamp::from_millisecond(at).ok()?;
    Some(i64::from(ts.to_zoned_datetime(zone).offset().seconds()) / 60)
}

/// Stable UTC-offset label for one valid IANA zone.
fn zone_offset_label(zone: &str, at: i64, prefix: &str) -> Option<String> {
    let minutes = zone_offset(zone, at)?;
    let absolute = minutes.abs();
    Some(format!(
        "{prefix}{}{:02}:{:02}",
        if minutes < 0 { "-" } else { "+" },
        absolute / 60,
        absolute % 60
    ))
}

fn normalize_icu_output(text: String) -> String {
    // The oracle engine's en/zh output uses the ordinary space before AM/PM.
    // ICU4X emits the newer CLDR narrow no-break space; retaining that one
    // difference would make otherwise identical copy fail byte-for-byte.
    text.replace('\u{202f}', " ")
}

fn parse_locale(locale: &str, force_h23: bool) -> Locale {
    let normalized = locale.replace('_', "-");
    let normalized = if force_h23 {
        with_hour_cycle_h23(&normalized)
    } else {
        normalized
    };
    Locale::try_from_str(&normalized).unwrap_or(Locale::UNKNOWN)
}

/// Add (or replace) the Unicode `hc` extension, equivalent to Intl's
/// `hourCycle: 'h23'` option winning over an extension carried by the locale.
fn with_hour_cycle_h23(locale: &str) -> String {
    if locale.is_empty() {
        return "en-u-hc-h23".to_owned();
    }
    let mut parts: Vec<&str> = locale.split('-').collect();
    if let Some(u) = parts.iter().position(|part| *part == "u") {
        let mut index = u + 1;
        while index < parts.len() {
            if parts[index].len() == 2 && parts[index] != "hc" {
                break;
            }
            if parts[index] == "hc" && index + 1 < parts.len() {
                parts[index + 1] = "h23";
                return parts.join("-");
            }
            index += 1;
        }
        parts.push("hc");
        parts.push("h23");
        parts.join("-")
    } else {
        format!("{locale}-u-hc-h23")
    }
}

fn icu_datetime(dt: jiff::civil::DateTime) -> Option<IcuDateTime<icu_calendar::Iso>> {
    let date = IcuDate::try_new_iso(i32::from(dt.year()), dt.month() as u8, dt.day() as u8).ok()?;
    let time = IcuTime::try_new(
        dt.hour() as u8,
        dt.minute() as u8,
        dt.second() as u8,
        dt.subsec_nanosecond() as u32,
    )
    .ok()?;
    Some(IcuDateTime { date, time })
}

fn ecma_datetime_bag(
    include_year: bool,
    include_seconds: bool,
    force_h23: bool,
) -> DateTimeFieldBag {
    let mut bag = DateTimeFieldBag::default();
    if include_year {
        bag.year = Some(Year::Numeric);
    }
    bag.month = Some(Month::Short);
    bag.day = Some(Day::Numeric);
    bag.hour = Some(if force_h23 {
        Hour::TwoDigit
    } else {
        Hour::Numeric
    });
    bag.minute = Some(Minute::TwoDigit);
    if include_seconds {
        bag.second = Some(Second::TwoDigit);
    }
    if force_h23 {
        // ECMA-402 `hourCycle: 'h23'`; `Clock24` is the UTS-35 H field.
        bag.hour_kind = Some(HourKind::Clock24);
    }
    bag
}

fn format_ecma_datetime(
    locale: &str,
    dt: jiff::civil::DateTime,
    include_year: bool,
    include_seconds: bool,
    force_h23: bool,
) -> Option<String> {
    let input = icu_datetime(dt)?;
    let locale = parse_locale(locale, force_h23);
    let fields = ecma_datetime_bag(include_year, include_seconds, force_h23)
        .to_field_set_builder()
        .build_date_and_time()
        .ok()?;
    let formatter = DateTimeFormatter::try_new(locale.into(), fields).ok()?;
    Some(normalize_icu_output(formatter.format(&input).to_string()))
}

fn format_ecma_time(locale: &str, dt: jiff::civil::DateTime) -> Option<String> {
    let input = icu_datetime(dt)?;
    let locale = parse_locale(locale, true);
    let mut bag = DateTimeFieldBag::default();
    bag.hour = Some(Hour::TwoDigit);
    bag.minute = Some(Minute::TwoDigit);
    bag.second = Some(Second::TwoDigit);
    bag.hour_kind = Some(HourKind::Clock24);
    let formatter =
        DateTimeFormatter::try_new(locale.into(), bag.to_field_set_builder().build_time().ok()?)
            .ok()?;
    Some(normalize_icu_output(
        formatter.format(&input.time).to_string(),
    ))
}

/// ICU/CLDR long generic zone naming used by the oracle's
/// `Intl.DateTimeFormat(..., timeZoneName: 'longGeneric')`.
pub fn long_generic_zone_name(zone: &str, locale: &str, at: i64) -> Option<String> {
    let jiff_zone = TimeZone::get(zone).ok()?;
    let timestamp = jiff::Timestamp::from_millisecond(at).ok()?;
    let zoned = timestamp.to_zoned_datetime(jiff_zone);
    let offset = UtcOffset::try_from_seconds(zoned.offset().seconds()).ok();
    let zone_input = IcuTimeZone::from_iana_id(zone)
        .with_offset(offset)
        .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(timestamp.as_second()));
    let formatter = NoCalendarFormatter::try_new(
        parse_locale(locale, false).into(),
        fieldsets::zone::GenericLong,
    )
    .ok()?;
    Some(normalize_icu_output(
        formatter.format(&zone_input).to_string(),
    ))
}

fn is_gmt_offset_name(name: &str) -> bool {
    name == "GMT" || name.starts_with("GMT+") || name.starts_with("GMT-")
}

/// Localize one IANA zone through ICU/CLDR, prefixed by its current UTC offset.
/// The raw IANA id remains the fallback when no readable half exists.
pub fn zone_label(zone: &str, t: &dyn Translate, at: i64) -> String {
    let offset = zone_offset_label(zone, at, &t.t0("time.utcPrefix"));
    let valid_zone = TimeZone::get(zone).is_ok();
    let name = valid_zone
        .then(|| long_generic_zone_name(zone, &t.t0("time.locale"), at))
        .flatten();
    match (offset, name) {
        (Some(offset), Some(name)) => {
            if is_gmt_offset_name(&name) {
                offset
            } else {
                format!("{offset} · {name}")
            }
        }
        (Some(offset), None) => format!("{offset} · {zone}"),
        (None, Some(name)) => name,
        (None, None) => zone.to_owned(),
    }
}

/// Name one zone and mark it when it is the host's own zone.
pub fn zone_name(zone: &str, system: &str, t: &dyn Translate, at: i64) -> String {
    let name = zone_label(zone, t, at);
    if zone == system {
        format!("{name}{}", t.t0("rule.zone.system"))
    } else {
        name
    }
}

/// Canonical IANA zones this runtime enumerates, or `None` when enumeration fails.
///
/// `Intl.supportedValuesOf('timeZone')` enumerates canonical identifiers rather
/// than backward aliases; ICU4X's IANA identifier inventory is the native equivalent.
pub fn time_zone_inventory() -> Option<Vec<String>> {
    // ECMA-402 enumerates Unicode's stable zone identifiers. They are neither
    // the fixed-offset `Etc/*` or POSIX ruler zones nor the newest IANA spelling
    // of a renamed city zone; the compatibility spelling remains canonical in
    // the exposed inventory even though ICU resolves both spellings.
    fn inventory_id(canonical: &str) -> Option<&str> {
        if canonical.starts_with("Etc/")
            || matches!(canonical, "CST6CDT" | "EST5EDT" | "MST7MDT" | "PST8PDT")
        {
            return None;
        }
        Some(match canonical {
            "Africa/Asmara" => "Africa/Asmera",
            "America/Argentina/Buenos_Aires" => "America/Buenos_Aires",
            "America/Argentina/Catamarca" => "America/Catamarca",
            "America/Argentina/Cordoba" => "America/Cordoba",
            "America/Argentina/Jujuy" => "America/Jujuy",
            "America/Argentina/Mendoza" => "America/Mendoza",
            "America/Atikokan" => "America/Coral_Harbour",
            "America/Indiana/Indianapolis" => "America/Indianapolis",
            "America/Kentucky/Louisville" => "America/Louisville",
            "America/Nuuk" => "America/Godthab",
            "Asia/Ho_Chi_Minh" => "Asia/Saigon",
            "Asia/Kathmandu" => "Asia/Katmandu",
            "Asia/Kolkata" => "Asia/Calcutta",
            "Asia/Yangon" => "Asia/Rangoon",
            "Atlantic/Faroe" => "Atlantic/Faeroe",
            "Europe/Kyiv" => "Europe/Kiev",
            "Pacific/Chuuk" => "Pacific/Truk",
            "Pacific/Kanton" => "Pacific/Enderbury",
            "Pacific/Pohnpei" => "Pacific/Ponape",
            zone => zone,
        })
    }
    let mut canonical = BTreeSet::new();
    for zone in IanaParserExtended::new().iter() {
        if let Some(inventory_id) = inventory_id(zone.canonical) {
            canonical.insert(inventory_id.to_owned());
        }
    }
    (!canonical.is_empty()).then(|| canonical.into_iter().collect())
}

/// Zones the time-zone menu offers: host zone first, then the runtime inventory
/// ordered by current UTC offset and canonical id, with a stored alias retained.
pub fn zone_choices(stored: &str, system: &str, at: i64) -> Vec<String> {
    let inventory = time_zone_inventory();
    let mut seen = BTreeSet::new();
    let mut zones = Vec::new();
    let mut push = |zone: &str| {
        if seen.insert(zone.to_owned()) {
            zones.push(zone.to_owned());
        }
    };
    for zone in FALLBACK_ZONES {
        push(zone);
    }
    if let Some(inventory) = inventory {
        for zone in inventory {
            push(&zone);
        }
    }
    push(stored);

    let mut choices: Vec<(String, i64)> = zones
        .into_iter()
        .filter(|zone| zone != system)
        .map(|zone| {
            let offset = zone_offset(&zone, at).unwrap_or(i64::MAX);
            (zone, offset)
        })
        .collect();
    choices.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    let mut ordered = vec![system.to_owned()];
    ordered.extend(choices.into_iter().map(|(zone, _)| zone));
    ordered
}

/// IANA zone a record's stored wall-clock rule interprets its time in.
pub fn record_time_zone(record: &ScheduleRecord) -> Option<String> {
    record_stored_time_zone(record)
}

/// The six clock digits `HHMMSS` of the DTSTART anchor, when present.
fn dtstart_clock(rrule_text: &str) -> Option<String> {
    let bytes = rrule_text.as_bytes();
    for index in 0..bytes.len() {
        if bytes[index] == b'T'
            && index + 6 < bytes.len()
            && bytes[index + 1..index + 7].iter().all(u8::is_ascii_digit)
        {
            return Some(rrule_text[index + 1..index + 7].to_owned());
        }
    }
    None
}

/// Format exact intervals or wall-clock rules without changing precision or zone.
pub fn format_schedule_frequency(
    record: &ScheduleRecord,
    t: &dyn Translate,
    zone: Option<&FrequencyZone>,
) -> String {
    if let ScheduleRecord::RRule(rrule_record) = record {
        let kind = host_frequency_kind(&rrule_record.rrule);
        if kind == HostFrequencyKind::Custom {
            return t.t0("frequency.hostCustom");
        }
        let fields = rrule_rule_fields(&rrule_record.rrule);
        if kind == HostFrequencyKind::Once {
            return t.t0("frequency.once");
        }
        // hostFrequencyKind returns custom for a rule without a DTSTART clock.
        let clock = dtstart_clock(&rrule_record.rrule).unwrap_or_default();
        let hour_num = fields
            .get("BYHOUR")
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_else(|| clock[0..2].parse().unwrap_or(0));
        let minute_num = fields
            .get("BYMINUTE")
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_else(|| clock[2..4].parse().unwrap_or(0));
        let time = clock_label(&format!("{hour_num:02}:{minute_num:02}:{}", &clock[4..6]));
        let time_zone = record_time_zone(record).unwrap_or_else(|| "UTC".to_owned());
        let interval: u64 = fields
            .get("INTERVAL")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1);
        let with_zone = |text: String| -> String {
            if zone.is_some_and(|context| context.system == time_zone) {
                text
            } else {
                let label = zone
                    .map(|context| (context.label)(&time_zone))
                    .unwrap_or_else(|| zone_label(&time_zone, t, crate_now_ms()));
                t.t("frequency.hostZone", &[("rule", text), ("timeZone", label)])
            }
        };
        match kind {
            HostFrequencyKind::Weekly => {
                const DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
                let weekdays: Vec<u32> = fields
                    .get("BYDAY")
                    .map(|value| {
                        value
                            .split(',')
                            .filter_map(|day| {
                                DAYS.iter()
                                    .position(|candidate| *candidate == day)
                                    .map(|index| index as u32 + 1)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.weeklyLocal"
                    } else {
                        "frequency.hostWeeklyInterval"
                    },
                    &[
                        ("weekdays", format_weekdays(&weekdays, t)),
                        ("time", time),
                        ("interval", interval.to_string()),
                    ],
                ));
            }
            HostFrequencyKind::Daily => {
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.dailyLocal"
                    } else {
                        "frequency.hostDailyInterval"
                    },
                    &[("time", time), ("interval", interval.to_string())],
                ));
            }
            HostFrequencyKind::Minutely | HostFrequencyKind::Hourly => {
                let unit = if kind == HostFrequencyKind::Minutely {
                    "minute"
                } else {
                    "hour"
                };
                return t.t(
                    "frequency.every",
                    &[
                        ("value", interval.to_string()),
                        ("unit", unit_label(unit, interval, t)),
                    ],
                );
            }
            HostFrequencyKind::Monthly => {
                let days = fields
                    .get("BYMONTHDAY")
                    .and_then(|value| value.split(',').next())
                    .unwrap_or("")
                    .to_owned();
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.hostMonthly"
                    } else {
                        "frequency.hostMonthlyInterval"
                    },
                    &[
                        ("days", days),
                        ("time", time),
                        ("interval", interval.to_string()),
                    ],
                ));
            }
            _ => return t.t0("frequency.hostCustom"),
        }
    }

    match record {
        ScheduleRecord::After(_) | ScheduleRecord::At(_) => t.t0("frequency.once"),
        ScheduleRecord::Cron(cron_record) => {
            if let Some(parsed) = parse_cron_expression(&cron_record.expression) {
                let rule = cron_preview(&parsed, t, &t.t0("time.locale"));
                return match zone {
                    None => t.t(
                        "frequency.cronRule",
                        &[
                            ("rule", rule),
                            (
                                "timeZone",
                                zone_label(&cron_record.time_zone, t, crate_now_ms()),
                            ),
                        ],
                    ),
                    Some(context) if context.system == cron_record.time_zone => rule,
                    Some(context) => t.t(
                        "frequency.cronRule",
                        &[
                            ("rule", rule),
                            ("timeZone", (context.label)(&cron_record.time_zone)),
                        ],
                    ),
                };
            }
            match zone {
                None => t.t(
                    "frequency.cron",
                    &[(
                        "timeZone",
                        zone_label(&cron_record.time_zone, t, crate_now_ms()),
                    )],
                ),
                Some(context) if context.system == cron_record.time_zone => {
                    t.t0("frequency.cronLocal")
                }
                Some(context) => t.t(
                    "frequency.cron",
                    &[("timeZone", (context.label)(&cron_record.time_zone))],
                ),
            }
        }
        ScheduleRecord::Daily(daily) => {
            let time = clock_label(&daily.time);
            match zone {
                None => t.t(
                    "frequency.daily",
                    &[
                        ("time", time),
                        ("timeZone", zone_label(&daily.time_zone, t, crate_now_ms())),
                    ],
                ),
                Some(context) if context.system == daily.time_zone => {
                    t.t("frequency.dailyLocal", &[("time", time)])
                }
                Some(context) => t.t(
                    "frequency.daily",
                    &[
                        ("time", time),
                        ("timeZone", (context.label)(&daily.time_zone)),
                    ],
                ),
            }
        }
        ScheduleRecord::Weekly(weekly) => {
            let weekday_text = format_weekdays(&weekly.weekdays, t);
            let time = clock_label(&weekly.time);
            match zone {
                None => t.t(
                    "frequency.weekly",
                    &[
                        ("weekdays", weekday_text),
                        ("time", time),
                        ("timeZone", zone_label(&weekly.time_zone, t, crate_now_ms())),
                    ],
                ),
                Some(context) if context.system == weekly.time_zone => t.t(
                    "frequency.weeklyLocal",
                    &[("weekdays", weekday_text), ("time", time)],
                ),
                Some(context) => t.t(
                    "frequency.weekly",
                    &[
                        ("weekdays", weekday_text),
                        ("time", time),
                        ("timeZone", (context.label)(&weekly.time_zone)),
                    ],
                ),
            }
        }
        ScheduleRecord::Every(every) => {
            let mut selected = ("second", 1u64);
            for candidate in UNIT_SECONDS {
                if every.every_seconds % candidate.1 == 0 {
                    selected = candidate;
                    break;
                }
            }
            let value = every.every_seconds / selected.1;
            t.t(
                "frequency.every",
                &[
                    ("value", value.to_string()),
                    ("unit", unit_label(selected.0, value, t)),
                ],
            )
        }
        ScheduleRecord::RRule(_) => unreachable!("handled above"),
    }
}

fn civil_of(ms: i64, zone: Option<&str>) -> Option<jiff::civil::DateTime> {
    let timestamp = jiff::Timestamp::from_millisecond(ms).ok()?;
    let time_zone = match zone {
        Some(name) => TimeZone::get(name).ok()?,
        None => TimeZone::system(),
    };
    Some(timestamp.to_zoned_datetime(time_zone).datetime())
}

/// Format one target instant as a localized month-and-day date with its time.
///
/// The year appears only when the instant falls outside the current year in the
/// displayed zone. The locale owns month names, ordering, separators and clock cycle.
pub fn format_schedule_next_run(
    scheduled_at: &str,
    locale: &str,
    time_zone: Option<&str>,
) -> String {
    let Some(at) = parse_instant_ms(scheduled_at) else {
        return scheduled_at.to_owned();
    };
    let now = crate_now_ms();
    let Some(dt) = civil_of(at, time_zone) else {
        return scheduled_at.to_owned();
    };
    let same_year = civil_of(now, time_zone).is_some_and(|now_dt| now_dt.year() == dt.year());
    format_ecma_datetime(locale, dt, !same_year, false, false)
        .unwrap_or_else(|| scheduled_at.to_owned())
}

/// Languages whose absolute date reads the year. Unlisted languages state it.
fn states_year(locale: &str) -> bool {
    let language = locale.to_lowercase();
    let language = language.split('-').next().unwrap_or("en");
    if language == "en" {
        return true;
    }
    if language == "zh" {
        return false;
    }
    true
}

/// Format one target as an absolute time in this device's zone.
pub fn format_schedule_absolute(scheduled_at: &str, locale: &str) -> String {
    let Some(at) = parse_instant_ms(scheduled_at) else {
        return scheduled_at.to_owned();
    };
    let Some(dt) = civil_of(at, None) else {
        return scheduled_at.to_owned();
    };
    format_ecma_datetime(locale, dt, states_year(locale), false, true)
        .unwrap_or_else(|| scheduled_at.to_owned())
}

/// Format the instant a held action becomes available, in this device's zone.
///
/// The clock reads to the second; month and day appear only for another day.
pub fn format_available_at(at: i64, locale: &str, now: i64) -> String {
    let Some(dt) = civil_of(at, None) else {
        return String::new();
    };
    let today = civil_of(now, None).is_some_and(|now_dt| {
        (now_dt.year(), now_dt.month(), now_dt.day()) == (dt.year(), dt.month(), dt.day())
    });
    if today {
        format_ecma_time(locale, dt).unwrap_or_default()
    } else {
        format_ecma_datetime(locale, dt, false, true, true).unwrap_or_default()
    }
}

/// One next-run line as its two texts: the device-zone stamp and the distance.
pub fn next_run_parts(
    scheduled_at: &str,
    locale: &str,
    now: i64,
    t: &dyn Translate,
) -> NextRunParts {
    NextRunParts {
        absolute: format_schedule_absolute(scheduled_at, locale),
        relative: format!("({})", format_schedule_relative(scheduled_at, now, t)),
    }
}

/// Format a relative target using the largest natural clock unit.
pub fn format_schedule_relative(scheduled_at: &str, now: i64, t: &dyn Translate) -> String {
    let Some(target) = parse_instant_ms(scheduled_at) else {
        // ECMAScript arithmetic on NaN stays NaN: it is neither future nor zero,
        // so the overdue template receives the lexical value `NaN` in seconds.
        return t.t(
            "relative.overdue",
            &[
                ("value", "NaN".to_owned()),
                ("unit", unit_label("second", 0, t)),
            ],
        );
    };
    let difference = target.saturating_sub(now);
    if difference == 0 {
        return t.t0("relative.now");
    }
    let absolute_seconds = difference.unsigned_abs() as f64 / SECOND_MS as f64;
    let mut selected = ("second", 1u64);
    for candidate in UNIT_SECONDS {
        if absolute_seconds >= candidate.1 as f64 {
            selected = candidate;
            break;
        }
    }
    let raw = absolute_seconds / selected.1 as f64;
    let value = if difference > 0 {
        raw.ceil()
    } else {
        raw.floor()
    }
    .max(1.0) as u64;
    let unit = unit_label(selected.0, value, t);
    t.t(
        if difference > 0 {
            "relative.future"
        } else {
            "relative.overdue"
        },
        &[("value", value.to_string()), ("unit", unit)],
    )
}

/// A record-like value that exposes the next-run instant used for ordering.
///
/// This local trait is the narrow cross-lane facade needed because TypeScript's
/// structural generic can order both plain records and catalog entries carrying
/// a delivery floor; no neighboring owner is edited to provide it.
pub trait ScheduleOrderKey {
    fn order_key(&self) -> String;
}

impl ScheduleOrderKey for ScheduleRecord {
    fn order_key(&self) -> String {
        self.scheduled_at().to_owned()
    }
}

impl ScheduleOrderKey for ScheduleCatalogEntry {
    fn order_key(&self) -> String {
        task_next_run_at(self.scheduled_at(), self.delivery_floor_ends_at.as_deref())
    }
}

/// Order overdue records first and future records by ascending target time,
/// preserving input order for equal targets.
pub fn order_schedule_records<T>(records: &[T], now: i64) -> Vec<T>
where
    T: ScheduleOrderKey + Clone,
{
    order_records_with_key(records, now, ScheduleOrderKey::order_key)
}

/// Callback form used by catalog projections whose next-run key is computed
/// outside the two built-in record shapes.
pub fn order_records_with_key<T, F>(records: &[T], now: i64, next_run: F) -> Vec<T>
where
    T: Clone,
    F: Fn(&T) -> String,
{
    let mut indexed: Vec<(usize, T)> = records.iter().cloned().enumerate().collect();
    indexed.sort_by(|left, right| {
        let left_time = parse_instant_ms_lenient(&next_run(&left.1));
        let right_time = parse_instant_ms_lenient(&next_run(&right.1));
        let left_overdue = left_time <= now;
        let right_overdue = right_time <= now;
        right_overdue
            .cmp(&left_overdue)
            .then(left_time.cmp(&right_time))
            .then(left.0.cmp(&right.0))
    });
    indexed.into_iter().map(|(_, record)| record).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::copy::ScheduleCopy;
    use crate::units::u148a::model::{AtScheduleRecord, EveryScheduleRecord, WeeklyScheduleRecord};

    fn t_en() -> ScheduleCopy {
        ScheduleCopy::manager("en")
    }

    fn weekly_record() -> WeeklyScheduleRecord {
        WeeklyScheduleRecord {
            id: "task".into(),
            title: "Weekly".into(),
            prompt: "p".into(),
            time: "09:30:00.000".into(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![1, 3],
            scheduled_at: "2026-10-01T15:00:00.000Z".into(),
        }
    }

    #[test]
    fn exact_clock_label_rules() {
        assert_eq!(clock_label("09:30:00.000"), "09:30");
        assert_eq!(clock_label("09:30:15.000"), "09:30:15");
        assert_eq!(clock_label("09:30:15.123"), "09:30:15");
        assert_eq!(clock_label("1:00:00"), "1:00");
    }

    #[test]
    fn weekdays_use_locale_copy_and_out_of_range_fallback() {
        let t = t_en();
        assert_eq!(format_weekdays(&[1, 3, 7], &t), "Mon, Wed, Sun");
        assert_eq!(format_weekdays(&[0], &t), "Mon");
        assert_eq!(format_weekdays(&[8], &t), "Mon");
    }

    #[test]
    fn frequency_formats_weekly_and_fixed_intervals() {
        let t = t_en();
        let weekly = ScheduleRecord::Weekly(weekly_record());
        assert_eq!(
            format_schedule_frequency(&weekly, &t, None),
            format!(
                "Weekly on Mon, Wed at 09:30 ({})",
                zone_label("Asia/Shanghai", &t, crate_now_ms())
            )
        );
        let zone = FrequencyZone {
            system: "Asia/Shanghai",
            label: &|zone| zone.to_owned(),
        };
        assert_eq!(
            format_schedule_frequency(&weekly, &t, Some(&zone)),
            "Weekly on Mon, Wed at 09:30"
        );

        let every = ScheduleRecord::Every(EveryScheduleRecord {
            id: "task".into(),
            title: "t".into(),
            prompt: "p".into(),
            every_seconds: 7_200,
            scheduled_at: "2026-10-01T15:00:00.000Z".into(),
        });
        assert_eq!(format_schedule_frequency(&every, &t, None), "Every 2 hours");
    }

    #[test]
    fn relative_rounding_matches_oracle_examples() {
        let t = t_en();
        let now = parse_instant_ms("2026-10-01T15:00:00.000Z").unwrap();
        assert_eq!(
            format_schedule_relative("2026-10-01T15:00:00.000Z", now, &t),
            "Due now"
        );
        assert_eq!(
            format_schedule_relative("2026-10-01T15:00:00.500Z", now, &t),
            "in 1 second"
        );
        assert_eq!(
            format_schedule_relative("2026-10-01T15:01:01.000Z", now, &t),
            "in 2 minutes"
        );
        assert_eq!(
            format_schedule_relative("2026-10-01T14:00:00.000Z", now, &t),
            "1 hour overdue"
        );
        assert_eq!(
            format_schedule_relative("not an instant", now, &t),
            "NaN seconds overdue"
        );
    }

    #[test]
    fn ordering_is_overdue_then_time_then_input_order() {
        let make = |id: &str, scheduled_at: &str| {
            ScheduleRecord::At(AtScheduleRecord {
                id: id.into(),
                title: id.into(),
                prompt: "p".into(),
                scheduled_at: scheduled_at.into(),
            })
        };
        let first = make("first", "2026-10-01T15:00:00.000Z");
        let second = make("second", "2026-10-01T15:00:00.000Z");
        let later = make("later", "2026-10-02T15:00:00.000Z");
        let now = parse_instant_ms("2026-10-01T15:00:00.000Z").unwrap();
        let ordered = order_schedule_records(&[later.clone(), first.clone(), second.clone()], now);
        assert_eq!(
            ordered.iter().map(|record| record.id()).collect::<Vec<_>>(),
            vec!["first", "second", "later"]
        );
    }

    #[test]
    fn inventory_is_canonical_and_zone_choices_are_offset_ordered() {
        let inventory = time_zone_inventory().expect("bundled tzdb inventory");
        assert_eq!(inventory.len(), 418);
        assert!(inventory.contains(&"America/Los_Angeles".to_owned()));
        assert!(inventory.contains(&"Asia/Calcutta".to_owned()));
        assert!(inventory.contains(&"Europe/Kiev".to_owned()));
        assert!(!inventory.contains(&"US/Pacific".to_owned()));
        assert!(!inventory.contains(&"Asia/Kolkata".to_owned()));
        assert!(!inventory.contains(&"Europe/Kyiv".to_owned()));
        assert!(!inventory.iter().any(|zone| zone.starts_with("Etc/")));
        assert!(!inventory.contains(&"PST8PDT".to_owned()));
        let at = parse_instant_ms("2026-01-15T00:00:00.000Z").unwrap();
        let choices = zone_choices("Asia/Shanghai", "Asia/Shanghai", at);
        assert_eq!(choices[0], "Asia/Shanghai");
        let los = choices
            .iter()
            .position(|z| z == "America/Los_Angeles")
            .unwrap();
        let utc = choices.iter().position(|z| z == "UTC").unwrap();
        let tokyo = choices.iter().position(|z| z == "Asia/Tokyo").unwrap();
        assert!(los < utc && utc < tokyo, "{choices:?}");
    }

    fn host_record(rule: &str) -> ScheduleRecord {
        ScheduleRecord::RRule(crate::units::u148a::model::RRuleScheduleRecord {
            id: "task-host".into(),
            title: "Host".into(),
            prompt: "Host".into(),
            rrule: format!("DTSTART;TZID=Asia/Shanghai:20261005T090000\nRRULE:{rule}"),
            scheduled_at: "2026-10-05T01:00:00.000Z".into(),
        })
    }

    #[test]
    fn rrule_frequency_matches_oracle_vectors() {
        let t = t_en();
        let zone = FrequencyZone {
            system: "Asia/Shanghai",
            label: &|zone| zone.to_owned(),
        };
        let vectors = [
            ("FREQ=WEEKLY;BYDAY=MO;COUNT=3", "Custom"),
            ("FREQ=DAILY;COUNT=1", "Once"),
            ("FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "Daily at 09:00"),
            ("FREQ=DAILY;INTERVAL=2", "Every 2 days at 09:00"),
            (
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE",
                "Every 2 weeks on Mon, Wed at 09:00",
            ),
            ("FREQ=MINUTELY;INTERVAL=15", "Every 15 minutes"),
            ("FREQ=HOURLY;INTERVAL=2", "Every 2 hours"),
            (
                "FREQ=MONTHLY;INTERVAL=1;BYMONTHDAY=15,-1;BYSETPOS=1",
                "Monthly on day 15 at 09:00, or month end",
            ),
            (
                "FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=15,-1;BYSETPOS=1",
                "Every 3 months on day 15 at 09:00, or month end",
            ),
        ];
        for (rule, expected) in vectors {
            assert_eq!(
                format_schedule_frequency(&host_record(rule), &t, Some(&zone)),
                expected,
                "{rule}"
            );
        }
    }

    #[test]
    fn next_run_matches_exact_oracle_examples() {
        assert_eq!(
            format_schedule_next_run("2001-10-01T15:00:00.000Z", "en", Some("UTC")),
            "Oct 1, 2001, 3:00 PM"
        );
        assert_eq!(
            format_schedule_next_run("2001-10-01T15:00:00.000Z", "zh-CN", Some("Asia/Shanghai")),
            "2001年10月1日 23:00"
        );
        assert_eq!(
            format_schedule_next_run("not an instant", "en", None),
            "not an instant"
        );
    }

    fn local_ms(year: i16, month: i8, day: i8, hour: i8, minute: i8, second: i8) -> i64 {
        jiff::civil::date(year, month, day)
            .at(hour, minute, second, 0)
            .to_zoned_datetime(TimeZone::system())
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    #[test]
    fn available_at_matches_exact_oracle_examples() {
        let now = local_ms(2026, 10, 19, 12, 0, 0);
        let today = local_ms(2026, 10, 19, 15, 51, 37);
        let tomorrow = local_ms(2026, 10, 20, 15, 51, 37);
        assert_eq!(format_available_at(today, "en", now), "15:51:37");
        assert_eq!(format_available_at(today, "zh-CN", now), "15:51:37");
        assert_eq!(format_available_at(tomorrow, "en", now), "Oct 20, 15:51:37");
        assert_eq!(
            format_available_at(tomorrow, "zh-CN", now),
            "10月20日 15:51:37"
        );
        assert_eq!(
            format_available_at(local_ms(2026, 10, 20, 0, 0, 5), "en", now),
            "Oct 20, 00:00:05"
        );
    }

    #[test]
    fn absolute_year_policy_matches_oracle() {
        let instant = "2026-10-01T15:00:00.000Z";
        assert!(format_schedule_absolute(instant, "en").contains("2026"));
        assert!(!format_schedule_absolute(instant, "zh-CN").contains("2026"));
        assert!(format_schedule_absolute(instant, "de").contains("2026"));
        assert_eq!(
            format_schedule_absolute("not an instant", "en"),
            "not an instant"
        );
    }

    #[test]
    fn icu_date_and_zone_formatting_match_oracle_examples() {
        let at = parse_instant_ms("2026-10-01T15:00:00.000Z").unwrap();
        let shown = format_schedule_next_run("2026-10-01T15:00:00.000Z", "en", Some("UTC"));
        if civil_of(crate_now_ms(), Some("UTC")).is_some_and(|now| now.year() == 2026) {
            assert_eq!(shown, "Oct 1, 3:00 PM");
        } else {
            assert_eq!(shown, "Oct 1, 2026, 3:00 PM");
        }
        let english = long_generic_zone_name("Asia/Shanghai", "en", at).unwrap();
        let chinese = long_generic_zone_name("Asia/Shanghai", "zh-CN", at).unwrap();
        assert!(!english.is_empty());
        assert!(!chinese.is_empty());
        assert_ne!(english, chinese);
    }
}
