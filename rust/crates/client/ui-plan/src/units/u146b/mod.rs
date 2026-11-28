//! Immutable plan previews derived from logged tool calls.

pub mod behavior;
pub mod copy;
pub mod plain_text;
pub mod plugin;
pub mod resource;
mod view;
pub use view::*;

use dsh_prelude::serde_json::{self, Value};

const PREFIX: &str = "dsh-resource://plan/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub call_id: String,
    pub title: String,
    pub markdown: String,
}

pub fn submitted_plan(kind: &str, data: &Value) -> Option<Plan> {
    if data.get("name")?.as_str()? != "exit_plan_mode" {
        return None;
    }
    let (id, args) = match kind {
        "tool/call" => (
            data.get("callId")?.as_str()?,
            serde_json::from_str(data.get("arguments")?.as_str()?).ok()?,
        ),
        "tool/ptc-dispatch-start" | "tool/ptc-dispatch" => (
            data.get("subCallId")?.as_str()?,
            data.get("arguments")?.clone(),
        ),
        _ => return None,
    };
    if id.is_empty() {
        return None;
    }
    let markdown = args.get("plan")?.as_str()?;
    let text = markdown.trim().strip_prefix('#')?;
    if !text.starts_with(char::is_whitespace) {
        return None;
    }
    let title = text.trim_start().split(['\r', '\n']).next()?;
    if title.is_empty() {
        return None;
    }
    Some(Plan {
        call_id: id.into(),
        title: title.into(),
        markdown: markdown.into(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentMode {
    OneShot,
    Continuable,
    Unknown,
}

impl SubagentMode {
    fn encode(self) -> &'static str {
        match self {
            Self::OneShot => "one-shot",
            Self::Continuable => "continuable",
            Self::Unknown => "unknown",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "one-shot" => Self::OneShot,
            "continuable" => Self::Continuable,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Session {
    Main(String),
    Subagent {
        parent_id: String,
        child_id: String,
        mode: SubagentMode,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub session: Session,
    pub call_id: String,
}

impl Address {
    pub fn encode(&self) -> String {
        let components = match &self.session {
            Session::Main(id) => vec![id.as_str(), &self.call_id],
            Session::Subagent {
                parent_id,
                child_id,
                mode,
            } => vec![
                "subagent",
                parent_id,
                child_id,
                mode.encode(),
                &self.call_id,
            ],
        };
        format!(
            "{PREFIX}{}",
            components
                .into_iter()
                .map(encode_component)
                .collect::<Vec<_>>()
                .join("/")
        )
    }

    pub fn parse(address: &str) -> Option<Self> {
        let encoded = address.strip_prefix(PREFIX)?;
        if encoded.contains(['?', '#']) {
            return None;
        }
        let mut components: Vec<_> = encoded.split('/').map(decode).collect::<Option<_>>()?;
        if components.iter().any(String::is_empty) {
            return None;
        }
        let call_id = components.pop()?;
        let session = match components.as_slice() {
            [id] => Session::Main(id.clone()),
            [prefix, parent_id, child_id, mode] if prefix == "subagent" => Session::Subagent {
                parent_id: parent_id.clone(),
                child_id: child_id.clone(),
                mode: SubagentMode::parse(mode)?,
            },
            _ => return None,
        };
        Some(Self { session, call_id })
    }
}

pub(crate) fn encode_component(part: &str) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for byte in part.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            result.push(char::from(byte));
        } else {
            write!(result, "%{byte:02X}").expect("string formatting is infallible");
        }
    }
    result
}

fn decode(part: &str) -> Option<String> {
    let mut bytes = part.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((hi * 16 + lo) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

#[derive(Clone, Debug)]
pub struct Record {
    pub seq: u64,
    pub kind: String,
    pub data: Value,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Search {
    Found(Plan),
    Earlier { through_seq: u64, before_seq: u64 },
    NotFound,
}

pub fn search_page(
    target: &Address,
    records: &[Record],
    has_more: bool,
    through_seq: u64,
) -> Search {
    for event in records {
        if let Some(plan) = submitted_plan(&event.kind, &event.data)
            && plan.call_id == target.call_id
        {
            return Search::Found(plan);
        }
    }
    if has_more && let Some(first) = records.first() {
        return Search::Earlier {
            through_seq,
            before_seq: first.seq,
        };
    }
    Search::NotFound
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn decode_saved_plan_identity_without_retaining_any_plan_text() {
        let target = Address {
            session: Session::Subagent {
                parent_id: "parent/slash".into(),
                child_id: "子".into(),
                mode: SubagentMode::OneShot,
            },
            call_id: "tool#1".into(),
        };
        assert_eq!(
            target.encode(),
            "dsh-resource://plan/subagent/parent%2Fslash/%E5%AD%90/one-shot/tool%231"
        );
        assert_eq!(Address::parse(&target.encode()), Some(target));
        assert!(Address::parse("dsh-resource://plan/id/%FF").is_none());
    }

    #[test]
    fn search_preserves_the_log_cut_and_matches_exactly_one_invocation() {
        let target = Address {
            session: Session::Main("session".into()),
            call_id: "target".into(),
        };
        let other = Record {
            seq: 7,
            kind: "tool/call".into(),
            data: json!({
                "name":"exit_plan_mode", "callId":"other", "arguments":r##"{"plan":"# Other"}"##,
            }),
        };
        assert_eq!(
            search_page(&target, &[other], true, 10),
            Search::Earlier {
                through_seq: 10,
                before_seq: 7
            }
        );
        let event = Record {
            seq: 4,
            kind: "tool/ptc-dispatch-start".into(),
            data: json!({
                "name":"exit_plan_mode", "subCallId":"target", "arguments":{"plan":"# Task\n\nDo it."},
            }),
        };
        assert_eq!(
            search_page(&target, &[event], false, 10),
            Search::Found(Plan {
                call_id: "target".into(),
                title: "Task".into(),
                markdown: "# Task\n\nDo it.".into(),
            })
        );
        assert_eq!(search_page(&target, &[], true, 10), Search::NotFound);
    }
}
