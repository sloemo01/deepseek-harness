//! Runtime inspection, session queries, and workflow reports from recorded text.

use chrono::{DateTime, Datelike, Timelike, Utc};
use regex::Regex;
use serde_json::Value;

use super::detail::{detail_json, detail_list, detail_record, inspection_items};
use super::types::{
    DetailBadge, DetailTone, ToolDetailField, ToolDetailGroup, ToolDetailItem, ToolDetailsModel,
    Translate, has_spill_notice, tr, tr_args,
};

fn valid_bcp47(locale: &str) -> bool {
    let mut parts = locale.split('-');
    let Some(language) = parts.next() else {
        return false;
    };
    if !(2..=8).contains(&language.len()) || !language.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (2..=8).contains(&part.len()) && part.chars().all(|ch| ch.is_ascii_alphanumeric())
    })
}

fn parse_date_value(value: &Value) -> Option<DateTime<Utc>> {
    if let Some(ms) = value.as_f64() {
        return DateTime::from_timestamp_millis(ms as i64);
    }
    let text = value.as_str()?;
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

fn format_medium_short(date: DateTime<Utc>) -> String {
    // This mirrors the English medium/short shape. Locale-sensitive grammar is
    // owned by the host locale layer in the native shell; the model keeps the
    // fallback contract exact and deterministic for malformed locale tags.
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][date.month0() as usize];
    let hour12 = match date.hour() % 12 {
        0 => 12,
        hour => hour,
    };
    let meridiem = if date.hour() < 12 { "AM" } else { "PM" };
    format!(
        "{month} {}, {}, {hour12}:{:02} {meridiem}",
        date.day(),
        date.year(),
        date.minute()
    )
}

fn format_full_seconds(date: DateTime<Utc>) -> String {
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][date.month0() as usize];
    let hour12 = match date.hour() % 12 {
        0 => 12,
        hour => hour,
    };
    let meridiem = if date.hour() < 12 { "AM" } else { "PM" };
    format!(
        "{month} {}, {}, {hour12}:{:02}:{:02} {meridiem} UTC",
        date.day(),
        date.year(),
        date.minute(),
        date.second()
    )
}

/// Format a recorded date like the TypeScript medium-date/short-time adapter;
/// malformed input or locale tags retain the recorded fallback verbatim.
pub fn date_text(value: &Value, locale: &str) -> String {
    let fallback = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return String::new(),
    };
    if !valid_bcp47(locale) {
        return fallback;
    }
    parse_date_value(value).map_or(fallback.clone(), |date| {
        if fallback.is_empty() && value.is_string() {
            fallback
        } else {
            format_medium_short(date)
        }
    })
}

/// Format the schedule adapter's long absolute date. Invalid locale tags use
/// the exact ISO fallback, matching `Intl.DateTimeFormat` constructor failure.
pub fn schedule_date_text(date_iso: &str, locale: &str) -> String {
    if !valid_bcp47(locale) {
        return date_iso.to_string();
    }
    DateTime::parse_from_rfc3339(date_iso)
        .ok()
        .map(|date| format_full_seconds(date.with_timezone(&Utc)))
        .unwrap_or_else(|| date_iso.to_string())
}

fn cordis_details(
    name: &str,
    args: &serde_json::Map<String, Value>,
    value: Option<&Value>,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    let value = value.filter(|value| detail_record(value))?;
    let object = value.as_object()?;
    if name == "cordis_inspect_list"
        || (name == "cordis_inspect" && object.get("providers").is_some_and(Value::is_array))
    {
        let providers = object.get("providers")?.as_array()?;
        return Some(detail_list(
            inspection_items(&Value::Array(providers.clone()), t, 0),
            tr_args(
                t,
                "detail.providers.count",
                &[("count", providers.len().to_string())],
            ),
            t,
        ));
    }
    if name == "cordis_inspect_query" || name == "cordis_inspect" {
        if !object.contains_key("data") {
            return None;
        }
        let provider = object.get("provider")?.as_str()?;
        let method = object.get("method")?.as_str()?;
        return Some(detail_list(
            inspection_items(object.get("data")?, t, 0),
            format!("{provider}.{method}"),
            t,
        ));
    }
    if name == "cordis_inspect_self" {
        if let Some(plugins) = object.get("plugins").and_then(Value::as_array) {
            return Some(detail_list(
                inspection_items(&Value::Array(plugins.clone()), t, 0),
                tr_args(
                    t,
                    "detail.plugins.count",
                    &[("count", plugins.len().to_string())],
                ),
                t,
            ));
        }
        fn js_primitive_string(value: Option<&Value>) -> Option<String> {
            match value? {
                Value::Null => None,
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                Value::Bool(boolean) => Some(boolean.to_string()),
                Value::Array(entries) => Some(
                    entries
                        .iter()
                        .map(|entry| match entry {
                            Value::Null => String::new(),
                            primitive => js_primitive_string(Some(primitive)).unwrap_or_default(),
                        })
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                Value::Object(_) => Some("[object Object]".into()),
            }
        }
        let fallback = js_primitive_string(args.get("pluginId"))
            .or_else(|| js_primitive_string(args.get("packageId")))
            .or_else(|| js_primitive_string(object.get("mode")))
            .unwrap_or_else(|| "undefined".into());
        return Some(detail_list(inspection_items(value, t, 0), fallback, t));
    }
    None
}

fn workflow_details(
    name: &str,
    args: &serde_json::Map<String, Value>,
    text: &str,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    if name == "workflow" {
        let pattern = Regex::new(r#"(?u)^workflow "([\s\S]*?)" completed \((\d+) agents?\)\.\nReturn value:\n([\s\S]*)$"#).ok()?;
        let captures = pattern.captures(text)?;
        let title = captures.get(1)?.as_str();
        let agents = captures.get(2)?.as_str();
        let value = detail_json(captures.get(3)?.as_str())?;
        let mut header = ToolDetailItem::new();
        header.title = Some(title.to_string());
        header.badge = Some(DetailBadge {
            label: tr(t, "detail.status.completed"),
            tone: DetailTone::Success,
        });
        header.fields = vec![ToolDetailField {
            label: tr(t, "detail.field.agents"),
            value: agents.to_string(),
        }];
        if let Some(code) = args.get("code").and_then(Value::as_str) {
            header.groups = Some(vec![ToolDetailGroup {
                label: tr(t, "detail.workflow.script"),
                items: vec![ToolDetailItem {
                    code: Some(super::types::ToolDetailCode {
                        text: code.to_string(),
                        language: Some("javascript".into()),
                    }),
                    ..ToolDetailItem::new()
                }],
            }]);
        }
        let mut items = vec![header];
        items.extend(inspection_items(&value, t, 0));
        return Some(detail_list(items, title.to_string(), t));
    }

    const SEPARATOR: &str = "\nFinal report:\n";
    let split = text.find(SEPARATOR)?;
    let header = &text[..split];
    let rounds_pattern = Regex::new(r"(?u)\b(\d+) rounds?\b").ok()?;
    let rounds = rounds_pattern
        .captures(header)
        .and_then(|captures| captures.get(1))
        .map(|match_| match_.as_str().to_string());
    let report = detail_json(&text[split + SEPARATOR.len()..])?;
    let object = report.as_object()?;
    let summary = object.get("summary")?.as_str()?;
    let evidence = object.get("evidence")?.as_array()?;
    if !evidence.iter().all(Value::is_string) {
        return None;
    }
    let next_steps = object.get("nextSteps")?.as_array()?;
    if !next_steps.iter().all(Value::is_string) {
        return None;
    }
    let blocker = object.get("blocker")?.as_str()?;
    let badge = if header.starts_with("Ralph worker reported completion ") {
        DetailBadge {
            label: tr(t, "detail.ralph.reportedComplete"),
            tone: DetailTone::Success,
        }
    } else if header.starts_with("Ralph worker reported a blocker ") {
        DetailBadge {
            label: tr(t, "detail.ralph.reportedBlocker"),
            tone: DetailTone::Warning,
        }
    } else if header.starts_with("Ralph reached its ") {
        DetailBadge {
            label: tr(t, "detail.ralph.limit"),
            tone: DetailTone::Warning,
        }
    } else {
        return None;
    };
    let mut groups = Vec::new();
    if !next_steps.is_empty() {
        groups.push(ToolDetailGroup {
            label: tr(t, "detail.report.nextSteps"),
            items: vec![ToolDetailItem {
                lines: Some(
                    next_steps
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                ),
                ..ToolDetailItem::new()
            }],
        });
    }
    if let Some(objective) = args.get("objective").and_then(Value::as_str) {
        groups.push(ToolDetailGroup {
            label: tr(t, "detail.field.task"),
            items: vec![ToolDetailItem {
                description: Some(objective.to_string()),
                ..ToolDetailItem::new()
            }],
        });
    }
    let mut fields = Vec::new();
    if let Some(rounds) = rounds {
        fields.push(ToolDetailField {
            label: tr(t, "detail.goal.rounds"),
            value: rounds,
        });
    }
    if !blocker.is_empty() {
        fields.push(ToolDetailField {
            label: tr(t, "detail.goal.reason"),
            value: blocker.to_string(),
        });
    }
    let mut item = ToolDetailItem::new();
    item.title = Some(summary.to_string());
    item.badge = Some(badge);
    item.fields = fields;
    if !evidence.is_empty() {
        item.lines = Some(
            evidence
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        );
    }
    item.groups = Some(groups);
    Some(detail_list(vec![item], summary.to_string(), t))
}

fn trace_field_key(key: &str) -> Option<&'static str> {
    match key {
        "Created" => Some("detail.field.time"),
        "Availability" => Some("detail.field.availability"),
        "Parent" => Some("detail.field.parent"),
        "Best match" => Some("detail.field.bestMatch"),
        "Target" => Some("detail.field.target"),
        "Replaced by" => Some("detail.trace.replacedBy"),
        "Replacement chain" => Some("detail.trace.replacementChain"),
        "Events replaced by target" => Some("detail.trace.replaces"),
        "Events cited directly as sources" => Some("detail.trace.sources"),
        "Direct derived events" => Some("detail.trace.derived"),
        _ => None,
    }
}

fn text_fields(text: &str, t: &Translate, locale: &str) -> Vec<ToolDetailField> {
    let pattern = Regex::new(r"(?u)^\s*([^:]+): (.+)$").expect("static regex");
    text.lines()
        .filter_map(|line| {
            let captures = pattern.captures(line)?;
            let key = captures.get(1)?.as_str();
            let value = captures.get(2)?.as_str();
            let translation_key = trace_field_key(key)?;
            let rendered = if key == "Created" {
                date_text(&Value::String(value.to_string()), locale)
            } else if value == "none" {
                tr(t, "detail.none")
            } else {
                value.to_string()
            };
            Some(ToolDetailField {
                label: tr(t, translation_key),
                value: rendered,
            })
        })
        .collect()
}

fn numbered_blocks(text: &str) -> Vec<&str> {
    fn numbered_start(text: &str) -> bool {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && text[digits..].starts_with(". ")
    }

    let mut cuts = vec![0usize];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' && numbered_start(&text[index + 1..]) {
            cuts.push(index + 1);
        }
    }
    cuts.iter()
        .enumerate()
        .map(|(position, start)| {
            let end = cuts
                .get(position + 1)
                .copied()
                .map_or(text.len(), |next| next - 1);
            &text[*start..end]
        })
        .filter(|block| numbered_start(block))
        .collect()
}

fn search_details(name: &str, text: &str, t: &Translate, locale: &str) -> Option<ToolDetailsModel> {
    if text == "No prior session matches found."
        || text.ends_with("\n\nNo prior event matches found.")
    {
        return Some(detail_list(
            Vec::new(),
            tr_args(t, "detail.matches.count", &[("count", "0".into())]),
            t,
        ));
    }
    let blocks = numbered_blocks(text);
    if blocks.is_empty() {
        return None;
    }
    let snippet_pattern =
        Regex::new(r"(?u)\n\s*Snippet: ([\s\S]*?)(?:\n\nResult cap reached\.|$)").ok()?;
    let mut items = Vec::new();
    for block in blocks {
        let snippet = snippet_pattern
            .captures(block)
            .and_then(|captures| captures.get(1))
            .map(|match_| match_.as_str().trim_end().to_string());
        if name == "session_search" {
            let pattern = Regex::new(r"(?u)^\d+\. Session (\S+) — (.*)").ok()?;
            let captures = pattern.captures(block)?;
            let mut item = ToolDetailItem::new();
            item.title = Some(captures.get(2)?.as_str().to_string());
            item.subtitle = Some(captures.get(1)?.as_str().to_string());
            item.description = snippet;
            item.fields = text_fields(block, t, locale);
            items.push(item);
        } else {
            let pattern =
                Regex::new(r"(?u)^\d+\. seq (\d+) \| ([^|]+) \| ([^|]+) \| ([^\n]+)").ok()?;
            let captures = pattern.captures(block)?;
            let seq = captures.get(1)?.as_str();
            let kind = captures.get(2)?.as_str();
            let surface = captures.get(3)?.as_str();
            let time = captures.get(4)?.as_str();
            let mut item = ToolDetailItem::new();
            item.title = Some(snippet.unwrap_or_else(|| kind.to_string()));
            item.subtitle = Some(format!("{} · #{seq}", kind.trim()));
            item.fields = vec![
                ToolDetailField {
                    label: tr(t, "detail.field.time"),
                    value: date_text(&Value::String(time.to_string()), locale),
                },
                ToolDetailField {
                    label: tr(t, "detail.field.surface"),
                    value: surface.trim().to_string(),
                },
            ];
            items.push(item);
        }
    }
    let mut model = detail_list(
        items,
        tr_args(t, "detail.matches.count", &[("count", "0".into())]),
        t,
    );
    model.summary = Some(tr_args(
        t,
        "detail.matches.count",
        &[("count", model.items.len().to_string())],
    ));
    if text.contains("Result cap reached.") {
        model.caption = Some(tr(t, "detail.matches.capped"));
    }
    Some(model)
}

fn event_read_details(text: &str, t: &Translate, locale: &str) -> Option<ToolDetailsModel> {
    let pattern = Regex::new(r"(?u)^Session (\S+) — ([^\n]*)\nTarget event seq (\d+):\n```json\n([\s\S]*?)\n```([\s\S]*)$").ok()?;
    let captures = pattern.captures(text)?;
    let event = detail_json(captures.get(4)?.as_str())?;
    let object = event.as_object()?;
    let event_type = object.get("type")?.as_str()?;
    let data = object.get("data").filter(|value| detail_record(value))?;
    let mut fields = vec![ToolDetailField {
        label: tr(t, "detail.field.seq"),
        value: captures.get(3)?.as_str().to_string(),
    }];
    if let Some(time) = object.get("time").and_then(Value::as_f64) {
        fields.push(ToolDetailField {
            label: tr(t, "detail.field.time"),
            value: date_text(&Value::Number(serde_json::Number::from_f64(time)?), locale),
        });
    }
    let adjacent = captures
        .get(5)
        .map(|match_| match_.as_str().trim())
        .unwrap_or("");
    let mut first = ToolDetailItem::new();
    first.title = Some(event_type.to_string());
    first.subtitle = Some(format!(
        "{} · {}",
        captures.get(2)?.as_str(),
        captures.get(1)?.as_str()
    ));
    first.fields = fields;
    let mut items = vec![first];
    items.extend(inspection_items(data, t, 0));
    if !adjacent.is_empty() {
        items.push(ToolDetailItem {
            groups: Some(vec![ToolDetailGroup {
                label: tr(t, "detail.event.neighbors"),
                items: vec![ToolDetailItem {
                    description: Some(adjacent.to_string()),
                    ..ToolDetailItem::new()
                }],
            }]),
            ..ToolDetailItem::new()
        });
    }
    Some(detail_list(
        items,
        format!("{event_type} · #{}", captures.get(3)?.as_str()),
        t,
    ))
}

fn trace_details(name: &str, text: &str, t: &Translate, locale: &str) -> Option<ToolDetailsModel> {
    let pattern = Regex::new(r"(?u)^Session (\S+) — ([^\n]*)\n([\s\S]*)$").ok()?;
    let captures = pattern.captures(text)?;
    let id = captures.get(1)?.as_str();
    let title = captures.get(2)?.as_str();
    let body = captures.get(3)?.as_str();
    if name == "session_event_trace" {
        let mut item = ToolDetailItem::new();
        item.title = Some(title.to_string());
        item.subtitle = Some(id.to_string());
        item.fields = text_fields(body, t, locale);
        return Some(detail_list(vec![item], title.to_string(), t));
    }
    let sections = body.split("\n\n").collect::<Vec<_>>();
    let mut first = ToolDetailItem::new();
    first.title = Some(title.to_string());
    first.subtitle = Some(id.to_string());
    first.fields = text_fields(sections.first().copied().unwrap_or_default(), t, locale);
    let mut items = vec![first];
    for section in sections.iter().skip(1) {
        let first_break = section.find('\n')?;
        let label = if section.starts_with("Ancestors (nearest first):") {
            tr(t, "detail.trace.ancestors")
        } else if section.starts_with("Descendants:") {
            tr(t, "detail.trace.descendants")
        } else {
            return None;
        };
        let body = &section[first_break + 1..];
        let mut item = ToolDetailItem::new();
        item.title = Some(label);
        if body == "- none" || body == "- none (target is a root session)" {
            item.description = Some(tr(t, "detail.none"));
        } else {
            item.lines = Some(
                body.split('\n')
                    .map(|line| {
                        line.strip_prefix("- ")
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                if let Some(index) = line.find("- ") {
                                    if line[..index].chars().all(char::is_whitespace) {
                                        return format!("{}{}", &line[..index], &line[index + 2..]);
                                    }
                                }
                                line.to_string()
                            })
                    })
                    .collect(),
            );
        }
        items.push(item);
    }
    Some(detail_list(items, title.to_string(), t))
}

/// Present successful inspection, query, and workflow text as named records.
pub fn inspection_details(
    name: &str,
    args: &serde_json::Map<String, Value>,
    text: &str,
    json: Option<&Value>,
    t: &Translate,
    locale: &str,
) -> Option<ToolDetailsModel> {
    if has_spill_notice(text) {
        return None;
    }
    match name {
        "cordis_inspect"
        | "cordis_inspect_list"
        | "cordis_inspect_query"
        | "cordis_inspect_self" => cordis_details(name, args, json, t),
        "workflow" | "ralph" => workflow_details(name, args, text, t),
        "session_search" | "session_event_search" => search_details(name, text, t, locale),
        "session_event_read" => event_read_details(text, t, locale),
        "session_trace" | "session_event_trace" => trace_details(name, text, t, locale),
        _ => None,
    }
}
