//! Chat-owned approval detail resolving a correlated Tool call's command.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u115a::model::{ChatNode, ChatNodeData, ToolCallBlock};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalToolCall {
    pub call_id: String,
    pub name: String,
    pub args_raw: String,
}

/// Extract the command line from a correlated Tool call: a shell `command`, or
/// the text `terminal_send` types into a terminal. Absent, empty, malformed, or
/// unrelated arguments produce no command.
pub fn command_of(call: Option<&ApprovalToolCall>) -> Option<String> {
    let call = call?;
    let args: Value = dsh_prelude::serde_json::from_str(&call.args_raw).ok()?;
    let object = args.as_object()?;
    let key = if call.name == "terminal_send" {
        "text"
    } else {
        "command"
    };
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|command| !command.is_empty())
        .map(str::to_owned)
}

/// Resolve the command of the Chat Tool node correlated with an approval.
/// Only dispatched (`phase: start`) roots are eligible; preparing and settled
/// roots never render approval command text.
pub fn approval_command(nodes: &[ChatNode], call_id: &str) -> Option<String> {
    for node in nodes {
        let ChatNodeData::ToolCall(data) = &node.data else {
            continue;
        };
        let ToolCallBlock::Start(root) = &data.root else {
            continue;
        };
        if root.head.call_id == call_id {
            return command_of(Some(&ApprovalToolCall {
                call_id: root.head.call_id.clone(),
                name: root.head.name.clone(),
                args_raw: root.args_raw.clone(),
            }));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, raw: &str) -> ApprovalToolCall {
        ApprovalToolCall {
            call_id: "c1".into(),
            name: name.into(),
            args_raw: raw.into(),
        }
    }

    #[test]
    fn command_of_accepts_only_non_empty_string_command_from_valid_json() {
        assert_eq!(command_of(None), None);
        assert_eq!(command_of(Some(&call("bash", "{"))), None);
        assert_eq!(command_of(Some(&call("bash", "{}"))), None);
        assert_eq!(command_of(Some(&call("bash", "{\"command\":42}"))), None);
        assert_eq!(command_of(Some(&call("bash", "{\"command\":\"\"}"))), None);
        assert_eq!(
            command_of(Some(&call("bash", "{\"command\":\"pnpm test\"}"))).as_deref(),
            Some("pnpm test")
        );
    }

    #[test]
    fn terminal_send_reads_typed_text_not_write_text() {
        assert_eq!(
            command_of(Some(&call(
                "terminal_send",
                "{\"sessionId\":\"pty-1\",\"text\":\"pnpm run dev\"}"
            )))
            .as_deref(),
            Some("pnpm run dev")
        );
        assert_eq!(
            command_of(Some(&call(
                "terminal_send",
                "{\"sessionId\":\"pty-1\",\"text\":\"\",\"submit\":true}"
            ))),
            None
        );
        assert_eq!(
            command_of(Some(&call(
                "write",
                "{\"path\":\"notes.md\",\"text\":\"draft\"}"
            ))),
            None
        );
    }
}
