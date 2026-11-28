//! Compact detail models derived from durable tool output.

use crate::units::u127a::regexlite::Regex;
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u127a::types::{
    ToolCallBlock, TranslateFn, parse_json, parsed_tool_call, single_result_text, tr, trp,
};

/// A semantic badge shown on a recorded entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailBadge {
    pub label: String,
    pub tone: String,
}

/// A scalar field shown inside an entity row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailField {
    pub label: String,
    pub value: String,
}

/// A recorded status value with its localized label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailStatus {
    pub value: String,
    pub label: String,
}

/// A localized change marker used by todo diff rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailChange {
    pub value: String,
    pub label: String,
}

/// A monospace payload attached to a detail row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailCode {
    pub text: String,
    pub language: Option<String>,
}

/// A file location a detail row can open.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailLocation {
    pub path: String,
    pub line: Option<f64>,
}

/// A named group of nested detail rows.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailGroup {
    pub label: String,
    pub items: Vec<ToolDetailItem>,
}

/// A compact detail row derived from durable tool output.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolDetailItem {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub badge: Option<DetailBadge>,
    pub status: Option<DetailStatus>,
    pub previous_status: Option<String>,
    pub change: Option<DetailChange>,
    pub fields: Vec<DetailField>,
    pub lines: Option<Vec<String>>,
    pub markdown: Option<String>,
    pub code: Option<DetailCode>,
    pub location: Option<DetailLocation>,
    pub groups: Option<Vec<DetailGroup>>,
}

impl ToolDetailItem {
    /// Construct an otherwise empty detail row.
    pub fn empty() -> Self {
        Self {
            title: None,
            subtitle: None,
            description: None,
            badge: None,
            status: None,
            previous_status: None,
            change: None,
            fields: Vec::new(),
            lines: None,
            markdown: None,
            code: None,
            location: None,
            groups: None,
        }
    }

    /// JSON projection used by the todo-diff baseline.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        if let Some(value) = &self.title {
            out.insert("title".into(), Value::String(value.clone()));
        }
        if let Some(value) = &self.subtitle {
            out.insert("subtitle".into(), Value::String(value.clone()));
        }
        if let Some(value) = &self.description {
            out.insert("description".into(), Value::String(value.clone()));
        }
        if let Some(value) = &self.previous_status {
            out.insert("previousStatus".into(), Value::String(value.clone()));
        }
        if let Some(value) = &self.badge {
            out.insert(
                "badge".into(),
                dsh_prelude::serde_json::json!({"label": value.label, "tone": value.tone}),
            );
        }
        if let Some(value) = &self.status {
            out.insert(
                "status".into(),
                dsh_prelude::serde_json::json!({"value": value.value, "label": value.label}),
            );
        }
        if let Some(value) = &self.change {
            out.insert(
                "change".into(),
                dsh_prelude::serde_json::json!({"value": value.value, "label": value.label}),
            );
        }
        if !self.fields.is_empty() {
            out.insert("fields".into(), Value::Array(self.fields.iter().map(|field| dsh_prelude::serde_json::json!({"label": field.label, "value": field.value})).collect()));
        }
        if let Some(value) = &self.lines {
            out.insert("lines".into(), dsh_prelude::serde_json::json!(value));
        }
        if let Some(value) = &self.markdown {
            out.insert("markdown".into(), Value::String(value.clone()));
        }
        if let Some(value) = &self.code {
            out.insert(
                "code".into(),
                dsh_prelude::serde_json::json!({"text": value.text, "language": value.language}),
            );
        }
        if let Some(value) = &self.location {
            out.insert(
                "location".into(),
                dsh_prelude::serde_json::json!({"path": value.path, "line": value.line}),
            );
        }
        if let Some(groups) = &self.groups {
            out.insert("groups".into(), Value::Array(groups.iter().map(|group| dsh_prelude::serde_json::json!({"label": group.label, "items": group.items.iter().map(Self::to_value).collect::<Vec<_>>()})).collect()));
        }
        Value::Object(out)
    }

    /// Parse the JSON projection produced by [`Self::to_value`].
    pub fn from_value(value: &Value) -> Option<Self> {
        let record = value.as_object()?;
        let mut item = Self::empty();
        item.title = record
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string);
        item.subtitle = record
            .get("subtitle")
            .and_then(Value::as_str)
            .map(str::to_string);
        item.description = record
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        item.previous_status = record
            .get("previousStatus")
            .and_then(Value::as_str)
            .map(str::to_string);
        item.badge = record.get("badge").and_then(|badge| {
            Some(DetailBadge {
                label: badge.get("label")?.as_str()?.to_string(),
                tone: badge.get("tone")?.as_str()?.to_string(),
            })
        });
        item.status = record.get("status").and_then(|status| {
            Some(DetailStatus {
                value: status.get("value")?.as_str()?.to_string(),
                label: status.get("label")?.as_str()?.to_string(),
            })
        });
        item.change = record.get("change").and_then(|change| {
            Some(DetailChange {
                value: change.get("value")?.as_str()?.to_string(),
                label: change.get("label")?.as_str()?.to_string(),
            })
        });
        item.fields = record
            .get("fields")
            .and_then(Value::as_array)
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(|field| {
                        Some(DetailField {
                            label: field.get("label")?.as_str()?.to_string(),
                            value: field.get("value")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        item.lines = record.get("lines").and_then(Value::as_array).map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });
        item.markdown = record
            .get("markdown")
            .and_then(Value::as_str)
            .map(str::to_string);
        item.code = record.get("code").and_then(|code| {
            Some(DetailCode {
                text: code.get("text")?.as_str()?.to_string(),
                language: code
                    .get("language")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        });
        item.location = record.get("location").and_then(|location| {
            Some(DetailLocation {
                path: location.get("path")?.as_str()?.to_string(),
                line: location.get("line").and_then(Value::as_f64),
            })
        });
        item.groups = record
            .get("groups")
            .and_then(Value::as_array)
            .map(|groups| {
                groups
                    .iter()
                    .filter_map(|group| {
                        Some(DetailGroup {
                            label: group.get("label")?.as_str()?.to_string(),
                            items: group
                                .get("items")?
                                .as_array()?
                                .iter()
                                .filter_map(Self::from_value)
                                .collect(),
                        })
                    })
                    .collect()
            });
        Some(item)
    }
}

/// Rows hidden behind a count of unchanged todo entries.
#[derive(Clone, Debug, PartialEq)]
pub struct UnchangedDetails {
    pub label: String,
    pub items: Vec<ToolDetailItem>,
}

/// Complete compact detail body model.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolDetailsModel {
    pub items: Vec<ToolDetailItem>,
    pub compact: Option<bool>,
    pub summary: Option<String>,
    pub expanded_summary: Option<String>,
    pub empty: Option<String>,
    pub caption: Option<String>,
    pub unchanged: Option<UnchangedDetails>,
}

impl ToolDetailsModel {
    /// Construct a detail model with only items.
    pub fn items(items: Vec<ToolDetailItem>) -> Self {
        Self {
            items,
            compact: None,
            summary: None,
            expanded_summary: None,
            empty: None,
            caption: None,
            unchanged: None,
        }
    }
}

/// Narrow parsed JSON to an object record.
pub fn detail_record(value: &Value) -> bool {
    value.is_object()
}

/// Check a recorded string field that must contain visible text.
pub fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|value| !value.trim().is_empty())
}

/// Decode an entire JSON result without accepting a partial prefix.
pub fn detail_json(text: &str) -> Option<Value> {
    parse_json(text)
}

fn status_key(status: &str) -> Option<&'static str> {
    Some(match status {
        "corrupt" => "detail.status.corrupt",
        "unsupported" => "detail.status.unsupported",
        "unavailable" => "detail.status.unavailable",
        "running" => "detail.status.running",
        "idle" => "detail.status.idle",
        "ready" => "detail.status.ready",
        "inactive" => "detail.status.inactive",
        "provisioning" => "detail.status.provisioning",
        "failed" | "error" => "detail.status.failed",
        "completed" | "complete" | "done" => "detail.status.completed",
        "pending" => "detail.todo.pending",
        "in_progress" => "detail.todo.in_progress",
        "deleted" => "detail.status.deleted",
        "killed" => "detail.status.killed",
        "blocked" => "detail.goal.blocked",
        "accepted" => "detail.status.accepted",
        "queued" => "detail.status.queued",
        _ => return None,
    })
}

/// Give a recorded status its localized name and static semantic color.
pub fn detail_badge(status: &str, t: &TranslateFn<'_>) -> DetailBadge {
    let tone = if ["completed", "complete", "done", "accepted"].contains(&status) {
        "success"
    } else if ["failed", "error"].contains(&status) {
        "error"
    } else if ["blocked", "killed", "pending", "queued", "inactive"].contains(&status) {
        "warning"
    } else if ["running", "in_progress", "provisioning"].contains(&status) {
        "info"
    } else {
        "neutral"
    };
    DetailBadge {
        label: status_key(status).map_or_else(|| status.to_string(), |key| tr(t, key)),
        tone: tone.to_string(),
    }
}

fn field_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "id" => "detail.field.id",
        "revision" => "detail.field.revision",
        "platform" => "detail.field.platform",
        "provider" => "detail.field.provider",
        "model" => "detail.field.model",
        "role" => "detail.field.role",
        "context" => "detail.field.context",
        "ownerId" => "detail.field.owner",
        "ready" => "detail.field.ready",
        "blockedBy" => "detail.field.dependencies",
        "writeScopes" => "detail.field.writeScopes",
        "writeScopeWarnings" => "detail.field.warnings",
        "diagnostics" => "detail.field.diagnostics",
        "methods" => "detail.field.methods",
        "inputSchema" => "detail.field.inputSchema",
        "outputSchema" => "detail.field.outputSchema",
        "currentPackageId" => "detail.field.currentPackage",
        "nextPackageId" => "detail.field.nextPackage",
        "latestRun" => "detail.field.latestRun",
        "packages" => "detail.field.packages",
        "registrations" => "detail.field.registrations",
        "props" => "detail.field.props",
        "data" => "detail.field.data",
        "source" => "detail.field.source",
        "arguments" => "row.input",
        "content" => "detail.field.content",
        "message" => "detail.field.message",
        "messageId" => "detail.field.messageId",
        "status" => "detail.state",
        "root" => "detail.field.root",
        "pid" => "detail.field.pid",
        "type" => "detail.field.type",
        "time" => "detail.field.time",
        "seq" => "detail.field.seq",
        "turn" => "detail.field.turn",
        "step" => "detail.field.step",
        "callId" => "detail.field.callId",
        "agentsStarted" => "detail.field.agents",
        "output" => "row.output",
        "result" => "detail.field.result",
        _ => return None,
    })
}

/// Name a known tool field while preserving extension-owned field names.
pub fn detail_label(key: &str, t: &TranslateFn<'_>) -> String {
    field_key(key).map_or_else(|| key.to_string(), |label| tr(t, label))
}

fn scalar(value: &Value, t: &TranslateFn<'_>) -> String {
    if value.is_null() {
        tr(t, "detail.none")
    } else if let Some(boolean) = value.as_bool() {
        tr(t, if boolean { "detail.yes" } else { "detail.no" })
    } else if let Some(text) = value.as_str() {
        text.to_string()
    } else {
        dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
    }
}

const INSPECTION_KEY_ORDER: [&str; 7] = [
    "subject",
    "title",
    "name",
    "pluginId",
    "packageId",
    "id",
    "summary",
];
const INSPECTION_DETAIL_KEYS: [&str; 2] = ["description", "purpose"];
const MAX_INSPECTION_ITEMS: usize = 40;

fn pretty_json(value: &Value) -> String {
    dsh_prelude::serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string())
}

/// Project open inspection records into readable fields and named disclosures.
pub fn inspection_items(value: &Value, t: &TranslateFn<'_>, depth: usize) -> Vec<ToolDetailItem> {
    if depth > 4 && value.is_object() || depth > 4 && value.is_array() {
        let mut item = ToolDetailItem::empty();
        item.code = Some(DetailCode {
            text: pretty_json(value),
            language: Some("json".to_string()),
        });
        return vec![item];
    }
    if let Some(array) = value.as_array() {
        let mut items: Vec<ToolDetailItem> = array
            .iter()
            .take(MAX_INSPECTION_ITEMS)
            .flat_map(|entry| inspection_items(entry, t, depth + 1))
            .collect();
        if array.len() > MAX_INSPECTION_ITEMS {
            let mut item = ToolDetailItem::empty();
            item.description = Some(trp(
                t,
                "detail.moreInInspect",
                &[("count", (array.len() - MAX_INSPECTION_ITEMS).to_string())],
            ));
            items.push(item);
        }
        if items.is_empty() {
            let mut item = ToolDetailItem::empty();
            item.description = Some(tr(t, "detail.empty"));
            return vec![item];
        }
        return items;
    }
    let Some(record) = value.as_object() else {
        let mut item = ToolDetailItem::empty();
        item.description = Some(scalar(value, t));
        return vec![item];
    };
    let title_key = INSPECTION_KEY_ORDER.iter().find(|key| {
        record
            .get(**key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    });
    let description_key = INSPECTION_DETAIL_KEYS.iter().find(|key| {
        record
            .get(**key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    });
    let title = title_key.and_then(|key| record.get(*key).and_then(Value::as_str));
    let mut fields = Vec::new();
    let mut groups = Vec::new();
    for (key, field) in record {
        if title_key.is_some_and(|title| key == *title)
            || description_key.is_some_and(|description| key == *description)
            || (key == "status" && field.is_string())
        {
            continue;
        }
        if key == "inputSchema" || key == "outputSchema" {
            let mut nested = ToolDetailItem::empty();
            nested.code = Some(DetailCode {
                text: pretty_json(field),
                language: Some("json".to_string()),
            });
            groups.push(DetailGroup {
                label: detail_label(key, t),
                items: vec![nested],
            });
            continue;
        }
        if field.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        if key == "arguments" {
            if let Some(args_text) = field.as_str() {
                if let Some(args) = detail_json(args_text).filter(detail_record) {
                    groups.push(DetailGroup {
                        label: detail_label(key, t),
                        items: inspection_items(&args, t, depth + 1),
                    });
                    continue;
                }
            }
        }
        if field.is_object() || field.is_array() {
            groups.push(DetailGroup {
                label: detail_label(key, t),
                items: inspection_items(field, t, depth + 1),
            });
        } else {
            fields.push(DetailField {
                label: detail_label(key, t),
                value: scalar(field, t),
            });
        }
    }
    let mut item = ToolDetailItem::empty();
    if title.is_some() || record.get("status").and_then(Value::as_str).is_some() {
        item.title = Some(
            title
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| tr(t, "detail.field.result")),
        );
    }
    item.description = description_key
        .and_then(|key| record.get(*key))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    item.badge = record
        .get("status")
        .and_then(Value::as_str)
        .map(|status| detail_badge(status, t));
    item.fields = fields;
    if !groups.is_empty() {
        item.groups = Some(groups);
    }
    vec![item]
}

/// Give a result list consistent historical context and empty-state copy.
pub fn detail_list(
    items: Vec<ToolDetailItem>,
    summary: String,
    t: &TranslateFn<'_>,
) -> ToolDetailsModel {
    let mut model = ToolDetailsModel::items(items);
    model.summary = Some(summary);
    model.caption = Some(tr(t, "detail.recordedResult"));
    model.empty = Some(tr(t, "detail.empty"));
    model
}

fn arg(args: &Map<String, Value>, key: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn receipt(
    title: String,
    badge: DetailBadge,
    t: &TranslateFn<'_>,
    fields: Vec<DetailField>,
    description: Option<String>,
) -> ToolDetailsModel {
    let mut item = ToolDetailItem::empty();
    item.title = Some(title.clone());
    item.badge = Some(badge.clone());
    item.fields = fields;
    item.description = description;
    let mut model = detail_list(vec![item], format!("{title} · {}", badge.label), t);
    model.expanded_summary = Some(title);
    model
}

fn team_task_items(value: &Value, t: &TranslateFn<'_>) -> Vec<ToolDetailItem> {
    inspection_items(value, t, 0)
        .into_iter()
        .map(|mut item| {
            item.fields = item
                .fields
                .into_iter()
                .map(|mut field| {
                    if field.label == "owner" {
                        field.label = tr(t, "detail.field.owner");
                    }
                    field
                })
                .collect();
            item
        })
        .collect()
}

fn agent_list(text: &str, json: Option<&Value>, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    let agents = json.and_then(|json| {
        json.as_object()
            .and_then(|record| record.get("agents"))
            .or(Some(json))
    });
    if let Some(agents) = agents.and_then(Value::as_array) {
        let items = inspection_items(&Value::Array(agents.clone()), t, 0)
            .into_iter()
            .map(|mut item| {
                if item.title.is_some() && item.description.is_some() {
                    let title = item.title.take();
                    item.title = item.description.take();
                    item.subtitle = title;
                }
                item
            })
            .collect();
        let mut model = detail_list(
            items,
            trp(
                t,
                "detail.agents.count",
                &[("count", agents.len().to_string())],
            ),
            t,
        );
        model.compact = Some(true);
        return Some(model);
    }
    let member_text = Regex::new(r"^Subagent capacity: running=\d+, limit=\d+\n")
        .ok()?
        .replace(text, "")
        .to_string();
    if member_text == "(no subagents)" {
        return Some(detail_list(
            Vec::new(),
            trp(t, "detail.agents.count", &[("count", "0".to_string())]),
            t,
        ));
    }
    let pattern = Regex::new(r"^(\S+) \[([^\]]+)\](?: parent=\S+ depth=\d+)?(?: — (.*))?$").ok()?;
    let mut items = Vec::new();
    for line in member_text.lines() {
        let captures = pattern.captures(line)?;
        let agent = captures.get(1)?.as_str();
        let state = captures.get(2)?.as_str();
        let title = captures
            .get(3)
            .map(|m| m.as_str())
            .filter(|v| !v.is_empty());
        let mut item = ToolDetailItem::empty();
        item.title = Some(title.unwrap_or(agent).to_string());
        if title.is_some() {
            item.subtitle = Some(agent.to_string());
        }
        item.badge = Some(detail_badge(state, t));
        items.push(item);
    }
    let mut model = detail_list(
        items,
        trp(
            t,
            "detail.agents.count",
            &[("count", member_text.lines().count().to_string())],
        ),
        t,
    );
    model.compact = Some(true);
    Some(model)
}

fn job_list(text: &str, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    if text == "(no background jobs)" {
        return Some(detail_list(
            Vec::new(),
            trp(t, "detail.jobs.count", &[("count", "0".to_string())]),
            t,
        ));
    }
    let pattern = Regex::new(r"^(\S+) \[([^\]]+)\] (\S+) — (.*)$").ok()?;
    let mut items = Vec::new();
    for line in text.lines() {
        let captures = pattern.captures(line)?;
        let mut item = ToolDetailItem::empty();
        item.title = Some(captures.get(4)?.as_str().to_string());
        item.subtitle = Some(captures.get(1)?.as_str().to_string());
        item.badge = Some(detail_badge(captures.get(3)?.as_str(), t));
        item.fields.push(DetailField {
            label: tr(t, "detail.field.type"),
            value: captures.get(2)?.as_str().to_string(),
        });
        items.push(item);
    }
    let count = items.len();
    Some(detail_list(
        items,
        trp(t, "detail.jobs.count", &[("count", count.to_string())]),
        t,
    ))
}

fn terminal_list(text: &str, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    if text == "(no terminal sessions)" {
        return Some(detail_list(
            Vec::new(),
            trp(t, "detail.terminals.count", &[("count", "0".to_string())]),
            t,
        ));
    }
    let pattern = Regex::new(
        r"^(\S+)(?: \((.*?)\))? \[([^\]]+)\] (running|exited code=(\S+) signal=(\S+))(?: pid=(\d+))?$",
    )
    .ok()?;
    let mut items = Vec::new();
    for line in text.lines() {
        let captures = pattern.captures(line)?;
        let id = captures.get(1)?.as_str();
        let name = captures.get(2).map(|m| m.as_str());
        let kind = captures.get(3)?.as_str();
        let state = captures.get(4)?.as_str();
        let exit_code = captures.get(5).map(|m| m.as_str());
        let signal = captures.get(6).map(|m| m.as_str());
        let pid = captures.get(7).map(|m| m.as_str());
        let mut fields = vec![DetailField {
            label: tr(t, "detail.field.type"),
            value: kind.to_string(),
        }];
        if let Some(pid) = pid {
            fields.push(DetailField {
                label: tr(t, "detail.field.pid"),
                value: pid.to_string(),
            });
        }
        if let Some(exit_code) = exit_code {
            fields.push(DetailField {
                label: tr(t, "detail.field.exitCode"),
                value: exit_code.to_string(),
            });
        }
        if let Some(signal) = signal.filter(|signal| *signal != "null") {
            fields.push(DetailField {
                label: tr(t, "detail.field.signal"),
                value: signal.to_string(),
            });
        }
        let mut item = ToolDetailItem::empty();
        item.title = Some(name.unwrap_or(id).to_string());
        item.subtitle = name.map(|_| id.to_string());
        item.badge = Some(if state == "running" {
            detail_badge("running", t)
        } else {
            DetailBadge {
                label: tr(t, "detail.status.exited"),
                tone: if exit_code == Some("0") {
                    "success"
                } else {
                    "neutral"
                }
                .to_string(),
            }
        });
        item.fields = fields;
        items.push(item);
    }
    let count = items.len();
    Some(detail_list(
        items,
        trp(t, "detail.terminals.count", &[("count", count.to_string())]),
        t,
    ))
}

fn lsp_details(
    args: &Map<String, Value>,
    text: &str,
    t: &TranslateFn<'_>,
) -> Option<ToolDetailsModel> {
    let file = arg(args, "file_path");
    let operation = arg(args, "operation");
    let line = args.get("line").and_then(Value::as_f64)?;
    let character = args.get("character").and_then(Value::as_f64)?;
    if file.is_empty() {
        return None;
    }
    let source = format!("{file}:{line}:{character}");
    if operation == "hover" {
        let mut item = ToolDetailItem::empty();
        item.title = Some(source.clone());
        item.location = Some(DetailLocation {
            path: file,
            line: Some(line),
        });
        item.markdown = Some(text.to_string());
        return Some(detail_list(vec![item], source, t));
    }
    if text == "No results." {
        return Some(detail_list(
            Vec::new(),
            trp(t, "detail.locations.count", &[("count", "0".to_string())]),
            t,
        ));
    }
    let pattern = Regex::new(r"^(.*):(\d+):(\d+)$").ok()?;
    let uri_scheme = Regex::new(r"^[a-zA-Z][a-zA-Z\d+.-]*:").ok()?;
    let windows_drive = Regex::new(r"^[a-zA-Z]:[\\/]").ok()?;
    let mut items = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("… ") {
            let mut item = ToolDetailItem::empty();
            item.description = Some(format!("… {rest}"));
            items.push(item);
            continue;
        }
        let captures = pattern.captures(line)?;
        let path = captures.get(1)?.as_str();
        let row = captures.get(2)?.as_str();
        let column = captures.get(3)?.as_str();
        let is_uri = uri_scheme.is_match(path) && !windows_drive.is_match(path);
        let mut item = ToolDetailItem::empty();
        item.title = Some(path.to_string());
        item.subtitle = Some(trp(
            t,
            "detail.location",
            &[("line", row.to_string()), ("column", column.to_string())],
        ));
        if !is_uri {
            item.location = Some(DetailLocation {
                path: path.to_string(),
                line: row.parse::<f64>().ok(),
            });
        }
        items.push(item);
    }
    let count = items.iter().filter(|item| item.title.is_some()).count();
    Some(detail_list(
        items,
        format!(
            "{file} · {}",
            trp(t, "detail.locations.count", &[("count", count.to_string())])
        ),
        t,
    ))
}

/// Read a successful delegation receipt from persisted metadata or historical text.
pub fn subagent_details(
    args: &Map<String, Value>,
    text: Option<&str>,
    meta: Option<&Value>,
    t: &TranslateFn<'_>,
) -> Option<ToolDetailsModel> {
    let mut fields = Vec::new();
    let description = arg(args, "description");
    if !description.trim().is_empty() {
        fields.push(DetailField {
            label: tr(t, "detail.field.agentDescription"),
            value: description.clone(),
        });
    }
    if let Some(meta) = meta {
        let record = meta.as_object()?;
        if record.get("kind").and_then(Value::as_str) != Some("activation") {
            return None;
        }
        let name = record.get("name").and_then(Value::as_str);
        let subagent_id = record.get("subagentId").and_then(Value::as_str);
        if record.contains_key("name") && name.is_none_or(|v| v.trim().is_empty()) {
            return None;
        }
        if record.contains_key("subagentId") && subagent_id.is_none_or(|v| v.trim().is_empty()) {
            return None;
        }
        if name.is_none() && subagent_id.is_none() {
            return None;
        }
        if let Some(name) = name {
            fields.push(DetailField {
                label: tr(t, "detail.field.agentName"),
                value: name.to_string(),
            });
        }
        if let Some(id) = subagent_id {
            fields.push(DetailField {
                label: tr(t, "detail.field.id"),
                value: id.to_string(),
            });
        }
    } else {
        let text = text?;
        let started = Regex::new(r"^started (background subagent job|subagent) (\S+)$")
            .ok()?
            .captures(text);
        if let Some(started) = started {
            let key = if started.get(1)?.as_str() == "background subagent job" {
                "detail.field.job"
            } else {
                "detail.field.id"
            };
            fields.push(DetailField {
                label: tr(t, key),
                value: started.get(2)?.as_str().to_string(),
            });
        } else {
            let mut nested = ToolDetailItem::empty();
            nested.description = Some(arg(args, "prompt"));
            let mut item = ToolDetailItem::empty();
            item.title = Some(tr(t, "detail.agent.reply"));
            item.markdown = Some(text.to_string());
            item.groups = Some(vec![DetailGroup {
                label: tr(t, "detail.field.task"),
                items: vec![nested],
            }]);
            let reply = tr(t, "detail.agent.reply");
            return Some(detail_list(vec![item], reply, t));
        }
    }
    let mut nested = ToolDetailItem::empty();
    nested.description = Some(arg(args, "prompt"));
    let mut item = ToolDetailItem::empty();
    item.title = Some(tr(t, "detail.receipt.started"));
    item.fields = fields;
    item.groups = Some(vec![DetailGroup {
        label: tr(t, "detail.field.task"),
        items: vec![nested],
    }]);
    let summary = if description.is_empty() {
        arg(args, "prompt")
    } else {
        description
    };
    Some(detail_list(vec![item], summary, t))
}

/// Derive entity lists and operation receipts from supported recorded output formats.
pub fn control_details(
    name: &str,
    args: &Map<String, Value>,
    text: &str,
    json: Option<&Value>,
    t: &TranslateFn<'_>,
) -> Option<ToolDetailsModel> {
    let target = ["target", "agent", "agent_id", "sessionId", "job_id"]
        .iter()
        .map(|key| arg(args, key))
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    match name {
        "session_send_message" => {
            let json = json?.as_object()?;
            let message_id = json
                .get("message_id")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            Some(receipt(
                arg(args, "session_id"),
                detail_badge("accepted", t),
                t,
                vec![DetailField {
                    label: tr(t, "detail.field.messageId"),
                    value: message_id.to_string(),
                }],
                Some(arg(args, "message")),
            ))
        }
        "list_agents" => agent_list(text, json, t),
        "job_list" => job_list(text, t),
        "terminal_list" => terminal_list(text, t),
        "lsp" => lsp_details(args, text, t),
        "spawn_teammate" => {
            let member = json?.as_object()?.get("member")?;
            Some(detail_list(
                inspection_items(member, t, 0),
                arg(args, "name"),
                t,
            ))
        }
        "team_task_create" | "team_task_get" | "team_task_update" => {
            let record = json?.as_object()?;
            let subject = record.get("subject").and_then(Value::as_str)?;
            Some(detail_list(
                team_task_items(json?, t),
                subject.to_string(),
                t,
            ))
        }
        "team_task_list" => {
            let record = json?.as_object()?;
            let tasks = record.get("tasks")?.as_array()?;
            if let Some(next_cursor) = record.get("nextCursor") {
                if !next_cursor.is_number() {
                    return None;
                }
            }
            let mut model = detail_list(
                team_task_items(&Value::Array(tasks.clone()), t),
                trp(
                    t,
                    "detail.tasks.count",
                    &[("count", tasks.len().to_string())],
                ),
                t,
            );
            if let Some(next_cursor) = record.get("nextCursor").and_then(Value::as_i64) {
                model.caption = Some(trp(
                    t,
                    "detail.tasks.nextPage",
                    &[("cursor", next_cursor.to_string())],
                ));
            }
            Some(model)
        }
        "send_message" => {
            let status = json
                .and_then(Value::as_object)
                .and_then(|record| record.get("status"))
                .and_then(Value::as_str);
            if matches!(status, Some("accepted" | "queued")) {
                let queued = status == Some("queued");
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(
                            t,
                            if queued {
                                "detail.status.queued"
                            } else {
                                "detail.receipt.delivered"
                            },
                        ),
                        tone: if queued { "warning" } else { "success" }.to_string(),
                    },
                    t,
                    Vec::new(),
                    Some(arg(args, "message")),
                ));
            }
            (text == format!("message delivered to agent {target}")).then(|| {
                receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.delivered"),
                        tone: "success".to_string(),
                    },
                    t,
                    Vec::new(),
                    Some(arg(args, "message")),
                )
            })
        }
        "interrupt_agent" => {
            if let Some(previous) = json
                .and_then(Value::as_object)
                .and_then(|record| record.get("previousStatus"))
                .and_then(Value::as_str)
            {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.interrupt"),
                        tone: "warning".to_string(),
                    },
                    t,
                    vec![DetailField {
                        label: tr(t, "detail.field.previousStatus"),
                        value: detail_badge(previous, t).label,
                    }],
                    None,
                ));
            }
            (text == format!("interrupt requested for agent {target}")).then(|| {
                receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.interrupt"),
                        tone: "warning".to_string(),
                    },
                    t,
                    Vec::new(),
                    None,
                )
            })
        }
        "wait_agent" => {
            let record = json?.as_object()?;
            let timed_out = record.get("timedOut")?.as_bool()?;
            if let Some(message) = record
                .get("noProgress")
                .and_then(Value::as_object)
                .and_then(|value| value.get("message"))
                .and_then(Value::as_str)
            {
                let mut item = ToolDetailItem::empty();
                item.title = Some(tr(t, "detail.wait.noProgress"));
                item.description = Some(message.to_string());
                let summary = tr(t, "detail.wait.noProgress");
                return Some(detail_list(vec![item], summary, t));
            }
            let label = tr(
                t,
                if timed_out {
                    "detail.wait.timeout"
                } else {
                    "detail.wait.ended"
                },
            );
            let mut model = receipt(
                tr(t, "detail.wait.title"),
                DetailBadge {
                    label: label.clone(),
                    tone: "neutral".to_string(),
                },
                t,
                Vec::new(),
                None,
            );
            model.summary = Some(label);
            model.expanded_summary = Some(String::new());
            Some(model)
        }
        "list_subagent_models" => {
            let items = text
                .lines()
                .map(|line| {
                    let mut item = ToolDetailItem::empty();
                    if let Some(split) = line.find(" — ") {
                        item.title = Some(line[..split].to_string());
                        item.description = Some(line[split + " — ".len()..].to_string());
                    } else {
                        item.description = Some(line.to_string());
                    }
                    item
                })
                .collect();
            let model = arg(args, "model");
            let provider = arg(args, "provider");
            let summary = if !model.is_empty() {
                model
            } else if !provider.is_empty() {
                provider
            } else {
                tr(t, "detail.models.title")
            };
            Some(detail_list(items, summary, t))
        }
        "job_output" => {
            let pattern = Regex::new(r"\n\[status: ([^,\]\n]+)(?:, ([^\]\n]+))\]$").ok()?;
            let captures = pattern.captures(text)?;
            let whole = captures.get(0)?;
            let status = captures.get(1)?.as_str();
            let output = &text[..whole.start()];
            const OUTPUT_TRUNCATED: &str = "\n[output truncated]";
            let truncated = output.ends_with(OUTPUT_TRUNCATED);
            let code = if truncated {
                output[..output.len() - OUTPUT_TRUNCATED.len()].to_string()
            } else {
                output.to_string()
            };
            let mut parts = Vec::new();
            if let Some(extra) = captures.get(2).map(|m| m.as_str()) {
                parts.push(extra.to_string());
            }
            if truncated {
                parts.push(tr(t, "detail.output.truncated"));
            }
            let mut item = ToolDetailItem::empty();
            item.title = Some(target.clone());
            item.badge = Some(detail_badge(status, t));
            item.description = (!parts.is_empty()).then(|| parts.join(" · "));
            item.code = Some(DetailCode {
                text: code,
                language: None,
            });
            let badge = detail_badge(status, t).label;
            let mut model = detail_list(vec![item], format!("{target} · {badge}"), t);
            model.expanded_summary = Some(target);
            Some(model)
        }
        "job_kill" => {
            if text == format!("requested cancellation of job {target}") {
                Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.cancel"),
                        tone: "warning".to_string(),
                    },
                    t,
                    Vec::new(),
                    Some(arg(args, "reason")),
                ))
            } else if text.starts_with(&format!("job {target} had already finished ")) {
                Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.alreadyFinished"),
                        tone: "neutral".to_string(),
                    },
                    t,
                    Vec::new(),
                    None,
                ))
            } else {
                None
            }
        }
        "terminal_open" => {
            let pattern = Regex::new(
                r"^started terminal session (\S+)(?: \((.*?)\))? \[type: ([^\]]+)\]\n([\s\S]*)$",
            )
            .ok()?;
            let captures = pattern.captures(text)?;
            let id = captures.get(1)?.as_str();
            let name = captures.get(2).map(|m| m.as_str());
            let mut item = ToolDetailItem::empty();
            item.title = Some(name.unwrap_or(id).to_string());
            item.subtitle = name.map(|_| id.to_string());
            item.badge = Some(DetailBadge {
                label: tr(t, "detail.receipt.started"),
                tone: "info".to_string(),
            });
            item.fields = vec![DetailField {
                label: tr(t, "detail.field.type"),
                value: captures.get(3)?.as_str().to_string(),
            }];
            item.code = Some(DetailCode {
                text: captures.get(4)?.as_str().to_string(),
                language: None,
            });
            Some(detail_list(vec![item], name.unwrap_or(id).to_string(), t))
        }
        "terminal_read" => {
            let pattern =
                Regex::new(r"\n\[lines: (\d+)-(\d+) of (\d+)\](\n\[output truncated\])?$").ok()?;
            let captures = pattern.captures(text)?;
            let whole = captures.get(0)?;
            let mut item = ToolDetailItem::empty();
            item.title = Some(target.clone());
            item.subtitle = Some(trp(
                t,
                "detail.output.lines",
                &[
                    ("begin", captures.get(1)?.as_str().to_string()),
                    ("end", captures.get(2)?.as_str().to_string()),
                    ("total", captures.get(3)?.as_str().to_string()),
                ],
            ));
            item.code = Some(DetailCode {
                text: text[..whole.start()].to_string(),
                language: None,
            });
            if captures.get(4).is_some() {
                item.description = Some(tr(t, "detail.output.truncated"));
            }
            Some(detail_list(vec![item], target, t))
        }
        "terminal_signal" => {
            let pattern =
                Regex::new(r"^delivered (\S+) to foreground process group (\d+)$").ok()?;
            let captures = pattern.captures(text)?;
            Some(receipt(
                target,
                DetailBadge {
                    label: tr(t, "detail.receipt.signal"),
                    tone: "success".to_string(),
                },
                t,
                vec![
                    DetailField {
                        label: tr(t, "detail.field.signal"),
                        value: captures.get(1)?.as_str().to_string(),
                    },
                    DetailField {
                        label: tr(t, "detail.field.processGroup"),
                        value: captures.get(2)?.as_str().to_string(),
                    },
                ],
                None,
            ))
        }
        "terminal_close" => {
            if text == format!("closed terminal session {target}") {
                Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.closed"),
                        tone: "neutral".to_string(),
                    },
                    t,
                    Vec::new(),
                    None,
                ))
            } else if text == format!("terminal session {target} was already closing") {
                Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.closing"),
                        tone: "neutral".to_string(),
                    },
                    t,
                    Vec::new(),
                    None,
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn count_value(value: &Value) -> bool {
    value.as_u64().is_some()
}

/// Derive the compact todo list from a todo_write call.
pub fn todos_detail(args: &Map<String, Value>, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    let todos = args.get("todos")?.as_array()?;
    let mut items = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for todo in todos {
        let record = todo.as_object()?;
        let content = record.get("content").and_then(Value::as_str)?;
        if content.trim().is_empty() || !seen.insert(content.trim().to_string()) {
            return None;
        }
        let status = record.get("status").and_then(Value::as_str)?;
        if !matches!(status, "completed" | "in_progress" | "pending") {
            return None;
        }
        let mut item = ToolDetailItem::empty();
        item.title = Some(content.trim().to_string());
        item.status = Some(DetailStatus {
            value: status.to_string(),
            label: tr(t, &format!("detail.todo.{status}")),
        });
        items.push(item);
    }
    let mut model = ToolDetailsModel::items(items);
    model.empty = Some(tr(t, "detail.todo.empty"));
    Some(model)
}

fn goal_detail(value: &Value, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    let record = value.as_object()?;
    if record.get("goal").is_some_and(Value::is_null) {
        let mut model = ToolDetailsModel::items(Vec::new());
        model.empty = Some(tr(t, "detail.goal.empty"));
        return Some(model);
    }
    let goal = record.get("goal")?.as_object()?;
    let id = goal
        .get("id")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())?;
    let objective = goal
        .get("objective")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())?;
    if !count_value(goal.get("revision")?)
        || !count_value(goal.get("roundsStarted")?)
        || !count_value(goal.get("maxGoalRounds")?)
    {
        return None;
    }
    let phase = goal.get("phase").and_then(Value::as_str)?;
    if !matches!(phase, "active" | "paused" | "blocked" | "complete") {
        return None;
    }
    let activation = record.get("activation").and_then(Value::as_str)?;
    if !matches!(activation, "armed" | "disarmed") {
        return None;
    }
    let state_key = if phase == "active" && activation == "disarmed" {
        "detail.goal.disarmed".to_string()
    } else {
        format!("detail.goal.{phase}")
    };
    let mut fields = vec![
        DetailField {
            label: tr(t, "detail.state"),
            value: tr(t, &state_key),
        },
        DetailField {
            label: tr(t, "detail.goal.rounds"),
            value: format!(
                "{} / {}",
                goal.get("roundsStarted")?.as_u64()?,
                goal.get("maxGoalRounds")?.as_u64()?
            ),
        },
    ];
    if let Some(blocked) = goal.get("blockedReason") {
        let blocked = blocked.as_object()?;
        let code = blocked
            .get("code")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty());
        let message = blocked
            .get("message")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty());
        if code.is_none() || message.is_none() {
            return None;
        }
        fields.push(DetailField {
            label: tr(t, "detail.goal.reason"),
            value: message?.to_string(),
        });
    }
    let mut item = ToolDetailItem::empty();
    item.title = Some(objective.to_string());
    item.fields = fields;
    let _ = id;
    Some(ToolDetailsModel::items(vec![item]))
}

fn interval(seconds: u64, t: &TranslateFn<'_>) -> String {
    if seconds % 86400 == 0 {
        trp(
            t,
            "detail.days",
            &[("count", (seconds / 86400).to_string())],
        )
    } else if seconds % 3600 == 0 {
        trp(
            t,
            "detail.hours",
            &[("count", (seconds / 3600).to_string())],
        )
    } else if seconds % 60 == 0 {
        trp(
            t,
            "detail.minutes",
            &[("count", (seconds / 60).to_string())],
        )
    } else {
        trp(t, "detail.seconds", &[("count", seconds.to_string())])
    }
}

fn short_time(time: &str) -> String {
    time.replace(":00.000", "").replace(".000", "")
}

fn weekday_text(days: &Value, t: &TranslateFn<'_>) -> Option<String> {
    let days = days.as_array()?;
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

fn schedule_item(value: &Value, t: &TranslateFn<'_>, _locale: &str) -> Option<ToolDetailItem> {
    let record = value.as_object()?;
    if record
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|v| v.trim().is_empty())
    {
        return None;
    }
    let scheduled_at = record.get("scheduledAt").and_then(Value::as_str)?;
    let title = record
        .get("title")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            record
                .get("prompt")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
        })?;
    let state = record
        .get("status")
        .or_else(|| record.get("state"))
        .and_then(Value::as_str)?;
    if !record.contains_key("status") {
        let prompt_valid = record
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|v| !v.trim().is_empty());
        let delivery = record.get("deliveryMode").and_then(Value::as_str);
        if !prompt_valid
            || !matches!(delivery, Some("host" | "session-local"))
            || !matches!(state, "scheduled" | "overdue")
        {
            return None;
        }
    } else if record
        .get("title")
        .and_then(Value::as_str)
        .is_none_or(|v| v.trim().is_empty())
        || !matches!(state, "active" | "paused" | "ended")
    {
        return None;
    }
    // ISO validation is deliberately conservative: chrono accepts the persisted
    // RFC3339 shape and the exact round-trip check rejects date-only strings.
    let parsed = dsh_prelude::chrono::DateTime::parse_from_rfc3339(scheduled_at).ok()?;
    if parsed.to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true) != scheduled_at
        && parsed.to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Secs, true) != scheduled_at
    {
        return None;
    }
    let kind = record.get("kind").and_then(Value::as_str)?;
    let frequency = match kind {
        "rrule" => {
            let rrule = record.get("rrule").and_then(Value::as_str)?;
            let rule = rrule
                .lines()
                .find_map(|line| line.strip_prefix("RRULE:"))
                .filter(|rule| !rule.trim().is_empty())?;
            let _ = rule;
            tr(t, "detail.schedule.custom")
        }
        "at" => tr(t, "detail.schedule.once"),
        "after" => {
            let seconds = record
                .get("afterSeconds")
                .and_then(Value::as_u64)
                .filter(|v| *v > 0)?;
            let _ = seconds;
            tr(t, "detail.schedule.once")
        }
        "every" => {
            let seconds = record
                .get("everySeconds")
                .and_then(Value::as_u64)
                .filter(|v| *v > 0)?;
            trp(
                t,
                "detail.schedule.every",
                &[("interval", interval(seconds, t))],
            )
        }
        "daily" => {
            let time = record
                .get("time")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            let zone = record
                .get("timeZone")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            trp(
                t,
                "detail.schedule.daily",
                &[("time", short_time(time)), ("zone", zone.to_string())],
            )
        }
        "weekly" => {
            let days = weekday_text(record.get("weekdays")?, t)?;
            let time = record
                .get("time")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            let zone = record
                .get("timeZone")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            trp(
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
            let expression = record
                .get("expression")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            let zone = record
                .get("timeZone")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())?;
            trp(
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
    let date_text = parsed.format("%b %-d, %Y, %-I:%M:%S %p %Z").to_string();
    let mut item = ToolDetailItem::empty();
    item.title = Some(title.to_string());
    item.fields = vec![
        DetailField {
            label: tr(t, "detail.schedule.when"),
            value: if date_text.trim().is_empty() {
                scheduled_at.to_string()
            } else {
                date_text
            },
        },
        DetailField {
            label: tr(t, "detail.schedule.frequency"),
            value: frequency,
        },
        DetailField {
            label: tr(t, "detail.state"),
            value: tr(t, &format!("detail.schedule.{state}")),
        },
    ];
    Some(item)
}

fn deleted_task(value: &Value, t: &TranslateFn<'_>) -> Option<ToolDetailsModel> {
    let record = value.as_object()?;
    let id = record
        .get("id")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())?;
    if record.get("deleted").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let mut item = ToolDetailItem::empty();
    item.title = Some(id.to_string());
    item.fields = vec![DetailField {
        label: tr(t, "detail.state"),
        value: tr(t, "detail.schedule.deleted"),
    }];
    Some(ToolDetailsModel::items(vec![item]))
}

fn cordis_details(
    name: &str,
    args: &Map<String, Value>,
    value: Option<&Value>,
    t: &TranslateFn<'_>,
) -> Option<ToolDetailsModel> {
    let record = value?.as_object()?;
    if name == "cordis_inspect_list"
        || (name == "cordis_inspect" && record.get("providers").is_some_and(Value::is_array))
    {
        let providers = record.get("providers")?.as_array()?;
        return Some(detail_list(
            inspection_items(&Value::Array(providers.clone()), t, 0),
            trp(
                t,
                "detail.providers.count",
                &[("count", providers.len().to_string())],
            ),
            t,
        ));
    }
    if name == "cordis_inspect_query" || name == "cordis_inspect" {
        let provider = record.get("provider").and_then(Value::as_str)?;
        let method = record.get("method").and_then(Value::as_str)?;
        let data = record.get("data")?;
        return Some(detail_list(
            inspection_items(data, t, 0),
            format!("{provider}.{method}"),
            t,
        ));
    }
    if name == "cordis_inspect_self" {
        if let Some(plugins) = record.get("plugins").and_then(Value::as_array) {
            return Some(detail_list(
                inspection_items(&Value::Array(plugins.clone()), t, 0),
                trp(
                    t,
                    "detail.plugins.count",
                    &[("count", plugins.len().to_string())],
                ),
                t,
            ));
        }
        let fallback = arg(args, "pluginId");
        let fallback = if fallback.is_empty() {
            arg(args, "packageId")
        } else {
            fallback
        };
        let fallback = if fallback.is_empty() {
            record
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        } else {
            fallback
        };
        return Some(detail_list(inspection_items(value?, t, 0), fallback, t));
    }
    None
}

fn workflow_details(
    name: &str,
    args: &Map<String, Value>,
    text: &str,
    t: &TranslateFn<'_>,
) -> Option<ToolDetailsModel> {
    if name == "workflow" {
        let pattern = Regex::new(
            r#"^workflow "([\s\S]*?)" completed \((\d+) agents?\)\.\nReturn value:\n([\s\S]*)$"#,
        )
        .ok()?;
        let captures = pattern.captures(text)?;
        let value = detail_json(captures.get(3)?.as_str())?;
        let mut header = ToolDetailItem::empty();
        header.title = Some(captures.get(1)?.as_str().to_string());
        header.badge = Some(DetailBadge {
            label: tr(t, "detail.status.completed"),
            tone: "success".to_string(),
        });
        header.fields = vec![DetailField {
            label: tr(t, "detail.field.agents"),
            value: captures.get(2)?.as_str().to_string(),
        }];
        if let Some(code) = args.get("code").and_then(Value::as_str) {
            let mut script = ToolDetailItem::empty();
            script.code = Some(DetailCode {
                text: code.to_string(),
                language: Some("javascript".to_string()),
            });
            header.groups = Some(vec![DetailGroup {
                label: tr(t, "detail.workflow.script"),
                items: vec![script],
            }]);
        }
        let mut items = vec![header];
        items.extend(inspection_items(&value, t, 0));
        return Some(detail_list(items, captures.get(1)?.as_str().to_string(), t));
    }
    const SEPARATOR: &str = "\nFinal report:\n";
    let split = text.find(SEPARATOR)?;
    let header = &text[..split];
    let rounds = Regex::new(r"\b(\d+) rounds?\b")
        .ok()?
        .captures(header)
        .and_then(|captures| captures.get(1).map(|m| m.as_str().to_string()));
    let report_value = detail_json(&text[split + SEPARATOR.len()..])?;
    let report = report_value.as_object()?;
    let summary = report.get("summary").and_then(Value::as_str)?;
    let evidence = report.get("evidence")?.as_array()?;
    if !evidence.iter().all(Value::is_string) {
        return None;
    }
    let next_steps = report.get("nextSteps")?.as_array()?;
    if !next_steps.iter().all(Value::is_string) {
        return None;
    }
    let blocker = report.get("blocker").and_then(Value::as_str)?;
    let badge = if header.starts_with("Ralph worker reported completion ") {
        DetailBadge {
            label: tr(t, "detail.ralph.reportedComplete"),
            tone: "success".to_string(),
        }
    } else if header.starts_with("Ralph worker reported a blocker ") {
        DetailBadge {
            label: tr(t, "detail.ralph.reportedBlocker"),
            tone: "warning".to_string(),
        }
    } else if header.starts_with("Ralph reached its ") {
        DetailBadge {
            label: tr(t, "detail.ralph.limit"),
            tone: "warning".to_string(),
        }
    } else {
        return None;
    };
    let mut groups = Vec::new();
    if !next_steps.is_empty() {
        let mut lines_item = ToolDetailItem::empty();
        lines_item.lines = Some(
            next_steps
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect(),
        );
        groups.push(DetailGroup {
            label: tr(t, "detail.report.nextSteps"),
            items: vec![lines_item],
        });
    }
    if let Some(objective) = args.get("objective").and_then(Value::as_str) {
        let mut task = ToolDetailItem::empty();
        task.description = Some(objective.to_string());
        groups.push(DetailGroup {
            label: tr(t, "detail.field.task"),
            items: vec![task],
        });
    }
    let mut fields = Vec::new();
    if let Some(rounds) = rounds {
        fields.push(DetailField {
            label: tr(t, "detail.goal.rounds"),
            value: rounds,
        });
    }
    if !blocker.is_empty() {
        fields.push(DetailField {
            label: tr(t, "detail.goal.reason"),
            value: blocker.to_string(),
        });
    }
    let mut item = ToolDetailItem::empty();
    item.title = Some(summary.to_string());
    item.badge = Some(badge);
    item.fields = fields;
    if !evidence.is_empty() {
        item.lines = Some(
            evidence
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect(),
        );
    }
    if !groups.is_empty() {
        item.groups = Some(groups);
    }
    Some(detail_list(vec![item], summary.to_string(), t))
}

fn trace_field_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "Created" => "detail.field.time",
        "Availability" => "detail.field.availability",
        "Parent" => "detail.field.parent",
        "Best match" => "detail.field.bestMatch",
        "Target" => "detail.field.target",
        "Replaced by" => "detail.trace.replacedBy",
        "Replacement chain" => "detail.trace.replacementChain",
        "Events replaced by target" => "detail.trace.replaces",
        "Events cited directly as sources" => "detail.trace.sources",
        "Direct derived events" => "detail.trace.derived",
        _ => return None,
    })
}

fn text_fields(text: &str, t: &TranslateFn<'_>, _locale: &str) -> Vec<DetailField> {
    let pattern = Regex::new(r"^\s*([^:]+): (.+)$").ok();
    let Some(pattern) = pattern else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let captures = pattern.captures(line)?;
            let key = trace_field_key(captures.get(1)?.as_str())?;
            let raw = captures.get(2)?.as_str();
            let value = if captures.get(1)?.as_str() == "Created" {
                raw.to_string()
            } else if raw == "none" {
                tr(t, "detail.none")
            } else {
                raw.to_string()
            };
            Some(DetailField {
                label: tr(t, key),
                value,
            })
        })
        .collect()
}

fn search_details(
    name: &str,
    text: &str,
    t: &TranslateFn<'_>,
    locale: &str,
) -> Option<ToolDetailsModel> {
    if text == "No prior session matches found."
        || text.ends_with("\n\nNo prior event matches found.")
    {
        return Some(detail_list(
            Vec::new(),
            trp(t, "detail.matches.count", &[("count", "0".to_string())]),
            t,
        ));
    }
    let blocks: Vec<&str> = Vec::new();
    // The scan above omits the final block; reconstruct with a simpler regex split
    // for correctness on persisted reports.
    let boundary = Regex::new(r"(?m)^\d+\. ").ok()?;
    let positions: Vec<_> = boundary.find_iter(text).map(|m| m.start()).collect();
    let mut owned_blocks = Vec::new();
    for (index, start) in positions.iter().enumerate() {
        let end = positions.get(index + 1).copied().unwrap_or(text.len());
        owned_blocks.push(&text[*start..end]);
    }
    let blocks = if owned_blocks.is_empty() {
        blocks
    } else {
        owned_blocks
    };
    if blocks.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for block in blocks {
        let snippet_pattern =
            Regex::new(r"\n\s*Snippet: ([\s\S]*?)(?:\n\nResult cap reached\.|$)").ok()?;
        let snippet = snippet_pattern
            .captures(block)
            .and_then(|captures| captures.get(1).map(|m| m.as_str().trim_end().to_string()));
        if name == "session_search" {
            let pattern = Regex::new(r"^\d+\. Session (\S+) — (.*)").ok()?;
            let captures = pattern.captures(block)?;
            let mut item = ToolDetailItem::empty();
            item.title = Some(captures.get(2)?.as_str().to_string());
            item.subtitle = Some(captures.get(1)?.as_str().to_string());
            item.description = snippet;
            item.fields = text_fields(block, t, locale);
            items.push(item);
        } else {
            let pattern = Regex::new(r"^\d+\. seq (\d+) \| ([^|]+) \| ([^|]+) \| ([^\n]+)").ok()?;
            let captures = pattern.captures(block)?;
            let mut item = ToolDetailItem::empty();
            item.title = Some(snippet.unwrap_or_else(|| {
                captures
                    .get(2)
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_string()
            }));
            item.subtitle = Some(format!(
                "{} · #{}",
                captures.get(2)?.as_str().trim(),
                captures.get(1)?.as_str()
            ));
            item.fields = vec![
                DetailField {
                    label: tr(t, "detail.field.time"),
                    value: captures.get(4)?.as_str().to_string(),
                },
                DetailField {
                    label: tr(t, "detail.field.surface"),
                    value: captures.get(3)?.as_str().trim().to_string(),
                },
            ];
            items.push(item);
        }
    }
    let count = items.len();
    let mut model = detail_list(
        items,
        trp(t, "detail.matches.count", &[("count", count.to_string())]),
        t,
    );
    if text.contains("Result cap reached.") {
        model.caption = Some(tr(t, "detail.matches.capped"));
    }
    Some(model)
}

fn event_read_details(text: &str, t: &TranslateFn<'_>, locale: &str) -> Option<ToolDetailsModel> {
    let pattern = Regex::new(
        r"^Session (\S+) — ([^\n]*)\nTarget event seq (\d+):\n```json\n([\s\S]*?)\n```([\s\S]*)$",
    )
    .ok()?;
    let captures = pattern.captures(text)?;
    let event_value = detail_json(captures.get(4)?.as_str())?;
    let event = event_value.as_object()?;
    let kind = event.get("type").and_then(Value::as_str)?;
    let data = event.get("data")?.as_object()?;
    let mut fields = vec![DetailField {
        label: tr(t, "detail.field.seq"),
        value: captures.get(3)?.as_str().to_string(),
    }];
    if let Some(time) = event.get("time").and_then(Value::as_i64) {
        fields.push(DetailField {
            label: tr(t, "detail.field.time"),
            value: time.to_string(),
        });
    }
    let mut items = Vec::new();
    let mut head = ToolDetailItem::empty();
    head.title = Some(kind.to_string());
    head.subtitle = Some(format!(
        "{} · {}",
        captures.get(2)?.as_str(),
        captures.get(1)?.as_str()
    ));
    head.fields = fields;
    items.push(head);
    items.extend(inspection_items(&Value::Object(data.clone()), t, 0));
    let adjacent = captures
        .get(5)
        .map(|m| m.as_str().trim())
        .filter(|v| !v.is_empty());
    if let Some(adjacent) = adjacent {
        let mut nested = ToolDetailItem::empty();
        nested.description = Some(adjacent.to_string());
        let mut group_item = ToolDetailItem::empty();
        group_item.groups = Some(vec![DetailGroup {
            label: tr(t, "detail.event.neighbors"),
            items: vec![nested],
        }]);
        items.push(group_item);
    }
    let _ = locale;
    Some(detail_list(
        items,
        format!("{kind} · #{}", captures.get(3)?.as_str()),
        t,
    ))
}

fn trace_details(
    name: &str,
    text: &str,
    t: &TranslateFn<'_>,
    locale: &str,
) -> Option<ToolDetailsModel> {
    let pattern = Regex::new(r"^Session (\S+) — ([^\n]*)\n([\s\S]*)$").ok()?;
    let captures = pattern.captures(text)?;
    let session = captures.get(1)?.as_str();
    let title = captures.get(2)?.as_str();
    let body = captures.get(3)?.as_str();
    if name == "session_event_trace" {
        let mut item = ToolDetailItem::empty();
        item.title = Some(title.to_string());
        item.subtitle = Some(session.to_string());
        item.fields = text_fields(body, t, locale);
        return Some(detail_list(vec![item], title.to_string(), t));
    }
    let sections: Vec<&str> = body.split("\n\n").collect();
    let mut head = ToolDetailItem::empty();
    head.title = Some(title.to_string());
    head.subtitle = Some(session.to_string());
    head.fields = text_fields(sections.first().copied().unwrap_or_default(), t, locale);
    let mut items = vec![head];
    for section in sections.iter().skip(1) {
        let first_break = section.find('\n')?;
        let label = if section.starts_with("Ancestors (nearest first):") {
            tr(t, "detail.trace.ancestors")
        } else if section.starts_with("Descendants:") {
            tr(t, "detail.trace.descendants")
        } else {
            return None;
        };
        let section_body = &section[first_break + 1..];
        let mut item = ToolDetailItem::empty();
        item.title = Some(label);
        if section_body == "- none" || section_body == "- none (target is a root session)" {
            item.description = Some(tr(t, "detail.none"));
        } else {
            item.lines = Some(
                section_body
                    .lines()
                    .map(|line| {
                        let indent_len = line.len() - line.trim_start().len();
                        let stripped = line
                            .trim_start()
                            .strip_prefix("- ")
                            .unwrap_or(line.trim_start());
                        format!("{}{}", " ".repeat(indent_len), stripped)
                    })
                    .collect(),
            );
        }
        items.push(item);
    }
    Some(detail_list(items, title.to_string(), t))
}

/// Spill-preview recognition for persisted shell text.
pub fn has_spill_notice(text: &str) -> bool {
    const OPEN: &str = "(";
    const CLOSE: &str = ")";
    const LOCATION: &str = " Full formatted result stored at: ";
    const GUIDANCE_SEPARATOR: &str = ". ";
    const SEPARATOR: &str = "\n\n";

    fn omission(text: &str) -> bool {
        let mut omission = text;
        if let Some(index) = omission.rfind(" images.") {
            let prefix = &omission[..index];
            if let Some(start) = prefix.rfind(" Omitted ") {
                let number = &prefix[start + " Omitted ".len()..];
                if !number.is_empty()
                    && number.bytes().all(|byte| byte.is_ascii_digit())
                    && number.parse::<u64>().is_ok_and(|count| count > 0)
                {
                    omission = &omission[..start];
                }
            }
        }
        if omission.is_empty() || omission == "More bytes were omitted." {
            return true;
        }
        let Some(count) = omission
            .strip_prefix("Omitted ")
            .and_then(|rest| rest.strip_suffix(" bytes."))
        else {
            return false;
        };
        count.parse::<u64>().is_ok()
    }

    if !text.ends_with(CLOSE) {
        return false;
    }
    let mut start = 0_usize;
    loop {
        let needle = format!("{SEPARATOR}{OPEN}");
        let next = text[start..].find(&needle).map(|index| start + index);
        let end = next.map_or(text.len() - CLOSE.len(), |index| index);
        if end < start {
            return false;
        }
        let candidate = &text[start..end];
        let location = candidate
            .get(OPEN.len()..)
            .and_then(|rest| rest.find(LOCATION).map(|index| index + OPEN.len()));
        if candidate.starts_with(OPEN)
            && let Some(location) = location
            && omission(&candidate[OPEN.len()..location])
        {
            return text[start + location + LOCATION.len()..].contains(GUIDANCE_SEPARATOR);
        }
        let Some(next) = next else {
            return false;
        };
        start = next + SEPARATOR.len();
    }
}

/// Present successful inspection, query, and workflow text as named records.
pub fn inspection_details(
    name: &str,
    args: &Map<String, Value>,
    text: &str,
    json: Option<&Value>,
    t: &TranslateFn<'_>,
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

/// Derive a supported successful result, retaining generic output on unknown data.
pub fn details_card_model(
    block: &ToolCallBlock,
    t: &TranslateFn<'_>,
    locale: &str,
) -> Option<ToolDetailsModel> {
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    let (name, args) = parsed_tool_call(block)?;
    let text = single_result_text(result);
    if name == "subagent" || name == "subagent_fork" {
        return subagent_details(&args, text, result.meta.as_ref(), t);
    }
    let text = text?;
    let value = detail_json(text);
    if let Some(details) = control_details(&name, &args, text, value.as_ref(), t)
        .or_else(|| inspection_details(&name, &args, text, value.as_ref(), t, locale))
    {
        return Some(details);
    }
    let value = value?;
    match name.as_str() {
        "create_goal" | "get_goal" | "update_goal" => goal_detail(&value, t),
        "schedule_create" | "schedule_update" | "schedule_view" => {
            schedule_item(&value, t, locale).map(|item| ToolDetailsModel::items(vec![item]))
        }
        "schedule_edit" => deleted_task(&value, t).or_else(|| {
            schedule_item(&value, t, locale).map(|item| ToolDetailsModel::items(vec![item]))
        }),
        "schedule_list" => {
            let entries = if value.is_array() {
                value.as_array()?
            } else {
                value.as_object()?.get("items")?.as_array()?
            };
            let mut items = Vec::new();
            for entry in entries {
                items.push(schedule_item(entry, t, locale)?);
            }
            let mut model = ToolDetailsModel::items(items);
            model.summary = Some(trp(
                t,
                "detail.schedule.count",
                &[("count", entries.len().to_string())],
            ));
            model.empty = Some(tr(t, "detail.schedule.empty"));
            Some(model)
        }
        "schedule_delete" => deleted_task(&value, t),
        _ => None,
    }
}

/// Recorded predecessor of one todo write.
#[derive(Clone, Debug, PartialEq)]
pub struct TodoBaseline {
    pub todos: Option<Vec<TodoItem>>,
}

/// Durable todo item used by baseline comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    pub content: String,
    pub status: String,
}

/// Compare this write with its predecessor in the loaded call history.
pub fn todo_diff_model(
    block: &ToolCallBlock,
    baseline: Option<&TodoBaseline>,
    has_more: bool,
    t: &TranslateFn<'_>,
) -> Option<(ToolDetailsModel, Option<String>)> {
    let result = block.result()?;
    if result.is_error {
        return None;
    }
    let (name, args) = parsed_tool_call(block)?;
    let current = if name == "todo_write" {
        todos_detail(&args, t)?
    } else {
        return None;
    };
    let previous = baseline.and_then(|baseline| {
        baseline.todos.as_ref().map(|todos| {
            let items = todos
                .iter()
                .map(|todo| {
                    let mut item = ToolDetailItem::empty();
                    item.title = Some(todo.content.clone());
                    item.status = Some(DetailStatus {
                        value: todo.status.clone(),
                        label: tr(t, &format!("detail.todo.{}", todo.status)),
                    });
                    item
                })
                .collect();
            ToolDetailsModel::items(items)
        })
    });
    if baseline.is_none() || (previous.is_none() && has_more) {
        let mut details = current;
        details.caption = Some(tr(t, "todo.diff.unavailable"));
        return Some((details, None));
    }
    let mut previous_by_title: Map<String, Value> = Map::new();
    if let Some(previous_model) = &previous {
        for item in &previous_model.items {
            if let Some(title) = &item.title {
                previous_by_title.insert(title.clone(), item.to_value());
            }
        }
    }
    let current_titles: std::collections::BTreeSet<_> = current
        .items
        .iter()
        .filter_map(|item| item.title.clone())
        .collect();
    let mut retained_positions = std::collections::BTreeMap::new();
    if let Some(previous_model) = &previous {
        let mut index = 0_usize;
        for item in &previous_model.items {
            if let Some(title) = &item.title {
                if current_titles.contains(title) {
                    retained_positions.insert(title.clone(), index);
                    index += 1;
                }
            }
        }
    }
    let mut retained_index = 0_usize;
    let mut items = Vec::new();
    let mut unchanged = Vec::new();
    let mut added = 0_usize;
    let mut updated = 0_usize;
    for item in &current.items {
        let Some(title) = item.title.clone() else {
            continue;
        };
        let before_value = previous_by_title.remove(&title);
        if before_value.is_none() {
            added += 1;
            let mut changed = item.clone();
            changed.change = Some(DetailChange {
                value: "added".to_string(),
                label: tr(t, "todo.diff.addedItem"),
            });
            items.push(changed);
        } else {
            let before: ToolDetailItem = ToolDetailItem::from_value(&before_value?)?;
            let moved = retained_positions.get(&title).copied() != Some(retained_index);
            retained_index += 1;
            let status_changed =
                before.status.as_ref().map(|s| &s.value) != item.status.as_ref().map(|s| &s.value);
            if status_changed || moved {
                updated += 1;
                let mut changed = item.clone();
                if status_changed {
                    changed.previous_status = before.status.map(|status| status.label);
                }
                changed.change = Some(DetailChange {
                    value: "updated".to_string(),
                    label: tr(
                        t,
                        if status_changed {
                            "todo.diff.updatedItem"
                        } else {
                            "todo.diff.movedItem"
                        },
                    ),
                });
                items.push(changed);
            } else {
                unchanged.push(item.clone());
            }
        }
    }
    let removed_count = previous_by_title.len();
    for value in previous_by_title.values() {
        let mut item: ToolDetailItem = ToolDetailItem::from_value(value)?;
        item.change = Some(DetailChange {
            value: "removed".to_string(),
            label: tr(t, "todo.diff.removedItem"),
        });
        items.push(item);
    }
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(trp(t, "todo.diff.added", &[("count", added.to_string())]));
    }
    if updated > 0 {
        parts.push(trp(
            t,
            "todo.diff.updated",
            &[("count", updated.to_string())],
        ));
    }
    if removed_count > 0 {
        parts.push(trp(
            t,
            "todo.diff.removed",
            &[("count", removed_count.to_string())],
        ));
    }
    let summary = if parts.is_empty() {
        tr(t, "todo.diff.noChanges")
    } else {
        parts.join(" · ")
    };
    let mut details = ToolDetailsModel::items(items);
    details.caption = Some(tr(
        t,
        if previous.is_none() {
            "todo.diff.initial"
        } else {
            "todo.diff.compare"
        },
    ));
    details.empty = Some(if current.items.is_empty() && previous.is_none() {
        tr(t, "detail.todo.empty")
    } else {
        tr(t, "todo.diff.noChanges")
    });
    if !unchanged.is_empty() {
        details.unchanged = Some(UnchangedDetails {
            label: trp(
                t,
                "todo.diff.unchanged",
                &[("count", unchanged.len().to_string())],
            ),
            items: unchanged,
        });
    }
    Some((details, Some(summary)))
}

/// Plan-like item accepted by `plan_summary`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanItemLike {
    pub content: Option<String>,
    pub status: Option<String>,
    pub active_form: Option<String>,
}

/// Summarize parallel plan progress exactly as row chrome does.
pub fn plan_summary(items: &[PlanItemLike]) -> (usize, usize, Option<String>, usize) {
    let total = items.len();
    let done = items
        .iter()
        .filter(|item| item.status.as_deref() == Some("completed"))
        .count();
    let active: Vec<&PlanItemLike> = items
        .iter()
        .filter(|item| item.status.as_deref() == Some("in_progress"))
        .collect();
    let first = active.first().and_then(|item| {
        item.active_form
            .as_deref()
            .filter(|value| !value.is_empty())
            .or(item.content.as_deref())
    });
    let active_content = if active.is_empty() {
        None
    } else {
        first.map(ToOwned::to_owned)
    };
    let active_extra = active.len().saturating_sub(1);
    (done, total, active_content, active_extra)
}
