//! Fixed-density heuristic token pricing shared by the meter service and the
//! pure context-breakdown projection, so both surfaces price identical content
//! to identical numbers.
//!
//! Native port of `packages/llm/token-meter/src/estimate.ts`. The fold inputs
//! here are `serde_json::Value` messages and blocks — the exact durable JSON
//! the TypeScript estimator prices with `JSON.stringify`, so no typed
//! round-trip can reorder or drop a key before pricing.
//!
//! Oracle-exact edge cases:
//! - JavaScript string `.length` counts UTF-16 code units, not bytes; every
//!   length feed in this module uses [`js_len`] so non-ASCII text prices
//!   identically to the oracle.
//! - `estimateStructuralBlock` strips the `offloaded` mark from image blocks
//!   before pricing the JSON reference; offload marks do not change the
//!   reference-only heuristic.
//! - `estimateSystemMessage` prices trimmed text blocks joined by blank-line
//!   separators with no per-block overhead, prices non-text blocks as their
//!   JSON serialization, and returns 0 for empty content ("no system
//!   prompt").
//! - `estimateToolsTokens` returns 0 when the envelope is absent or its tool
//!   list is empty.

use serde_json::Value;

/// Fixed text-density estimate used until exact tokenization is needed.
pub const CHARS_PER_TOKEN: u64 = 4;
/// Per-block structural overhead for JSON framing and type tags.
pub const BLOCK_OVERHEAD: u64 = 4;
/// Role-field framing overhead added to every priced message.
pub const ROLE_OVERHEAD: u64 = 4;

/// JavaScript `string.length`: UTF-16 code units, not bytes.
pub fn js_len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}

fn text_tokens(text: &str) -> u64 {
    ceil_div(js_len(text), CHARS_PER_TOKEN)
}

/// Compact JSON serialization standing in for `JSON.stringify`.
///
/// `serde_json` emits the same minimal layout (no insignificant whitespace,
/// no non-ASCII escaping) and the workspace-wide `preserve_order` feature
/// keeps object keys in insertion order the way JavaScript objects do.
fn stringify(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn stringify_len(value: &Value) -> u64 {
    js_len(&stringify(value))
}

/// Structural JSON price of one block outside the typed pricing arms: the
/// fixed heuristic for merge-extended blocks and for image references, whose
/// request price is route-owned rather than fixed. Image offload marks do not
/// change this reference-only heuristic; route pricing owns their
/// placeholders.
pub fn estimate_structural_block(block: &Value) -> u64 {
    if block.get("type").and_then(Value::as_str) == Some("image") {
        let mut reference = block.clone();
        if let Some(object) = reference.as_object_mut() {
            object.remove("offloaded");
        }
        return BLOCK_OVERHEAD + ceil_div(stringify_len(&reference), CHARS_PER_TOKEN);
    }
    BLOCK_OVERHEAD + ceil_div(stringify_len(block), CHARS_PER_TOKEN)
}

/// Price one content block under the fixed density heuristic.
pub fn estimate_block(block: &Value) -> u64 {
    match block.get("type").and_then(Value::as_str) {
        Some("text") | Some("reasoning") => {
            let text = block.get("text").and_then(Value::as_str).unwrap_or("");
            text_tokens(text) + BLOCK_OVERHEAD
        }
        Some("tool-call") => {
            let name = block.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = block.get("arguments").and_then(Value::as_str).unwrap_or("");
            text_tokens(name) + text_tokens(arguments) + BLOCK_OVERHEAD
        }
        // ContentBlockMap is merge-extensible; unknown blocks (and image
        // references, whose request price is route-owned) retain a
        // conservative structural JSON price under the fixed heuristic.
        _ => estimate_structural_block(block),
    }
}

/// Price content blocks recursively under the fixed density heuristic.
pub fn estimate_content(blocks: &[Value]) -> u64 {
    blocks.iter().map(estimate_block).sum()
}

/// Price the rendered system prompt: the `system/message` surface node's
/// text. Adapters serialize the prompt as a plain string — a system-role
/// message or the request's system field — not as a typed content block, so
/// the price is text density plus blank-line separators and role framing with
/// no per-block overhead. Returns 0 for empty content ("no system prompt").
pub fn estimate_system_message(message: &Value) -> u64 {
    let mut characters: u64 = 0;
    let empty = Vec::new();
    let blocks = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    for block in blocks {
        let text = if block.get("type").and_then(Value::as_str) == Some("text") {
            block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned()
        } else {
            stringify(block)
        };
        let length = js_len(&text);
        if length == 0 {
            continue;
        }
        if characters > 0 {
            characters += 2;
        }
        characters += length;
    }
    if characters == 0 {
        0
    } else {
        ceil_div(characters, CHARS_PER_TOKEN) + ROLE_OVERHEAD
    }
}

/// Heuristically price one model-visible message: content and role-framing
/// tokens under the fixed heuristic; a system-role message prices as
/// [`estimate_system_message`].
pub fn estimate_message(message: &Value) -> u64 {
    if message.get("role").and_then(Value::as_str) == Some("system") {
        return estimate_system_message(message);
    }
    let empty = Vec::new();
    let blocks = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    estimate_content(blocks) + ROLE_OVERHEAD
}

/// Price the tool-schema part of a canonical request envelope — the
/// envelope's only priced field, since the system prompt is a surface node.
/// Returns 0 when the header is absent or its tool list is empty.
///
/// The oracle prices `canonicalHeader(header)`, but canonicalization only
/// drops empty or absent tool lists — exactly the inputs this function
/// already prices to zero — so reading the raw header is observationally
/// identical.
pub fn estimate_tools_schema_value(tools: &Value) -> u64 {
    let Some(list) = tools.as_array() else {
        return 0;
    };
    if list.is_empty() {
        return 0;
    }
    ceil_div(stringify_len(tools), CHARS_PER_TOKEN) + BLOCK_OVERHEAD
}

pub fn estimate_tools_tokens(header: Option<&Value>) -> u64 {
    let tools = header.and_then(|header| header.get("tools"));
    let Some(tools) = tools else {
        return 0;
    };
    estimate_tools_schema_value(tools)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn prices_every_content_block_shape_under_the_fixed_heuristic() {
        assert_eq!(
            estimate_content(&[json!({ "type": "text", "text": "abcd" })]),
            5
        );
        assert_eq!(
            estimate_content(&[json!({ "type": "reasoning", "text": "abcdefgh" })]),
            6
        );
        assert_eq!(
            estimate_content(&[
                json!({ "type": "tool-call", "id": "c", "name": "bash", "arguments": "{\"a\":1}" })
            ]),
            7
        );
        let unknown = json!({ "type": "mystery", "payload": "abc" });
        let expected = 4 + (stringify_len(&unknown) + 3) / 4;
        assert_eq!(estimate_content(&[unknown]), expected);
    }

    #[test]
    fn utf16_length_counts_code_units_not_bytes() {
        // 'é' is one UTF-16 unit but two UTF-8 bytes; the oracle prices UTF-16.
        assert_eq!(js_len("é"), 1);
        assert_eq!(js_len("abcd"), 4);
        // An astral character counts as two UTF-16 code units, like JS.
        assert_eq!(js_len("😀"), 2);
    }

    #[test]
    fn image_blocks_price_without_the_offloaded_mark() {
        let plain = json!({ "type": "image", "attachment": { "attachmentId": "a" } });
        let offloaded =
            json!({ "type": "image", "attachment": { "attachmentId": "a" }, "offloaded": true });
        assert_eq!(estimate_block(&plain), estimate_block(&offloaded));
        let expected = 4 + (stringify_len(&plain) + 3) / 4;
        assert_eq!(estimate_block(&plain), expected);
    }

    #[test]
    fn system_message_pricing_edge_cases() {
        let system = |content: Vec<Value>| json!({ "role": "system", "content": content, "source": { "kind": "system-prompt" } });
        assert_eq!(estimate_system_message(&system(vec![])), 0);
        assert_eq!(
            estimate_system_message(&system(vec![json!({ "type": "text", "text": " \n " })])),
            0
        );
        assert_eq!(
            estimate_system_message(&system(vec![json!({ "type": "text", "text": "abcdefgh" })])),
            6
        );
        // Two text blocks join with a blank-line separator (2 characters).
        let joined = system(vec![
            json!({ "type": "text", "text": " abcd " }),
            json!({ "type": "text", "text": "efgh" }),
        ]);
        let reference = system(vec![json!({ "type": "text", "text": "abcd\n\nefgh" })]);
        assert_eq!(
            estimate_system_message(&joined),
            estimate_system_message(&reference)
        );
        // estimateMessage routes the system role to the same figure.
        assert_eq!(
            estimate_message(&system(vec![json!({ "type": "text", "text": "abcdefgh" })])),
            6
        );
        // A non-text block in a system message keeps a conservative JSON price.
        let image = json!({ "type": "image", "attachment": { "attachmentId": "a" } });
        let mixed = system(vec![
            json!({ "type": "text", "text": "abcd" }),
            image.clone(),
        ]);
        let characters = 4 + 2 + stringify_len(&image);
        assert_eq!(
            estimate_system_message(&mixed),
            characters.div_ceil(CHARS_PER_TOKEN) + ROLE_OVERHEAD
        );
    }

    #[test]
    fn non_system_messages_add_block_and_role_overhead() {
        let user = json!({
            "role": "user",
            "content": [{ "type": "text", "text": "abcd" }],
            "source": { "kind": "user" },
        });
        // 1 text + 4 block + 4 role.
        assert_eq!(estimate_message(&user), 9);
    }

    #[test]
    fn tools_price_to_zero_when_absent_or_empty() {
        assert_eq!(estimate_tools_tokens(None), 0);
        assert_eq!(estimate_tools_tokens(Some(&json!({ "config": {} }))), 0);
        assert_eq!(
            estimate_tools_tokens(Some(&json!({ "config": {}, "tools": [] }))),
            0
        );
        let tools = json!([{
            "name": "bash",
            "description": "run a command",
            "parameters": { "type": "object", "properties": {} },
        }]);
        let header = json!({ "config": {}, "tools": tools.clone() });
        assert_eq!(
            estimate_tools_tokens(Some(&header)),
            stringify_len(&tools).div_ceil(CHARS_PER_TOKEN) + BLOCK_OVERHEAD
        );
    }
}
