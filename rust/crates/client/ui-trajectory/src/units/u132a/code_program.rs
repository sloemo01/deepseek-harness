//! Read program source and language hints from recorded tool arguments and
//! schemas, ported from `trajectory-code-program.ts`.

use dsh_prelude::serde_json::{Map, Value as JsonValue};

use super::types::TrajectoryCellProps;

/// Identify tools supported by the trajectory code inspector: whether this
/// tool executes a program shown by the code inspector.
pub fn is_program_tool(name: Option<&str>) -> bool {
    matches!(name, Some("run_code") | Some("cua_run_code"))
}

/// Validated source and original arguments for one recorded program call.
pub struct CodeProgram {
    /// The raw recorded argument JSON.
    pub raw_input: String,
    /// The program source.
    pub source: String,
    /// The recorded description, or the first non-empty source line.
    pub description: String,
    /// The complete original arguments.
    pub arguments: Map<String, JsonValue>,
    /// The language the recorded evidence proves, if exactly one.
    pub language: Option<ProgramLanguage>,
}

/// Program language the inspector highlights.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProgramLanguage {
    /// TypeScript.
    TypeScript,
    /// Python.
    Python,
}

fn parse_record(value: Option<&str>) -> Option<Map<String, JsonValue>> {
    let value = value?;
    match dsh_prelude::serde_json::from_str::<JsonValue>(value) {
        Ok(JsonValue::Object(map)) => Some(map),
        _ => None,
    }
}

fn recorded_language(schema_raw: Option<&str>) -> Option<ProgramLanguage> {
    let schema = parse_record(schema_raw)?;
    let declared_language = schema
        .get("description")
        .and_then(JsonValue::as_str)
        .and_then(|description| {
            let rest = description.strip_prefix("Execute a program in `")?;
            let end = rest.find('`')?;
            Some(rest[..end].to_lowercase())
        });
    if let Some(declared) = &declared_language {
        if declared != "typescript" && declared != "python" {
            return None;
        }
    }
    let description_text = schema
        .get("parameters")
        .and_then(JsonValue::as_object)
        .and_then(|parameters| parameters.get("properties"))
        .and_then(JsonValue::as_object)
        .and_then(|properties| properties.get("code"))
        .and_then(JsonValue::as_object)
        .and_then(|code| code.get("description"))
        .and_then(JsonValue::as_str)
        .map(str::to_string);
    let typescript = declared_language.as_deref() == Some("typescript")
        || description_text
            .as_deref()
            .is_some_and(|description| description.to_lowercase().contains("typescript"));
    let python = declared_language.as_deref() == Some("python")
        || description_text
            .as_deref()
            .is_some_and(|description| description.to_lowercase().contains("python"));
    if typescript == python {
        return None;
    }
    if typescript {
        Some(ProgramLanguage::TypeScript)
    } else {
        Some(ProgramLanguage::Python)
    }
}

/// Resolve a program without guessing its language from source or current
/// runtime settings. Unknown explicit languages or conflicting recorded hints
/// leave the source unhighlighted.
pub fn code_program(cell: &TrajectoryCellProps) -> Option<CodeProgram> {
    if cell.kind != super::types::TrajectoryCellKind::Tool
        && cell.kind != super::types::TrajectoryCellKind::Subtool
    {
        return None;
    }
    if !is_program_tool(cell.tool_name.as_deref()) {
        return None;
    }
    let input = cell.input_detail.as_deref()?;
    let args = parse_record(Some(input))?;
    let code = args.get("code")?.as_str()?;
    if let Some(description) = args.get("description") {
        if !description.is_string() {
            return None;
        }
    }
    let description = match args.get("description").and_then(JsonValue::as_str) {
        Some(description) if !description.trim().is_empty() => description.to_string(),
        _ => code
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(|line| line.trim().to_string())
            .unwrap_or_default(),
    };
    Some(CodeProgram {
        raw_input: input.to_string(),
        source: code.to_string(),
        description,
        language: recorded_language(cell.schema_detail.as_deref()),
        arguments: args,
    })
}
