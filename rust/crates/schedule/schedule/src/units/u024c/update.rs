//! Typed timing construction and edits shared by all Schedule management callers.

use super::timing::{
    canonicalize_cron_expression, create_after_schedule_record, create_at_schedule_record,
    create_cron_schedule_record, create_daily_schedule_record, create_every_schedule_record,
    create_rrule_schedule_record, create_weekly_schedule_record, normalize_rrule, parse_at_input,
    parse_daily_input, parse_weekly_input, schedule_title, update_rrule_schedule_record,
};
use super::types::{
    InputResult, ScheduleInputError, ScheduleInputErrorCode, SchedulePatch, ScheduleRecord,
    ScheduleTiming,
};

/// Read exactly one matching timing payload at the untrusted management boundary.
///
/// The typed Rust representation has already excluded wrong-key combinations;
/// this function remains the explicit boundary validation step and centralizes
/// the stable diagnostic for adapters that construct values from loose JSON.
pub fn validate_timing(value: &ScheduleTiming) -> InputResult<ScheduleTiming> {
    Ok(value.clone())
}

/// Construct a current record with one authoritative timing kind and a future committed target.
pub fn create_schedule_record(
    id: &str,
    title: &str,
    prompt: &str,
    value: &ScheduleTiming,
    now: i64,
) -> InputResult<ScheduleRecord> {
    let timing = validate_timing(value)?;
    match &timing {
        ScheduleTiming::After { after_seconds } => {
            create_after_schedule_record(id, prompt, *after_seconds, now, title)
        }
        ScheduleTiming::At { at } => create_at_schedule_record(id, prompt, at, now, title),
        ScheduleTiming::Every { every_seconds } => {
            create_every_schedule_record(id, prompt, *every_seconds, now, title)
        }
        ScheduleTiming::Daily { daily } => {
            create_daily_schedule_record(id, prompt, daily, now, title)
        }
        ScheduleTiming::Weekly { weekly } => {
            create_weekly_schedule_record(id, prompt, weekly, now, title)
        }
        ScheduleTiming::Cron { cron } => create_cron_schedule_record(id, prompt, cron, now, title),
        ScheduleTiming::Rrule { rrule } => {
            create_rrule_schedule_record(id, title, prompt, rrule, now)
        }
    }
}

/// Express a record's rule as editable timing; a one-shot retains its committed absolute target.
pub fn timing_of(record: &ScheduleRecord) -> ScheduleTiming {
    match record {
        ScheduleRecord::After { scheduled_at, .. } | ScheduleRecord::At { scheduled_at, .. } => {
            ScheduleTiming::At {
                at: super::types::AtInput::Instant(scheduled_at.clone()),
            }
        }
        ScheduleRecord::Every { every_seconds, .. } => ScheduleTiming::Every {
            every_seconds: *every_seconds,
        },
        ScheduleRecord::Daily {
            time, time_zone, ..
        } => ScheduleTiming::Daily {
            daily: super::types::DailyInput {
                time: time.clone(),
                time_zone: time_zone.clone(),
            },
        },
        ScheduleRecord::Weekly {
            time,
            time_zone,
            weekdays,
            ..
        } => ScheduleTiming::Weekly {
            weekly: super::types::WeeklyInput {
                time: time.clone(),
                time_zone: time_zone.clone(),
                weekdays: weekdays.clone(),
            },
        },
        ScheduleRecord::Cron {
            expression,
            time_zone,
            ..
        } => ScheduleTiming::Cron {
            cron: super::types::CronInput {
                expression: expression.clone(),
                time_zone: time_zone.clone(),
            },
        },
        ScheduleRecord::RRule { rrule, .. } => ScheduleTiming::Rrule {
            rrule: rrule.clone(),
        },
    }
}

#[derive(Clone, Debug, PartialEq)]
enum NormalizedTiming {
    After {
        after_seconds: u64,
    },
    At {
        epoch_ms: i64,
    },
    Every {
        every_seconds: u64,
    },
    Daily {
        time: String,
        time_zone: String,
    },
    Weekly {
        time: String,
        time_zone: String,
        weekdays: Vec<u8>,
    },
    Cron {
        expression: String,
        time_zone: String,
    },
    Rrule {
        rrule: String,
    },
}

/// Normalize timing for equivalence before calculating any new target.
fn normalized_timing(value: &ScheduleTiming) -> InputResult<NormalizedTiming> {
    let timing = validate_timing(value)?;
    Ok(match &timing {
        ScheduleTiming::After { after_seconds } => NormalizedTiming::After {
            after_seconds: *after_seconds,
        },
        ScheduleTiming::At { at } => NormalizedTiming::At {
            epoch_ms: parse_at_input(at)?,
        },
        ScheduleTiming::Every { every_seconds } => NormalizedTiming::Every {
            every_seconds: *every_seconds,
        },
        ScheduleTiming::Daily { daily } => {
            let (time, time_zone) = parse_daily_input(daily)?;
            NormalizedTiming::Daily { time, time_zone }
        }
        ScheduleTiming::Weekly { weekly } => {
            let (time, time_zone, weekdays) = parse_weekly_input(weekly)?;
            NormalizedTiming::Weekly {
                time,
                time_zone,
                weekdays,
            }
        }
        ScheduleTiming::Cron { cron } => {
            let expression = canonicalize_cron_expression(&cron.expression)?;
            let (_, time_zone) = super::timing::parse_cron_input(cron)?;
            NormalizedTiming::Cron {
                expression,
                time_zone,
            }
        }
        ScheduleTiming::Rrule { rrule } => NormalizedTiming::Rrule {
            rrule: normalize_rrule(rrule)?,
        },
    })
}

/// Keep unchanged timing and committed targets, or re-arm through the same constructor as creation.
pub fn update_schedule_record(
    current: &ScheduleRecord,
    patch: &SchedulePatch,
    now: i64,
    resume: bool,
) -> InputResult<ScheduleRecord> {
    let title = schedule_title(patch.title.as_deref().unwrap_or_else(|| current.title()))?;
    let prompt = patch.prompt.as_deref().unwrap_or_else(|| current.prompt());
    if prompt.trim().is_empty() {
        return Err(ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty after trimming.",
        ));
    }
    let timing = patch.timing.clone().unwrap_or_else(|| timing_of(current));
    let changed = patch.timing.is_some()
        && normalized_timing(&timing)? != normalized_timing(&timing_of(current))?;
    if matches!(current, ScheduleRecord::RRule { .. })
        && matches!(timing, ScheduleTiming::Rrule { .. })
    {
        let ScheduleTiming::Rrule { rrule } = &timing else {
            unreachable!("matched rrule timing")
        };
        return update_rrule_schedule_record(
            current,
            &title,
            prompt,
            changed.then_some(rrule.as_str()),
            now,
            changed || resume,
        );
    }
    if changed || resume {
        match create_schedule_record(current.id(), &title, prompt, &timing, now) {
            Ok(record) => return Ok(record),
            Err(error) if resume && !changed && error.code == ScheduleInputErrorCode::NotFuture => {
                return Err(ScheduleInputError::new(
                    ScheduleInputErrorCode::NotFuture,
                    "This task has no future occurrence. Set a future schedule before resuming it.",
                ));
            }
            Err(error) => return Err(error),
        }
    }
    if title == current.title() && prompt.trim() == current.prompt() {
        Ok(current.clone())
    } else {
        Ok(current.with_title_prompt(title, prompt.trim().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u024c::types::{AtInput, ScheduleTiming};

    #[test]
    fn after_creation_uses_acceptance_clock_and_trims_fields() {
        let record = create_schedule_record(
            "schedule-test",
            "  title  ",
            "  hello  ",
            &ScheduleTiming::After { after_seconds: 60 },
            1_700_000_000_000,
        )
        .unwrap();
        assert_eq!(record.title(), "title");
        assert_eq!(record.prompt(), "hello");
        assert_eq!(record.scheduled_at(), "2023-11-14T22:14:20.000Z");
    }

    #[test]
    fn unchanged_absolute_timing_does_not_rearm() {
        let current = ScheduleRecord::At {
            id: "schedule-test".into(),
            title: "title".into(),
            prompt: "hello".into(),
            scheduled_at: "2026-01-01T00:00:00.000Z".into(),
        };
        let patch = SchedulePatch {
            title: Some("new title".into()),
            ..Default::default()
        };
        let updated = update_schedule_record(&current, &patch, 1_700_000_000_000, false).unwrap();
        assert_eq!(updated.scheduled_at(), "2026-01-01T00:00:00.000Z");
        assert_eq!(updated.title(), "new title");
    }

    #[test]
    fn equivalent_at_offset_is_not_a_rule_change() {
        let current = ScheduleRecord::At {
            id: "schedule-test".into(),
            title: "title".into(),
            prompt: "hello".into(),
            scheduled_at: "2026-01-01T00:00:00.000Z".into(),
        };
        let patch = SchedulePatch {
            timing: Some(ScheduleTiming::At {
                at: AtInput::Instant("2026-01-01T01:00:00+01:00".into()),
            }),
            ..Default::default()
        };
        let updated = update_schedule_record(&current, &patch, 1_700_000_000_000, false).unwrap();
        assert_eq!(updated.scheduled_at(), "2026-01-01T00:00:00.000Z");
    }
}
