//! Typed timing construction and edits shared by all Schedule management
//! callers, ported from `packages/schedule/schedule/src/update.ts`.

use crate::units::u024a::domain::{
    ScheduleFailure, create_after_schedule_record, create_at_schedule_record,
    create_cron_schedule_record, create_daily_schedule_record, create_every_schedule_record,
    create_rrule_schedule_record, create_weekly_schedule_record, has_exact_keys, is_record,
    normalize_rrule, normalized_prompt_check, parse_at_input, parse_cron_input, parse_daily_input,
    parse_weekly_input, schedule_title, update_rrule_schedule_record,
};
use crate::units::u024a::types::{ScheduleInputErrorCode, ScheduleRecord};
use dsh_prelude::serde_json;

const SELECTORS: [(&str, &str); 7] = [
    ("after", "after_seconds"),
    ("at", "at"),
    ("every", "every_seconds"),
    ("daily", "daily"),
    ("weekly", "weekly"),
    ("cron", "cron"),
    ("rrule", "rrule"),
];

/// Read exactly one matching timing payload at the untrusted management boundary.
fn validate_timing(
    value: &serde_json::Value,
) -> Result<(&'static str, serde_json::Value), ScheduleFailure> {
    let invalid = || {
        ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "timing must contain exactly kind and its matching selector.",
        )
    };
    if !is_record(value) {
        return Err(invalid());
    }
    let empty = serde_json::Map::new();
    let object = value.as_object().unwrap_or(&empty);
    let kind = object
        .get("kind")
        .and_then(|kind| kind.as_str())
        .unwrap_or("");
    let Some(&(kind_name, selector)) = SELECTORS.iter().find(|(name, _)| *name == kind) else {
        return Err(invalid());
    };
    if !has_exact_keys(object, &["kind", selector]) {
        return Err(invalid());
    }
    Ok((
        kind_name,
        object
            .get(selector)
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    ))
}

/// Construct a current record with one authoritative timing kind and a future committed target.
pub fn create_schedule_record(
    id: &str,
    title: &str,
    prompt: &str,
    value: &serde_json::Value,
    now: i64,
) -> Result<ScheduleRecord, ScheduleFailure> {
    let (kind, selector) = validate_timing(value)?;
    match kind {
        "after" => Ok(ScheduleRecord::After(create_after_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "at" => Ok(ScheduleRecord::At(create_at_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "every" => Ok(ScheduleRecord::Every(create_every_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "daily" => Ok(ScheduleRecord::Daily(create_daily_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "weekly" => Ok(ScheduleRecord::Weekly(create_weekly_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "cron" => Ok(ScheduleRecord::Cron(create_cron_schedule_record(
            id, prompt, &selector, now, title,
        )?)),
        "rrule" => {
            let text = selector.as_str().unwrap_or("");
            Ok(ScheduleRecord::RRule(create_rrule_schedule_record(
                id, title, prompt, text, now,
            )?))
        }
        _ => Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "timing must contain exactly kind and its matching selector.",
        )),
    }
}

/// Express a record's rule as editable timing; a one-shot retains its committed absolute target.
pub fn timing_of(record: &ScheduleRecord) -> serde_json::Value {
    match record {
        ScheduleRecord::After(one) => serde_json::json!({
            "kind": "at",
            "at": one.scheduled_at,
        }),
        ScheduleRecord::At(one) => serde_json::json!({
            "kind": "at",
            "at": one.scheduled_at,
        }),
        ScheduleRecord::Every(every) => serde_json::json!({
            "kind": "every",
            "every_seconds": every.every_seconds,
        }),
        ScheduleRecord::Daily(daily) => serde_json::json!({
            "kind": "daily",
            "daily": {"time": daily.time, "time_zone": daily.time_zone},
        }),
        ScheduleRecord::Weekly(weekly) => serde_json::json!({
            "kind": "weekly",
            "weekly": {"time": weekly.time, "time_zone": weekly.time_zone, "weekdays": weekly.weekdays},
        }),
        ScheduleRecord::Cron(cron) => serde_json::json!({
            "kind": "cron",
            "cron": {"expression": cron.expression, "time_zone": cron.time_zone},
        }),
        ScheduleRecord::RRule(rrule) => serde_json::json!({
            "kind": "rrule",
            "rrule": rrule.rrule,
        }),
    }
}

/// Normalize timing for equivalence before calculating any new target.
fn normalized_timing(value: &serde_json::Value) -> Result<serde_json::Value, ScheduleFailure> {
    let (kind, selector) = validate_timing(value)?;
    match kind {
        "after" | "every" => {
            let selector_key = SELECTORS
                .iter()
                .find(|(name, _)| *name == kind)
                .map(|pair| pair.1)
                .unwrap_or("");
            let mut object = serde_json::Map::new();
            object.insert(
                "kind".to_owned(),
                serde_json::Value::String(kind.to_owned()),
            );
            object.insert(selector_key.to_owned(), selector.clone());
            Ok(serde_json::Value::Object(object))
        }
        "at" => {
            let epoch = parse_at_input(&selector)?;
            Ok(serde_json::json!({"kind": "at", "at": epoch}))
        }
        "daily" => {
            let (time, time_zone) = parse_daily_input(&selector)?;
            Ok(serde_json::json!({"kind": "daily", "time": time, "timeZone": time_zone}))
        }
        "weekly" => {
            let (time, time_zone, weekdays) = parse_weekly_input(&selector)?;
            Ok(
                serde_json::json!({"kind": "weekly", "time": time, "timeZone": time_zone, "weekdays": weekdays}),
            )
        }
        "cron" => {
            let (expression, time_zone) = parse_cron_input(&selector)?;
            Ok(serde_json::json!({"kind": "cron", "expression": expression, "timeZone": time_zone}))
        }
        "rrule" => {
            let text = selector.as_str().unwrap_or("");
            let normalized = normalize_rrule(text)?;
            Ok(serde_json::json!({"kind": "rrule", "rrule": normalized}))
        }
        _ => unreachable!("validate_timing constrains the kind"),
    }
}

/// Deep strict equality of normalized timing values, treating integral floats
/// and integers as equal like JavaScript's `isDeepStrictEqual` over numbers.
fn json_deep_equal(left: &serde_json::Value, right: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            if a == b {
                return true;
            }
            match (a.as_f64(), b.as_f64()) {
                (Some(one), Some(other)) => one == other,
                _ => false,
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| json_deep_equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.get(key)
                        .is_some_and(|other| json_deep_equal(value, other))
                })
        }
        _ => left == right,
    }
}

/// Fields changed together by one atomic update; an omitted field keeps its stored value.
#[derive(Debug, Clone, Default)]
pub struct SchedulePatch {
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub timing: Option<serde_json::Value>,
    pub target: Option<serde_json::Value>,
    pub active: Option<bool>,
}

/// Keep unchanged timing and committed targets, or re-arm through the same constructor as creation.
pub fn update_schedule_record(
    current: &ScheduleRecord,
    patch: &SchedulePatch,
    now: i64,
    resume: bool,
) -> Result<ScheduleRecord, ScheduleFailure> {
    let title = schedule_title(patch.title.as_deref().unwrap_or(current.title()))?;
    let prompt_text = patch.prompt.as_deref().unwrap_or(current.prompt());
    normalized_prompt_check(prompt_text)?;
    let current_timing = timing_of(current);
    let timing = patch
        .timing
        .clone()
        .unwrap_or_else(|| current_timing.clone());
    let changed = patch.timing.is_some()
        && !json_deep_equal(
            &normalized_timing(&timing)?,
            &normalized_timing(&current_timing)?,
        );
    if let (ScheduleRecord::RRule(current_rrule), Some(timing_kind)) =
        (current, timing.get("kind").and_then(|k| k.as_str()))
    {
        if timing_kind == "rrule" && current.kind() == "rrule" {
            let rrule_text = if changed {
                timing.get("rrule").and_then(|value| value.as_str())
            } else {
                None
            };
            return Ok(ScheduleRecord::RRule(update_rrule_schedule_record(
                current_rrule,
                Some(&title),
                Some(prompt_text.trim()),
                rrule_text,
                now,
                changed || resume,
            )?));
        }
    }
    if changed || resume {
        match create_schedule_record(current.id(), &title, prompt_text.trim(), &timing, now) {
            Ok(record) => return Ok(record),
            Err(failure) => {
                if resume && !changed && failure.code() == "not_future" {
                    return Err(ScheduleFailure::input(
                        ScheduleInputErrorCode::NotFuture,
                        "This task has no future occurrence. Set a future schedule before resuming it.",
                    ));
                }
                return Err(failure);
            }
        }
    }
    if title == current.title() && prompt_text.trim() == current.prompt() {
        return Ok(current.clone());
    }
    let mut updated = current.clone();
    match &mut updated {
        ScheduleRecord::After(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::At(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::Every(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::Daily(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::Weekly(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::Cron(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
        ScheduleRecord::RRule(record) => {
            record.title = title;
            record.prompt = prompt_text.trim().to_owned();
        }
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_after_record() {
        let record = create_schedule_record(
            "sched-1",
            "title",
            "  prompt  ",
            &serde_json::json!({"kind": "after", "after_seconds": 60}),
            1_704_067_200_000,
        )
        .unwrap();
        let ScheduleRecord::After(after) = record else {
            panic!("expected after record");
        };
        assert_eq!(after.prompt, "prompt");
        assert_eq!(after.scheduled_at, "2024-01-01T00:01:00.000Z");
    }

    #[test]
    fn rejects_conflicting_timing_keys() {
        assert!(
            create_schedule_record(
                "sched-1",
                "title",
                "prompt",
                &serde_json::json!({"kind": "after", "after_seconds": 60, "at": "2025-01-01T00:00:00Z"}),
                1_704_067_200_000,
            )
            .is_err()
        );
    }
}
