//! Prompt rendering and runtime-context snapshot assembly.
//!
//! Ported from the pure rendering half of
//! `packages/core/system-prompt/src/index.ts`. Registry/scope composition is a
//! separate integration concern; these functions are exact for an already
//! assembled presentation.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

pub const PERSONA_PREFIX_SECTION: &str = "deployment:persona-prefix";
pub const PERSONA_SUFFIX_SECTION: &str = "deployment:persona-suffix";
pub const TOOL_ORDER_REST: &str = "<unlisted-tools>";

pub const HARNESS_IDENTITY_ORDER: i64 = -1000;
pub const DEPLOYMENT_PERSONA_PREFIX_ORDER: i64 = 0;
pub const PLAN_POLICY_ORDER: i64 = 500;
pub const TEAM_POLICY_ORDER: i64 = 600;
pub const PTC_ONLY_ORDER: i64 = 800;
pub const FILE_REFERENCE_ORDER: i64 = 900;
pub const TOOL_BASH_ORDER: i64 = 1000;
pub const TOOL_PWSH_ORDER: i64 = 1010;
pub const TOOL_READ_ORDER: i64 = 1100;
pub const TOOL_WRITE_ORDER: i64 = 1200;
pub const TOOL_EDIT_ORDER: i64 = 1300;
pub const TOOL_APPLY_PATCH_ORDER: i64 = 1350;
pub const TOOL_GLOB_ORDER: i64 = 1400;
pub const TOOL_GREP_ORDER: i64 = 1500;
pub const TOOL_JOBS_ORDER: i64 = 1600;
pub const TOOL_PTY_ORDER: i64 = 1700;
pub const TOOL_PTY_PANEL_ORDER: i64 = 1710;
pub const TOOL_WEB_SEARCH_ORDER: i64 = 2000;
pub const TOOL_WEB_FETCH_ORDER: i64 = 2100;
pub const TOOL_LSP_ORDER: i64 = 2200;
pub const TOOL_SESSION_QUERY_ORDER: i64 = 2300;
pub const TOOL_GOAL_ORDER: i64 = 2400;
pub const TOOL_SCHEDULE_ORDER: i64 = 2500;
pub const TOOL_WORKFLOW_ORDER: i64 = 2600;
pub const TOOL_RALPH_ORDER: i64 = 2700;
pub const TOOL_SUBAGENT_ORDER: i64 = 2800;
pub const TOOL_REPORT_ORDER: i64 = 2900;
pub const TOOL_COMPUTER_USE_ORDER: i64 = 3000;
pub const MCP_SERVERS_ORDER: i64 = 3100;
pub const TOOLS_SDK_ORDER: i64 = 5000;
pub const DELIVERABLE_FILE_REFERENCES_ORDER: i64 = 9000;
pub const STRUCTURED_OUTPUT_ORDER: i64 = 9900;
pub const HARNESS_SOURCE_ORDER: i64 = 10000;
pub const WEB_SURFACE_ORDER: i64 = 10100;
pub const DEPLOYMENT_PERSONA_SUFFIX_ORDER: i64 = 10200;

pub const WORKING_DIRECTORY_CONTEXT_ORDER: i64 = 100;
pub const SANDBOX_POLICY_CONTEXT_ORDER: i64 = 110;
pub const APPROVAL_POLICY_CONTEXT_ORDER: i64 = 115;
pub const SUBAGENT_DELEGATION_CONTEXT_ORDER: i64 = 120;
pub const HARNESS_SOURCE_CONTEXT_ORDER: i64 = 200;
pub const WEB_SURFACE_CONTEXT_ORDER: i64 = 210;
pub const PLUGIN_CLIS_CONTEXT_ORDER: i64 = 220;

/// Owner-resolved placement of a repository prompt section, keyed by the exact
/// `SECTION_ORDERS` member name in `packages/core/system-prompt/src/index.ts`.
/// `None` for names outside the owner table, matching the oracle's compile-time
/// rejection of keys outside `keyof typeof SECTION_ORDERS`.
pub fn section_order(name: &str) -> Option<i64> {
    Some(match name {
        "HARNESS_IDENTITY" => HARNESS_IDENTITY_ORDER,
        "DEPLOYMENT_PERSONA_PREFIX" => DEPLOYMENT_PERSONA_PREFIX_ORDER,
        "PLAN_POLICY" => PLAN_POLICY_ORDER,
        "TEAM_POLICY" => TEAM_POLICY_ORDER,
        "PTC_ONLY" => PTC_ONLY_ORDER,
        "FILE_REFERENCE" => FILE_REFERENCE_ORDER,
        "TOOL_BASH" => TOOL_BASH_ORDER,
        "TOOL_PWSH" => TOOL_PWSH_ORDER,
        "TOOL_READ" => TOOL_READ_ORDER,
        "TOOL_WRITE" => TOOL_WRITE_ORDER,
        "TOOL_EDIT" => TOOL_EDIT_ORDER,
        "TOOL_APPLY_PATCH" => TOOL_APPLY_PATCH_ORDER,
        "TOOL_GLOB" => TOOL_GLOB_ORDER,
        "TOOL_GREP" => TOOL_GREP_ORDER,
        "TOOL_JOBS" => TOOL_JOBS_ORDER,
        "TOOL_PTY" => TOOL_PTY_ORDER,
        "TOOL_PTY_PANEL" => TOOL_PTY_PANEL_ORDER,
        "TOOL_WEB_SEARCH" => TOOL_WEB_SEARCH_ORDER,
        "TOOL_WEB_FETCH" => TOOL_WEB_FETCH_ORDER,
        "TOOL_LSP" => TOOL_LSP_ORDER,
        "TOOL_SESSION_QUERY" => TOOL_SESSION_QUERY_ORDER,
        "TOOL_GOAL" => TOOL_GOAL_ORDER,
        "TOOL_SCHEDULE" => TOOL_SCHEDULE_ORDER,
        "TOOL_WORKFLOW" => TOOL_WORKFLOW_ORDER,
        "TOOL_RALPH" => TOOL_RALPH_ORDER,
        "TOOL_SUBAGENT" => TOOL_SUBAGENT_ORDER,
        "TOOL_REPORT" => TOOL_REPORT_ORDER,
        "TOOL_COMPUTER_USE" => TOOL_COMPUTER_USE_ORDER,
        "MCP_SERVERS" => MCP_SERVERS_ORDER,
        "TOOLS_SDK" => TOOLS_SDK_ORDER,
        "DELIVERABLE_FILE_REFERENCES" => DELIVERABLE_FILE_REFERENCES_ORDER,
        "STRUCTURED_OUTPUT" => STRUCTURED_OUTPUT_ORDER,
        "HARNESS_SOURCE" => HARNESS_SOURCE_ORDER,
        "WEB_SURFACE" => WEB_SURFACE_ORDER,
        "DEPLOYMENT_PERSONA_SUFFIX" => DEPLOYMENT_PERSONA_SUFFIX_ORDER,
        _ => return None,
    })
}

/// Owner-resolved placement of a repository runtime context, keyed by the exact
/// `CONTEXT_ORDERS` member name in the oracle.
pub fn context_order(name: &str) -> Option<i64> {
    Some(match name {
        "WORKING_DIRECTORY" => WORKING_DIRECTORY_CONTEXT_ORDER,
        "SANDBOX_POLICY" => SANDBOX_POLICY_CONTEXT_ORDER,
        "APPROVAL_POLICY" => APPROVAL_POLICY_CONTEXT_ORDER,
        "SUBAGENT_DELEGATION" => SUBAGENT_DELEGATION_CONTEXT_ORDER,
        "HARNESS_SOURCE" => HARNESS_SOURCE_CONTEXT_ORDER,
        "WEB_SURFACE" => WEB_SURFACE_CONTEXT_ORDER,
        "PLUGIN_CLIS" => PLUGIN_CLIS_CONTEXT_ORDER,
        _ => return None,
    })
}

/// One section of an assembly with provider text already resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AssembledSection {
    pub name: String,
    pub order: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retire: Option<bool>,
}

/// One resolved dynamic context contribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AssembledContext {
    pub name: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolate: Option<bool>,
}

/// A named part of a rendered runtime context snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ContextSnapshotSection {
    pub name: String,
    pub text: String,
}

/// Prompt inputs whose sections/contexts are rendered with registered variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssembly {
    pub sections: Vec<AssembledSection>,
    pub contexts: Vec<AssembledContext>,
    /// `None` represents a registered provider that yielded undefined for this assembly.
    pub variables: BTreeMap<String, Option<String>>,
}

fn valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn malformed_reference_error(prefix: &str, kind: &str, owner: &str) -> String {
    format!(
        "malformed prompt variable reference at \"{prefix}…\" in {kind} \"{owner}\" (references are complete simple {{{{name}}}} groups)"
    )
}

/// Interpolate one section or context and attribute diagnostics to its owning input.
pub fn interpolate_prompt_text(
    text: &str,
    owner: &str,
    variables: &BTreeMap<String, Option<String>>,
    kind: &str,
) -> Result<String, String> {
    let mut result = String::new();
    let mut last = 0usize;
    loop {
        let Some(relative_open) = text[last..].find("{{") else {
            break;
        };
        let open = last + relative_open;
        let after_open = open + 2;
        let tail = &text[after_open..];

        // GROUP_AT is /^\{\{([^{}]*)\}\}/: the closing braces must be immediate
        // except for non-brace interior characters.
        let mut closing: Option<usize> = None;
        let mut malformed_group = false;
        for (offset, ch) in tail.char_indices() {
            if ch == '{' {
                malformed_group = true;
                break;
            }
            if ch == '}' {
                if tail.as_bytes().get(offset + 1) == Some(&b'}') {
                    closing = Some(after_open + offset);
                } else {
                    malformed_group = true;
                }
                break;
            }
        }

        let Some(close) = closing else {
            if malformed_group || text[after_open..].find("}}").is_some() {
                let prefix: String = text[open..].chars().take(16).collect();
                return Err(malformed_reference_error(&prefix, kind, owner));
            }
            // An unmatched opening pair is literal prose. Consume the pair and
            // resume after it, matching the TypeScript scan.
            result.push_str(&text[last..after_open]);
            last = after_open;
            continue;
        };

        let name = &text[after_open..close];
        if !valid_variable_name(name) {
            return Err(format!(
                "malformed prompt variable reference \"{{{{{name}}}}}\" in {kind} \"{owner}\" (variable names match /^[a-z][a-z0-9_]*$/)"
            ));
        }
        let Some(value) = variables.get(name) else {
            let known = variables.keys().cloned().collect::<Vec<_>>().join(", ");
            return Err(format!(
                "unknown prompt variable \"{{{{{name}}}}}\" in {kind} \"{owner}\"; registered variables: {}",
                if known.is_empty() {
                    "(none)".into()
                } else {
                    known
                }
            ));
        };
        let Some(value) = value else {
            return Err(format!(
                "prompt variable \"{{{{{name}}}}}\" has no value for this assembly ({kind} \"{owner}\")"
            ));
        };
        result.push_str(&text[last..open]);
        result.push_str(value);
        last = close + 2;
    }
    result.push_str(&text[last..]);
    Ok(result)
}

/// Render the complete system prompt as model-visible text.
pub fn render_prompt(assembly: &PromptAssembly) -> Result<String, String> {
    let mut rendered = Vec::new();
    for section in assembly
        .sections
        .iter()
        .filter(|section| section.retire != Some(true))
    {
        let text = if section.interpolate == Some(false) {
            section.text.clone()
        } else {
            interpolate_prompt_text(&section.text, &section.name, &assembly.variables, "section")?
        };
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            rendered.push(trimmed.to_owned());
        }
    }
    Ok(rendered.join("\n\n"))
}

/// The model-facing snapshot text for an already-rendered section list.
pub fn join_context_sections(sections: &[ContextSnapshotSection]) -> String {
    let body = sections
        .iter()
        .map(|section| section.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if body.is_empty() {
        String::new()
    } else {
        format!(
            "Current runtime context. This snapshot supersedes earlier runtime-context snapshots.\n\n{body}"
        )
    }
}

/// Render dynamic context while retaining named contributions.
pub fn render_context_sections(
    assembly: &PromptAssembly,
) -> Result<Vec<ContextSnapshotSection>, String> {
    let mut out = Vec::new();
    for context in &assembly.contexts {
        let text = if context.interpolate == Some(false) {
            context.text.clone()
        } else {
            interpolate_prompt_text(&context.text, &context.name, &assembly.variables, "context")?
        };
        if !text.is_empty() {
            out.push(ContextSnapshotSection {
                name: context.name.clone(),
                text,
            });
        }
    }
    Ok(out)
}

/// Render the complete dynamic context snapshot.
pub fn render_context_snapshot(assembly: &PromptAssembly) -> Result<String, String> {
    Ok(join_context_sections(&render_context_sections(assembly)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assembly() -> PromptAssembly {
        let mut variables = BTreeMap::new();
        variables.insert("cwd".to_owned(), Some("/repo".to_owned()));
        variables.insert("empty".to_owned(), None);
        PromptAssembly {
            sections: vec![
                AssembledSection {
                    name: "base".into(),
                    order: 0,
                    text: " Work in {{cwd}}. ".into(),
                    interpolate: None,
                    complete: None,
                    replacement: None,
                    retire: None,
                },
                AssembledSection {
                    name: "literal".into(),
                    order: 1,
                    text: "Keep {{cwd}} literal".into(),
                    interpolate: Some(false),
                    complete: None,
                    replacement: None,
                    retire: None,
                },
            ],
            contexts: vec![AssembledContext {
                name: "cwd".into(),
                text: "cwd: {{cwd}}".into(),
                interpolate: None,
            }],
            variables,
        }
    }

    #[test]
    fn renders_prompt_and_context_snapshot_exactly() {
        let assembly = assembly();
        assert_eq!(
            render_prompt(&assembly).unwrap(),
            "Work in /repo.\n\nKeep {{cwd}} literal"
        );
        assert_eq!(
            render_context_snapshot(&assembly).unwrap(),
            "Current runtime context. This snapshot supersedes earlier runtime-context snapshots.\n\ncwd: /repo"
        );
    }

    #[test]
    fn unknown_and_valueless_variables_are_distinct_errors() {
        let assembly = assembly();
        assert!(
            interpolate_prompt_text("{{missing}}", "x", &assembly.variables, "section")
                .unwrap_err()
                .contains("unknown prompt variable")
        );
        assert!(
            interpolate_prompt_text("{{empty}}", "x", &assembly.variables, "section")
                .unwrap_err()
                .contains("has no value")
        );
        assert!(
            interpolate_prompt_text("{{Bad}}", "x", &assembly.variables, "section")
                .unwrap_err()
                .contains("malformed prompt variable")
        );
    }
}
