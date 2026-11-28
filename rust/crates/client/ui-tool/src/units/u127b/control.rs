//! Entity lists and receipts for agent, job, terminal, and language-server tools.

use regex::Regex;
use serde_json::Value;

use super::detail::{detail_badge, detail_list, detail_record, inspection_items, nonempty};
use super::types::{
    DetailBadge, DetailTone, ToolDetailCode, ToolDetailField, ToolDetailGroup, ToolDetailItem,
    ToolDetailLocation, ToolDetailsModel, Translate, tr, tr_args,
};

const OUTPUT_TRUNCATED: &str = "\n[output truncated]";

/// Format a finite JSON number in the ordinary non-exponent form produced by
/// JavaScript for the integral values these receipts carry. JSON input cannot
/// carry NaN or infinities; shortest-roundtrip fractional output matches the
/// recorder for ordinary decimal coordinates/cursors.
fn js_number_string(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn arg(args: &serde_json::Map<String, Value>, key: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn receipt(
    title: String,
    badge: DetailBadge,
    t: &Translate,
    fields: Vec<ToolDetailField>,
    description: Option<String>,
) -> ToolDetailsModel {
    let mut item = ToolDetailItem::new();
    item.title = Some(title.clone());
    item.badge = Some(badge.clone());
    item.fields = fields;
    item.description = description;
    let mut model = detail_list(vec![item], format!("{title} · {}", badge.label), t);
    model.expanded_summary = Some(title);
    model
}

/// Localize task ownership without interpreting inspection providers' own `owner` fields.
fn team_task_items(value: &Value, t: &Translate) -> Vec<ToolDetailItem> {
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

fn agent_list(text: &str, json: Option<&Value>, t: &Translate) -> Option<ToolDetailsModel> {
    // Capacity is model-facing; the member card keeps its existing presentation.
    let agents = match json {
        Some(value) if detail_record(value) => value.get("agents"),
        Some(value) => Some(value),
        None => None,
    };
    if let Some(agents) = agents.and_then(Value::as_array) {
        let items = inspection_items(&Value::Array(agents.clone()), t, 0)
            .into_iter()
            .map(|item| {
                if item.title.is_none() || item.description.is_none() {
                    return item;
                }
                let title = item.title.clone();
                let description = item.description.clone();
                ToolDetailItem {
                    title: description,
                    subtitle: title,
                    description: None,
                    ..item
                }
            })
            .collect::<Vec<_>>();
        let mut model = detail_list(
            items,
            tr_args(
                t,
                "detail.agents.count",
                &[("count", agents.len().to_string())],
            ),
            t,
        );
        model.compact = true;
        return Some(model);
    }
    let capacity = Regex::new(r"(?u)^Subagent capacity: running=\d+, limit=\d+\n").ok()?;
    let member_text = capacity.replace(text, "");
    if member_text.is_empty() {
        return None;
    }
    if member_text == "(no subagents)" {
        return Some(detail_list(
            Vec::new(),
            tr_args(t, "detail.agents.count", &[("count", "0".into())]),
            t,
        ));
    }
    let row = Regex::new(r"(?u)^(\S+) \[([^\]]+)\](?: parent=\S+ depth=\d+)?(?: — (.*))?$").ok()?;
    let mut items = Vec::new();
    for line in member_text.split('\n') {
        let captures = row.captures(line)?;
        let agent = captures.get(1)?.as_str();
        let state = captures.get(2)?.as_str();
        let title = captures.get(3).map(|match_| match_.as_str()).unwrap_or("");
        let mut item = ToolDetailItem::new();
        item.title = Some(if title.is_empty() {
            agent.to_string()
        } else {
            title.to_string()
        });
        if !title.is_empty() {
            item.subtitle = Some(agent.to_string());
        }
        item.badge = Some(detail_badge(state, t));
        items.push(item);
    }
    let mut model = detail_list(
        items,
        tr_args(t, "detail.agents.count", &[("count", "0".into())]),
        t,
    );
    let count = model.items.len().to_string();
    model.summary = Some(tr_args(t, "detail.agents.count", &[("count", count)]));
    model.compact = true;
    Some(model)
}

fn job_list(text: &str, t: &Translate) -> Option<ToolDetailsModel> {
    if text.is_empty() {
        return None;
    }
    if text == "(no background jobs)" {
        return Some(detail_list(
            Vec::new(),
            tr_args(t, "detail.jobs.count", &[("count", "0".into())]),
            t,
        ));
    }
    let row = Regex::new(r"(?u)^(\S+) \[([^\]]+)\] (\S+) — (.*)$").ok()?;
    let mut items = Vec::new();
    for line in text.split('\n') {
        let captures = row.captures(line)?;
        let id = captures.get(1)?.as_str();
        let kind = captures.get(2)?.as_str();
        let state = captures.get(3)?.as_str();
        let title = captures.get(4)?.as_str();
        let mut item = ToolDetailItem::new();
        item.title = Some(title.to_string());
        item.subtitle = Some(id.to_string());
        item.badge = Some(detail_badge(state, t));
        item.fields.push(ToolDetailField {
            label: tr(t, "detail.field.type"),
            value: kind.to_string(),
        });
        items.push(item);
    }
    Some(detail_list(
        items,
        tr_args(t, "detail.jobs.count", &[("count", "0".into())]),
        t,
    ))
    .map(|mut model| {
        model.summary = Some(tr_args(
            t,
            "detail.jobs.count",
            &[("count", model.items.len().to_string())],
        ));
        model
    })
}

fn terminal_list(text: &str, t: &Translate) -> Option<ToolDetailsModel> {
    if text.is_empty() {
        return None;
    }
    if text == "(no terminal sessions)" {
        return Some(detail_list(
            Vec::new(),
            tr_args(t, "detail.terminals.count", &[("count", "0".into())]),
            t,
        ));
    }
    let row = Regex::new(
        r"(?u)^(\S+)(?: \((.*?)\))? \[([^\]]+)\] (running|exited code=(\S+) signal=(\S+))(?: pid=(\d+))?$",
    )
    .ok()?;
    let mut items = Vec::new();
    for line in text.split('\n') {
        let captures = row.captures(line)?;
        let id = captures.get(1)?.as_str();
        let name = captures.get(2).map(|match_| match_.as_str());
        let kind = captures.get(3)?.as_str();
        let state = captures.get(4)?.as_str();
        let exit_code = captures.get(5).map(|match_| match_.as_str());
        let signal = captures.get(6).map(|match_| match_.as_str());
        let pid = captures.get(7).map(|match_| match_.as_str());
        let mut fields = vec![ToolDetailField {
            label: tr(t, "detail.field.type"),
            value: kind.to_string(),
        }];
        if let Some(pid) = pid {
            fields.push(ToolDetailField {
                label: tr(t, "detail.field.pid"),
                value: pid.to_string(),
            });
        }
        if let Some(exit_code) = exit_code {
            fields.push(ToolDetailField {
                label: tr(t, "detail.field.exitCode"),
                value: exit_code.to_string(),
            });
        }
        if let Some(signal) = signal.filter(|signal| *signal != "null") {
            fields.push(ToolDetailField {
                label: tr(t, "detail.field.signal"),
                value: signal.to_string(),
            });
        }
        let mut item = ToolDetailItem::new();
        item.title = Some(name.unwrap_or(id).to_string());
        if name.is_some() {
            item.subtitle = Some(id.to_string());
        }
        item.badge = Some(if state == "running" {
            detail_badge("running", t)
        } else {
            DetailBadge {
                label: tr(t, "detail.status.exited"),
                tone: if exit_code == Some("0") {
                    DetailTone::Success
                } else {
                    DetailTone::Neutral
                },
            }
        });
        item.fields = fields;
        items.push(item);
    }
    Some(detail_list(
        items,
        tr_args(t, "detail.terminals.count", &[("count", "0".into())]),
        t,
    ))
    .map(|mut model| {
        model.summary = Some(tr_args(
            t,
            "detail.terminals.count",
            &[("count", model.items.len().to_string())],
        ));
        model
    })
}

fn lsp_details(
    args: &serde_json::Map<String, Value>,
    text: &str,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    let file = arg(args, "file_path");
    let operation = arg(args, "operation");
    let line_number = args.get("line").and_then(Value::as_f64)?;
    let character = args.get("character").and_then(Value::as_f64)?;
    if file.is_empty() {
        return None;
    }
    let source = format!(
        "{file}:{}:{}",
        js_number_string(line_number),
        js_number_string(character)
    );
    if operation == "hover" {
        let mut item = ToolDetailItem::new();
        item.title = Some(source.clone());
        item.location = Some(ToolDetailLocation {
            path: file,
            line: Some(line_number.into()),
        });
        item.markdown = Some(text.to_string());
        return Some(detail_list(vec![item], source, t));
    }
    if text == "No results." {
        return Some(detail_list(
            Vec::new(),
            tr_args(t, "detail.locations.count", &[("count", "0".into())]),
            t,
        ));
    }
    let location = Regex::new(r"(?u)^(.*):(\d+):(\d+)$").ok()?;
    let uri = Regex::new(r"(?i)^[a-z][a-z\d+.-]*:").ok()?;
    let windows_drive = Regex::new(r"(?i)^[a-z]:[\\/]").ok()?;
    let mut items = Vec::new();
    for line in text.split('\n') {
        if let Some(description) = line.strip_prefix("… ") {
            let mut item = ToolDetailItem::new();
            item.description = Some(format!("… {description}"));
            items.push(item);
            continue;
        }
        let captures = location.captures(line)?;
        let path = captures.get(1)?.as_str();
        let row = captures.get(2)?.as_str();
        let column = captures.get(3)?.as_str();
        let is_uri = uri.is_match(path) && !windows_drive.is_match(path);
        let mut item = ToolDetailItem::new();
        item.title = Some(path.to_string());
        item.subtitle = Some(tr_args(
            t,
            "detail.location",
            &[("line", row.to_string()), ("column", column.to_string())],
        ));
        if !is_uri {
            item.location = Some(ToolDetailLocation {
                path: path.to_string(),
                line: row.parse::<f64>().ok().map(Into::into),
            });
        }
        items.push(item);
    }
    let count = items.iter().filter(|item| item.title.is_some()).count();
    Some(detail_list(
        items,
        format!(
            "{file} · {}",
            tr_args(t, "detail.locations.count", &[("count", count.to_string())])
        ),
        t,
    ))
}

/// Read a successful delegation receipt from persisted metadata or historical text.
pub fn subagent_details(
    args: &serde_json::Map<String, Value>,
    text: Option<&str>,
    meta: Option<&Value>,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    let mut fields: Vec<ToolDetailField> = Vec::new();
    let description = arg(args, "description");
    if nonempty(&Value::String(description.clone())) {
        fields.push(ToolDetailField {
            label: tr(t, "detail.field.agentDescription"),
            value: description.clone(),
        });
    }
    if let Some(meta) = meta {
        let object = meta.as_object()?;
        if object.get("kind").and_then(Value::as_str) != Some("activation") {
            return None;
        }
        if let Some(name) = object.get("name") {
            if !nonempty(name) {
                return None;
            }
            fields.push(ToolDetailField {
                label: tr(t, "detail.field.agentName"),
                value: name.as_str()?.to_string(),
            });
        }
        if let Some(id) = object.get("subagentId") {
            if !nonempty(id) {
                return None;
            }
            fields.push(ToolDetailField {
                label: tr(t, "detail.field.id"),
                value: id.as_str()?.to_string(),
            });
        }
        if !object.contains_key("name") && !object.contains_key("subagentId") {
            return None;
        }
    } else {
        let text = text?;
        let started = Regex::new(r"(?u)^started (background subagent job|subagent) (\S+)$").ok()?;
        if let Some(captures) = started.captures(text) {
            let value = captures.get(2)?.as_str();
            fields.push(ToolDetailField {
                label: tr(
                    t,
                    if captures.get(1)?.as_str() == "background subagent job" {
                        "detail.field.job"
                    } else {
                        "detail.field.id"
                    },
                ),
                value: value.to_string(),
            });
        } else {
            let mut reply = ToolDetailItem::new();
            reply.title = Some(tr(t, "detail.agent.reply"));
            reply.markdown = Some(text.to_string());
            reply.groups = Some(vec![ToolDetailGroup {
                label: tr(t, "detail.field.task"),
                items: vec![ToolDetailItem {
                    description: Some(arg(args, "prompt")),
                    ..ToolDetailItem::new()
                }],
            }]);
            return Some(detail_list(vec![reply], tr(t, "detail.agent.reply"), t));
        }
    }
    let mut item = ToolDetailItem::new();
    item.title = Some(tr(t, "detail.receipt.started"));
    item.fields = fields;
    item.groups = Some(vec![ToolDetailGroup {
        label: tr(t, "detail.field.task"),
        items: vec![ToolDetailItem {
            description: Some(arg(args, "prompt")),
            ..ToolDetailItem::new()
        }],
    }]);
    let summary = if description.is_empty() {
        arg(args, "prompt")
    } else {
        description
    };
    Some(detail_list(vec![item], summary, t))
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.as_object()?.get(key)?.as_str()
}

fn bool_field(value: &Value, key: &str) -> Option<bool> {
    value.as_object()?.get(key)?.as_bool()
}

/// Derive entity lists and operation receipts from supported recorded output formats.
pub fn control_details(
    name: &str,
    args: &serde_json::Map<String, Value>,
    text: &str,
    json: Option<&Value>,
    t: &Translate,
) -> Option<ToolDetailsModel> {
    // Historical `send_message` and `interrupt_agent` records name their target with `agent_id`.
    let target = {
        let target = arg(args, "target");
        if !target.is_empty() {
            target
        } else {
            let agent = arg(args, "agent");
            if !agent.is_empty() {
                agent
            } else {
                let agent_id = arg(args, "agent_id");
                if !agent_id.is_empty() {
                    agent_id
                } else {
                    let session = arg(args, "sessionId");
                    if !session.is_empty() {
                        session
                    } else {
                        arg(args, "job_id")
                    }
                }
            }
        }
    };
    match name {
        "session_send_message" => {
            let json = json.filter(|value| detail_record(value))?;
            let message_id = json
                .get("message_id")
                .filter(|value| nonempty(value))?
                .as_str()?;
            Some(receipt(
                arg(args, "session_id"),
                detail_badge("accepted", t),
                t,
                vec![ToolDetailField {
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
            let member = json?
                .as_object()?
                .get("member")
                .filter(|value| detail_record(value))?;
            Some(detail_list(
                inspection_items(member, t, 0),
                arg(args, "name"),
                t,
            ))
        }
        "team_task_create" | "team_task_get" | "team_task_update" => {
            let value = json.filter(|value| detail_record(value))?;
            let subject = string_field(value, "subject")?;
            Some(detail_list(
                team_task_items(value, t),
                subject.to_string(),
                t,
            ))
        }
        "team_task_list" => {
            let value = json.filter(|value| detail_record(value))?;
            let tasks = value.get("tasks")?.as_array()?;
            if let Some(cursor) = value.get("nextCursor")
                && !cursor.is_number()
            {
                return None;
            }
            let mut model = detail_list(
                team_task_items(&Value::Array(tasks.clone()), t),
                tr_args(
                    t,
                    "detail.tasks.count",
                    &[("count", tasks.len().to_string())],
                ),
                t,
            );
            if let Some(cursor) = value.get("nextCursor").and_then(Value::as_f64) {
                model.caption = Some(tr_args(
                    t,
                    "detail.tasks.nextPage",
                    &[("cursor", js_number_string(cursor))],
                ));
            }
            Some(model)
        }
        "send_message" => {
            let status = json
                .filter(|value| detail_record(value))
                .and_then(|value| value.get("status"))
                .and_then(Value::as_str);
            if status == Some("accepted") || status == Some("queued") {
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
                        tone: if queued {
                            DetailTone::Warning
                        } else {
                            DetailTone::Success
                        },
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
                        tone: DetailTone::Success,
                    },
                    t,
                    Vec::new(),
                    Some(arg(args, "message")),
                )
            })
        }
        "interrupt_agent" => {
            if let Some(previous) = json
                .filter(|value| detail_record(value))
                .and_then(|value| value.get("previousStatus"))
                .and_then(Value::as_str)
            {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.interrupt"),
                        tone: DetailTone::Warning,
                    },
                    t,
                    vec![ToolDetailField {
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
                        tone: DetailTone::Warning,
                    },
                    t,
                    Vec::new(),
                    None,
                )
            })
        }
        "wait_agent" => {
            let value = json.filter(|item| detail_record(item))?;
            let timed_out = bool_field(value, "timedOut")?;
            if let Some(message) = value
                .get("noProgress")
                .and_then(Value::as_object)
                .and_then(|progress| progress.get("message"))
                .and_then(Value::as_str)
            {
                let mut item = ToolDetailItem::new();
                item.title = Some(tr(t, "detail.wait.noProgress"));
                item.description = Some(message.to_string());
                return Some(detail_list(vec![item], tr(t, "detail.wait.noProgress"), t));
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
                    tone: DetailTone::Neutral,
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
                .split('\n')
                .map(|line| {
                    let mut item = ToolDetailItem::new();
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
            let marker = Regex::new(r"(?u)\n\[status: ([^,\]\n]+)(?:, ([^\]\n]+))?\]$").ok()?;
            let captures = marker.captures(text)?;
            let whole = captures.get(0)?;
            let status = captures.get(1)?.as_str();
            let output = &text[..whole.start()];
            let truncated = output.ends_with(OUTPUT_TRUNCATED);
            let code = if truncated {
                output[..output.len() - OUTPUT_TRUNCATED.len()].to_string()
            } else {
                output.to_string()
            };
            let description = [
                captures.get(2).map(|match_| match_.as_str().to_string()),
                truncated.then(|| tr(t, "detail.output.truncated")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let mut item = ToolDetailItem::new();
            item.title = Some(target.clone());
            item.badge = Some(detail_badge(status, t));
            if !description.is_empty() {
                item.description = Some(description);
            }
            item.code = Some(ToolDetailCode {
                text: code,
                language: None,
            });
            let mut model = detail_list(
                vec![item],
                format!("{target} · {}", detail_badge(status, t).label),
                t,
            );
            model.expanded_summary = Some(target);
            Some(model)
        }
        "job_kill" => {
            if text == format!("requested cancellation of job {target}") {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.cancel"),
                        tone: DetailTone::Warning,
                    },
                    t,
                    Vec::new(),
                    Some(arg(args, "reason")),
                ));
            }
            if text.starts_with(&format!("job {target} had already finished ")) {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.alreadyFinished"),
                        tone: DetailTone::Neutral,
                    },
                    t,
                    Vec::new(),
                    None,
                ));
            }
            None
        }
        "terminal_open" => {
            let pattern = Regex::new(r"(?u)^started terminal session (\S+)(?: \((.*?)\))? \[type: ([^\]]+)\]\n([\s\S]*)$").ok()?;
            let captures = pattern.captures(text)?;
            let id = captures.get(1)?.as_str();
            let name = captures.get(2).map(|match_| match_.as_str());
            let kind = captures.get(3)?.as_str();
            let output = captures.get(4)?.as_str();
            let mut item = ToolDetailItem::new();
            item.title = Some(name.unwrap_or(id).to_string());
            if name.is_some() {
                item.subtitle = Some(id.to_string());
            }
            item.badge = Some(DetailBadge {
                label: tr(t, "detail.receipt.started"),
                tone: DetailTone::Info,
            });
            item.fields = vec![ToolDetailField {
                label: tr(t, "detail.field.type"),
                value: kind.to_string(),
            }];
            item.code = Some(ToolDetailCode {
                text: output.to_string(),
                language: None,
            });
            Some(detail_list(vec![item], name.unwrap_or(id).to_string(), t))
        }
        "terminal_read" => {
            let pattern =
                Regex::new(r"(?u)\n\[lines: (\d+)-(\d+) of (\d+)\](\n\[output truncated\])?$")
                    .ok()?;
            let captures = pattern.captures(text)?;
            let whole = captures.get(0)?;
            let mut item = ToolDetailItem::new();
            item.title = Some(target.clone());
            item.subtitle = Some(tr_args(
                t,
                "detail.output.lines",
                &[
                    ("begin", captures.get(1)?.as_str().to_string()),
                    ("end", captures.get(2)?.as_str().to_string()),
                    ("total", captures.get(3)?.as_str().to_string()),
                ],
            ));
            item.code = Some(ToolDetailCode {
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
                Regex::new(r"(?u)^delivered (\S+) to foreground process group (\d+)$").ok()?;
            let captures = pattern.captures(text)?;
            Some(receipt(
                target,
                DetailBadge {
                    label: tr(t, "detail.receipt.signal"),
                    tone: DetailTone::Success,
                },
                t,
                vec![
                    ToolDetailField {
                        label: tr(t, "detail.field.signal"),
                        value: captures.get(1)?.as_str().to_string(),
                    },
                    ToolDetailField {
                        label: tr(t, "detail.field.processGroup"),
                        value: captures.get(2)?.as_str().to_string(),
                    },
                ],
                None,
            ))
        }
        "terminal_close" => {
            if text == format!("closed terminal session {target}") {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.closed"),
                        tone: DetailTone::Neutral,
                    },
                    t,
                    Vec::new(),
                    None,
                ));
            }
            if text == format!("terminal session {target} was already closing") {
                return Some(receipt(
                    target,
                    DetailBadge {
                        label: tr(t, "detail.receipt.closing"),
                        tone: DetailTone::Neutral,
                    },
                    t,
                    Vec::new(),
                    None,
                ));
            }
            None
        }
        _ => None,
    }
}
