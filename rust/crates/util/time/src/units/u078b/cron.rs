//! Strict five-field Cron parsing and bounded zone-aware occurrence arithmetic.

use serde::{Deserialize, Serialize};

use crate::units::u078b::calendar::{Date, DateTime, format_utc_instant};
use crate::units::u078b::instant::{
    MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, TimeZoneResult, canonicalize_time_zone,
    is_four_digit_year_instant,
};
use crate::units::u078b::recurrence::{
    RecurrenceInputError, RecurrenceOccurrence, RecurrenceRejection, RecurrenceResult,
    recurrence_decision,
};
use crate::units::u078b::tz;

/// Gregorian calendar repetition bound for forward and backward searches.
pub const CRON_SEARCH_HORIZON_YEARS: i64 = 400;

#[derive(Debug, Clone, Copy)]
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

#[derive(Debug, Clone)]
struct ParsedCronField {
    values: Vec<i32>,
    canonical: String,
    star: bool,
}

/// Parsed five-field cron rule: canonical text plus every field's matched values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CronFields {
    pub expression: String,
    pub minutes: Vec<i32>,
    pub hours: Vec<i32>,
    pub days_of_month: Vec<i32>,
    pub months: Vec<i32>,
    pub days_of_week: Vec<i32>,
    pub day_of_month_star: bool,
    pub day_of_week_star: bool,
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for character in value.chars() {
        match character {
            '\"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            character if character < '\u{20}' => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out.push('\"');
    out
}

fn invalid_cron_field(spec: CronFieldSpec, element: &str) -> RecurrenceInputError {
    RecurrenceInputError::syntax(format!(
        "cron.expression {} field element {} must be *, a value, a-b, */n, a-b/n, or a comma-separated list of those.",
        spec.name,
        json_string(element)
    ))
}

fn cron_field_value(text: &str, spec: CronFieldSpec) -> Result<i32, RecurrenceInputError> {
    let value = text.parse::<i32>().ok();
    let Some(value) = value.filter(|value| *value >= spec.min && *value <= spec.max) else {
        return Err(RecurrenceInputError::syntax(format!(
            "cron.expression {} field value {} is outside {}-{}.",
            spec.name, text, spec.min, spec.max
        )));
    };
    Ok(value)
}

fn cron_field_step(text: &str, spec: CronFieldSpec) -> Result<i32, RecurrenceInputError> {
    let step = text.parse::<i32>().ok().filter(|step| *step >= 1);
    step.ok_or_else(|| {
        RecurrenceInputError::syntax(format!(
            "cron.expression {} field step must be a positive integer.",
            spec.name
        ))
    })
}

fn cron_field_values(raw: &str, spec: CronFieldSpec) -> Result<Vec<i32>, RecurrenceInputError> {
    let mut matched = Vec::new();
    for element in raw.split(',') {
        if element.is_empty() {
            return Err(RecurrenceInputError::syntax(format!(
                "cron.expression {} field must not contain an empty list element.",
                spec.name
            )));
        }
        if element == "*" {
            matched.extend(spec.min..=spec.max);
            continue;
        }
        if element.starts_with('*') {
            let Some(step_text) = element.strip_prefix("*/") else {
                return Err(invalid_cron_field(spec, element));
            };
            if step_text.is_empty() || !step_text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(invalid_cron_field(spec, element));
            }
            let step = cron_field_step(step_text, spec)?;
            let mut value = spec.min;
            while value <= spec.max {
                matched.push(value);
                value += step;
            }
            continue;
        }
        let parts: Vec<&str> = element.split('/').collect();
        if parts.len() > 2 {
            return Err(invalid_cron_field(spec, element));
        }
        let range_parts: Vec<&str> = parts[0].split('-').collect();
        if range_parts.len() > 2
            || range_parts
                .iter()
                .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
            || parts.get(1).is_some_and(|part| {
                part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            return Err(invalid_cron_field(spec, element));
        }
        let start = cron_field_value(range_parts[0], spec)?;
        if range_parts.len() == 1 {
            if parts.len() == 2 {
                return Err(invalid_cron_field(spec, element));
            }
            matched.push(start);
            continue;
        }
        let last = cron_field_value(range_parts[1], spec)?;
        if start > last {
            return Err(RecurrenceInputError::syntax(format!(
                "cron.expression {} field range {}-{} is inverted.",
                spec.name, start, last
            )));
        }
        let step = if parts.len() == 2 {
            cron_field_step(parts[1], spec)?
        } else {
            1
        };
        let mut value = start;
        while value <= last {
            matched.push(value);
            value += step;
        }
    }
    let mut values: Vec<i32> = matched
        .into_iter()
        .map(|value| {
            if spec.canonical_max != spec.max && value == spec.max {
                spec.min
            } else {
                value
            }
        })
        .collect();
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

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
    let mut parts = Vec::new();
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

fn star_walk(spec: CronFieldSpec, step: i32) -> Vec<i32> {
    let mut values = Vec::new();
    let mut value = spec.min;
    while value <= spec.max {
        values.push(if spec.canonical_max != spec.max && value == spec.max {
            spec.min
        } else {
            value
        });
        value += step;
    }
    values.sort_unstable();
    values.dedup();
    values
}

fn encode_star_cron_field(values: &[i32], spec: CronFieldSpec) -> String {
    if values.len() as i32 == spec.canonical_max - spec.min + 1 {
        return "*".into();
    }
    let mut best_step = 1;
    let mut best_walk: Vec<i32> = Vec::new();
    for step in 1..=(spec.max - spec.min + 1) {
        let walk = star_walk(spec, step);
        if walk.len() > best_walk.len() && walk.iter().all(|value| values.contains(value)) {
            best_step = step;
            best_walk = walk;
        }
    }
    let remaining: Vec<i32> = values
        .iter()
        .copied()
        .filter(|value| !best_walk.contains(value))
        .collect();
    let walk_text = format!("*/{best_step}");
    if remaining.is_empty() {
        walk_text
    } else {
        format!("{walk_text},{}", encode_cron_field(&remaining))
    }
}

fn parse_cron_field(
    raw: &str,
    spec: CronFieldSpec,
) -> Result<ParsedCronField, RecurrenceInputError> {
    let values = cron_field_values(raw, spec)?;
    if values.is_empty() {
        return Err(invalid_cron_field(spec, raw));
    }
    let star = raw.starts_with('*');
    Ok(ParsedCronField {
        canonical: if star {
            encode_star_cron_field(&values, spec)
        } else {
            encode_cron_field(&values)
        },
        values,
        star,
    })
}

fn parse_cron_expression(expression: &str) -> Result<CronFields, RecurrenceInputError> {
    if expression.is_empty() || expression.trim() != expression {
        return Err(RecurrenceInputError::syntax(
            "cron.expression must be a non-empty trimmed string.",
        ));
    }
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(RecurrenceInputError::syntax(
            "cron.expression must contain exactly five whitespace-separated fields: minute hour day-of-month month day-of-week.",
        ));
    }
    let parsed: Result<Vec<ParsedCronField>, _> = fields
        .iter()
        .enumerate()
        .map(|(index, field)| parse_cron_field(field, CRON_FIELDS[index]))
        .collect();
    let parsed = parsed?;
    Ok(CronFields {
        expression: parsed
            .iter()
            .map(|field| field.canonical.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        minutes: parsed[0].values.clone(),
        hours: parsed[1].values.clone(),
        days_of_month: parsed[2].values.clone(),
        months: parsed[3].values.clone(),
        days_of_week: parsed[4].values.clone(),
        day_of_month_star: parsed[2].star,
        day_of_week_star: parsed[4].star,
    })
}

fn zoned_wall(epoch: i64, zone_data: &tz::ZoneData) -> Option<DateTime> {
    let offset = zone_data.offset_at(epoch);
    DateTime::from_wall_epoch_ms(epoch.checked_add(offset)?)
}

fn local_date(epoch: i64, zone_data: &tz::ZoneData) -> Option<Date> {
    Some(zoned_wall(epoch, zone_data)?.date)
}

fn local_instant(date: Date, minute_of_day: i32, zone_data: &tz::ZoneData) -> Option<i64> {
    let time = DateTime {
        date,
        hour: (minute_of_day / 60) as u8,
        minute: (minute_of_day % 60) as u8,
        second: 0,
        millisecond: 0,
    };
    zone_data.resolve_local(time)
}

fn cron_date_matches(parsed: &CronFields, date: Date) -> bool {
    if !parsed.months.contains(&i32::from(date.month)) {
        return false;
    }
    let day_of_month = parsed.days_of_month.contains(&i32::from(date.day));
    let day_of_week = parsed
        .days_of_week
        .contains(&i32::from(date.cron_weekday()));
    if !parsed.day_of_month_star && !parsed.day_of_week_star {
        day_of_month || day_of_week
    } else {
        day_of_month && day_of_week
    }
}

fn cron_times(parsed: &CronFields, reverse: bool) -> Vec<i32> {
    let mut hours = parsed.hours.clone();
    let mut minutes = parsed.minutes.clone();
    if reverse {
        hours.reverse();
        minutes.reverse();
    }
    let mut out = Vec::with_capacity(hours.len() * minutes.len());
    for hour in hours {
        for minute in &minutes {
            out.push(hour * 60 + minute);
        }
    }
    out
}

fn next_cron_target(parsed: &CronFields, time_zone: &str, floor: i64) -> Option<String> {
    let zone_data = tz::zone_data(time_zone)?;
    let local_floor = zoned_wall(floor, &zone_data)?;
    let first_date = local_floor.date;
    let mut date = first_date;
    let floor_minute = i32::from(local_floor.hour) * 60 + i32::from(local_floor.minute);
    let utc_data = tz::zone_data("UTC")?;
    let ceiling = local_date(MAX_FOUR_DIGIT_YEAR_MS, &utc_data)?.add_days(1);
    let horizon = date.add_months(CRON_SEARCH_HORIZON_YEARS * 12);
    let last_date = horizon.min(ceiling);
    let times = cron_times(parsed, false);
    while date <= last_date {
        if !parsed.months.contains(&i32::from(date.month)) {
            date = date.add_months(1).with_day(1);
            continue;
        }
        if cron_date_matches(parsed, date) {
            for minute in &times {
                if date == first_date && *minute < floor_minute {
                    continue;
                }
                let Some(target) = local_instant(date, *minute, &zone_data) else {
                    continue;
                };
                if target > MAX_FOUR_DIGIT_YEAR_MS {
                    return None;
                }
                if target >= MIN_FOUR_DIGIT_YEAR_MS && target > floor {
                    return format_utc_instant(target);
                }
            }
        }
        date = date.add_days(1);
    }
    None
}

fn latest_cron_occurrence(
    parsed: &CronFields,
    time_zone: &str,
    decision: i64,
    saved_target: i64,
) -> i64 {
    let Some(zone_data) = tz::zone_data(time_zone) else {
        return saved_target;
    };
    let Some(utc_data) = tz::zone_data("UTC") else {
        return saved_target;
    };
    let Some(mut date) = local_date(decision, &utc_data).map(|date| date.add_days(1)) else {
        return saved_target;
    };
    let Some(floor_date) = local_date(MIN_FOUR_DIGIT_YEAR_MS, &zone_data) else {
        return saved_target;
    };
    let horizon = date.add_months(-CRON_SEARCH_HORIZON_YEARS * 12);
    let first_date = horizon.max(floor_date);
    let times = cron_times(parsed, false);
    let reverse_times = cron_times(parsed, true);
    while date >= first_date {
        if !parsed.months.contains(&i32::from(date.month)) {
            date = date.with_day(1).add_days(-1);
            continue;
        }
        if cron_date_matches(parsed, date) {
            let mut earliest = None;
            for minute in &times {
                earliest = local_instant(date, *minute, &zone_data);
                if earliest.is_some() {
                    break;
                }
            }
            if earliest.is_some_and(|instant| instant > decision) {
                date = date.add_days(-1);
                continue;
            }
            for minute in &reverse_times {
                let Some(candidate) = local_instant(date, *minute, &zone_data) else {
                    continue;
                };
                if candidate > decision || candidate < MIN_FOUR_DIGIT_YEAR_MS {
                    continue;
                }
                return candidate.max(saved_target);
            }
        }
        date = date.add_days(-1);
    }
    saved_target
}

/// Parsed Cron value; expression and zone stay authoritative independently of any task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    fields: CronFields,
    time_zone: String,
}

impl Cron {
    pub fn fields(&self) -> &CronFields {
        &self.fields
    }

    pub fn expression(&self) -> &str {
        &self.fields.expression
    }

    pub fn time_zone(&self) -> &str {
        &self.time_zone
    }

    /// Parse one five-field expression and its explicit IANA zone.
    pub fn parse(expression: &str, time_zone: &str) -> RecurrenceResult<Self> {
        RecurrenceResult::parse((|| {
            let parsed = parse_cron_expression(expression)?;
            let zone = match canonicalize_time_zone(time_zone) {
                TimeZoneResult::Accepted { time_zone } => time_zone,
                rejected => {
                    return Err(RecurrenceInputError::new(
                        RecurrenceRejection::TimeZone,
                        "Cron requires a valid UTC or IANA Area/Location zone.",
                    )
                    .with_cause(format!("{rejected:?}")));
                }
            };
            Ok(Self {
                fields: parsed,
                time_zone: zone,
            })
        })())
    }

    /// First strictly future occurrence, skipping gaps and choosing the earlier overlap.
    pub fn next(&self, after: f64) -> Result<Option<String>, String> {
        if !is_four_digit_year_instant(after) {
            return Err("Cron lower bound must be a four-digit-year instant".into());
        }
        Ok(next_cron_target(
            &self.fields,
            &self.time_zone,
            after as i64,
        ))
    }

    /// Latest due occurrence and first future occurrence, without replaying a backlog.
    pub fn resolve(
        &self,
        scheduled_at: &str,
        accepted_at: f64,
    ) -> Result<RecurrenceOccurrence, String> {
        let saved_target = recurrence_decision(scheduled_at, accepted_at)?;
        let accepted = accepted_at as i64;
        let occurrence_at = format_utc_instant(latest_cron_occurrence(
            &self.fields,
            &self.time_zone,
            accepted,
            saved_target,
        ))
        .ok_or_else(|| "resolved Cron occurrence is not representable".to_owned())?;
        let next_scheduled_at = self.next(accepted_at)?;
        Ok(RecurrenceOccurrence {
            occurrence_at,
            next_scheduled_at,
        })
    }
}
