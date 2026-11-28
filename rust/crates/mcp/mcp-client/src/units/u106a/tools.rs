//! Deterministic MCP tool naming and on-demand catalog formatting.

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// DeepSeek function-name contract: at most 64 characters.
pub const MAX_PUBLIC_NAME_LENGTH: usize = 64;
/// Hex chars of the SHA-256 identity hash appended on lossy normalization.
pub const HASH_LENGTH: usize = 12;
/// Raw name of the loader tool inside the server's namespace.
pub const LOADER_RAW_NAME: &str = "load_tools";

fn normalize_name(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// Derive the model-facing public name for one MCP tool.
///
/// The clean case is `mcp__<serverName>__<rawName>` verbatim. If character
/// replacement or truncation changes it, a 12-hex-char SHA-256 hash of the
/// exact `(serverName, rawName)` identity is appended so distinct identities
/// never collapse into one public name.
pub fn public_tool_name(server_name: &str, raw_name: &str) -> String {
    let joined = format!("mcp__{server_name}__{raw_name}");
    let normalized = normalize_name(&joined);
    if normalized == joined && normalized.chars().count() <= MAX_PUBLIC_NAME_LENGTH {
        return normalized;
    }
    let hash = Sha256::digest(format!("{server_name}\0{raw_name}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let prefix_len = MAX_PUBLIC_NAME_LENGTH - HASH_LENGTH - 1;
    let prefix = normalized.chars().take(prefix_len).collect::<String>();
    format!("{prefix}_{}", &hash[..HASH_LENGTH])
}

/// First description line with whitespace collapsed, capped at the configured
/// character length. Rust `chars` are Unicode scalar values, so truncation can
/// never split a surrogate pair as UTF-16 indexing could.
pub fn catalog_summary(description: &str, max_length: usize) -> String {
    let first = description.trim().lines().next().unwrap_or("");
    let mut whitespace = false;
    let mut line = String::new();
    for ch in first.chars() {
        if ch.is_whitespace() {
            whitespace = true;
        } else {
            if whitespace && !line.is_empty() {
                line.push(' ');
            }
            whitespace = false;
            line.push(ch);
        }
    }
    let line = line.trim();
    if line.chars().count() <= max_length {
        return line.to_owned();
    }
    let prefix = line
        .chars()
        .take(max_length.saturating_sub(3))
        .collect::<String>();
    format!("{prefix}...")
}

/// Catalog rendering state for one on-demand server. Registration itself stays
/// in the owning tools seam; this type owns the deterministic list and exact
/// model-facing text.
pub struct McpToolCatalog {
    pub server_name: String,
    pub loader_name: String,
    description_max_length: usize,
    offered: BTreeMap<String, String>,
}

impl McpToolCatalog {
    pub fn new(server_name: impl Into<String>, description_max_length: usize) -> Self {
        let server_name = server_name.into();
        Self {
            loader_name: public_tool_name(&server_name, LOADER_RAW_NAME),
            server_name,
            description_max_length,
            offered: BTreeMap::new(),
        }
    }

    /// Publish raw-name → description rows for the current generation.
    pub fn publish(&mut self, tools: impl IntoIterator<Item = (String, String)>) {
        self.offered = tools.into_iter().collect();
    }

    /// Withdraw the generation while retaining no stale rows.
    pub fn withdraw(&mut self) {
        self.offered.clear();
    }

    pub fn len(&self) -> usize {
        self.offered.len()
    }

    pub fn is_empty(&self) -> bool {
        self.offered.is_empty()
    }

    /// Render the system prompt catalog exactly as the on-demand loader does.
    pub fn render(&self) -> String {
        if self.offered.is_empty() {
            return String::new();
        }
        let tools = self
            .offered
            .iter()
            .map(|(name, description)| {
                let summary = catalog_summary(description, self.description_max_length);
                if summary.is_empty() {
                    format!("- {name}")
                } else {
                    format!("- {name}: {summary}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        [
            format!("### On-demand tools from MCP server {}", self.server_name),
            format!(
                "These tools are not in your tool list. Before calling one, load it with {}.",
                self.loader_name
            ),
            tools,
        ]
        .join("\n\n")
    }
}

/// Validate one load request before any registration side effect occurs.
pub fn validate_load_request(
    server_name: &str,
    loader_name: &str,
    offered: &BTreeSet<String>,
    requested: &[String],
) -> Result<(), String> {
    if requested.is_empty() {
        return Err(format!("{loader_name} requires at least one tool name"));
    }
    let unknown = requested
        .iter()
        .filter(|name| !offered.contains(*name))
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(format!(
            "MCP server {server_name} does not offer {}; use names from its on-demand tool list",
            unknown.join(", ")
        ));
    }
    Ok(())
}

/// Format the loader result after exact registration outcomes are known.
pub fn load_result_message(loaded: &[String], present: &[String]) -> String {
    let mut lines = Vec::new();
    if !loaded.is_empty() {
        lines.push(format!("Loaded: {}.", loaded.join(", ")));
    }
    if !present.is_empty() {
        lines.push(format!("Already loaded: {}.", present.join(", ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_names_are_verbatim_and_lossy_names_are_hashed() {
        assert_eq!(public_tool_name("srv", "echo"), "mcp__srv__echo");
        let lossy = public_tool_name("srv", "a b/c");
        assert_eq!(lossy.len(), "mcp__srv__a_b_c".len() + HASH_LENGTH + 1);
        assert!(lossy.contains('_'));
        assert_ne!(lossy, public_tool_name("srv", "a b/d"));
    }

    #[test]
    fn catalog_is_sorted_and_capped() {
        let mut catalog = McpToolCatalog::new("srv", 12);
        catalog.publish([
            ("z".into(), "last".into()),
            ("a".into(), "first   line\nsecond".into()),
        ]);
        let rendered = catalog.render();
        assert!(rendered.starts_with("### On-demand tools from MCP server srv"));
        assert!(rendered.find("- a").unwrap() < rendered.find("- z").unwrap());
    }
}
