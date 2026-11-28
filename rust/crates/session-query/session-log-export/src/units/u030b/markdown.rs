//! Pure backend converter for one complete committed Session log.

use serde_json::Value;

/// Heading used when the log carries no title and the Session has no name.
pub const UNTITLED_SESSION_MARKDOWN_TITLE: &str = "Untitled Session";

fn val<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut out = value;
    for key in path {
        out = out.get(*key)?;
    }
    Some(out)
}

fn visible_content(content: Option<&Value>) -> String {
    let mut parts = Vec::new();
    if let Some(blocks) = content.and_then(Value::as_array) {
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            parts.push(text.to_owned())
                        }
                    }
                }
                Some("image") => parts.push(image_label(block.get("attachment"))),
                Some("file") => parts.push(file_label(block.get("attachment"))),
                _ => {}
            }
        }
    }
    parts.join("\n\n")
}

fn image_label(reference: Option<&Value>) -> String {
    let name = label_name(
        reference
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str),
    );
    let width = reference
        .and_then(|r| r.get("width"))
        .map(render_number)
        .unwrap_or_else(|| "0".into());
    let height = reference
        .and_then(|r| r.get("height"))
        .map(render_number)
        .unwrap_or_else(|| "0".into());
    let bytes = reference
        .and_then(|r| r.get("bytes"))
        .map(render_number)
        .unwrap_or_else(|| "0".into());
    format!("[Image: {name} ({width}×{height}, {bytes} bytes)]")
}

fn file_label(reference: Option<&Value>) -> String {
    let name = label_name(
        reference
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str),
    );
    let bytes = reference
        .and_then(|r| r.get("bytes"))
        .map(render_number)
        .unwrap_or_else(|| "0".into());
    format!("[File: {name} ({bytes} bytes)]")
}

fn render_number(value: &Value) -> String {
    value
        .as_i64()
        .map(|n| n.to_string())
        .or_else(|| value.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

fn label_name(name: Option<&str>) -> String {
    let normalized = name
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(']', "\\]");
    if normalized.is_empty() {
        "attachment".into()
    } else {
        normalized
    }
}

fn trim_blank_edge_lines(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut start = 0;
    let mut end = lines.len();
    while start < end && lines[start].trim().is_empty() {
        start += 1;
    }
    while end > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    lines[start..end].join("\n")
}

fn quote(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let normalized = normalized.trim_end_matches('\n');
    normalized
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".into()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn fenced(text: &str, language: &str, trim_trailing: bool) -> String {
    let owned;
    let content = if trim_trailing {
        owned = text.trim_end_matches('\n').to_owned();
        &owned
    } else {
        text
    };
    let mut longest = 0usize;
    let mut run = 0usize;
    for ch in content.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}{language}\n{content}\n{fence}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fence {
    character: char,
    length: usize,
}

fn opening_fence(line: &str) -> Option<Fence> {
    let stripped = line
        .strip_prefix("   ")
        .or_else(|| line.strip_prefix("  "))
        .or_else(|| line.strip_prefix(' '))
        .unwrap_or(line);
    if line.len() - stripped.len() > 3 {
        return None;
    }
    let first = stripped.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let length = stripped.chars().take_while(|ch| *ch == first).count();
    if length < 3 {
        return None;
    }
    let info = &stripped[length..];
    if first == '`' && info.contains('`') {
        return None;
    }
    Some(Fence {
        character: first,
        length,
    })
}

fn closes_fence(line: &str, fence: Fence) -> bool {
    let stripped = line
        .strip_prefix("   ")
        .or_else(|| line.strip_prefix("  "))
        .or_else(|| line.strip_prefix(' '))
        .unwrap_or(line);
    if stripped
        .chars()
        .take_while(|ch| *ch == fence.character)
        .count()
        < fence.length
    {
        return false;
    }
    stripped
        .chars()
        .skip_while(|ch| *ch == fence.character)
        .all(char::is_whitespace)
}

fn scan_markdown(markdown: &str) -> (Vec<(String, bool)>, Option<Fence>) {
    let mut scanned = Vec::new();
    let mut fence = None;
    let mut indented = false;
    for line in markdown
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
    {
        if let Some(open) = fence {
            scanned.push((line.to_owned(), true));
            if closes_fence(line, open) {
                fence = None;
            }
            continue;
        }
        if let Some(opening) = opening_fence(line) {
            fence = Some(opening);
            indented = false;
            scanned.push((line.to_owned(), true));
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            indented = true;
            scanned.push((line.to_owned(), true));
            continue;
        }
        scanned.push((line.to_owned(), indented && line.trim().is_empty()));
        if !line.trim().is_empty() {
            indented = false;
        }
    }
    (scanned, fence)
}

fn close_unfinished_fence(markdown: &str) -> String {
    let (_, open) = scan_markdown(markdown);
    let Some(open) = open else {
        return markdown.to_owned();
    };
    format!(
        "{}\n{}",
        markdown.trim_end_matches('\n'),
        open.character.to_string().repeat(open.length)
    )
}

fn escape_wrapper_tags(text: &str) -> String {
    // Escape only case-insensitive details/summary tags, mirroring the narrow
    // generated-wrapper protection rather than HTML-escaping arbitrary copy.
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    while let Some(found) = lower[pos..].find('<') {
        let at = pos + found;
        let after = &lower[at + 1..];
        let rest = after.strip_prefix('/').unwrap_or(after);
        let tag = rest
            .strip_prefix("details")
            .or_else(|| rest.strip_prefix("summary"));
        if let Some(tagrest) = tag {
            if tagrest
                .chars()
                .next()
                .is_none_or(|ch| ch.is_whitespace() || ch == '/' || ch == '>')
            {
                out.push_str(&text[pos..at]);
                out.push_str("&lt;");
                pos = at + 1;
                continue;
            }
        }
        out.push_str(&text[pos..=at]);
        pos = at + 1;
    }
    out.push_str(&text[pos..]);
    out
}

fn escape_wrapper_tags_outside_fences(markdown: &str) -> String {
    scan_markdown(markdown)
        .0
        .into_iter()
        .map(|(line, code)| {
            if code {
                line
            } else {
                escape_wrapper_tags(&line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone)]
struct ToolEntry {
    name: String,
    arguments: String,
    result_text: Option<String>,
    is_error: bool,
    reason: Option<String>,
}

#[derive(Clone)]
enum Segment {
    User(String),
    Assistant { text: String, tool_calls: bool },
    Tool(usize),
}

fn json_arguments(arguments: &str) -> String {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| arguments.to_owned())
}

fn render_entry(segment: &Segment, tools: &[ToolEntry]) -> String {
    match segment {
        Segment::Assistant { text, .. } => {
            let text = escape_wrapper_tags_outside_fences(&close_unfinished_fence(
                &trim_blank_edge_lines(text),
            ));
            format!("**Assistant**\n\n{text}")
        }
        Segment::Tool(index) => {
            let entry = &tools[*index];
            let heading = format!("**Tool: `{}`**", escape_wrapper_tags(&entry.name));
            let arguments = if entry.arguments.is_empty() {
                "(no arguments)".into()
            } else {
                fenced(&json_arguments(&entry.arguments), "json", true)
            };
            let heading_result = if entry.is_error {
                "**Result (error)**"
            } else {
                "**Result**"
            };
            let body = if entry.result_text.is_none() {
                "(no result recorded)".to_owned()
            } else if entry
                .reason
                .as_deref()
                .is_some_and(|reason| !reason.is_empty())
            {
                let mut body = format!(
                    "Error: {}",
                    escape_wrapper_tags(entry.reason.as_deref().unwrap())
                );
                let text = entry.result_text.as_deref().unwrap_or_default();
                if !text.is_empty() {
                    body.push_str(&format!("\n\n{}", fenced(text, "", true)));
                }
                body
            } else {
                let text = entry.result_text.as_deref().unwrap_or_default();
                if text.is_empty() {
                    "(no output)".into()
                } else {
                    fenced(text, "", true)
                }
            };
            format!("{heading}\n\n{arguments}\n\n{heading_result}\n\n{body}")
        }
        Segment::User(_) => unreachable!(),
    }
}

fn collapsible(entries: &[Segment], tools: &[ToolEntry]) -> String {
    let summary = if entries.len() == 1 {
        "1 previous message".into()
    } else {
        format!("{} previous messages", entries.len())
    };
    let body = entries
        .iter()
        .map(|entry| render_entry(entry, tools))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("<details><summary>{summary}</summary>\n\n{body}\n\n</details>")
}

/// Render one complete committed Session log as Markdown. The raw log is
/// authoritative: compaction replacements do not remove earlier messages and
/// inherited history appears once. Ends in exactly one newline.
pub fn format_session_markdown(events: &[Value], source_path: Option<&str>) -> String {
    let title = events
        .iter()
        .rev()
        .find(|event| event.get("type").and_then(Value::as_str) == Some("session/title"))
        .and_then(|event| val(event, &["data", "title"]))
        .and_then(Value::as_str)
        .map(|title| {
            title
                .replace("\r\n", " ")
                .replace(['\r', '\n'], " ")
                .trim()
                .to_owned()
        })
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| UNTITLED_SESSION_MARKDOWN_TITLE.into());
    let mut sections = vec![format!("# {title}")];
    if let Some(path) = source_path.filter(|path| !path.is_empty()) {
        sections.push(format!("Session file:\n\n{}", fenced(path, "text", false)));
    }

    let mut turns: Vec<Vec<Segment>> = Vec::new();
    let mut tool_entries: Vec<ToolEntry> = Vec::new();
    let mut calls: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut current: Option<usize> = None;
    let begin = |turns: &mut Vec<Vec<Segment>>| {
        turns.push(Vec::new());
        turns.len() - 1
    };
    for event in events {
        match event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "turn/start" => {
                current = Some(begin(&mut turns));
            }
            "turn/end" => current = None,
            "user/message" => {
                if event.get("surfaceOp").and_then(Value::as_str) != Some("append")
                    || val(event, &["data", "source", "kind"]).and_then(Value::as_str)
                        != Some("user")
                {
                    continue;
                }
                let text = visible_content(val(event, &["data", "content"]));
                if !text.is_empty() {
                    let idx = current.unwrap_or_else(|| begin(&mut turns));
                    turns[idx].push(Segment::User(text));
                }
            }
            "assistant/message" => {
                if event.get("surfaceOp").and_then(Value::as_str) != Some("append") {
                    continue;
                }
                let text = visible_content(val(event, &["data", "message", "content"]));
                let tool_calls = val(event, &["data", "message", "content"])
                    .and_then(Value::as_array)
                    .is_some_and(|blocks| {
                        blocks.iter().any(|block| {
                            block.get("type").and_then(Value::as_str) == Some("tool-call")
                        })
                    });
                if !trim_blank_edge_lines(&text).is_empty() {
                    let idx = current.unwrap_or_else(|| begin(&mut turns));
                    turns[idx].push(Segment::Assistant { text, tool_calls });
                }
            }
            "tool/call" => {
                let idx = current.unwrap_or_else(|| begin(&mut turns));
                let entry_index = tool_entries.len();
                tool_entries.push(ToolEntry {
                    name: val(event, &["data", "name"])
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    arguments: val(event, &["data", "arguments"])
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    result_text: None,
                    is_error: false,
                    reason: None,
                });
                turns[idx].push(Segment::Tool(entry_index));
                if let Some(call_id) = val(event, &["data", "callId"]).and_then(Value::as_str) {
                    calls.insert(call_id.into(), entry_index);
                }
            }
            "tool/result" => {
                if event.get("surfaceOp").and_then(Value::as_str) != Some("append") {
                    continue;
                }
                let idx = current.unwrap_or_else(|| begin(&mut turns));
                let call_id = val(event, &["data", "message", "toolCallId"])
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let entry_index = calls.get(&call_id).copied().unwrap_or_else(|| {
                    let created = tool_entries.len();
                    tool_entries.push(ToolEntry {
                        name: "unknown".into(),
                        arguments: String::new(),
                        result_text: None,
                        is_error: false,
                        reason: None,
                    });
                    turns[idx].push(Segment::Tool(created));
                    calls.insert(call_id.clone(), created);
                    created
                });
                let entry = &mut tool_entries[entry_index];
                entry.result_text =
                    Some(visible_content(val(event, &["data", "message", "content"])));
                entry.is_error = val(event, &["data", "message", "isError"])
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                entry.reason = val(event, &["data", "error", "reason"])
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            _ => {}
        }
    }
    // Turn-level call links intentionally share the tool vector because every
    // entry carries its complete immutable result after collection.
    for turn in turns.into_iter().filter(|turn| !turn.is_empty()) {
        let final_index = turn.last().and_then(|segment| match segment {
            Segment::Assistant { tool_calls, .. } if !tool_calls => Some(turn.len() - 1),
            _ => None,
        });
        let end = final_index.unwrap_or(turn.len());
        let mut pending = Vec::new();
        for segment in &turn[..end] {
            if let Segment::User(text) = segment {
                if !pending.is_empty() {
                    sections.push(collapsible(&pending, &tool_entries));
                    pending.clear();
                }
                sections.push(quote(text));
            } else {
                pending.push(segment.clone());
            }
        }
        if !pending.is_empty() {
            sections.push(collapsible(&pending, &tool_entries));
        }
        if let Some(index) = final_index {
            if let Segment::Assistant { text, .. } = &turn[index] {
                let final_text = close_unfinished_fence(&trim_blank_edge_lines(text));
                if !final_text.is_empty() {
                    sections.push(final_text);
                }
            }
        }
    }
    format!("{}\n", sections.join("\n\n").trim_end())
}

#[cfg(test)]
mod tests {
    use super::format_session_markdown;
    use serde_json::json;

    #[test]
    fn renders_user_final_and_tool_details() {
        let events = vec![
            json!({"type":"session/title","data":{"title":"Test"}}),
            json!({"type":"turn/start","data":{}}),
            json!({"type":"user/message","surfaceOp":"append","data":{"source":{"kind":"user"},"content":[{"type":"text","text":"hi"}]}}),
            json!({"type":"tool/call","data":{"callId":"1","name":"run","arguments":"{\"a\":1}"}}),
            json!({"type":"tool/result","surfaceOp":"append","data":{"message":{"toolCallId":"1","isError":false,"content":[{"type":"text","text":"ok"}]}}}),
            json!({"type":"assistant/message","surfaceOp":"append","data":{"message":{"content":[{"type":"text","text":"done"}]}}}),
        ];
        let markdown = format_session_markdown(&events, None);
        assert!(markdown.contains("# Test"));
        assert!(markdown.contains("> hi"));
        assert!(markdown.contains("**Tool: `run`**"));
        assert!(markdown.ends_with("done\n"));
    }
}
