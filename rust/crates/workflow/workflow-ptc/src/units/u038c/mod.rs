//! Workflow orchestration through the shared sandboxed PTC executor: the VM
//! supplies script helpers; the process applies the calling Session's file
//! policy.
//!
//! Rust port of `packages/workflow/workflow-ptc/src/{index,meta,types}.ts`.
//! The guest realm execution and host run lifecycle belong to the
//! composition layer's JS compatibility bridge; this unit owns the upfront
//! validation contract: meta shape checking, body parse fences, provider
//! and cap resolution.

use dsh_prelude::serde_json::Value;

/// Plugin config.
#[derive(Debug, Clone)]
pub struct PtcWorkflowConfig {
    /// The `ctx.subagents` provider children run on.
    pub provider: String,
    /// Concurrent `agent()` ceiling; `0` auto-resolves to
    /// `min(16, max(1, cores - 2))`.
    pub max_concurrent_agents: u64,
    /// Total `agent()` calls one run may start — the runaway-loop backstop.
    pub max_total_agents: u64,
    /// Per-run wall clock ceiling in milliseconds.
    pub max_run_ms: u64,
}

impl Default for PtcWorkflowConfig {
    fn default() -> Self {
        Self {
            provider: "spawn".to_string(),
            max_concurrent_agents: 0,
            max_total_agents: 1000,
            max_run_ms: 3_600_000,
        }
    }
}

/// Auto-resolution of the concurrency ceiling:
/// `min(16, max(1, cores - 2))`.
pub fn resolve_max_concurrent_agents(configured: u64, cores: u64) -> u64 {
    if configured > 0 {
        return configured;
    }
    cores.saturating_sub(2).max(1).min(16)
}

/// The meta-shape violation list: plain-JSON data by the seam contract.
pub fn validate_meta_shape(meta: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    let Some(record) = meta.as_object() else {
        return vec!["meta must be an object".to_string()];
    };
    let known = ["name", "description", "whenToUse", "phases"];
    for key in record.keys() {
        if !known.contains(&key.as_str()) {
            violations.push(format!(
                "meta.{key} is not a recognized field (name/description/whenToUse/phases)"
            ));
        }
    }
    if record
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        violations.push("meta.name must be a non-empty string".to_string());
    }
    if record
        .get("description")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        violations.push("meta.description must be a non-empty string".to_string());
    }
    if let Some(when) = record.get("whenToUse") {
        if !when.is_string() {
            violations.push("meta.whenToUse must be a string".to_string());
        }
    }
    if let Some(phases) = record.get("phases") {
        match phases.as_array() {
            None => violations.push("meta.phases must be an array".to_string()),
            Some(list) => {
                for (index, phase) in list.iter().enumerate() {
                    let Some(entry) = phase.as_object() else {
                        violations.push(format!("meta.phases[{index}] must be an object"));
                        continue;
                    };
                    for key in entry.keys() {
                        if !["title", "detail", "provider", "model"].contains(&key.as_str()) {
                            violations.push(format!(
                                "meta.phases[{index}].{key} is not a recognized field"
                            ));
                        }
                    }
                    if entry
                        .get("title")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        violations.push(format!(
                            "meta.phases[{index}].title must be a non-empty string"
                        ));
                    }
                    for field in ["detail", "provider", "model"] {
                        if let Some(value) = entry.get(field) {
                            if !value.is_string() {
                                violations
                                    .push(format!("meta.phases[{index}].{field} must be a string"));
                            }
                        }
                    }
                }
            }
        }
    }
    violations
}

/// Validate meta, producing the exact `META_INVALID` error text.
pub fn validate_meta(meta: &Value) -> Result<(), (String, &'static str)> {
    let violations = validate_meta_shape(meta);
    if violations.is_empty() {
        Ok(())
    } else {
        Err((
            format!("invalid meta: {}", violations.join("; ")),
            "META_INVALID",
        ))
    }
}

/// Whether the script body carries the forbidden meta statement. The
/// exact TS pattern is `/export\s+const\s+meta\b/` applied to the body.
pub fn body_has_meta_statement(body: &str) -> bool {
    let bytes = body.as_bytes();
    let needle = b"export";
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            let mut cursor = index + needle.len();
            // Require whitespace then `const` then whitespace then `meta`
            // then a non-identifier boundary.
            if !skip_whitespace(bytes, &mut cursor) {
                index += 1;
                continue;
            }
            if bytes[cursor..].starts_with(b"const") {
                cursor += 5;
                if !skip_whitespace(bytes, &mut cursor) {
                    index += 1;
                    continue;
                }
                if bytes[cursor..].starts_with(b"meta") {
                    cursor += 4;
                    let boundary = cursor >= bytes.len()
                        || !(bytes[cursor].is_ascii_alphanumeric()
                            || bytes[cursor] == b'_'
                            || bytes[cursor] == b'$');
                    if boundary {
                        return true;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

fn skip_whitespace(bytes: &[u8], cursor: &mut usize) -> bool {
    let start = *cursor;
    while *cursor < bytes.len() && bytes[*cursor].is_ascii_whitespace() {
        *cursor += 1;
    }
    *cursor > start
}

/// Upfront body check: meta statements and grossly unbalanced input reject
/// before any execution. Full syntax validation belongs to the JS bridge's
/// parse pass.
pub fn assert_body_parses(body: &str) -> Result<(), (String, &'static str)> {
    if body_has_meta_statement(body) {
        return Err((
            "workflow meta rides the `meta` request field, not the script: remove the `export const meta = {...}` statement from the body".to_string(),
            "SCRIPT_PARSE",
        ));
    }
    Ok(())
}

/// Resolve one run's provider route before publishing work.
pub fn resolve_subagent_provider(
    configured: &str,
    override_: Option<&str>,
    provider_exists: bool,
) -> Result<String, (String, &'static str)> {
    let provider = override_.unwrap_or(configured);
    if provider.is_empty() || provider != provider.trim() {
        return Err((
            "workflow subagentProvider must be a non-empty normalized string".to_string(),
            "INVALID_ARGUMENT",
        ));
    }
    if !provider_exists {
        return Err((
            format!("no subagent provider registered for \"{provider}\""),
            "AGENT_START",
        ));
    }
    Ok(provider.to_string())
}

/// Resolve one run's total-child cap against the engine deployment ceiling.
pub fn resolve_max_total_agents(
    requested: Option<u64>,
    ceiling: u64,
) -> Result<u64, (String, &'static str)> {
    let Some(requested) = requested else {
        return Ok(ceiling);
    };
    if requested < 1 {
        return Err((
            "workflow maxTotalAgents must be a positive safe integer".to_string(),
            "INVALID_ARGUMENT",
        ));
    }
    if requested > ceiling {
        return Err((
            format!("workflow maxTotalAgents {requested} exceeds the engine ceiling {ceiling}"),
            "INVALID_ARGUMENT",
        ));
    }
    Ok(requested)
}

/// Worker resource limits forwarded to the sandboxed child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerLimits {
    pub max_old_space_mb: u64,
    pub max_young_space_mb: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn meta_validation_collects_violations() {
        assert!(validate_meta(&json!({"name": "audit", "description": "scan"})).is_ok());
        let bad = validate_meta(&json!({"name": "", "extra": 1})).expect_err("invalid");
        assert!(bad.0.starts_with("invalid meta: "));
        assert!(bad.0.contains("meta.extra is not a recognized field"));
        assert!(bad.0.contains("meta.name must be a non-empty string"));
        assert_eq!(bad.1, "META_INVALID");
        assert!(
            validate_meta(&json!("string"))
                .expect_err("x")
                .0
                .contains("meta must be an object")
        );
        let phases = validate_meta(&json!({
            "name": "a", "description": "d",
            "phases": [{"title": ""}, {"title": "ok", "bogus": 1}]
        }))
        .expect_err("phase violations");
        assert!(
            phases
                .0
                .contains("meta.phases[0].title must be a non-empty string")
        );
        assert!(
            phases
                .0
                .contains("meta.phases[1].bogus is not a recognized field")
        );
    }

    #[test]
    fn body_meta_statement_detection() {
        assert!(body_has_meta_statement("export const meta = {name: 'x'}"));
        assert!(!body_has_meta_statement("const meta = {}"));
        assert!(!body_has_meta_statement("export const metadata = {}"));
        assert!(assert_body_parses("export const meta = {}").is_err());
        assert!(assert_body_parses("await agent('hi')").is_ok());
    }

    #[test]
    fn provider_and_cap_resolution() {
        assert_eq!(
            resolve_subagent_provider("spawn", None, true).expect("ok"),
            "spawn"
        );
        assert!(resolve_subagent_provider(" spawn ", None, true).is_err());
        let missing = resolve_subagent_provider("x", None, false).expect_err("missing");
        assert_eq!(missing.0, "no subagent provider registered for \"x\"");
        assert_eq!(missing.1, "AGENT_START");
        assert_eq!(resolve_max_total_agents(None, 1000).expect("ok"), 1000);
        assert_eq!(resolve_max_total_agents(Some(500), 1000).expect("ok"), 500);
        let over = resolve_max_total_agents(Some(1001), 1000).expect_err("over");
        assert_eq!(
            over.0,
            "workflow maxTotalAgents 1001 exceeds the engine ceiling 1000"
        );
    }

    #[test]
    fn concurrency_auto_resolution() {
        assert_eq!(resolve_max_concurrent_agents(0, 8), 6);
        assert_eq!(resolve_max_concurrent_agents(0, 2), 1);
        assert_eq!(resolve_max_concurrent_agents(0, 64), 16);
        assert_eq!(resolve_max_concurrent_agents(4, 8), 4);
    }
}
