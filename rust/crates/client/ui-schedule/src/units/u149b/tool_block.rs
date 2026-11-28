//! Narrow cross-lane facade for the Tool call blocks the schedule card reads.
//!
//! The oracle imports `ToolCallViewProps['block']` type-only from
//! `@deepseek-ai/dsh-client-ui-tool`: a running call (`preparing`/`start`
//! phases) or a settled `tool-result` node. The native ui-tool lane owns the
//! full projection; this facade carries exactly the fields
//! `schedule-create-card.ts` and `schedule-turn.ts` read, so the card logic is
//! verbatim while the conversation engine integration is owned elsewhere.
//! When the ui-tool lane lands its shared block types, these aliases are the
//! single adaptation point.

/// Content block of a settled tool result, narrowed from wire JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum ResultContent {
    /// One text payload.
    Text(String),
    /// Any non-text block; the card never reads its payload.
    Other,
}

/// The call-time head paired with a settled result: wire name and raw arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct CallHead {
    /// Wire Tool name.
    pub name: String,
    /// Raw model argument text of the call.
    pub args_raw: String,
}

/// One Tool call block as the card receives it: a running call or a settled result.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolBlock {
    /// A call still preparing: it carries no arguments yet.
    Preparing,
    /// A started call streaming or finished streaming its arguments.
    Started {
        /// Raw argument text as streamed so far.
        args_raw: String,
    },
    /// A settled Tool result; its call-time arguments live on the paired call.
    Settled(ToolResultBlock),
}

/// A settled `tool-result` node, the fields the schedule card and the Turn
/// accumulator read.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResultBlock {
    /// Event sequence of the settlement.
    pub seq: u64,
    /// Event time of the settlement.
    pub time: i64,
    /// The call this result settles.
    pub call_id: String,
    /// Wire Tool name.
    pub name: String,
    /// Paired call head, absent when the log entry lost it.
    pub call: Option<CallHead>,
    /// Event sequence of the call (the oracle's `callTime`).
    pub call_time: u64,
    /// Result content blocks.
    pub content: Vec<ResultContent>,
    /// Whether the result is an error.
    pub is_error: bool,
}

impl ToolBlock {
    /// Raw argument text the card may read for a pending title: the paired
    /// call's arguments of a settled result, a started call's own streamed
    /// text, or nothing for a call still preparing.
    pub fn args_raw(&self) -> &str {
        match self {
            Self::Preparing => "",
            Self::Started { args_raw } => args_raw,
            Self::Settled(result) => result
                .call
                .as_ref()
                .map(|call| call.args_raw.as_str())
                .unwrap_or(""),
        }
    }
}

impl ToolResultBlock {
    /// Concatenated text of a settled result, or `None` when it is not exactly
    /// one non-empty text block.
    pub fn result_text(&self) -> Option<&str> {
        if self.content.len() != 1 {
            return None;
        }
        match &self.content[0] {
            ResultContent::Text(text) if !text.is_empty() => Some(text.as_str()),
            _ => None,
        }
    }
}

/// Narrow one wire content block (`{ type: 'text', text }` or anything else)
/// into the facade representation.
pub fn narrow_content_block(value: &serde_json::Value) -> ResultContent {
    if value.get("type").and_then(|kind| kind.as_str()) == Some("text")
        && let Some(text) = value.get("text").and_then(|text| text.as_str())
    {
        return ResultContent::Text(text.to_owned());
    }
    ResultContent::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_text_requires_exactly_one_nonempty_text_block() {
        let mut result = ToolResultBlock {
            seq: 1,
            time: 1,
            call_id: "c".into(),
            name: "schedule_create".into(),
            call: None,
            call_time: 0,
            content: vec![ResultContent::Text("x".into())],
            is_error: false,
        };
        assert_eq!(result.result_text(), Some("x"));
        result.content = vec![ResultContent::Text(String::new())];
        assert_eq!(result.result_text(), None);
        result.content = vec![ResultContent::Text("x".into()), ResultContent::Other];
        assert_eq!(result.result_text(), None);
        result.content = vec![];
        assert_eq!(result.result_text(), None);
    }

    #[test]
    fn args_raw_prefers_paired_call_for_settled_results() {
        let settled = ToolBlock::Settled(ToolResultBlock {
            seq: 1,
            time: 1,
            call_id: "c".into(),
            name: "n".into(),
            call: Some(CallHead {
                name: "n".into(),
                args_raw: "{\"a\":1}".into(),
            }),
            call_time: 0,
            content: vec![],
            is_error: false,
        });
        assert_eq!(settled.args_raw(), "{\"a\":1}");
        let started = ToolBlock::Started {
            args_raw: "{\"a\":".into(),
        };
        assert_eq!(started.args_raw(), "{\"a\":");
        assert_eq!(ToolBlock::Preparing.args_raw(), "");
    }
}
