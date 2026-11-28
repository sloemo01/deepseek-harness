//! User-text matching rules: original-text Session references and whitespace
//! display replacements. Coordinates are UTF-16 code units, the oracle contract.

use std::sync::Arc;

use dsh_prelude::serde_json::{Value, json};

use crate::units::u117a::draft::utf16_slice;
use crate::units::u117a::user_text_document::{UserTextNode, UserTextRule};

fn replacement(text: &str, start: usize, end: usize, display: &str) -> Option<UserTextNode> {
    Some(UserTextNode {
        id: "text".into(),
        start,
        end,
        data: json!({
            "text": utf16_slice(text, start, end)?,
            "display": display,
        }),
    })
}

fn fact_bool(value: Option<Value>) -> bool {
    value.and_then(|value| value.as_bool()).unwrap_or(false)
}

fn fact_strings(value: Option<Value>) -> Vec<String> {
    value
        .as_ref()
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// JavaScript `WhiteSpace`/`LineTerminator` membership used by `\s`.
fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn utf16_chars(text: &str) -> impl Iterator<Item = (usize, usize, char)> + '_ {
    text.char_indices().scan(0usize, |utf16, (byte, ch)| {
        let start = *utf16;
        *utf16 += ch.len_utf16();
        Some((start, byte, ch))
    })
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn whitespace_run_from(text: &str, byte_start: usize) -> usize {
    let mut end = byte_start;
    for (byte, ch) in text[byte_start..].char_indices() {
        if !is_js_whitespace(ch) {
            break;
        }
        end = byte_start + byte + ch.len_utf8();
    }
    end
}

fn utf16_at_byte(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

fn whitespace_before(text: &str, byte: usize) -> bool {
    text[..byte]
        .chars()
        .next_back()
        .is_some_and(is_js_whitespace)
}

/// Offer the next whitespace run whose display collapses to one space.
pub fn collapse_whitespace_rule() -> Arc<UserTextRule> {
    Arc::new(UserTextRule::new(
        "text.collapse-whitespace",
        1010,
        |text, from, context| {
            if !fact_bool(context.read("collapseWhitespace")) {
                return Ok(None);
            }
            let mut search_from = from;
            loop {
                let mut found: Option<(usize, usize, usize)> = None;
                for (start, byte, ch) in utf16_chars(text) {
                    if start < search_from || !is_js_whitespace(ch) {
                        continue;
                    }
                    let byte_end = whitespace_run_from(text, byte);
                    let end = utf16_at_byte(text, byte_end);
                    found = Some((start, byte, end));
                    break;
                }
                let Some((start, byte, end)) = found else {
                    return Ok(None);
                };
                // A cursor inside an already matched run does not create a
                // new original run; regex iteration resumes after that run.
                if whitespace_before(text, byte) {
                    search_from = end;
                    continue;
                }
                let raw = utf16_slice(text, start, end).unwrap_or_default();
                if raw != " " {
                    return Ok(replacement(text, start, end, " "));
                }
                search_from = end;
            }
        },
    ))
}

/// Offer original document-edge whitespace, winning same-start collisions
/// with collapse through its lower order.
pub fn trim_whitespace_rule() -> Arc<UserTextRule> {
    Arc::new(UserTextRule::new(
        "text.trim-whitespace",
        1000,
        |text, from, context| {
            if !fact_bool(context.read("trimWhitespace")) {
                return Ok(None);
            }
            if from == 0 {
                let mut end_byte = 0usize;
                for (byte, ch) in text.char_indices() {
                    if !is_js_whitespace(ch) {
                        break;
                    }
                    end_byte = byte + ch.len_utf8();
                }
                if end_byte > 0 {
                    return Ok(replacement(text, 0, utf16_at_byte(text, end_byte), ""));
                }
            }
            let mut start_byte = text.len();
            while start_byte > 0 {
                let Some((previous_byte, ch)) = text[..start_byte].char_indices().next_back()
                else {
                    break;
                };
                if !is_js_whitespace(ch) {
                    break;
                }
                start_byte = previous_byte;
            }
            let start = utf16_at_byte(text, start_byte);
            if start == utf16_len(text) || start < from {
                return Ok(None);
            }
            Ok(replacement(text, start, utf16_len(text), ""))
        },
    ))
}

fn wire_session_at(text: &str, start_utf16: usize, byte_start: usize) -> Option<(usize, String)> {
    let rest = &text[byte_start..];
    if !rest.starts_with("@[") {
        return None;
    }
    let label_start = 2;
    let mut label_end = None;
    for (index, ch) in rest[label_start..].char_indices() {
        if ch == ']' || ch == '\n' {
            label_end = Some(label_start + index);
            break;
        }
    }
    let label_end = label_end?;
    if label_end == label_start || !rest[label_end..].starts_with("](dsh-session:") {
        return None;
    }
    let target_start = label_end + "](dsh-session:".len();
    let mut target_len = 0usize;
    for ch in rest[target_start..].chars() {
        if ch == ')' {
            break;
        }
        if ch.is_whitespace() {
            return None;
        }
        target_len += ch.len_utf8();
    }
    let close = target_start + target_len;
    if target_len == 0 || rest.as_bytes().get(close) != Some(&b')') {
        return None;
    }
    let total_bytes = close + 1;
    let end = start_utf16 + utf16_len(&rest[..total_bytes]);
    Some((end, rest[label_start..label_end].to_owned()))
}

/// Find the nearest Session reference; bare labels read Facts only at a
/// non-wire `@` position and the longest label wins at one start.
pub fn session_reference_rule() -> Arc<UserTextRule> {
    Arc::new(UserTextRule::new("session", 10, |text, from, context| {
        let mut labels: Option<Vec<String>> = None;
        for (start, byte, ch) in utf16_chars(text) {
            if ch != '@' || start < from {
                continue;
            }
            if let Some((end, label)) = wire_session_at(text, start, byte) {
                return Ok(Some(UserTextNode {
                    id: "session".into(),
                    start,
                    end,
                    data: json!({ "label": label }),
                }));
            }
            if labels.is_none() {
                labels = Some(fact_strings(context.read("sessionLabels")));
            }
            let mut best: Option<(usize, String)> = None;
            for label in labels.as_ref().expect("labels read once") {
                if label.is_empty() {
                    continue;
                }
                let byte_after_at = byte + '@'.len_utf8();
                if !text[byte_after_at..].starts_with(label) {
                    continue;
                }
                let end = start + 1 + utf16_len(label);
                if best.as_ref().is_none_or(|(best_end, _)| end > *best_end) {
                    best = Some((end, label.clone()));
                }
            }
            if let Some((end, label)) = best {
                return Ok(Some(UserTextNode {
                    id: "session".into(),
                    start,
                    end,
                    data: json!({ "label": label }),
                }));
            }
        }
        Ok(None)
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::units::u117a::user_text_document::{UserTextDocument, UserTextDocumentInput};

    use super::*;

    fn evaluate(
        text: &str,
        facts: BTreeMap<String, Value>,
        rules: Vec<Arc<UserTextRule>>,
    ) -> Vec<UserTextNode> {
        let mut rules = rules;
        rules.sort_by_key(|rule| rule.order);
        let mut document = UserTextDocument::default();
        document
            .evaluate(
                &UserTextDocumentInput {
                    text: text.into(),
                    facts,
                },
                &rules,
            )
            .expect("rules evaluate")
    }

    fn visible(nodes: &[UserTextNode]) -> String {
        nodes
            .iter()
            .map(|node| {
                if node.id == "text" {
                    node.data
                        .get("display")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| {
                            node.data
                                .get("text")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        })
                        .unwrap_or_default()
                } else {
                    format!("[{}]", node.id)
                }
            })
            .collect::<String>()
    }

    #[test]
    fn whitespace_edge_collision_matches_oracle() {
        let text = " \tA\n  B \r";
        let facts = BTreeMap::from([
            ("collapseWhitespace".into(), Value::Bool(true)),
            ("trimWhitespace".into(), Value::Bool(true)),
        ]);
        let nodes = evaluate(
            text,
            facts,
            vec![collapse_whitespace_rule(), trim_whitespace_rule()],
        );
        assert_eq!(
            nodes,
            vec![
                UserTextNode {
                    id: "text".into(),
                    start: 0,
                    end: 2,
                    data: json!({"text":" \t","display":""})
                },
                UserTextNode {
                    id: "text".into(),
                    start: 2,
                    end: 3,
                    data: json!({"text":"A"})
                },
                UserTextNode {
                    id: "text".into(),
                    start: 3,
                    end: 6,
                    data: json!({"text":"\n  ","display":" "})
                },
                UserTextNode {
                    id: "text".into(),
                    start: 6,
                    end: 7,
                    data: json!({"text":"B"})
                },
                UserTextNode {
                    id: "text".into(),
                    start: 7,
                    end: 9,
                    data: json!({"text":" \r","display":""})
                },
            ]
        );
        assert_eq!(visible(&nodes), "A B");
    }

    #[test]
    fn whitespace_switches_missing_leave_original() {
        let text = "  原文\r\n\t🙂e\u{0301}  ";
        let nodes = evaluate(
            text,
            BTreeMap::new(),
            vec![collapse_whitespace_rule(), trim_whitespace_rule()],
        );
        assert_eq!(visible(&nodes), text);
    }

    #[test]
    fn session_wire_and_longest_bare_label_match() {
        let facts = BTreeMap::from([("sessionLabels".into(), json!(["types", "types/react"]))]);
        let nodes = evaluate(
            "see @[two  words](dsh-session:x) and @types/react",
            facts,
            vec![session_reference_rule()],
        );
        let sessions: Vec<_> = nodes.iter().filter(|node| node.id == "session").collect();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].data["label"], "two  words");
        assert_eq!(sessions[1].data["label"], "types/react");
    }

    #[test]
    fn session_positions_are_utf16() {
        let facts = BTreeMap::from([("sessionLabels".into(), json!(["会话一"]))]);
        let nodes = evaluate("🙂 @会话一", facts, vec![session_reference_rule()]);
        let session = nodes
            .iter()
            .find(|node| node.id == "session")
            .expect("session");
        assert_eq!((session.start, session.end), (3, 7));
    }

    #[test]
    fn single_spaces_are_not_collapsed() {
        let facts = BTreeMap::from([("collapseWhitespace".into(), Value::Bool(true))]);
        let nodes = evaluate("a b  c", facts, vec![collapse_whitespace_rule()]);
        assert_eq!(visible(&nodes), "a b c");
    }
}
