//! Browser-safe formatting shared by Session and Host reminder catalogs,
//! ported from `schedule-format.ts`. ICU-dependent pieces (long generic zone
//! names, locale month ordering) are isolated behind [`ZoneNames`] so the
//! integration layer can bind CLDR data; the bundled implementation carries
//! the offset arithmetic and English-generic fallback exactly.

use jiff::tz::TimeZone;

use super::cron::parse_instant_ms_lenient;
use super::model::ScheduleRecord;
use super::task_cron::{cron_preview, parse_cron_expression};
use super::task_record::{HostFrequencyKind, host_frequency_kind, record_time_zone};
use super::text::{Translate, rrule_rule_fields};

/// Universal fallback when a runtime cannot enumerate its ICU time-zone data.
pub const FALLBACK_ZONES: [&str; 1] = ["UTC"];

/// Host-zone context a frequency line uses to omit or name a rule's stored zone.
pub struct FrequencyZone<'a> {
    /// Host's current IANA zone; a rule storing this zone shows no zone.
    pub system: &'a str,
    /// ICU-localized name and offset of one zone.
    pub label: &'a dyn Fn(&str) -> String,
}

/// UTC offset in minutes of one IANA zone at the given instant.
pub fn zone_offset(zone: &str, at: i64) -> Option<i64> {
    let zone = TimeZone::get(zone).ok()?;
    let ts = jiff::Timestamp::from_millisecond(at).ok()?;
    let zoned = ts.to_zoned_datetime(zone);
    Some(i64::from(zoned.offset().seconds()) / 60)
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

/// Localized long-generic zone naming, the one piece of ICU/CLDR data the
/// formatting layer cannot derive from tzdata alone.
pub trait ZoneNames {
    /// The long generic name of `zone` in `locale` at `at`, or `None` when the
    /// runtime cannot name it (matching the oracle's `undefined` path, which
    /// keeps the offset-only label or the IANA id).
    fn long_generic(&self, zone: &str, locale: &str, at: i64) -> Option<String>;
}

/// Fallback namer: no CLDR names, so labels read as the oracle's engine-less
/// fallback (`UTC+08:00 · Asia/Shanghai`, or the bare IANA id).
pub struct IanaZoneNames;

impl ZoneNames for IanaZoneNames {
    fn long_generic(&self, _zone: &str, _locale: &str, _at: i64) -> Option<String> {
        None
    }
}

/// Localize one IANA zone prefixed by its current UTC offset.
///
/// The raw IANA id remains internal unless the runtime cannot name a valid
/// stored alias: `UTC+08:00 · China Standard Time` with CLDR data, and the
/// oracle's engine-less fallback `UTC+08:00 · Asia/Shanghai` without it.
pub fn zone_label_with(zone: &str, t: &dyn Translate, at: i64, names: &dyn ZoneNames) -> String {
    let offset = zone_offset_label(zone, at, &t.t0("time.utcPrefix"));
    let locale = t.t0("time.locale");
    let name = names.long_generic(zone, &locale, at);
    match (offset, name) {
        (Some(offset), Some(name)) => {
            if name.starts_with("GMT") {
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

/// `zoneLabel` with the bundled no-CLDR namer.
pub fn zone_label(zone: &str, t: &dyn Translate, at: i64) -> String {
    zone_label_with(zone, t, at, &IanaZoneNames)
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

/// Zones the time-zone menu offers, in menu order: the host's current zone,
/// followed by the inventory ordered by current UTC offset and canonical id,
/// including a stored alias the inventory omits.
pub fn zone_choices(
    stored: &str,
    system: &str,
    at: i64,
    inventory: Option<&[String]>,
) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut zones: Vec<String> = Vec::new();
    for zone in FALLBACK_ZONES {
        if seen.insert(zone.to_owned()) {
            zones.push(zone.to_owned());
        }
    }
    if let Some(inventory) = inventory {
        for zone in inventory {
            if seen.insert(zone.clone()) {
                zones.push(zone.clone());
            }
        }
    }
    if seen.insert(stored.to_owned()) {
        zones.push(stored.to_owned());
    }
    let mut choices: Vec<(String, i64)> = zones
        .into_iter()
        .filter(|zone| zone != system)
        .map(|zone| {
            let offset = zone_offset(&zone, at).unwrap_or(i64::MAX);
            (zone, offset)
        })
        .collect();
    choices.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    let mut ordered: Vec<String> = vec![system.to_owned()];
    ordered.extend(choices.into_iter().map(|(zone, _)| zone));
    ordered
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
        .map(|&weekday| t.t0(WEEKDAY_KEYS[(weekday.clamp(1, 7) - 1) as usize]))
        .collect::<Vec<_>>()
        .join(&t.t0("frequency.weekday.join"))
}

/// Localized clock text that omits fractional seconds and zero seconds.
fn clock_label(time: &str) -> String {
    let no_fraction = match time.split_once('.') {
        Some((head, _)) => head,
        None => time,
    };
    match no_fraction.strip_suffix(":00") {
        Some(head) if head.len() == 5 => head.to_owned(),
        _ => no_fraction.to_owned(),
    }
}

/// Localized unit word for one integral magnitude.
fn unit_label(unit: &str, value: u64, t: &dyn Translate) -> String {
    t.t(
        &format!("unit.{unit}.{}", if value == 1 { "one" } else { "other" }),
        &[("count", value.to_string())],
    )
}

/// Format exact intervals or wall-clock rules without changing their precision or zone.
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
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or_else(|| clock[0..2].parse().unwrap_or(0));
        let minute_num = fields
            .get("BYMINUTE")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or_else(|| clock[2..4].parse().unwrap_or(0));
        let time = clock_label(&format!("{hour_num:02}:{minute_num:02}:{}", &clock[4..6]));
        let time_zone = record_time_zone(record).unwrap_or_else(|| "UTC".to_owned());
        let interval: u64 = fields
            .get("INTERVAL")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let with_zone = |text: String| -> String {
            if zone.is_some_and(|z| z.system == time_zone) {
                text
            } else {
                let label = zone
                    .map(|z| (z.label)(&time_zone))
                    .unwrap_or_else(|| zone_label(&time_zone, t, crate_now_ms()));
                t.t("frequency.hostZone", &[("rule", text), ("timeZone", label)])
            }
        };
        match kind {
            HostFrequencyKind::Weekly => {
                const DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
                let weekdays: Vec<u32> = fields
                    .get("BYDAY")
                    .map(|v| {
                        v.split(',')
                            .filter_map(|day| {
                                DAYS.iter().position(|d| *d == day).map(|i| i as u32 + 1)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let params = [
                    ("weekdays", format_weekdays(&weekdays, t)),
                    ("time", time),
                    ("interval", interval.to_string()),
                ];
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.weeklyLocal"
                    } else {
                        "frequency.hostWeeklyInterval"
                    },
                    &params,
                ));
            }
            HostFrequencyKind::Daily => {
                let params = [("time", time), ("interval", interval.to_string())];
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.dailyLocal"
                    } else {
                        "frequency.hostDailyInterval"
                    },
                    &params,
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
                    .and_then(|v| v.split(',').next())
                    .unwrap_or("")
                    .to_owned();
                let params = [
                    ("days", days),
                    ("time", time),
                    ("interval", interval.to_string()),
                ];
                return with_zone(t.t(
                    if interval == 1 {
                        "frequency.hostMonthly"
                    } else {
                        "frequency.hostMonthlyInterval"
                    },
                    &params,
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
                    Some(z) if z.system == cron_record.time_zone => rule,
                    Some(z) => t.t(
                        "frequency.cronRule",
                        &[
                            ("rule", rule),
                            ("timeZone", (z.label)(&cron_record.time_zone)),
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
                Some(z) if z.system == cron_record.time_zone => t.t0("frequency.cronLocal"),
                Some(z) => t.t(
                    "frequency.cron",
                    &[("timeZone", (z.label)(&cron_record.time_zone))],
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
                Some(z) if z.system == daily.time_zone => {
                    t.t("frequency.dailyLocal", &[("time", time)])
                }
                Some(z) => t.t(
                    "frequency.daily",
                    &[("time", time), ("timeZone", (z.label)(&daily.time_zone))],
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
                Some(z) if z.system == weekly.time_zone => t.t(
                    "frequency.weeklyLocal",
                    &[("weekdays", weekday_text), ("time", time)],
                ),
                Some(z) => t.t(
                    "frequency.weekly",
                    &[
                        ("weekdays", weekday_text),
                        ("time", time),
                        ("timeZone", (z.label)(&weekly.time_zone)),
                    ],
                ),
            }
        }
        ScheduleRecord::Every(every) => {
            const UNITS: [(&str, u64); 4] = [
                ("day", 86_400),
                ("hour", 3_600),
                ("minute", 60),
                ("second", 1),
            ];
            let mut selected = ("second", 1u64);
            for candidate in UNITS {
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

/// The six clock digits `HHMMSS` of the DTSTART anchor, when present.
fn dtstart_clock(rrule_text: &str) -> Option<String> {
    for line in rrule_text.lines() {
        if line.starts_with("DTSTART") {
            if let Some(pos) = line.find('T') {
                let clock: String = line[pos + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if clock.len() == 6 {
                    return Some(clock);
                }
            }
        }
    }
    None
}

/// Current epoch milliseconds, injected at the integration boundary in the
/// oracle through `Date.now()`; the pure formatting layer samples it here so
/// all zone-offset arithmetic in one render agrees.
pub fn crate_now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

const UNIT_SECONDS: [(&str, u64); 4] = [
    ("day", 86_400),
    ("hour", 3_600),
    ("minute", 60),
    ("second", 1),
];

/// Format a relative target using the largest natural clock unit.
pub fn format_schedule_relative(scheduled_at: &str, now: i64, t: &dyn Translate) -> String {
    let target = parse_instant_ms_lenient(scheduled_at);
    let difference = target - now;
    if difference == 0 {
        return t.t0("relative.now");
    }
    let absolute_seconds = difference.unsigned_abs() as f64 / 1000.0;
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

/// One next-run line as its two texts: the device-zone stamp and the distance.
pub fn next_run_parts(
    scheduled_at: &str,
    locale: &str,
    now: i64,
    t: &dyn Translate,
) -> (String, String) {
    (
        format_schedule_absolute(scheduled_at, locale),
        format!("({})", format_schedule_relative(scheduled_at, now, t)),
    )
}

/// Languages whose absolute date reads the year; every unlisted language states it.
fn states_year(locale: &str) -> bool {
    let language = locale.to_lowercase();
    let language = language.split('-').next().unwrap_or("en");
    !matches!(language, "zh")
}

/// English month short names; the locale-owned rendering for non-English
/// languages uses the same CLDR tables for the built-in languages.
pub fn month_name_short(locale: &str, month: u32) -> &'static str {
    let language = locale.split(['-', '_']).next().unwrap_or("en");
    let table: [&'static str; 12] = match language {
        "zh" | "ja" => [
            "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
        ],
        _ => [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ],
    };
    table[(month.clamp(1, 12) - 1) as usize]
}

fn civil_of(ms: i64, zone: Option<&str>) -> Option<jiff::civil::DateTime> {
    let ts = jiff::Timestamp::from_millisecond(ms).ok()?;
    let tz = match zone {
        Some(name) => TimeZone::get(name).ok()?,
        None => TimeZone::system(),
    };
    Some(ts.to_zoned_datetime(tz).datetime())
}

/// Format one target instant as a localized month-and-day date with its time.
///
/// The year appears only when the instant falls outside the current year in
/// the displayed zone. `en` renders `Dec 31, 9:00 AM`; `zh-CN` renders
/// `12月31日 09:00`. Other built-in languages follow the English field order,
/// which ICU replaces once the integration binds CLDR patterns.
pub fn format_schedule_next_run(
    scheduled_at: &str,
    locale: &str,
    time_zone: Option<&str>,
) -> String {
    let at = match super::cron::parse_instant_ms(scheduled_at) {
        Some(at) => at,
        None => return scheduled_at.to_owned(),
    };
    let now = crate_now_ms();
    let Some(dt) = civil_of(at, time_zone) else {
        return scheduled_at.to_owned();
    };
    let same_year = civil_of(now, time_zone).is_some_and(|now_dt| now_dt.year() == dt.year());
    let month = month_name_short(locale, dt.month() as u32);
    let language = locale.split(['-', '_']).next().unwrap_or("en");
    if language == "zh" || language == "ja" {
        let year_part = if same_year {
            String::new()
        } else {
            format!("{}年", dt.year())
        };
        format!(
            "{year_part}{}月{}日 {:02}:{:02}",
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute()
        )
    } else {
        let hour12 = {
            let h = dt.hour() % 12;
            if h == 0 { 12 } else { h }
        };
        let meridiem = if dt.hour() < 12 { "AM" } else { "PM" };
        if same_year {
            format!(
                "{month} {}, {hour12}:{:02} {meridiem}",
                dt.day(),
                dt.minute()
            )
        } else {
            format!(
                "{month} {}, {}, {hour12}:{:02} {meridiem}",
                dt.day(),
                dt.year(),
                dt.minute()
            )
        }
    }
}

/// Format one target as an absolute time in this device's zone.
///
/// The locale owns the month name, field order, and separators: English reads
/// `Sep 19, 2026, 15:51`; Chinese reads `9月19日 15:51` without the year.
pub fn format_schedule_absolute(scheduled_at: &str, locale: &str) -> String {
    let at = match super::cron::parse_instant_ms(scheduled_at) {
        Some(at) => at,
        None => return scheduled_at.to_owned(),
    };
    let Some(dt) = civil_of(at, None) else {
        return scheduled_at.to_owned();
    };
    let month = month_name_short(locale, dt.month() as u32);
    let language = locale.split(['-', '_']).next().unwrap_or("en");
    if language == "zh" || language == "ja" {
        let year_part = if states_year(locale) {
            format!("{}年", dt.year())
        } else {
            String::new()
        };
        format!(
            "{year_part}{}月{}日 {:02}:{:02}",
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute()
        )
    } else if states_year(locale) {
        format!(
            "{month} {}, {}, {:02}:{:02}",
            dt.day(),
            dt.year(),
            dt.hour(),
            dt.minute()
        )
    } else {
        format!("{month} {}, {:02}:{:02}", dt.day(), dt.hour(), dt.minute())
    }
}

/// Format the instant a held action becomes available, in this device's zone.
///
/// The clock reads to the second, and the month and day appear only for another day.
pub fn format_available_at(at: i64, locale: &str, now: i64) -> String {
    let Some(dt) = civil_of(at, None) else {
        return String::new();
    };
    let today = civil_of(now, None).is_some_and(|now_dt| {
        (now_dt.year(), now_dt.month(), now_dt.day()) == (dt.year(), dt.month(), dt.day())
    });
    let clock = format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second());
    if today {
        return clock;
    }
    let month = month_name_short(locale, dt.month() as u32);
    let language = locale.split(['-', '_']).next().unwrap_or("en");
    if language == "zh" || language == "ja" {
        format!("{}月{}日 {clock}", dt.month(), dt.day())
    } else {
        format!("{month} {}, {clock}", dt.day())
    }
}

/// Order overdue records first and future records by ascending target time.
pub fn order_schedule_records<T, F>(records: &[T], now: i64, next_run: F) -> Vec<T>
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
    use super::super::copy::ScheduleCopy;
    use super::super::model::*;
    use super::*;

    fn t_en() -> ScheduleCopy {
        ScheduleCopy::manager("en")
    }

    fn weekly_record() -> ScheduleRecord {
        ScheduleRecord::Weekly(WeeklyScheduleRecord {
            id: "task".into(),
            title: "Weekly".into(),
            prompt: "p".into(),
            time: "09:30:00.000".into(),
            time_zone: "Asia/Shanghai".into(),
            weekdays: vec![1, 3],
            scheduled_at: "2026-10-01T15:00:00.000Z".into(),
        })
    }

    #[test]
    fn weekly_frequency_names_weekdays() {
        let text = format_schedule_frequency(&weekly_record(), &t_en(), None);
        assert!(text.contains("Mon"), "{text}");
        assert!(text.contains("Wed"), "{text}");
        assert!(text.contains("09:30"), "{text}");
    }

    #[test]
    fn weekly_local_omits_system_zone() {
        let zone = FrequencyZone {
            system: "Asia/Shanghai",
            label: &|z| z.to_owned(),
        };
        let text = format_schedule_frequency(&weekly_record(), &t_en(), Some(&zone));
        assert!(!text.contains("Shanghai"), "{text}");
    }

    #[test]
    fn every_frequency_picks_largest_unit() {
        let record = ScheduleRecord::Every(EveryScheduleRecord {
            id: "task".into(),
            title: "t".into(),
            prompt: "p".into(),
            every_seconds: 301,
            scheduled_at: "2026-10-01T15:00:00.000Z".into(),
        });
        assert_eq!(
            format_schedule_frequency(&record, &t_en(), None),
            "Every 301 seconds"
        );
        let record = ScheduleRecord::Every(EveryScheduleRecord {
            id: "task".into(),
            title: "t".into(),
            prompt: "p".into(),
            every_seconds: 7200,
            scheduled_at: "2026-10-01T15:00:00.000Z".into(),
        });
        assert_eq!(
            format_schedule_frequency(&record, &t_en(), None),
            "Every 2 hours"
        );
    }

    #[test]
    fn relative_formatting() {
        let t = t_en();
        let now = super::super::cron::parse_instant_ms("2026-10-01T15:00:00.000Z").unwrap();
        assert_eq!(
            format_schedule_relative("2026-10-01T15:00:00.000Z", now, &t),
            "Due now"
        );
        let future = format_schedule_relative("2026-10-01T16:00:00.000Z", now, &t);
        assert!(future.contains('1'), "{future}");
    }

    #[test]
    fn zone_choices_order() {
        let inventory: Vec<String> = ["Europe/Paris", "America/Los_Angeles", "Asia/Tokyo", "UTC"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let at = super::super::cron::parse_instant_ms("2026-01-15T00:00:00.000Z").unwrap();
        let choices = zone_choices("Asia/Shanghai", "Asia/Shanghai", at, Some(&inventory));
        assert_eq!(choices[0], "Asia/Shanghai");
        let la = choices
            .iter()
            .position(|z| z == "America/Los_Angeles")
            .unwrap();
        let utc = choices.iter().position(|z| z == "UTC").unwrap();
        let tokyo = choices.iter().position(|z| z == "Asia/Tokyo").unwrap();
        assert!(la < utc && utc < tokyo, "{choices:?}");
    }

    #[test]
    fn clock_label_trims() {
        assert_eq!(clock_label("09:30:00.000"), "09:30");
        assert_eq!(clock_label("09:30:15.000"), "09:30:15");
    }
}
