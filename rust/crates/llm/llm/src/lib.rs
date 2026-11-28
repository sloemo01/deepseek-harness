//! Rust migration crate for `packages/llm/llm`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod chat_completions;
pub mod units;

/// Canonical provider-neutral tool wire vocabulary owned by this crate.
///
/// `dsh-tools` defines and executes tools, but their model-facing schema and
/// content blocks are part of the LLM request contract, exactly as in the
/// TypeScript oracle.
pub use units::u085a::{ContentBlock, ToolSchema};

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::{Value, json};

    use super::ToolSchema;

    #[test]
    fn tool_schema_wire_shape_matches_the_oracle() {
        let schema = ToolSchema {
            defer_loading: Some(true),
            name: "present".into(),
            description: "Declare deliverables".into(),
            parameters: json!({
                "type": "object",
                "properties": { "files": { "type": "array" } },
                "required": ["files"]
            })
            .as_object()
            .expect("parameters object")
            .clone(),
        };

        assert_eq!(
            dsh_prelude::serde_json::to_value(&schema).expect("serialize schema"),
            json!({
                "deferLoading": true,
                "name": "present",
                "description": "Declare deliverables",
                "parameters": {
                    "type": "object",
                    "properties": { "files": { "type": "array" } },
                    "required": ["files"]
                }
            })
        );
    }

    #[test]
    fn tool_schema_omits_defer_loading_unless_true() {
        let schema = ToolSchema {
            defer_loading: None,
            name: "bash".into(),
            description: "Run a command".into(),
            parameters: json!({ "type": "object" })
                .as_object()
                .expect("parameters object")
                .clone(),
        };
        let wire = dsh_prelude::serde_json::to_value(&schema).expect("serialize schema");
        assert!(
            !wire
                .as_object()
                .expect("wire object")
                .contains_key("deferLoading")
        );
        assert_eq!(wire.get("name"), Some(&Value::String("bash".into())));
    }
}
