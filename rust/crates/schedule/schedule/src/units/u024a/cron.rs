//! Strict five-field Cron parsing and bounded, zone-aware occurrence
//! arithmetic, ported from `dsh-util-time`'s `cron.ts` with Vixie
//! day-of-month/day-of-week semantics.

use dsh_prelude::serde_json;
use crate::units::u024a::instant::LocalCalendarTime;
use crate::units::u024a::instant::{
    MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, PlainDate, format_instant,
    is_four_digit_year_instant,
};
use crate::units::u024a::recurrence::{
    RecurrenceInputError, RecurrenceOccurrence, RecurrenceResult, recurrence_decision,
};
use crate::units::u024a::zone::{
    TimeZoneResult, canonicalize_time_zone, local_date, resolve_local_instant,
};

/// Gregorian calendar repetition bound for both forward and backward searches.
pub const CRON_SEARCH_HORIZON_YEARS: i64 = 400;

/// Field bounds of the supported five-field cron dialect, in evaluation order.
struct CronFieldSpec {
    name: &'static str,
    min: i64,
    max: i64,
    canonical_max: i64,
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

/// One parsed cron field: matched values, canonical spelling, and Vixie star flag.
struct ParsedCronField {
    values: Vec<i64>,
    canonical: String,
    star: bool,
}

fn invalid_cron_field(spec: &CronFieldSpec, element: &str) -> RecurrenceInputError {
    RecurrenceInputError::new(
        "syntax",
        format!(
            "cron.expression {} field element {} must be *, a value, a-b, */n, a-b/n, or a comma-separated list of those.",
            spec.name,
            serde_json::to_string(element).unwrap_or_else(|_| element.to_owned())
        ),
    )
}

fn cron_field_value(text: &str, spec: &CronFieldSpec) -> Result<i64, RecurrenceInputError> {
    let value: i64 = if text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty() {
        text.parse().unwrap_or(-1)
    } else {
        -1
    };
    if value < spec.min || value > spec.max {
        return Err(RecurrenceInputError::new(
            "syntax",
            format!(
                "cron.expression {} field value {} is outside {}-{}.",
                spec.name, text, spec.min, spec.max
            ),
        ));
    }
    Ok(value)
}

fn cron_field_step(text: &str, spec: &CronFieldSpec) -> Result<i64, RecurrenceInputError> {
    let step: i64 = if text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty() {
        text.parse().unwrap_or(0)
    } else {
        0
    };
    if step < 1 {
        return Err(RecurrenceInputError::new(
            "syntax",
            format!(
                "cron.expression {} field step must be a positive integer.",
                spec.name
            ),
        ));
    }
    Ok(step)
}

/// Expand one comma-separated cron field into its matched value set.
fn cron_field_values(raw: &str, spec: &CronFieldSpec) -> Result<Vec<i64>, RecurrenceInputError> {
    let mut matched: Vec<i64> = Vec::new();
    for element in raw.split(',') {
        if element.is_empty() {
            return Err(RecurrenceInputError::new(
                "syntax",
                format!(
                    "cron.expression {} field must not contain an empty list element.",
                    spec.name
                ),
            ));
        }
        if element == "*" {
            for value in spec.min..=spec.max {
                matched.push(value);
            }
            continue;
        }
        if element.starts_with('*') {
            let stepped = element.strip_prefix("*/");
            let Some(step_text) =
                stepped.filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            else {
                return Err(invalid_cron_field(spec, element));
            };
            let step = cron_field_step(step_text, spec)?;
            let mut value = spec.min;
            while value <= spec.max {
                matched.push(value);
                value += step;
            }
            continue;
        }
        // shape: start[-end][/step], all digits
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let (range_part, step_part) = match element.split_once('/') {
            Some((range, step)) => (range, Some(step)),
            None => (element, None),
        };
        let (start_text, end_text) = match range_part.split_once('-') {
            Some((start, end)) => (start, Some(end)),
            None => (range_part, None),
        };
        if !digits(start_text) {
            return Err(invalid_cron_field(spec, element));
        }
        let start = cron_field_value(start_text, spec)?;
        if end_text.is_none() {
            if step_part.is_some() {
                return Err(invalid_cron_field(spec, element));
            }
            matched.push(start);
            continue;
        }
        let end_text = end_text.unwrap_or("");
        if !digits(end_text) {
            return Err(invalid_cron_field(spec, element));
        }
        let last = cron_field_value(end_text, spec)?;
        if start > last {
            return Err(RecurrenceInputError::new(
                "syntax",
                format!(
                    "cron.expression {} field range {}-{} is inverted.",
                    spec.name, start, last
                ),
            ));
        }
        let step = match step_part {
            Some(step_text) => {
                if !digits(step_text) {
                    return Err(invalid_cron_field(spec, element));
                }
                cron_field_step(step_text, spec)?
            }
            None => 1,
        };
        let mut value = start;
        while value <= last {
            matched.push(value);
            value += step;
        }
    }
    let folded: Vec<i64> = matched
        .iter()
        .map(|value| {
            if spec.canonical_max != spec.max && *value == spec.max {
                spec.min
            } else {
                *value
            }
        })
        .collect();
    let mut unique: Vec<i64> = folded.clone();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return Err(invalid_cron_field(spec, raw));
    }
    Ok(unique)
}

/// Encode one matched value set as the shortest equivalent comma-separated cron field.
fn encode_cron_field(values: &[i64]) -> String {
    let first = values[0];
    if values.len() == 1 {
        return first.to_string();
    }
    let last = values[values.len() - 1];
    let step = values[1] - first;
    let uniform = values
        .windows(2)
        .skip(1)
        .all(|pair| pair[1] - pair[0] == step);
    if uniform {
        if step == 1 {
            return format!("{first}-{last}");
        }
        return format!("{first}-{last}/{step}");
    }
    let mut parts: Vec<String> = Vec::new();
    let mut run_start = first;
    let mut previous = first;
    for &current in &values[1..] {
        if current == previous + 1 {
            previous = current;
            continue;
        }
        parts.push(if run_start == previous {
            run_start.to_string()
        } else {
            format!("{run_start}-{previous}")
        });
        run_start = current;
        previous = current;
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
fn star_walk(spec: &CronFieldSpec, step: i64) -> Vec<i64> {
    let mut walked: Vec<i64> = Vec::new();
    let mut value = spec.min;
    while value <= spec.max {
        let folded = if spec.canonical_max != spec.max && value == spec.max {
            spec.min
        } else {
            value
        };
        if !walked.contains(&folded) {
            walked.push(folded);
        }
        value += step;
    }
    walked.sort_unstable();
    walked
}

/// Canonical spelling of a field whose text started with `*`.
fn encode_star_cron_field(
    values: &[i64],
    spec: &CronFieldSpec,
) -> Result<String, RecurrenceInputError> {
    if values.len() as i64 == spec.canonical_max - spec.min + 1 {
        return Ok("*".to_owned());
    }
    let mut best_step = 0i64;
    let mut best_walk: Vec<i64> = Vec::new();
    let mut step = 1i64;
    while step <= spec.max - spec.min + 1 {
        let walk = star_walk(spec, step);
        if walk.len() > best_walk.len() && walk.iter().all(|value| values.contains(value)) {
            best_step = step;
            best_walk = walk;
        }
        step += 1;
    }
    if best_walk.is_empty() {
        return Err(RecurrenceInputError::new(
            "syntax",
            format!("{} cannot keep a leading `*`.", spec.name),
        ));
    }
    let remaining: Vec<i64> = values
        .iter()
        .copied()
        .filter(|value| !best_walk.contains(value))
        .collect();
    let walk_text = format!("*/{best_step}");
    if remaining.is_empty() {
        Ok(walk_text)
    } else {
        Ok(format!("{},{}", walk_text, encode_cron_field(&remaining)))
    }
}

/// Parse one cron field into its matched values, canonical spelling, and star flag.
fn parse_cron_field(
    raw: &str,
    spec: &CronFieldSpec,
) -> Result<ParsedCronField, RecurrenceInputError> {
    let values = cron_field_values(raw, spec)?;
    let star = raw.starts_with('*');
    let canonical = if star {
        encode_star_cron_field(&values, spec)?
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
#[derive(Debug, Clone)]
pub struct CronFields {
    pub expression: String,
    pub minutes: Vec<i64>,
    pub hours: Vec<i64>,
    pub days_of_month: Vec<i64>,
    pub months: Vec<i64>,
    pub days_of_week: Vec<i64>,
    pub day_of_month_star: bool,
    pub day_of_week_star: bool,
}

/// Parse and canonicalize one strict five-field cron expression.
fn parse_cron_expression(expression: &str) -> Result<CronFields, RecurrenceInputError> {
    if expression.is_empty() || expression.trim() != expression {
        return Err(RecurrenceInputError::new(
            "syntax",
            "cron.expression must be a non-empty trimmed string.",
        ));
    }
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(RecurrenceInputError::new(
            "syntax",
            "cron.expression must contain exactly five whitespace-separated fields: minute hour day-of-month month day-of-week.",
        ));
    }
    let mut parsed: Vec<ParsedCronField> = Vec::with_capacity(5);
    for (index, field) in fields.iter().enumerate() {
        parsed.push(parse_cron_field(field, &CRON_FIELDS[index])?);
    }
    let expression = parsed
        .iter()
        .map(|field| field.canonical.clone())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(CronFields {
        expression,
        minutes: parsed[0].values.clone(),
        hours: parsed[1].values.clone(),
        days_of_month: parsed[2].values.clone(),
        months: parsed[3].values.clone(),
        days_of_week: parsed[4].values.clone(),
        day_of_month_star: parsed[2].star,
        day_of_week_star: parsed[4].star,
    })
}

/// Whether one local date matches the rule under Vixie DOM/DOW semantics.
fn cron_date_matches(parsed: &CronFields, date: PlainDate) -> bool {
    if !parsed.months.contains(&i64::from(date.month)) {
        return false;
    }
    let day_of_month = parsed.days_of_month.contains(&i64::from(date.day));
    // Cron weekdays: Sunday 0 through Saturday 6; ISO Monday 1..Sunday 7 maps with % 7.
    let cron_weekday = i64::from(date.day_of_week() % 7);
    let day_of_week = parsed.days_of_week.contains(&cron_weekday);
    let dom_restricted = !parsed.day_of_month_star;
    let dow_restricted = !parsed.day_of_week_star;
    if dom_restricted && dow_restricted {
        day_of_month || day_of_week
    } else {
        day_of_month && day_of_week
    }
}

fn local_time_of(date: PlainDate, minute_of_day: i64) -> LocalCalendarTime {
    LocalCalendarTime {
        year: date.year,
        month: date.month,
        day: date.day,
        hour: (minute_of_day / 60) as u8,
        minute: (minute_of_day % 60) as u8,
        second: 0,
        millisecond: 0,
    }
}

/// Enumerate local minutes of day in ascending (or reverse) order.
fn cron_times(parsed: &CronFields, reverse: bool) -> Vec<i64> {
    let mut times = Vec::new();
    let hours: Vec<i64> = if reverse {
        parsed.hours.iter().rev().copied().collect()
    } else {
        parsed.hours.clone()
    };
    let minutes: Vec<i64> = if reverse {
        parsed.minutes.iter().rev().copied().collect()
    } else {
        parsed.minutes.clone()
    };
    for hour in hours {
        for &minute in &minutes {
            times.push(hour * 60 + minute);
        }
    }
    times
}

/// Find the first strictly future cron occurrence without leaving the four-digit UTC year range.
fn next_cron_target(parsed: &CronFields, time_zone: &str, floor: i64) -> Option<String> {
    let floor_fields = crate::units::u024a::zone::calendar_in_zone(floor, time_zone)?;
    let first_date = PlainDate {
        year: floor_fields.year,
        month: floor_fields.month,
        day: floor_fields.day,
    };
    let floor_minute = i64::from(floor_fields.hour) * 60 + i64::from(floor_fields.minute);
    let mut date = first_date;
    let ceiling = local_date(MAX_FOUR_DIGIT_YEAR_MS, "UTC").add_days(1);
    let horizon = date.add_years(CRON_SEARCH_HORIZON_YEARS);
    let last_date = horizon.min(ceiling);
    while date <= last_date {
        if !parsed.months.contains(&i64::from(date.month)) {
            date = date.add_months(1).first_of_month();
            continue;
        }
        if cron_date_matches(parsed, date) {
            for minute in cron_times(parsed, false) {
                if date == first_date && minute < floor_minute {
                    continue;
                }
                let Some(target) = resolve_local_instant(local_time_of(date, minute), time_zone)
                else {
                    continue;
                };
                if target > MAX_FOUR_DIGIT_YEAR_MS {
                    return None;
                }
                if target >= MIN_FOUR_DIGIT_YEAR_MS && target > floor {
                    return Some(format_instant(target));
                }
            }
        }
        date = date.add_days(1);
    }
    None
}

/// Find the latest matching cron occurrence at or before a decision without leaving the committed floor.
fn latest_cron_occurrence(
    parsed: &CronFields,
    time_zone: &str,
    decision: i64,
    saved_target: i64,
) -> i64 {
    // Offsets are less than 24 hours; a date-line rollback can make a due local
    // date later than the UTC decision date, which is why the walk starts one day after it.
    let mut date = local_date(decision, "UTC").add_days(1);
    let floor_date = local_date(MIN_FOUR_DIGIT_YEAR_MS, time_zone);
    let horizon = date.add_years(-CRON_SEARCH_HORIZON_YEARS);
    let first_date = horizon.max(floor_date);
    while date >= first_date {
        if !parsed.months.contains(&i64::from(date.month)) {
            date = date.first_of_month().add_days(-1);
            continue;
        }
        if cron_date_matches(parsed, date) {
            // One conversion of the date's earliest wall clock decides whether the
            // whole date lies beyond the decision.
            let mut earliest: Option<i64> = None;
            for minute in cron_times(parsed, false) {
                earliest = resolve_local_instant(local_time_of(date, minute), time_zone);
                if earliest.is_some() {
                    break;
                }
            }
            if let Some(earliest) = earliest {
                if earliest > decision {
                    date = date.add_days(-1);
                    continue;
                }
            }
            for minute in cron_times(parsed, true) {
                let Some(candidate) = resolve_local_instant(local_time_of(date, minute), time_zone)
                else {
                    continue;
                };
                if candidate > decision || candidate < MIN_FOUR_DIGIT_YEAR_MS {
                    continue;
                }
                // A committed target remains due even if current tzdata places the rule before it.
                return candidate.max(saved_target);
            }
        }
        date = date.add_days(-1);
    }
    saved_target
}

/// Parsed Cron value; expression and zone stay authoritative independently of any task.
#[derive(Debug, Clone)]
pub struct Cron {
    parsed: CronFields,
    pub time_zone: String,
}

impl Cron {
    /// Immutable matched fields and canonical text.
    pub fn fields(&self) -> &CronFields {
        &self.parsed
    }

    /// Canonical five-field expression, preserving Vixie star semantics.
    pub fn expression(&self) -> &str {
        &self.parsed.expression
    }

    /// Parse one five-field expression and its explicit IANA zone.
    pub fn parse(expression: &str, time_zone: &str) -> RecurrenceResult<Cron> {
        crate::units::u024a::recurrence::parse_recurrence(|| {
            let parsed = parse_cron_expression(expression)?;
            match canonicalize_time_zone(time_zone) {
                TimeZoneResult::Accepted { time_zone: zone } => Ok(Cron {
                    parsed,
                    time_zone: zone,
                }),
                TimeZoneResult::Rejected { .. } => Err(RecurrenceInputError::new(
                    "time_zone",
                    "Cron requires a valid UTC or IANA Area/Location zone.",
                )),
            }
        })
    }

    /// First strictly future occurrence, skipping gaps and choosing the earlier overlap.
    pub fn next(&self, after: i64) -> Result<Option<String>, String> {
        if !is_four_digit_year_instant(after) {
            return Err("Cron lower bound must be a four-digit-year instant".to_owned());
        }
        Ok(next_cron_target(&self.parsed, &self.time_zone, after))
    }

    /// Latest due occurrence and first future occurrence, without replaying a backlog.
    pub fn resolve(
        &self,
        scheduled_at: &str,
        accepted_at: i64,
    ) -> Result<RecurrenceOccurrence, String> {
        let saved_target = recurrence_decision(scheduled_at, accepted_at)?;
        let occurrence_at = format_instant(latest_cron_occurrence(
            &self.parsed,
            &self.time_zone,
            accepted_at,
            saved_target,
        ));
        let next_scheduled_at = next_cron_target(&self.parsed, &self.time_zone, accepted_at);
        Ok(RecurrenceOccurrence {
            occurrence_at,
            next_scheduled_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(expression: &str) -> Cron {
        match Cron::parse(expression, "UTC") {
            RecurrenceResult::Accepted { rule } => rule,
            RecurrenceResult::Rejected { detail, .. } => panic!("expected acceptance: {detail}"),
        }
    }

    #[test]
    fn canonicalizes_star_step() {
        let rule = accepted("*/15 * * * *");
        assert_eq!(rule.expression(), "*/15 * * * *");
    }

    #[test]
    fn folds_sunday_seven() {
        let rule = accepted("0 0 * * 7");
        assert_eq!(rule.expression(), "0 0 * * 0");
    }

    #[test]
    fn rejects_inverted_range() {
        assert!(matches!(
            Cron::parse("5-2 * * * *", "UTC"),
            RecurrenceResult::Rejected { .. }
        ));
    }

    #[test]
    fn rejects_four_fields() {
        assert!(matches!(
            Cron::parse("* * * *", "UTC"),
            RecurrenceResult::Rejected { .. }
        ));
    }

    #[test]
    fn encodes_uniform_range_with_step() {
        let rule = accepted("0-30/10 * * * *");
        assert_eq!(rule.expression(), "0-30/10 * * * *");
    }

    #[test]
    fn next_minutely_occurrence() {
        let rule = accepted("* * * * *");
        let next = rule.next(1_700_000_000_000).unwrap();
        assert_eq!(next, Some("2023-11-14T22:14:00.000Z".to_owned()));
    }

    #[test]
    fn vixie_or_semantics_when_both_restricted() {
        // minute 0 hour 0, day-of-month 1, day-of-week 1 (Monday): either matches.
        let rule = accepted("0 0 1 * 1");
        // 2024-01-01 is a Monday AND the first; 2024-01-08 is a Monday but not the first.
        let next = rule.next(1_704_067_200_000).unwrap(); // 2024-01-01T00:00:00Z exactly
        assert_eq!(next, Some("2024-01-08T00:00:00.000Z".to_owned()));
    }
}
