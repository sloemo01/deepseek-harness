//! Message quotes: structured references to prior session messages and inline formatting.
//!
//! Ported from `packages/session/message-quotes/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MessageQuote {
    pub session_id: String,
    pub seq: u64,
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_offset: Option<usize>,
}

pub fn format_message_quote(quote: &MessageQuote) -> String {
    let body = quote
        .excerpt
        .lines()
        .map(|l| format!("> {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "[quote session={} seq={}]\n{}",
        quote.session_id, quote.seq, body
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_multiline_message_quote() {
        let q = MessageQuote {
            session_id: "s1".into(),
            seq: 4,
            excerpt: "line 1\nline 2".into(),
            start_offset: None,
            end_offset: None,
        };
        let rendered = format_message_quote(&q);
        assert!(rendered.contains("> line 1\n> line 2"));
    }
}
