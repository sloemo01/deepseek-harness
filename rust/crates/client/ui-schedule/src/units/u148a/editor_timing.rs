//! Lossless guided and Custom editor projections for typed Schedule timing,
//! ported from `editor-timing.ts`.

use jiff::tz::TimeZone;

use super::cron::Cron;
use super::model::{
    AtInput, CronInput, DailyInput, LocalAtInput, ScheduleCatalogEntry, ScheduleRecord,
    ScheduleTiming, WeeklyInput,
};
use super::rrule::RRule;
use super::task_record::{HostFrequencyKind, host_frequency_kind};
use super::text::rrule_rule_fields;

/// Periods represented by guided controls, plus a lossless advanced editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrequencyPreset {
    Once,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Advanced,
}

impl FrequencyPreset {
    /// The oracle's string discriminants.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Minutely => "minutely",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Advanced => "advanced",
        }
    }
}

/// Editable values that determine one typed timing selector.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingDraft {
    pub frequency: FrequencyPreset,
    pub interval: String,
    pub start: String,
    pub time_zone: String,
    pub rrule: String,
    /// Stored typed timing, retained in Custom and used to anchor guided edits
    /// to the current period.
    pub retained_timing: Option<ScheduleTiming>,
    pub weekdays: Vec<u32>,
    /// Day of the month; a month without that day runs on its last day.
    pub month_day: u32,
    /// Daily `HH:MM` clock time.
    pub daily_time: String,
}

const WEEKDAY: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Render an instant as the selected zone's local date and clock time.
pub fn start_in_zone(time_zone: &str, at: i64) -> String {
    let zone = TimeZone::get(time_zone).unwrap_or(TimeZone::UTC);
    let Some(ts) = jiff::Timestamp::from_millisecond(at).ok() else {
        return String::new();
    };
    let dt = ts.to_zoned_datetime(zone).datetime();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// Device-local zone name; the integration layer binds the platform default.
pub fn system_time_zone() -> String {
    TimeZone::system().iana_name().unwrap_or("UTC").to_owned()
}

/// ISO weekday (Monday 1 .. Sunday 7) of one `YYYY-MM-DD` date.
fn iso_weekday_of(date: &str) -> u32 {
    let Ok(parsed) = date.parse::<jiff::civil::Date>() else {
        return 1;
    };
    u32::try_from(parsed.weekday().to_monday_zero_offset()).unwrap_or(0) + 1
}

/// Initial form values for a new schedule: guided timing with a one-hour-ahead
/// one-shot default.
pub fn default_timing() -> TimingDraft {
    default_timing_at(now_ms(), &system_time_zone())
}

/// `defaultTiming` at an explicit instant and zone, for deterministic tests.
pub fn default_timing_at(now: i64, system_zone: &str) -> TimingDraft {
    // Local wall clock one hour ahead, in the device zone (the oracle uses the
    // browser zone, which the integration layer passes as `system_zone`).
    let start = start_in_zone(system_zone, now + 60 * 60_000);
    let start = format!("{}:00", &start[..16]);
    let day: u32 = start[8..10].parse().unwrap_or(1);
    let weekday = iso_weekday_of(&start[..10]);
    TimingDraft {
        frequency: FrequencyPreset::Once,
        interval: "1".to_owned(),
        start: start.clone(),
        time_zone: system_zone.to_owned(),
        rrule: String::new(),
        retained_timing: None,
        weekdays: vec![weekday],
        month_day: day,
        daily_time: start[11..16].to_owned(),
    }
}

fn strip_separators(text: &str) -> String {
    text.chars().filter(|c| *c != '-' && *c != ':').collect()
}

/// Format guided timing as DTSTART and RRULE content lines; return advanced
/// text verbatim. Draft fields and future occurrences require separate validation.
pub fn rrule_from_draft(draft: &TimingDraft, interval_from_now: bool) -> String {
    if draft.frequency == FrequencyPreset::Advanced {
        return draft.rrule.clone();
    }
    let now = now_ms();
    let anchor = if interval_from_now
        && matches!(
            draft.frequency,
            FrequencyPreset::Minutely | FrequencyPreset::Hourly
        ) {
        start_in_zone(&draft.time_zone, now / 60_000 * 60_000)
    } else {
        draft.start.clone()
    };
    let time = if draft.frequency == FrequencyPreset::Daily {
        format!("{}:00", draft.daily_time)
    } else {
        anchor[11..].to_owned()
    };
    let mut start = strip_separators(&format!("{}T{}", &anchor[..10], time));
    let freq_text = match draft.frequency {
        FrequencyPreset::Minutely => "MINUTELY",
        FrequencyPreset::Hourly => "HOURLY",
        FrequencyPreset::Daily => "DAILY",
        FrequencyPreset::Weekly => "WEEKLY",
        FrequencyPreset::Monthly => "MONTHLY",
        _ => "DAILY",
    };
    let rule = match draft.frequency {
        FrequencyPreset::Once => "FREQ=DAILY;COUNT=1".to_owned(),
        FrequencyPreset::Minutely | FrequencyPreset::Hourly => {
            format!("FREQ={freq_text};INTERVAL={}", draft.interval)
        }
        FrequencyPreset::Daily => {
            let hour: u32 = draft.daily_time[..2].parse().unwrap_or(0);
            let minute: u32 = draft.daily_time[3..5].parse().unwrap_or(0);
            format!(
                "FREQ=DAILY;INTERVAL={};BYHOUR={hour};BYMINUTE={minute}",
                draft.interval
            )
        }
        FrequencyPreset::Weekly => {
            let days = draft
                .weekdays
                .iter()
                .map(|day| WEEKDAY[((*day).clamp(1, 7) - 1) as usize])
                .collect::<Vec<_>>()
                .join(",");
            format!("FREQ=WEEKLY;INTERVAL={};BYDAY={days}", draft.interval)
        }
        FrequencyPreset::Monthly => {
            format!(
                "FREQ=MONTHLY;INTERVAL={};BYMONTHDAY={},-1;BYSETPOS=1",
                draft.interval, draft.month_day
            )
        }
        FrequencyPreset::Advanced => unreachable!("advanced returned above"),
    };
    if interval_from_now
        && draft.retained_timing.is_some()
        && !matches!(
            draft.frequency,
            FrequencyPreset::Once | FrequencyPreset::Minutely | FrequencyPreset::Hourly
        )
    {
        let clock = if draft.frequency == FrequencyPreset::Daily {
            String::new()
        } else {
            let hour: u32 = time[..2].parse().unwrap_or(0);
            let minute: u32 = time[3..5].parse().unwrap_or(0);
            format!(";BYHOUR={hour};BYMINUTE={minute}")
        };
        // Anchor the interval grid to this period so an earlier edited clock
        // can still occur within it.
        let second: u32 = time[6..8].parse().unwrap_or(0);
        let probe = format!(
            "DTSTART;TZID={}:{}\nRRULE:{rule}{clock};BYSECOND={second}",
            draft.time_zone,
            strip_separators(&start_in_zone(&draft.time_zone, now))
        );
        let next = RRule::parse(&probe).ok().and_then(|rule| rule.next_ms(now));
        // Callers reject invalid drafts; the Host rejects exhaustion. BYSECOND
        // would make this probe Custom.
        let Some(next) = next else { return probe };
        start = strip_separators(&start_in_zone(&draft.time_zone, next));
    }
    format!("DTSTART;TZID={}:{start}\nRRULE:{rule}", draft.time_zone)
}

/// Recover only supported form rules; unknown rules remain verbatim in Advanced mode.
pub fn timing_from_record(record: &ScheduleCatalogEntry) -> TimingDraft {
    timing_from_record_at(record, now_ms(), &system_time_zone())
}

/// `timingFromRecord` at an explicit instant and device zone, for deterministic tests.
pub fn timing_from_record_at(
    entry: &ScheduleCatalogEntry,
    now: i64,
    system_zone: &str,
) -> TimingDraft {
    let initial = default_timing_at(now, system_zone);
    let record = &entry.record;
    if let ScheduleRecord::Cron(cron) = record {
        return TimingDraft {
            frequency: FrequencyPreset::Advanced,
            rrule: cron.expression.clone(),
            time_zone: cron.time_zone.clone(),
            ..initial
        };
    }
    if !matches!(record, ScheduleRecord::RRule(_)) {
        let scheduled_at_ms = super::cron::parse_instant_ms_lenient(record.scheduled_at());
        let (retained_timing, stored_zone): (ScheduleTiming, Option<String>) = match record {
            ScheduleRecord::After(_) | ScheduleRecord::At(_) => (
                ScheduleTiming::At {
                    at: AtInput::Instant(record.scheduled_at().to_owned()),
                },
                None,
            ),
            ScheduleRecord::Every(every) => (
                ScheduleTiming::Every {
                    every_seconds: every.every_seconds,
                },
                Some("UTC".to_owned()),
            ),
            ScheduleRecord::Daily(daily) => (
                ScheduleTiming::Daily {
                    daily: DailyInput {
                        time: daily.time.clone(),
                        time_zone: daily.time_zone.clone(),
                    },
                },
                Some(daily.time_zone.clone()),
            ),
            ScheduleRecord::Weekly(weekly) => (
                ScheduleTiming::Weekly {
                    weekly: WeeklyInput {
                        time: weekly.time.clone(),
                        time_zone: weekly.time_zone.clone(),
                        weekdays: weekly.weekdays.clone(),
                    },
                },
                Some(weekly.time_zone.clone()),
            ),
            ScheduleRecord::Cron(_) | ScheduleRecord::RRule(_) => unreachable!(),
        };
        let mut time_zone = stored_zone.unwrap_or_else(|| initial.time_zone.clone());
        let mut start = start_in_zone(&time_zone, scheduled_at_ms);
        if matches!(record, ScheduleRecord::After(_) | ScheduleRecord::At(_)) {
            // A local time that cannot round-trip to the stored instant needs
            // an unambiguous UTC display.
            let round_trip = {
                let zone = TimeZone::get(&time_zone).unwrap_or(TimeZone::UTC);
                parse_local_instant(&start, &zone) == Some(scheduled_at_ms / 1_000 * 1_000)
            };
            if !round_trip {
                time_zone = "UTC".to_owned();
                start = start_in_zone(&time_zone, scheduled_at_ms);
            }
        }
        let guided = TimingDraft {
            start: start.clone(),
            time_zone: time_zone.clone(),
            retained_timing: Some(retained_timing),
            daily_time: start[11..16].to_owned(),
            month_day: start[8..10].parse().unwrap_or(1),
            weekdays: vec![iso_weekday_of(&start[..10])],
            ..default_timing_at(now, system_zone)
        };
        match record {
            ScheduleRecord::After(_) | ScheduleRecord::At(_) => {
                return TimingDraft {
                    frequency: FrequencyPreset::Once,
                    ..guided
                };
            }
            ScheduleRecord::Every(every) => {
                if every.every_seconds % 60 == 0 {
                    let hourly = every.every_seconds % 3_600 == 0;
                    return TimingDraft {
                        frequency: if hourly {
                            FrequencyPreset::Hourly
                        } else {
                            FrequencyPreset::Minutely
                        },
                        interval: (every.every_seconds / if hourly { 3_600 } else { 60 })
                            .to_string(),
                        ..guided
                    };
                }
            }
            ScheduleRecord::Daily(daily) => {
                if is_integral_clock(&daily.time) {
                    return TimingDraft {
                        frequency: FrequencyPreset::Daily,
                        daily_time: daily.time[..5].to_owned(),
                        ..guided
                    };
                }
            }
            ScheduleRecord::Weekly(weekly) => {
                if is_clock_with_seconds(&weekly.time) {
                    return TimingDraft {
                        frequency: FrequencyPreset::Weekly,
                        start: format!("{}T{}", &start[..10], &weekly.time[..8]),
                        weekdays: weekly.weekdays.clone(),
                        ..guided
                    };
                }
            }
            ScheduleRecord::Cron(_) | ScheduleRecord::RRule(_) => unreachable!(),
        }
        return TimingDraft {
            frequency: FrequencyPreset::Advanced,
            rrule: String::new(),
            ..guided
        };
    }
    let ScheduleRecord::RRule(rrule_record) = record else {
        unreachable!()
    };
    let kind = host_frequency_kind(&rrule_record.rrule);
    let fields = rrule_rule_fields(&rrule_record.rrule);
    let start_match = parse_dtstart(&rrule_record.rrule);
    let start = match &start_match {
        None => initial.start.clone(),
        Some((_, digits)) => format!(
            "{}-{}-{}T{}:{}:{}",
            &digits[0..4],
            &digits[4..6],
            &digits[6..8],
            &digits[9..11],
            &digits[11..13],
            &digits[13..15]
        ),
    };
    let by_day: Vec<u32> = fields
        .get("BYDAY")
        .map(|value| {
            value
                .split(',')
                .filter_map(|day| WEEKDAY.iter().position(|d| *d == day).map(|i| i as u32 + 1))
                .collect()
        })
        .unwrap_or_default();
    // A guided daily rule names one hour and one minute, or neither and keeps
    // the DTSTART clock.
    let hour = fields
        .get("BYHOUR")
        .cloned()
        .unwrap_or_else(|| start[11..13].to_owned());
    let minute = fields
        .get("BYMINUTE")
        .cloned()
        .unwrap_or_else(|| start[14..16].to_owned());
    let month_day = if kind == HostFrequencyKind::Monthly {
        fields
            .get("BYMONTHDAY")
            .and_then(|v| v.split(',').next().and_then(|d| d.parse().ok()))
    } else {
        None
    };
    let start_weekday = iso_weekday_of(&start[..10]);
    TimingDraft {
        frequency: if kind == HostFrequencyKind::Custom {
            FrequencyPreset::Advanced
        } else {
            match kind {
                HostFrequencyKind::Once => FrequencyPreset::Once,
                HostFrequencyKind::Minutely => FrequencyPreset::Minutely,
                HostFrequencyKind::Hourly => FrequencyPreset::Hourly,
                HostFrequencyKind::Daily => FrequencyPreset::Daily,
                HostFrequencyKind::Weekly => FrequencyPreset::Weekly,
                HostFrequencyKind::Monthly => FrequencyPreset::Monthly,
                HostFrequencyKind::Custom => unreachable!(),
            }
        },
        interval: fields
            .get("INTERVAL")
            .cloned()
            .unwrap_or_else(|| "1".to_owned()),
        start: start.clone(),
        time_zone: start_match
            .and_then(|(zone, _)| zone)
            .unwrap_or_else(|| "UTC".to_owned()),
        rrule: rrule_record.rrule.clone(),
        retained_timing: None,
        weekdays: if by_day.is_empty() {
            vec![start_weekday]
        } else {
            by_day
        },
        month_day: month_day.unwrap_or_else(|| start[8..10].parse().unwrap_or(1)),
        daily_time: if kind == HostFrequencyKind::Daily {
            let hour_num: u32 = hour.parse().unwrap_or(0);
            let minute_num: u32 = minute.parse().unwrap_or(0);
            format!("{hour_num:02}:{minute_num:02}")
        } else {
            start[11..16].to_owned()
        },
    }
}

/// `(zone, digits)` of a DTSTART line, where digits is the full `YYYYMMDDTHHMMSS`.
fn parse_dtstart(rrule_text: &str) -> Option<(Option<String>, String)> {
    for line in rrule_text.lines() {
        if let Some(rest) = line.strip_prefix("DTSTART") {
            let (zone, value) = if let Some(v) = rest.strip_prefix(':') {
                (None, v.trim_end_matches('Z'))
            } else if let Some(zoned) = rest.strip_prefix(";TZID=") {
                let (z, v) = zoned.split_once(':')?;
                (Some(z.to_owned()), v)
            } else {
                continue;
            };
            if value.len() == 15
                && value[..8].bytes().all(|b| b.is_ascii_digit())
                && value.as_bytes().get(8) == Some(&b'T')
                && value[9..].bytes().all(|b| b.is_ascii_digit())
            {
                return Some((zone, value.to_owned()));
            }
        }
    }
    None
}

/// `HH:MM:00` or with a zero fraction.
fn is_integral_clock(time: &str) -> bool {
    // /^\d{2}:\d{2}:00(?:\.0+)?$/
    let bytes = time.as_bytes();
    if time.len() < 8 || bytes[2] != b':' || bytes[5] != b':' {
        return false;
    }
    if !time[..2].bytes().all(|b| b.is_ascii_digit())
        || !time[3..5].bytes().all(|b| b.is_ascii_digit())
        || &time[6..8] != "00"
    {
        return false;
    }
    match time.get(8..) {
        None => true,
        Some(fraction) => {
            fraction.starts_with('.')
                && fraction[1..].chars().all(|c| c == '0')
                && fraction.len() > 1
        }
    }
}

/// `HH:MM:SS` with optional zero fraction.
fn is_clock_with_seconds(time: &str) -> bool {
    // /^\d{2}:\d{2}:\d{2}(?:\.0+)?$/
    let bytes = time.as_bytes();
    if time.len() < 8 || bytes[2] != b':' || bytes[5] != b':' {
        return false;
    }
    if !time[..2].bytes().all(|b| b.is_ascii_digit())
        || !time[3..5].bytes().all(|b| b.is_ascii_digit())
        || !time[6..8].bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    match time.get(8..) {
        None => true,
        Some(fraction) => {
            fraction.is_empty()
                || fraction.starts_with('.')
                    && fraction[1..].chars().all(|c| c == '0')
                    && fraction.len() > 1
        }
    }
}

/// Resolve `YYYY-MM-DDTHH:MM:SS` in one zone to epoch milliseconds.
fn parse_local_instant(local: &str, zone: &TimeZone) -> Option<i64> {
    let dt: jiff::civil::DateTime = local.parse().ok()?;
    super::cron::resolve_local_instant(dt, zone)
}

/// Resolve Custom Cron or RRULE text into its distinct management type.
pub fn timing_from_draft(draft: &TimingDraft, interval_from_now: bool) -> ScheduleTiming {
    if draft.frequency == FrequencyPreset::Advanced {
        if draft.rrule.trim().is_empty() {
            if let Some(retained) = &draft.retained_timing {
                return retained.clone();
            }
        }
        if !draft.rrule.trim_start().starts_with("DTSTART") {
            let expression = draft.rrule.trim();
            let canonical = Cron::parse(expression, &draft.time_zone)
                .map(|cron| cron.expression().to_owned())
                .unwrap_or_else(|_| expression.to_owned());
            return ScheduleTiming::Cron {
                cron: CronInput {
                    expression: canonical,
                    time_zone: draft.time_zone.clone(),
                },
            };
        }
    }
    let rrule = rrule_from_draft(draft, interval_from_now);
    let canonical = if draft.frequency == FrequencyPreset::Advanced {
        RRule::parse(&rrule)
            .ok()
            .map(|rule| rule.expression().to_owned())
    } else {
        None
    };
    ScheduleTiming::RRule {
        rrule: canonical.unwrap_or(rrule),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_rule_from_default_draft() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T08:00:00.000Z").unwrap();
        let draft = default_timing_at(now, "UTC");
        assert_eq!(draft.frequency, FrequencyPreset::Once);
        let text = rrule_from_draft(&draft, false);
        assert!(text.starts_with("DTSTART;TZID=UTC:"), "{text}");
        assert!(text.ends_with("RRULE:FREQ=DAILY;COUNT=1"), "{text}");
    }

    #[test]
    fn weekly_rule_names_weekdays() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T08:00:00.000Z").unwrap();
        let mut draft = default_timing_at(now, "UTC");
        draft.frequency = FrequencyPreset::Weekly;
        draft.weekdays = vec![1, 5];
        let text = rrule_from_draft(&draft, false);
        assert!(text.contains("BYDAY=MO,FR"), "{text}");
    }

    #[test]
    fn monthly_rule_carries_fallback_day() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T08:00:00.000Z").unwrap();
        let mut draft = default_timing_at(now, "UTC");
        draft.frequency = FrequencyPreset::Monthly;
        draft.month_day = 31;
        let text = rrule_from_draft(&draft, false);
        assert!(text.contains("BYMONTHDAY=31,-1;BYSETPOS=1"), "{text}");
    }

    #[test]
    fn advanced_cron_resolves_to_cron_timing() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T08:00:00.000Z").unwrap();
        let mut draft = default_timing_at(now, "UTC");
        draft.frequency = FrequencyPreset::Advanced;
        draft.rrule = "0 9 * * 1-5".to_owned();
        draft.time_zone = "Europe/Berlin".to_owned();
        let timing = timing_from_draft(&draft, false);
        assert_eq!(
            timing,
            ScheduleTiming::Cron {
                cron: CronInput {
                    expression: "0 9 * * 1-5".to_owned(),
                    time_zone: "Europe/Berlin".to_owned()
                }
            }
        );
    }

    #[test]
    fn guided_monthly_round_trips() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T08:00:00.000Z").unwrap();
        let text = {
            let mut draft = default_timing_at(now, "UTC");
            draft.frequency = FrequencyPreset::Monthly;
            draft.month_day = 15;
            rrule_from_draft(&draft, false)
        };
        let entry = ScheduleCatalogEntry {
            record: ScheduleRecord::RRule(super::super::model::RRuleScheduleRecord {
                id: "t".into(),
                title: "t".into(),
                prompt: "p".into(),
                rrule: text.clone(),
                scheduled_at: "2026-07-15T09:00:00.000Z".into(),
            }),
            target: super::super::model::ScheduleTarget::Session {
                session_id: "s".into(),
            },
            involved_session_ids: vec![],
            status: super::super::model::CatalogStatus::Active,
            created_at: None,
            updated_at: None,
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        };
        let recovered = timing_from_record_at(&entry, now, "UTC");
        assert_eq!(recovered.frequency, FrequencyPreset::Monthly);
        assert_eq!(recovered.month_day, 15);
    }
}
