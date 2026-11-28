//! Assistant-output collection and final textual answer extraction.

use super::types::AssistantOutputBlock;
use serde_json::Value;

/// Append stream blocks in order and derive visible text/tool invocations.
pub fn collect_assistant_output(blocks: &[Value]) -> Vec<AssistantOutputBlock> {
    blocks
        .iter()
        .map(|block| {
            let kind = block
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            AssistantOutputBlock {
                kind: kind.clone(),
                text: block.get("text").and_then(Value::as_str).map(str::to_owned),
                name: block.get("name").and_then(Value::as_str).map(str::to_owned),
                arguments: block
                    .get("arguments")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                data: block.clone(),
            }
        })
        .collect()
}

/// Concatenate text blocks only; reasoning is never assistant-visible output.
pub fn assistant_text(blocks: &[AssistantOutputBlock]) -> String {
    blocks
        .iter()
        .filter(|block| block.kind == "text")
        .filter_map(|block| block.text.clone())
        .collect()
}
