//! Model-facing contract of the `present` tool: the exact compiled parameter
//! and output JSON schemas, the verbatim tool description, and the pure
//! output renderer. Ported from `packages/deliverables/tool-present/src/index.ts`;
//! the schemas are the compile result of `parameterSchemaSpecToJsonSchema` /
//! `valueSchemaSpecToJsonSchema` in `packages/core/tools/src/schema.ts`
//! applied to the TypeScript author specs.

use serde_json::{Value, json};

use crate::units::u022b::types::PresentOutput;

/// Stable Loader identity of the plugin.
pub const PLUGIN_NAME: &str = "tool-present";

/// Services used by the scoped delivery tool, in declaration order.
pub const INJECT: [&str; 4] = ["tools", "fs", "agents", "workingDirectory"];

/// Registered tool name.
pub const TOOL_NAME: &str = "present";

/// Verbatim model-facing tool description.
pub const TOOL_DESCRIPTION: &str = "Declare existing files as final deliverables for the user. \
Hosts may show presented files only after your turn ends, so call it once the files are final. \
If the user needs to review files earlier, such as before a tool call that waits for their answer, link them in your message instead. \
Use it when the user needs a separate file, especially Office documents, spreadsheets, and slide decks; \
prefer your final response when that suffices. The user opens the current files; their contents are not copied.";

/// Compiled parameter JSON schema exactly as the model-facing wire format.
///
/// The author spec's inline `required: true` markers compile into `required`
/// arrays on the containing object nodes; annotation keys (`description`) are
/// copied verbatim.
pub fn parameter_json_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "files": {
                "type": "array",
                // 4 is the recommended per-call count; `maxFiles` is the enforced ceiling above it.
                "description": "Usually the 1-2 most important deliverables; at most 4 per call.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path of an existing regular file. Relative paths use the Session working directory."
                        },
                        "description": {
                            "type": "string",
                            "description": "Brief description for the user."
                        }
                    },
                    "required": ["path"]
                }
            }
        },
        "required": ["files"]
    })
}

/// Compiled canonical output JSON schema.
pub fn output_json_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "turn": { "type": "integer" },
            "files": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "path": { "type": "string" },
                        "description": { "type": "string" }
                    },
                    "required": ["path"]
                }
            }
        },
        "required": ["turn", "files"]
    })
}

/// One model/UI-facing content block, the narrowing of `ContentBlock` the
/// renderer produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentBlock {
    Text { text: String },
}

/// Pure output renderer, ported from
/// `render: (_args, value) => [{ type: 'text', text: value.files.map(file => `Presented ${file.path}`).join('\n') }]`.
///
/// One text block per call; one `Presented <path>` line per file in argument
/// order, joined by a single newline. An empty file list renders an empty
/// string inside the single block.
pub fn render_output(value: &PresentOutput) -> Vec<ContentBlock> {
    let text = value
        .files
        .iter()
        .map(|file| format!("Presented {}", file.path))
        .collect::<Vec<_>>()
        .join("\n");
    vec![ContentBlock::Text { text }]
}
