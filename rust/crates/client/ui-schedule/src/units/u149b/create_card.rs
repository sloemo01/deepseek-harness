//! Pure card model for one `schedule_create` call in the Session transcript,
//! ported from `schedule-create-card.ts`.
//!
//! The tool's model-facing result is its canonical task value serialized as
//! JSON, so the created task's identity and rule are read from that text.
//! Presentation runs while a call streams and again on Session-log replay of
//! arbitrary logged arguments, so every step narrows wire JSON and returns
//! empty rather than throwing.

use serde_json::Value;

use crate::units::u148a::model::{
    AfterScheduleRecord, AtScheduleRecord, CronScheduleRecord, DailyScheduleRecord,
    EveryScheduleRecord, RRuleScheduleRecord, ScheduleRecord, WeeklyScheduleRecord,
};

use super::tool_block::ToolBlock;

/// Derived presentation of one `schedule_create` call.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleCreateCardModel {
    /// Created task narrowed from the settled result, or `None` when the
    /// result carries none.
    pub task: Option<ScheduleRecord>,
    /// Single-line task title from the result, the call arguments, or the wire
    /// tool name.
    pub title: String,
    /// Raw model-facing result text of a settled call, when it is one text block.
    pub output: Option<String>,
}

/// First physical line of one task instruction, without surrounding whitespace.
///
/// The oracle's `/\r?\n/` break: only a `\n` (optionally preceded by `\r`)
/// ends the line, and the trailing `\r` of a CRLF pair is removed by the trim.
fn first_line(text: &str) -> &str {
    match text.find('\n') {
        Some(newline) => text[..newline].trim(),
        None => text.trim(),
    }
}

/// One integral JSON number as `u64`, or `None` for fractional, negative, or
/// non-numeric values. The wire sends integral seconds and ISO weekdays; the
/// typed model cannot represent the fractional numbers the oracle's `number`
/// check would technically pass, so fractional values narrow out here.
fn integral(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|n| n.fract() == 0.0 && *n >= 0.0)
            .map(|n| n as u64)
    })
}

fn text_field<'a>(record: &'a Value, field: &str) -> Option<&'a str> {
    record.get(field).and_then(|value| value.as_str())
}

/**
 * Narrow one opaque value to a complete Schedule rule.
 *
 * The value arrives from replayed wire JSON, so each rule kind is checked for
 * the fields `formatScheduleFrequency` reads. A missing identity or an
 * incomplete rule returns `None` and the card renders without a task.
 *
 * The result JSON normally carries the stored title. A result recorded before
 * that field existed carries none, so this narrowing derives the display title
 * from the instruction's first line; when the instruction has no such line it
 * returns `None`.
 */
pub fn narrow_schedule_record(value: &Value) -> Option<ScheduleRecord> {
    let record = value.as_object()?;
    let id = text_field(value, "id").filter(|id| !id.is_empty())?;
    let prompt = text_field(value, "prompt").filter(|prompt| !prompt.is_empty())?;
    let scheduled_at = text_field(value, "scheduledAt")?;
    let stored_title = text_field(value, "title").filter(|title| !title.trim().is_empty());
    let title = match stored_title {
        Some(title) => title.to_owned(),
        None => {
            let derived = first_line(prompt);
            if derived.is_empty() {
                return None;
            }
            derived.to_owned()
        }
    };
    if !record.contains_key("kind") {
        return None;
    }
    let kind = text_field(value, "kind")?;
    let id = id.to_owned();
    let prompt = prompt.to_owned();
    let scheduled_at = scheduled_at.to_owned();
    match kind {
        "rrule" => {
            let rrule = text_field(value, "rrule").filter(|rrule| !rrule.is_empty())?;
            Some(ScheduleRecord::RRule(RRuleScheduleRecord {
                id,
                title,
                prompt,
                scheduled_at,
                rrule: rrule.to_owned(),
            }))
        }
        "after" => {
            let after_seconds = integral(value.get("afterSeconds")?)?;
            Some(ScheduleRecord::After(AfterScheduleRecord {
                id,
                title,
                prompt,
                after_seconds,
                scheduled_at,
            }))
        }
        "at" => Some(ScheduleRecord::At(AtScheduleRecord {
            id,
            title,
            prompt,
            scheduled_at,
        })),
        "every" => {
            let every_seconds = integral(value.get("everySeconds")?)?;
            Some(ScheduleRecord::Every(EveryScheduleRecord {
                id,
                title,
                prompt,
                every_seconds,
                scheduled_at,
            }))
        }
        "daily" => {
            let time = text_field(value, "time")?;
            let time_zone = text_field(value, "timeZone")?;
            Some(ScheduleRecord::Daily(DailyScheduleRecord {
                id,
                title,
                prompt,
                time: time.to_owned(),
                time_zone: time_zone.to_owned(),
                scheduled_at,
            }))
        }
        "weekly" => {
            let time = text_field(value, "time")?;
            let time_zone = text_field(value, "timeZone")?;
            let weekdays = value.get("weekdays")?.as_array()?;
            let weekdays: Option<Vec<u32>> = weekdays
                .iter()
                .map(|entry| integral(entry).and_then(|day| u32::try_from(day).ok()))
                .collect();
            Some(ScheduleRecord::Weekly(WeeklyScheduleRecord {
                id,
                title,
                prompt,
                time: time.to_owned(),
                time_zone: time_zone.to_owned(),
                weekdays: weekdays?,
                scheduled_at,
            }))
        }
        "cron" => {
            let expression = text_field(value, "expression")?;
            let time_zone = text_field(value, "timeZone")?;
            Some(ScheduleRecord::Cron(CronScheduleRecord {
                id,
                title,
                prompt,
                expression: expression.to_owned(),
                time_zone: time_zone.to_owned(),
                scheduled_at,
            }))
        }
        _ => None,
    }
}

/// Task title a still-running call announces from its own arguments.
fn pending_title(args_raw: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(args_raw).ok()?;
    if !parsed.is_object() {
        return None;
    }
    if let Some(title) = text_field(&parsed, "title").filter(|title| !title.trim().is_empty()) {
        return Some(title.trim().to_owned());
    }
    let prompt = text_field(&parsed, "prompt")?;
    let title = first_line(prompt);
    (!title.is_empty()).then(|| title.to_owned())
}

/**
 * Derive the transcript card of one `schedule_create` call.
 *
 * `tool_name` is the wire Tool name, used when no task title is available.
 */
pub fn schedule_create_card_model(block: &ToolBlock, tool_name: &str) -> ScheduleCreateCardModel {
    let output = match block {
        ToolBlock::Settled(result) => result.result_text().map(str::to_owned),
        _ => None,
    };
    let task = output
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| narrow_schedule_record(&value));
    let title = match &task {
        Some(task) => task.title().to_owned(),
        None => pending_title(block.args_raw()).unwrap_or_else(|| tool_name.to_owned()),
    };
    ScheduleCreateCardModel {
        task,
        title,
        output,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u149b::tool_block::{CallHead, ResultContent, ToolResultBlock};

    const PROMPT: &str = "Check the deployment\nand report";
    const SCHEDULED_AT: &str = "2026-10-01T15:00:00.000Z";

    fn daily() -> Value {
        serde_json::json!({
            "id": "task-daily", "kind": "daily", "title": "Check the deployment",
            "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
            "time": "23:00:00.000", "timeZone": "Asia/Shanghai",
        })
    }

    fn weekly() -> Value {
        serde_json::json!({
            "id": "task-weekly", "kind": "weekly", "title": "Check the deployment",
            "prompt": PROMPT, "scheduledAt": "2026-10-01T01:00:00.000Z",
            "time": "09:00:00.000", "timeZone": "Asia/Shanghai", "weekdays": [1, 3],
        })
    }

    fn cron() -> Value {
        serde_json::json!({
            "id": "task-cron", "kind": "cron", "title": "Check the deployment",
            "prompt": PROMPT, "scheduledAt": "2026-10-01T01:15:00.000Z",
            "expression": "*/15 9-17 * * 1-5", "timeZone": "Asia/Shanghai",
        })
    }

    fn host_task() -> Value {
        serde_json::json!({
            "kind": "rrule", "id": "task-host", "title": "Check the deployment", "prompt": PROMPT,
            "rrule": "DTSTART;TZID=Asia/Shanghai:20261005T090000\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,WE",
            "scheduledAt": "2026-10-05T01:00:00.000Z",
            "target": { "kind": "session", "sessionId": "session-alpha" },
            "involvedSessionIds": ["session-alpha"], "status": "active",
            "createdAt": "2026-10-01T00:00:00.000Z", "updatedAt": "2026-10-01T00:00:00.000Z",
        })
    }

    fn merge(base: &Value, patch: Value) -> Value {
        let mut object = base.as_object().unwrap().clone();
        if let Value::Object(patch) = patch {
            for (key, value) in patch {
                if value.is_null() {
                    object.remove(&key);
                } else {
                    object.insert(key, value);
                }
            }
        }
        Value::Object(object)
    }

    #[test]
    fn rejects_incomplete_or_unknown_values() {
        let mut rejections: Vec<Value> = vec![
            Value::Null,
            Value::String("task".into()),
            serde_json::json!([]),
            serde_json::json!({ "kind": "at", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT }),
        ];
        rejections.push(merge(&daily(), serde_json::json!({ "id": "" })));
        rejections.push(merge(&daily(), serde_json::json!({ "prompt": null })));
        rejections.push(merge(&daily(), serde_json::json!({ "prompt": "" })));
        rejections.push(merge(&daily(), serde_json::json!({ "prompt": 7 })));
        rejections.push(merge(
            &daily(),
            serde_json::json!({ "title": "", "prompt": "\nCheck the deployment" }),
        ));
        rejections.push(merge(&daily(), serde_json::json!({ "scheduledAt": null })));
        rejections.push(merge(&daily(), serde_json::json!({ "kind": "cronx" })));
        rejections.push(merge(&host_task(), serde_json::json!({ "kind": null })));
        rejections.push(merge(&host_task(), serde_json::json!({ "rrule": null })));
        rejections.push(merge(&host_task(), serde_json::json!({ "rrule": "" })));
        rejections.push(merge(&daily(), serde_json::json!({ "kind": "after" })));
        rejections.push(merge(&daily(), serde_json::json!({ "kind": "every" })));
        rejections.push(serde_json::json!({
            "id": "x", "kind": "daily", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
            "timeZone": "UTC",
        }));
        rejections.push(serde_json::json!({
            "id": "x", "kind": "daily", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
            "time": "09:00:00",
        }));
        rejections.push(merge(&daily(), serde_json::json!({ "kind": "weekly" })));
        rejections.push(merge(&weekly(), serde_json::json!({ "time": null })));
        rejections.push(merge(&weekly(), serde_json::json!({ "timeZone": null })));
        rejections.push(merge(&weekly(), serde_json::json!({ "weekdays": "Mon" })));
        rejections.push(merge(&weekly(), serde_json::json!({ "weekdays": ["Mon"] })));
        rejections.push(merge(&cron(), serde_json::json!({ "expression": null })));
        rejections.push(merge(&cron(), serde_json::json!({ "timeZone": null })));
        for value in rejections {
            assert_eq!(narrow_schedule_record(&value), None, "value: {value}");
        }
    }

    #[test]
    fn accepts_every_rule_kind() {
        let after = serde_json::json!({
            "id": "a", "kind": "after", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
            "afterSeconds": 60,
        });
        let narrowed = narrow_schedule_record(&after).unwrap();
        assert_eq!(narrowed.title(), "Check the deployment");
        assert!(matches!(narrowed, ScheduleRecord::After(_)));

        let at = serde_json::json!({
            "id": "b", "kind": "at", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
        });
        assert!(matches!(
            narrow_schedule_record(&at).unwrap(),
            ScheduleRecord::At(_)
        ));

        let every = serde_json::json!({
            "id": "c", "kind": "every", "prompt": PROMPT, "scheduledAt": SCHEDULED_AT,
            "everySeconds": 300,
        });
        assert!(matches!(
            narrow_schedule_record(&every).unwrap(),
            ScheduleRecord::Every(_)
        ));

        assert_eq!(
            narrow_schedule_record(&daily()).unwrap(),
            narrow_schedule_record(&daily()).unwrap()
        );
        assert!(matches!(
            narrow_schedule_record(&weekly()).unwrap(),
            ScheduleRecord::Weekly(_)
        ));
        assert!(matches!(
            narrow_schedule_record(&cron()).unwrap(),
            ScheduleRecord::Cron(_)
        ));
        assert!(matches!(
            narrow_schedule_record(&host_task()).unwrap(),
            ScheduleRecord::RRule(_)
        ));
    }

    #[test]
    fn stored_title_wins_over_derived_and_blank_title_falls_back() {
        let renamed = merge(&daily(), serde_json::json!({ "title": "Deployment check" }));
        assert_eq!(
            narrow_schedule_record(&renamed).unwrap().title(),
            "Deployment check"
        );
        // A result recorded before the stored field existed keeps its task;
        // the card names it from the instruction's first line.
        let untitled = merge(&daily(), serde_json::json!({ "title": null }));
        assert_eq!(
            narrow_schedule_record(&untitled).unwrap().title(),
            "Check the deployment"
        );
    }

    fn settled(text: &str, args_raw: &str) -> ToolBlock {
        ToolBlock::Settled(ToolResultBlock {
            seq: 1,
            time: 1,
            call_id: "call-created".into(),
            name: "schedule_create".into(),
            call: Some(CallHead {
                name: "schedule_create".into(),
                args_raw: args_raw.to_owned(),
            }),
            call_time: 0,
            content: vec![ResultContent::Text(text.to_owned())],
            is_error: false,
        })
    }

    #[test]
    fn card_model_names_settled_task() {
        let block = settled(&host_task().to_string(), "{}");
        let model = schedule_create_card_model(&block, "schedule_create");
        assert_eq!(model.title, "Check the deployment");
        assert!(matches!(model.task, Some(ScheduleRecord::RRule(_))));
        assert_eq!(
            model.output.as_deref(),
            Some(host_task().to_string().as_str())
        );
    }

    #[test]
    fn card_model_falls_back_to_arguments_then_tool_name() {
        let args = serde_json::json!({
            "prompt": PROMPT,
            "daily": { "time": "23:00:00", "time_zone": "Asia/Shanghai" },
        })
        .to_string();
        let running = ToolBlock::Started {
            args_raw: args.clone(),
        };
        let model = schedule_create_card_model(&running, "schedule_create");
        assert_eq!(model.title, "Check the deployment");
        assert_eq!(model.task, None);
        assert_eq!(model.output, None);

        // An explicit argument title wins over the instruction's first line.
        let titled = ToolBlock::Started {
            args_raw: serde_json::json!({ "title": "  Named  ", "prompt": PROMPT }).to_string(),
        };
        assert_eq!(
            schedule_create_card_model(&titled, "schedule_create").title,
            "Named"
        );

        let empty = ToolBlock::Started {
            args_raw: String::new(),
        };
        assert_eq!(
            schedule_create_card_model(&empty, "schedule_create").title,
            "schedule_create"
        );
        assert_eq!(
            schedule_create_card_model(&ToolBlock::Preparing, "schedule_create").title,
            "schedule_create"
        );
    }

    #[test]
    fn card_model_rejects_error_and_non_json_results() {
        let block = settled("not json", "{}");
        let model = schedule_create_card_model(&block, "schedule_create");
        assert_eq!(model.task, None);
        assert_eq!(model.title, "schedule_create");
        assert_eq!(model.output.as_deref(), Some("not json"));
    }

    #[test]
    fn first_line_breaks_only_on_newline() {
        assert_eq!(first_line("one\ntwo"), "one");
        assert_eq!(first_line("one\r\ntwo"), "one");
        assert_eq!(first_line("one\rtwo"), "one\rtwo");
        assert_eq!(first_line("  padded  "), "padded");
        assert_eq!(first_line("\nleading"), "");
    }
}
