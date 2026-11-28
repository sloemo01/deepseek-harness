//! Pure `schedule_create` transcript-card model, matching `schedule-create-card.ts`.

use dsh_client_ui_tool::units::u127a::{RunningPhase, ToolCallBlock, ToolResultNode};
use serde_json::Value;

use crate::units::u148a::model::ScheduleRecord;

pub const SCHEDULE_CREATE_TOOL: &str = "schedule_create";

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleCreateCardModel {
    pub task: Option<ScheduleRecord>,
    pub title: String,
    pub output: Option<String>,
}

fn first_line(text: &str) -> String {
    text.split(['\r', '\n'])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

fn result_text(block: &ToolResultNode) -> Option<String> {
    if block.content.len() != 1 {
        return None;
    }
    let first = &block.content[0];
    if first.kind != "text" {
        return None;
    }
    first.text.as_ref().filter(|text| !text.is_empty()).cloned()
}

fn string_array(value: &Value) -> Option<Vec<u32>> {
    let array = value.as_array()?;
    array
        .iter()
        .map(|entry| entry.as_u64().and_then(|v| u32::try_from(v).ok()))
        .collect()
}

/// Narrow opaque replayed JSON to one complete Schedule rule.
pub fn narrow_schedule_record(value: &Value) -> Option<ScheduleRecord> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str().filter(|id| !id.is_empty())?;
    let prompt = object.get("prompt")?.as_str().filter(|p| !p.is_empty())?;
    let scheduled_at = object.get("scheduledAt")?.as_str()?;
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| first_line(prompt));
    if title.is_empty() {
        return None;
    }
    let record = match object.get("kind")?.as_str()? {
        "rrule" => ScheduleRecord::RRule(crate::units::u148a::model::RRuleScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            rrule: object
                .get("rrule")?
                .as_str()
                .filter(|v| !v.is_empty())?
                .into(),
            scheduled_at: scheduled_at.into(),
        }),
        "after" => ScheduleRecord::After(crate::units::u148a::model::AfterScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            after_seconds: object.get("afterSeconds")?.as_u64()?,
            scheduled_at: scheduled_at.into(),
        }),
        "at" => ScheduleRecord::At(crate::units::u148a::model::AtScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            scheduled_at: scheduled_at.into(),
        }),
        "every" => ScheduleRecord::Every(crate::units::u148a::model::EveryScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            every_seconds: object.get("everySeconds")?.as_u64()?,
            scheduled_at: scheduled_at.into(),
        }),
        "daily" => ScheduleRecord::Daily(crate::units::u148a::model::DailyScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            time: object.get("time")?.as_str()?.into(),
            time_zone: object.get("timeZone")?.as_str()?.into(),
            scheduled_at: scheduled_at.into(),
        }),
        "weekly" => ScheduleRecord::Weekly(crate::units::u148a::model::WeeklyScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            time: object.get("time")?.as_str()?.into(),
            time_zone: object.get("timeZone")?.as_str()?.into(),
            weekdays: string_array(object.get("weekdays")?)?,
            scheduled_at: scheduled_at.into(),
        }),
        "cron" => ScheduleRecord::Cron(crate::units::u148a::model::CronScheduleRecord {
            id: id.into(),
            title,
            prompt: prompt.into(),
            expression: object.get("expression")?.as_str()?.into(),
            time_zone: object.get("timeZone")?.as_str()?.into(),
            scheduled_at: scheduled_at.into(),
        }),
        _ => return None,
    };
    Some(record)
}

/// Task title a still-running call announces from its own arguments.
pub fn pending_title(args_raw: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(args_raw).ok()?;
    if let Some(title) = parsed.get("title").and_then(Value::as_str) {
        if !title.trim().is_empty() {
            return Some(title.trim().to_owned());
        }
    }
    let prompt = parsed.get("prompt")?.as_str()?;
    let title = first_line(prompt);
    (!title.is_empty()).then_some(title)
}

/// Derive presentation of one `schedule_create` block. Failed or malformed
/// settlements retain raw output but no task identity, exactly like the oracle.
pub fn schedule_create_card_model(
    block: &ToolCallBlock,
    tool_name: &str,
) -> ScheduleCreateCardModel {
    let (task, output, args_raw) = match block {
        ToolCallBlock::Result(result) => {
            let text = result_text(result);
            let task = text
                .as_deref()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .as_ref()
                .and_then(narrow_schedule_record);
            let raw = result
                .call
                .as_ref()
                .map(|call| call.args_raw.clone())
                .unwrap_or_default();
            (task, text, raw)
        }
        ToolCallBlock::Running(call) => (
            None,
            None,
            if call.phase == RunningPhase::Start {
                call.args_raw.clone().unwrap_or_default()
            } else {
                String::new()
            },
        ),
    };
    let title = task
        .as_ref()
        .map(|task| task.title().to_owned())
        .or_else(|| pending_title(&args_raw))
        .unwrap_or_else(|| tool_name.to_owned());
    ScheduleCreateCardModel {
        task,
        title,
        output,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn narrows_complete_rrule_and_derives_legacy_title() {
        let record = narrow_schedule_record(&json!({
            "kind":"rrule","id":"t","prompt":" first \nsecond","scheduledAt":"2026-01-01T00:00:00Z","rrule":"DTSTART:20260101T000000Z\nRRULE:FREQ=DAILY;COUNT=1"
        }))
        .unwrap();
        assert_eq!(record.title(), "first");
    }

    #[test]
    fn rejects_incomplete_records() {
        assert!(narrow_schedule_record(&json!({"kind":"at","id":"t","prompt":"p"})).is_none());
        assert!(
            narrow_schedule_record(
                &json!({"kind":"after","id":"t","prompt":"p","scheduledAt":"x"})
            )
            .is_none()
        );
    }

    #[test]
    fn pending_title_uses_first_prompt_line() {
        assert_eq!(
            pending_title(r#"{"prompt":"  digest\nmore"}"#),
            Some("digest".into())
        );
    }
}
