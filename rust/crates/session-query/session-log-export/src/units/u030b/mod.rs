//! Session log export to Markdown, JSON, and JSONL formats.
//!
//! Ported from `packages/session-query/session-log-export/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ExportFormat {
    Markdown,
    Json,
    Jsonl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ExportableEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
}

pub fn export_session_log(
    session_id: &str,
    title: Option<&str>,
    events: &[ExportableEvent],
    format: ExportFormat,
) -> Result<String, String> {
    match format {
        ExportFormat::Json => serde_json::to_string_pretty(&dsh_prelude::serde_json::json!({
            "sessionId": session_id,
            "title": title,
            "events": events,
        }))
        .map_err(|e| e.to_string()),
        ExportFormat::Jsonl => {
            let mut out = String::new();
            for ev in events {
                let line = serde_json::to_string(ev).map_err(|e| e.to_string())?;
                out.push_str(&line);
                out.push('\n');
            }
            Ok(out)
        }
        ExportFormat::Markdown => {
            let mut md = format!("# {}\n\n", title.unwrap_or(session_id));
            for ev in events {
                match ev.kind.as_str() {
                    "message/user" => {
                        let text = ev.data.get("content").and_then(Value::as_str).unwrap_or("");
                        md.push_str(&format!("## User (#{})\n\n{}\n\n", ev.seq, text));
                    }
                    "message/assistant" => {
                        let text = ev.data.get("content").and_then(Value::as_str).unwrap_or("");
                        md.push_str(&format!("## Assistant (#{})\n\n{}\n\n", ev.seq, text));
                    }
                    "tool/call" => {
                        let name = ev
                            .data
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        md.push_str(&format!("- Tool call `{name}` (#{})\n", ev.seq));
                    }
                    _ => {}
                }
            }
            Ok(md)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn exports_markdown_and_jsonl() {
        let evs = vec![ExportableEvent {
            kind: "message/user".into(),
            seq: 0,
            time: 1,
            data: json!({ "content": "Hello" }),
        }];
        let md = export_session_log("s1", Some("Demo"), &evs, ExportFormat::Markdown).unwrap();
        assert!(md.contains("# Demo"));
        assert!(md.contains("Hello"));
        let jsonl = export_session_log("s1", None, &evs, ExportFormat::Jsonl).unwrap();
        assert_eq!(jsonl.lines().count(), 1);
    }
}
