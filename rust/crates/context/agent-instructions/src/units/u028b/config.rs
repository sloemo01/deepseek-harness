//! Configuration normalization for workspace instruction discovery and rendering.
//!
//! Ported from `packages/context/agent-instructions/src/config.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u028b::nodepath;
use crate::units::u028b::paths::{resolve_agents_home, resolve_dsh_home};

const DEFAULT_PROJECT_ROOT_MARKERS: &[&str] = &[".git"];
const DEFAULT_INSTRUCTION_FILE_CANDIDATES: &[&str] = &["AGENTS.md", "CLAUDE.md"];
const DEFAULT_LOCAL_INSTRUCTION_FILE_CANDIDATES: &[&str] = &["AGENTS.local.md", "CLAUDE.local.md"];
const DEFAULT_MAX_SOURCE_BYTES: f64 = 1_048_576.0;
const RESERVED_PATH_SEGMENTS: &[&str] = &["", ".", ".."];

/// User-facing workspace instruction loader configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    /// Directory entries that identify the project root while walking upward from cwd.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root_markers: Option<Vec<String>>,
    /// UTF-8 byte cap for each instruction chain within one rendered batch.
    pub max_bytes: f64,
    /// Maximum UTF-8 bytes read from one instruction file; larger files are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_source_bytes: Option<f64>,
    /// Ordered same-directory project candidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_file_candidates: Option<Vec<String>>,
    /// Ordered same-directory local-overlay candidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_instruction_file_candidates: Option<Vec<String>>,
}

/// Normalized instruction discovery configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ResolvedDiscoveryConfig {
    pub dsh_home: String,
    pub agents_home: String,
    pub project_root_markers: Vec<String>,
    pub instruction_file_candidates: Vec<String>,
    pub local_instruction_file_candidates: Vec<String>,
}

/// Normalized configuration used by discovery and reconciliation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ResolvedConfig {
    #[serde(flatten)]
    pub discovery: ResolvedDiscoveryConfig,
    pub max_bytes: f64,
    pub max_source_bytes: f64,
}

/// Optional discovery controls plus the already-resolved homes.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryOptions {
    pub project_root_markers: Option<Vec<String>>,
    pub instruction_file_candidates: Option<Vec<String>>,
    pub local_instruction_file_candidates: Option<Vec<String>>,
    pub dsh_home: Option<String>,
    pub agents_home: Option<String>,
}

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn json_string_array(values: &[String]) -> String {
    let inner: Vec<String> = values
        .iter()
        .map(|v| format!("\"{}\"", json_escape(v)))
        .collect();
    format!("[{}]", inner.join(","))
}

fn json_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// Identify the discovery, precedence, and budget semantics of one baseline.
///
/// Matches `JSON.stringify` key order and number formatting exactly so resumed
/// sessions compare identities byte for byte.
pub fn workspace_baseline_identity(
    config: &ResolvedConfig,
    cwd: &str,
    project_root: &str,
) -> String {
    format!(
        "{{\"projectRoot\":\"{}\",\"projectRootMarkers\":{},\"maxBytes\":{},\"maxSourceBytes\":{},\"instructionFileCandidates\":{},\"localInstructionFileCandidates\":{}}}",
        json_escape(&nodepath::relative(cwd, project_root)),
        json_string_array(&config.discovery.project_root_markers),
        json_number(config.max_bytes),
        json_number(config.max_source_bytes),
        json_string_array(&config.discovery.instruction_file_candidates),
        json_string_array(&config.discovery.local_instruction_file_candidates),
    )
}

fn resolve_instruction_file_candidates(
    candidates: Option<&[String]>,
    fallback: &[&str],
) -> Vec<String> {
    let owned: Vec<String> = match candidates {
        Some(values) => values.to_vec(),
        None => fallback.iter().map(|value| (*value).to_string()).collect(),
    };
    owned
        .into_iter()
        .filter(|candidate| {
            !RESERVED_PATH_SEGMENTS.contains(&candidate.as_str())
                && !candidate.contains('/')
                && !candidate.contains('\\')
        })
        .collect()
}

/// Resolve the subset of configuration used before instruction content is rendered.
pub fn resolve_discovery_config(options: &DiscoveryOptions) -> ResolvedDiscoveryConfig {
    ResolvedDiscoveryConfig {
        dsh_home: resolve_dsh_home(options.dsh_home.as_deref()),
        agents_home: resolve_agents_home(options.agents_home.as_deref()),
        project_root_markers: options.project_root_markers.clone().unwrap_or_else(|| {
            DEFAULT_PROJECT_ROOT_MARKERS
                .iter()
                .map(|value| (*value).to_string())
                .collect()
        }),
        instruction_file_candidates: resolve_instruction_file_candidates(
            options.instruction_file_candidates.as_deref(),
            DEFAULT_INSTRUCTION_FILE_CANDIDATES,
        ),
        local_instruction_file_candidates: resolve_instruction_file_candidates(
            options.local_instruction_file_candidates.as_deref(),
            DEFAULT_LOCAL_INSTRUCTION_FILE_CANDIDATES,
        ),
    }
}

/// Resolve row defaults, the process harness home, and valid same-directory candidates.
pub fn resolve_config(config: &Config) -> ResolvedConfig {
    ResolvedConfig {
        discovery: resolve_discovery_config(&DiscoveryOptions {
            project_root_markers: config.project_root_markers.clone(),
            instruction_file_candidates: config.instruction_file_candidates.clone(),
            local_instruction_file_candidates: config.local_instruction_file_candidates.clone(),
            dsh_home: None,
            agents_home: None,
        }),
        max_bytes: config.max_bytes,
        max_source_bytes: config.max_source_bytes.unwrap_or(DEFAULT_MAX_SOURCE_BYTES),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_filter_drops_reserved_and_nested_names() {
        let resolved = resolve_instruction_file_candidates(
            Some(&[
                "AGENTS.md".to_string(),
                "".to_string(),
                ".".to_string(),
                "..".to_string(),
                "sub/AGENTS.md".to_string(),
                "sub\\AGENTS.md".to_string(),
            ]),
            DEFAULT_INSTRUCTION_FILE_CANDIDATES,
        );
        assert_eq!(resolved, vec!["AGENTS.md".to_string()]);
    }

    #[test]
    fn identity_matches_json_stringify_shape() {
        let mut config = resolve_config(&Config {
            max_bytes: 1024.0,
            ..Config::default()
        });
        config.discovery.project_root_markers = vec![".git".to_string()];
        config.max_source_bytes = 1_048_576.0;
        let identity = workspace_baseline_identity(&config, "/ws/proj/sub", "/ws/proj");
        assert!(identity.starts_with("{\"projectRoot\":\"..\","));
        assert!(identity.contains("\"maxBytes\":1024,"));
        assert!(identity.contains("\"maxSourceBytes\":1048576,"));
    }
}
