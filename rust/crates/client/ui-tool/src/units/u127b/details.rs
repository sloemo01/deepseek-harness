//! Recorded todo, goal, and schedule values for the compact detail body.

use serde_json::Value;

use crate::units::u127a::{self, ToolCallBlock};

use super::control::{control_details, subagent_details};
use super::detail::{detail_json, detail_record, nonempty};
use super::inspection::{inspection_details, schedule_date_text};
use super::types::{
    ToolDetailField, ToolDetailItem, ToolDetailStatus, ToolDetailsModel, Translate, tr, tr_args,
};

fn count(value: &Value) -> bool {
    value.as_f64().is_some_and(|value| {
        value.fract() == 0.0 && value >= 0.0 && value <= 9_007_199_254_740_991.0
    })
}

fn count_value(value: &Value) -> Option<u64> {
    count(value)
        .then(|| value.as_f64().map(|number| number as u64))
        .flatten()
}

/// Derive the compact todo list from a todo_write call.
pub fn todos_detail(
    args: &serde_json::Map<String, Value>,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    let todos = args.get("todos")?.as_array()?;
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for todo in todos {
        let object = todo.as_object()?;
        let content = object
            .get("content")
            .filter(|value| nonempty(value))?
            .as_str()?
            .trim();
        let status = object.get("status")?.as_str()?;
        if !matches!(status, "completed" | "in_progress" | "pending")
            || !seen.insert(content.to_string())
        {
            return None;
        }
        let mut item = ToolDetailItem::new();
        item.title = Some(content.to_string());
        item.status = Some(ToolDetailStatus {
            value: status.to_string(),
            label: tr(t, &format!("detail.todo.{status}")),
        });
        items.push(item);
    }
    let mut model = ToolDetailsModel::items(items);
    model.empty = Some(tr(t, "detail.todo.empty"));
    Some(model)
}

fn goal_detail(value: &Value, t: &Translate) -> Option<ToolDetailsModel> {
    let object = value.as_object()?;
    if object.get("goal") == Some(&Value::Null) {
        let mut model = ToolDetailsModel::items(Vec::new());
        model.empty = Some(tr(t, "detail.goal.empty"));
        return Some(model);
    }
    let goal = object.get("goal")?.as_object()?;
    if !goal.get("id").is_some_and(nonempty)
        || !goal.get("objective").is_some_and(nonempty)
        || !goal.get("revision").is_some_and(count)
        || !goal.get("roundsStarted").is_some_and(count)
        || !goal.get("maxGoalRounds").is_some_and(count)
    {
        return None;
    }
    let phase = goal.get("phase")?.as_str()?;
    if !matches!(phase, "active" | "paused" | "blocked" | "complete") {
        return None;
    }
    let activation = object.get("activation")?.as_str()?;
    if !matches!(activation, "armed" | "disarmed") {
        return None;
    }
    let state_key = if phase == "active" && activation == "disarmed" {
        "detail.goal.disarmed".to_string()
    } else {
        format!("detail.goal.{phase}")
    };
    let rounds_started = count_value(goal.get("roundsStarted")?)?;
    let max_rounds = count_value(goal.get("maxGoalRounds")?)?;
    let mut fields = vec![
        ToolDetailField {
            label: tr(t, "detail.state"),
            value: tr(t, &state_key),
        },
        ToolDetailField {
            label: tr(t, "detail.goal.rounds"),
            value: format!("{rounds_started} / {max_rounds}"),
        },
    ];
    if let Some(reason) = goal.get("blockedReason") {
        let reason = reason.as_object()?;
        if !reason.get("code").is_some_and(nonempty) || !reason.get("message").is_some_and(nonempty)
        {
            return None;
        }
        fields.push(ToolDetailField {
            label: tr(t, "detail.goal.reason"),
            value: reason.get("message")?.as_str()?.to_string(),
        });
    }
    let mut item = ToolDetailItem::new();
    item.title = Some(goal.get("objective")?.as_str()?.to_string());
    item.fields = fields;
    Some(ToolDetailsModel::items(vec![item]))
}

fn interval(seconds: u64, t: &Translate) -> String {
    if seconds % 86_400 == 0 {
        tr_args(
            t,
            "detail.days",
            &[("count", (seconds / 86_400).to_string())],
        )
    } else if seconds % 3_600 == 0 {
        tr_args(
            t,
            "detail.hours",
            &[("count", (seconds / 3_600).to_string())],
        )
    } else if seconds % 60 == 0 {
        tr_args(
            t,
            "detail.minutes",
            &[("count", (seconds / 60).to_string())],
        )
    } else {
        tr_args(t, "detail.seconds", &[("count", seconds.to_string())])
    }
}

/// A stored wall clock without its zero seconds.
fn short_time(time: &str) -> String {
    time.strip_suffix(":00.000")
        .or_else(|| time.strip_suffix(".000"))
        .unwrap_or(time)
        .to_string()
}

/// Localized weekday list of a stored weekly rule.
fn weekday_text(days: Option<&Value>, t: &Translate) -> Option<String> {
    let days = days?.as_array()?;
    if days.is_empty() {
        return None;
    }
    let mut labels = Vec::new();
    for day in days {
        let day = day.as_u64()?;
        if !(1..=7).contains(&day) {
            return None;
        }
        labels.push(tr(t, &format!("detail.weekday.{day}")));
    }
    Some(labels.join(&tr(t, "detail.weekday.join")))
}

fn canonical_iso(value: &str) -> bool {
    // `Date#toISOString()` emits exactly twenty-four ASCII bytes with three
    // fractional digits and a `Z` zone. Since the TypeScript oracle compares
    // that canonical rendering with the input string, only that shape can pass.
    let bytes = value.as_bytes();
    if bytes.len() != 24
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'.'
        || bytes[23] != b'Z'
        || !bytes.iter().enumerate().all(|(index, byte)| {
            matches!(index, 4 | 7 | 10 | 13 | 16 | 19 | 23) || byte.is_ascii_digit()
        })
    {
        return false;
    }
    chrono::DateTime::parse_from_rfc3339(value).is_ok()
}

fn schedule_item(value: &Value, t: &Translate, locale: &str) -> Option<ToolDetailItem> {
    let object = value.as_object()?;
    if !object.get("id").is_some_and(nonempty) {
        return None;
    }
    let scheduled_at = object.get("scheduledAt")?.as_str()?;
    let title = if object.get("title").is_some_and(nonempty) {
        object.get("title")?.as_str()?
    } else {
        object.get("prompt")?.as_str().unwrap_or("")
    };
    if !nonempty(&Value::String(title.to_string())) {
        return None;
    }
    let state_value = match object.get("status") {
        Some(Value::Null) | None => object.get("state"),
        some => some,
    };
    let state = state_value.and_then(Value::as_str)?;
    if !object.contains_key("status") {
        if !object.get("prompt").is_some_and(nonempty) {
            return None;
        }
        let delivery = object.get("deliveryMode")?.as_str()?;
        if !matches!(delivery, "host" | "session-local")
            || !matches!(state, "scheduled" | "overdue")
        {
            return None;
        }
    } else if !object.get("title").is_some_and(nonempty)
        || !matches!(state, "active" | "paused" | "ended")
    {
        return None;
    }
    if !canonical_iso(scheduled_at) {
        return None;
    }
    let frequency = match object.get("kind")?.as_str()? {
        "rrule" => {
            let rrule = object.get("rrule")?.as_str()?;
            let rule = rrule
                .lines()
                .find(|line| line.starts_with("RRULE:"))
                .map(|line| &line["RRULE:".len()..])?;
            if rule.trim().is_empty() {
                return None;
            }
            tr(t, "detail.schedule.custom")
        }
        "at" => tr(t, "detail.schedule.once"),
        "after" => {
            let seconds = count_value(object.get("afterSeconds")?)?;
            if seconds == 0 {
                return None;
            }
            tr(t, "detail.schedule.once")
        }
        "every" => {
            let seconds = count_value(object.get("everySeconds")?)?;
            if seconds == 0 {
                return None;
            }
            tr_args(
                t,
                "detail.schedule.every",
                &[("interval", interval(seconds, t))],
            )
        }
        "daily" => {
            let time = object
                .get("time")
                .filter(|value| nonempty(value))?
                .as_str()?;
            let zone = object
                .get("timeZone")
                .filter(|value| nonempty(value))?
                .as_str()?;
            tr_args(
                t,
                "detail.schedule.daily",
                &[("time", short_time(time)), ("zone", zone.to_string())],
            )
        }
        "weekly" => {
            let days = weekday_text(object.get("weekdays"), t)?;
            let time = object
                .get("time")
                .filter(|value| nonempty(value))?
                .as_str()?;
            let zone = object
                .get("timeZone")
                .filter(|value| nonempty(value))?
                .as_str()?;
            tr_args(
                t,
                "detail.schedule.weekly",
                &[
                    ("days", days),
                    ("time", short_time(time)),
                    ("zone", zone.to_string()),
                ],
            )
        }
        "cron" => {
            let expression = object
                .get("expression")
                .filter(|value| nonempty(value))?
                .as_str()?;
            let zone = object
                .get("timeZone")
                .filter(|value| nonempty(value))?
                .as_str()?;
            tr_args(
                t,
                "detail.schedule.cron",
                &[
                    ("expression", expression.to_string()),
                    ("zone", zone.to_string()),
                ],
            )
        }
        _ => return None,
    };
    let mut item = ToolDetailItem::new();
    item.title = Some(title.to_string());
    item.fields = vec![
        ToolDetailField {
            label: tr(t, "detail.schedule.when"),
            value: schedule_date_text(scheduled_at, locale),
        },
        ToolDetailField {
            label: tr(t, "detail.schedule.frequency"),
            value: frequency,
        },
        ToolDetailField {
            label: tr(t, "detail.state"),
            value: tr(t, &format!("detail.schedule.{state}")),
        },
    ];
    Some(item)
}

fn single(item: Option<ToolDetailItem>) -> Option<ToolDetailsModel> {
    item.map(|item| ToolDetailsModel::items(vec![item]))
}

fn deleted_task(value: &Value, t: &Translate) -> Option<ToolDetailsModel> {
    let object = value.as_object()?;
    if !object.get("id").is_some_and(nonempty) || object.get("deleted") != Some(&Value::Bool(true))
    {
        return None;
    }
    let mut item = ToolDetailItem::new();
    item.title = object.get("id")?.as_str().map(str::to_string);
    item.fields = vec![ToolDetailField {
        label: tr(t, "detail.state"),
        value: tr(t, "detail.schedule.deleted"),
    }];
    Some(ToolDetailsModel::items(vec![item]))
}

/// Derive a supported successful result, retaining generic output on unknown
/// or malformed data.
pub fn details_card_model(
    block: &ToolCallBlock,
    t: &Translate,
    locale: &str,
) -> Option<ToolDetailsModel> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let call = u127a::parsed_tool_call(block)?;
    let text = u127a::single_result_text(result);
    if call.name == "subagent" || call.name == "subagent_fork" {
        return subagent_details(&call.args, text, result.meta.as_ref(), t);
    }
    let text = text?;
    let value = detail_json(text);
    let details = control_details(&call.name, &call.args, text, value.as_ref(), t)
        .or_else(|| inspection_details(&call.name, &call.args, text, value.as_ref(), t, locale));
    if details.is_some() {
        return details;
    }
    let value = value.as_ref()?;
    match call.name.as_str() {
        "create_goal" | "get_goal" | "update_goal" => goal_detail(value, t),
        "schedule_create" | "schedule_update" | "schedule_view" => {
            single(schedule_item(value, t, locale))
        }
        "schedule_edit" => {
            deleted_task(value, t).or_else(|| single(schedule_item(value, t, locale)))
        }
        "schedule_list" => {
            let entries = if value.is_array() {
                value.as_array()?
            } else if detail_record(value) {
                value.get("items")?.as_array()?
            } else {
                return None;
            };
            let mut items = Vec::new();
            for entry in entries {
                items.push(schedule_item(entry, t, locale)?);
            }
            let mut model = ToolDetailsModel::items(items);
            model.summary = Some(tr_args(
                t,
                "detail.schedule.count",
                &[("count", model.items.len().to_string())],
            ));
            model.empty = Some(tr(t, "detail.schedule.empty"));
            Some(model)
        }
        "schedule_delete" => deleted_task(value, t),
        _ => None,
    }
}
