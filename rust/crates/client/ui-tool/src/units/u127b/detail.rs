//! Recorded-value formatting shared by entity lists and inspection results.

use serde_json::Value;

use super::types::{
    DetailBadge, DetailTone, ToolDetailCode, ToolDetailField, ToolDetailGroup, ToolDetailItem,
    ToolDetailsModel, Translate, tr, tr_args,
};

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
    serde_json::from_str(text).ok()
}

/// Give a recorded status its localized name and static semantic color.
pub fn detail_badge(status: &str, t: &Translate) -> DetailBadge {
    let key = match status {
        "corrupt" => Some("detail.status.corrupt"),
        "unsupported" => Some("detail.status.unsupported"),
        "unavailable" => Some("detail.status.unavailable"),
        "running" => Some("detail.status.running"),
        "idle" => Some("detail.status.idle"),
        "ready" => Some("detail.status.ready"),
        "inactive" => Some("detail.status.inactive"),
        "provisioning" => Some("detail.status.provisioning"),
        "failed" | "error" => Some("detail.status.failed"),
        "completed" | "complete" | "done" => Some("detail.status.completed"),
        "pending" => Some("detail.todo.pending"),
        "in_progress" => Some("detail.todo.in_progress"),
        "deleted" => Some("detail.status.deleted"),
        "killed" => Some("detail.status.killed"),
        "blocked" => Some("detail.goal.blocked"),
        "accepted" => Some("detail.status.accepted"),
        "queued" => Some("detail.status.queued"),
        _ => None,
    };
    let tone = match status {
        "completed" | "complete" | "done" | "accepted" => DetailTone::Success,
        "failed" | "error" => DetailTone::Error,
        "blocked" | "killed" | "pending" | "queued" | "inactive" => DetailTone::Warning,
        "running" | "in_progress" | "provisioning" => DetailTone::Info,
        _ => DetailTone::Neutral,
    };
    DetailBadge {
        label: key.map_or_else(|| status.to_string(), |key| tr(t, key)),
        tone,
    }
}

/// Name a known tool field while preserving extension-owned field names.
pub fn detail_label(key: &str, t: &Translate) -> String {
    let original = key;
    let key = match key {
        "id" => Some("detail.field.id"),
        "revision" => Some("detail.field.revision"),
        "platform" => Some("detail.field.platform"),
        "provider" => Some("detail.field.provider"),
        "model" => Some("detail.field.model"),
        "role" => Some("detail.field.role"),
        "context" => Some("detail.field.context"),
        "ownerId" => Some("detail.field.owner"),
        "ready" => Some("detail.field.ready"),
        "blockedBy" => Some("detail.field.dependencies"),
        "writeScopes" => Some("detail.field.writeScopes"),
        "writeScopeWarnings" => Some("detail.field.warnings"),
        "diagnostics" => Some("detail.field.diagnostics"),
        "methods" => Some("detail.field.methods"),
        "inputSchema" => Some("detail.field.inputSchema"),
        "outputSchema" => Some("detail.field.outputSchema"),
        "currentPackageId" => Some("detail.field.currentPackage"),
        "nextPackageId" => Some("detail.field.nextPackage"),
        "latestRun" => Some("detail.field.latestRun"),
        "packages" => Some("detail.field.packages"),
        "registrations" => Some("detail.field.registrations"),
        "props" => Some("detail.field.props"),
        "data" => Some("detail.field.data"),
        "source" => Some("detail.field.source"),
        "arguments" => Some("row.input"),
        "content" => Some("detail.field.content"),
        "message" => Some("detail.field.message"),
        "messageId" => Some("detail.field.messageId"),
        "status" => Some("detail.state"),
        "root" => Some("detail.field.root"),
        "pid" => Some("detail.field.pid"),
        "type" => Some("detail.field.type"),
        "time" => Some("detail.field.time"),
        "seq" => Some("detail.field.seq"),
        "turn" => Some("detail.field.turn"),
        "step" => Some("detail.field.step"),
        "callId" => Some("detail.field.callId"),
        "agentsStarted" => Some("detail.field.agents"),
        "output" => Some("row.output"),
        "result" => Some("detail.field.result"),
        _ => None,
    };
    key.map_or_else(|| original.to_string(), |key| tr(t, key))
}

fn scalar(value: &Value, t: &Translate) -> String {
    if value.is_null() {
        return tr(t, "detail.none");
    }
    if let Some(value) = value.as_bool() {
        return tr(t, if value { "detail.yes" } else { "detail.no" });
    }
    if let Some(value) = value.as_str() {
        return value.to_string();
    }
    serde_json::to_string(value).unwrap_or_default()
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

fn json_code(value: &Value) -> ToolDetailCode {
    ToolDetailCode {
        text: serde_json::to_string_pretty(value).unwrap_or_default(),
        language: Some("json".into()),
    }
}

fn key_has_nonempty_string<'key>(
    value: &serde_json::Map<String, Value>,
    keys: &[&'key str],
) -> Option<&'key str> {
    keys.iter().copied().find(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty())
    })
}

/// Project open inspection records into readable fields and named disclosures.
pub fn inspection_items(value: &Value, t: &Translate, depth: usize) -> Vec<ToolDetailItem> {
    if depth > 4 && (value.is_object() || value.is_array()) {
        let mut item = ToolDetailItem::new();
        item.code = Some(json_code(value));
        return vec![item];
    }
    if let Some(entries) = value.as_array() {
        let mut items = entries
            .iter()
            .take(MAX_INSPECTION_ITEMS)
            .flat_map(|entry| inspection_items(entry, t, depth + 1))
            .collect::<Vec<_>>();
        if entries.len() > MAX_INSPECTION_ITEMS {
            let mut item = ToolDetailItem::new();
            item.description = Some(tr_args(
                t,
                "detail.moreInInspect",
                &[("count", (entries.len() - MAX_INSPECTION_ITEMS).to_string())],
            ));
            items.push(item);
        }
        if items.is_empty() {
            let mut item = ToolDetailItem::new();
            item.description = Some(tr(t, "detail.empty"));
            return vec![item];
        }
        return items;
    }
    let Some(object) = value.as_object() else {
        let mut item = ToolDetailItem::new();
        item.description = Some(scalar(value, t));
        return vec![item];
    };

    let title_key = key_has_nonempty_string(object, &INSPECTION_KEY_ORDER);
    let description_key = key_has_nonempty_string(object, &INSPECTION_DETAIL_KEYS);
    let title = title_key
        .and_then(|key| object.get(key)?.as_str())
        .map(str::to_string);
    let mut fields: Vec<ToolDetailField> = Vec::new();
    let mut groups: Vec<ToolDetailGroup> = Vec::new();
    for (key, field) in object {
        if Some(key.as_str()) == title_key
            || Some(key.as_str()) == description_key
            || (key == "status" && field.is_string())
        {
            continue;
        }
        if key == "inputSchema" || key == "outputSchema" {
            groups.push(ToolDetailGroup {
                label: detail_label(key, t),
                items: vec![ToolDetailItem {
                    code: Some(json_code(field)),
                    ..ToolDetailItem::new()
                }],
            });
            continue;
        }
        if field.as_array().is_some_and(|entries| entries.is_empty()) {
            continue;
        }
        if key == "arguments"
            && let Some(text) = field.as_str()
            && let Some(args) = detail_json(text)
            && detail_record(&args)
        {
            groups.push(ToolDetailGroup {
                label: detail_label(key, t),
                items: inspection_items(&args, t, depth + 1),
            });
            continue;
        }
        if field.is_object() || field.is_array() {
            groups.push(ToolDetailGroup {
                label: detail_label(key, t),
                items: inspection_items(field, t, depth + 1),
            });
        } else {
            fields.push(ToolDetailField {
                label: detail_label(key, t),
                value: scalar(field, t),
            });
        }
    }
    let status = object.get("status").and_then(Value::as_str);
    let mut item = ToolDetailItem::new();
    if title.is_some() || status.is_some() {
        item.title = Some(title.unwrap_or_else(|| tr(t, "detail.field.result")));
    }
    if let Some(key) = description_key
        && let Some(description) = object.get(key).and_then(Value::as_str)
    {
        item.description = Some(description.to_string());
    }
    if let Some(status) = status {
        item.badge = Some(detail_badge(status, t));
    }
    item.fields = fields;
    if !groups.is_empty() {
        item.groups = Some(groups);
    }
    vec![item]
}

/// Give a result list consistent historical context and empty-state copy.
pub fn detail_list(items: Vec<ToolDetailItem>, summary: String, t: &Translate) -> ToolDetailsModel {
    let mut model = ToolDetailsModel::items(items);
    model.summary = Some(summary);
    model.caption = Some(tr(t, "detail.recordedResult"));
    model.empty = Some(tr(t, "detail.empty"));
    model
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    fn translator() -> Translate {
        Rc::new(|key: &str, args: &BTreeMap<String, String>| {
            if args.is_empty() {
                key.to_string()
            } else {
                format!("{key}:{args:?}")
            }
        })
    }

    #[test]
    fn narrows_json_and_badges() {
        let t = translator();
        assert!(detail_record(&json!({})));
        assert!(!detail_record(&json!([])));
        assert!(nonempty(&json!(" x ")));
        assert!(!nonempty(&json!(" ")));
        assert_eq!(detail_json("{"), None);
        assert_eq!(
            detail_badge("completed", &t),
            DetailBadge {
                label: "detail.status.completed".into(),
                tone: DetailTone::Success,
            }
        );
        assert_eq!(
            detail_badge("other", &t),
            DetailBadge {
                label: "other".into(),
                tone: DetailTone::Neutral,
            }
        );
    }

    #[test]
    fn projects_nested_inspection_items() {
        let t = translator();
        let rows = inspection_items(
            &json!({
                "title":"Record", "description":"Description", "status":"running",
                "inputSchema":{"type":"object"}, "arguments":"{\"x\":1}", "empty":[], "count":2
            }),
            &t,
            0,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title.as_deref(), Some("Record"));
        assert_eq!(rows[0].description.as_deref(), Some("Description"));
        assert_eq!(
            rows[0].badge.as_ref().map(|badge| badge.label.as_str()),
            Some("detail.status.running")
        );
        assert!(
            rows[0]
                .groups
                .as_ref()
                .is_some_and(|groups| groups.len() == 2)
        );
    }
}
