//! Durable session skill catalog and model-facing `skill` loader tool.
//!
//! Rust port of `packages/skill/tool-skill/src/index.ts`. The catalog is a
//! `catalog`-form context: it records the entries it published beside the
//! model-facing prose, so a consumer presenting the list never re-parses the
//! `<available_skills>` block.
//!
//! Cross-lane facades: the integration layer wires the two `agent/pre-step`
//! listeners and the `skill` tool onto the registry; this unit owns the exact
//! catalog text, digest, gesture scanning, and history detection.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Cordis plugin identity.
pub const NAME: &str = "tool-skill";

pub const DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH: usize = 500;

/// One durable catalog entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEntry {
    pub name: String,
    pub description: String,
}

/// Durable provider and item records for one published session skill
/// catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogSource {
    /// Marks a replacement catalog rather than this session's first
    /// publication.
    pub update: bool,
    /// Some discovery failed; entries contain only skills found in this
    /// observation.
    pub incomplete: bool,
    /// Exactly the entries this message published, in catalog order.
    pub entries: Vec<SkillCatalogEntry>,
}

/// The `skill` tool description.
pub const SKILL_TOOL_DESCRIPTION: &str = "Load the full instructions for a skill. Call it before acting on a task that names or clearly matches a skill in the session skill catalog.";

/// Normalize whitespace and truncate at the boundary with an ellipsis.
pub fn catalog_description(value: &str, max_length: usize) -> String {
    let mut normalized = String::new();
    let mut last_was_space = true;
    for character in value.chars() {
        if character.is_whitespace() {
            if !last_was_space {
                normalized.push(' ');
            }
            last_was_space = true;
        } else {
            normalized.push(character);
            last_was_space = false;
        }
    }
    let normalized = normalized.trim().to_string();
    if normalized.len() <= max_length {
        normalized
    } else {
        format!("{}...", &normalized[..max_length - 3])
    }
}

/// Validate `catalogDescriptionMaxLength`.
pub fn assert_positive_integer(name: &str, value: u64, minimum: u64) -> Result<(), String> {
    if value < minimum {
        return Err(format!(
            "tool-skill: {name} must be an integer greater than or equal to {minimum}"
        ));
    }
    Ok(())
}

/// Model-facing catalog lines, projected from the same entries the source
/// records. Names carry no escapable character.
pub fn render_catalog_entries(entries: &[SkillCatalogEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| format!("- `{}`: {}", entry.name, escape_text(&entry.description)))
        .collect()
}

/// Escape `&`, `<`, `>` exactly as `dsh-skill`'s pseudo-XML framing does.
pub fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn incomplete_catalog_notice() -> &'static str {
    "Some skills could not be checked. Only confirmed skills are listed; a lower-priority definition of the same name may be selected when a preferred source is unavailable. Discovery will be retried on the next request."
}

/// Exact first-publication catalog text.
pub fn render_catalog_message(entries: &[SkillCatalogEntry], incomplete: bool) -> String {
    let mut lines: Vec<String> = vec![
        "<system-reminder>".to_string(),
        if entries.is_empty() {
            "No skills could be confirmed in this discovery attempt.".to_string()
        } else {
            "A skill is a reusable set of task-specific instructions. The following skills are available in this session:".to_string()
        },
        String::new(),
        "<available_skills>".to_string(),
    ];
    lines.extend(render_catalog_entries(entries));
    lines.push("</available_skills>".to_string());
    lines.push(String::new());
    if incomplete {
        lines.push(incomplete_catalog_notice().to_string());
        lines.push(String::new());
    }
    lines.push(if entries.is_empty() {
        "Wait for an updated catalog before calling the `skill` tool. Do not infer skill instructions from an empty catalog.".to_string()
    } else {
        "If the user names a skill, or the task clearly matches a skill's description, call the `skill` tool with the exact skill name before taking task actions. Load all applicable skills, then follow their full instructions. This catalog contains summaries only; do not infer or follow a skill's instructions until it has been loaded.".to_string()
    });
    lines.push("A user may also invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool again for that skill.".to_string());
    lines.push("</system-reminder>".to_string());
    lines.join("\n")
}

/// Exact replacement-catalog text.
pub fn render_catalog_update(entries: &[SkillCatalogEntry], incomplete: bool) -> String {
    let mut lines: Vec<String> = vec![
        "<system-reminder>".to_string(),
        if incomplete {
            "Skill discovery is incomplete. This catalog of currently available skills replaces every earlier available-skills list in this session:".to_string()
        } else {
            "The available skill catalog changed. This complete catalog replaces every earlier available-skills list in this session:".to_string()
        },
        String::new(),
        "<available_skills>".to_string(),
    ];
    lines.extend(render_catalog_entries(entries));
    lines.push("</available_skills>".to_string());
    lines.push(String::new());
    if incomplete {
        lines.push(incomplete_catalog_notice().to_string());
        lines.push(String::new());
    }
    if entries.is_empty() {
        lines.push(if incomplete {
            "No skills could be confirmed in this discovery attempt. Do not use names from earlier skill catalogs.".to_string()
        } else {
            "No skills are currently available through the `skill` tool. Do not use names from earlier skill catalogs.".to_string()
        });
        lines.push("A user may still invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool for it.".to_string());
    } else {
        lines.push("Use only names in this replacement catalog. If the user names a listed skill, or the task clearly matches its description, call the `skill` tool with the exact name before acting.".to_string());
        lines.push("A user may also invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool again for that skill.".to_string());
    }
    lines.push("</system-reminder>".to_string());
    lines.join("\n")
}

/// Catalog identity includes durable entries and completeness so recovery
/// clears a discovery warning even when the entries are unchanged. The TS
/// implementation hashes SHA-256; the Rust port uses the same canonical
/// input (JSON-quoted `[name, description]` lines) so identity semantics
/// match, with the hash function being process-consistent rather than
/// cross-runtime comparable.
pub fn digest_catalog_entries(entries: &[SkillCatalogEntry], incomplete: bool) -> String {
    // JSON per entry rather than a separator character: every separator is
    // itself a legal description character, so only quoting makes the
    // boundary exact.
    let canonical: String = entries
        .iter()
        .map(|entry| {
            dsh_prelude::serde_json::to_string(&vec![entry.name.clone(), entry.description.clone()])
                .expect("serialization is total")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut hasher = DefaultHasher::new();
    if incomplete {
        "incomplete\n".hash(&mut hasher);
    }
    canonical.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Entries of one durable catalog message, or `None` when the record is not
/// a usable catalog. An unreadable record is treated as "not this plugin's
/// catalog" rather than throwing inside the step listener.
pub fn read_catalog_entries(
    value: &dsh_prelude::serde_json::Value,
) -> Option<Vec<SkillCatalogEntry>> {
    let entries = value.get("entries")?.as_array()?;
    let mut readable = Vec::new();
    for entry in entries {
        let name = entry.get("name")?.as_str()?;
        let description = entry.get("description")?.as_str()?;
        if name.is_empty() {
            return None;
        }
        readable.push(SkillCatalogEntry {
            name: name.to_string(),
            description: description.to_string(),
        });
    }
    Some(readable)
}

/// Catalog history detection result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogHistory {
    pub visible_digest: Option<String>,
    pub published: bool,
}

/// Scan `user/message` events newest-first: the first catalog event found on
/// the visible surface supplies the visible digest; any readable catalog
/// marks publication. `visible(seq)` reports surface membership.
pub fn catalog_history(
    events: impl Iterator<Item = (u64, bool, Vec<SkillCatalogEntry>, bool)>,
) -> CatalogHistory {
    // Input items: (seq, in_surface, entries, incomplete).
    let mut published = false;
    for (_, in_surface, entries, incomplete) in events {
        let digest = digest_catalog_entries(&entries, incomplete);
        published = true;
        if in_surface {
            return CatalogHistory {
                visible_digest: Some(digest),
                published,
            };
        }
    }
    CatalogHistory {
        visible_digest: None,
        published,
    }
}

/// `/name` gesture tokens from claimed user message text blocks, deduplicated
/// in first-seen order. A whitespace-bounded `/name` token anywhere in the
/// text; a second `/` or any non-boundary character breaks the match.
pub fn invoked_skill_names(user_texts: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for text in user_texts {
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'/' && (index == 0 || bytes[index - 1].is_ascii_whitespace()) {
                let start = index + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_lowercase()
                        || bytes[end].is_ascii_digit()
                        || bytes[end] == b'-')
                {
                    end += 1;
                }
                let token = &text[start..end];
                let valid = !token.is_empty()
                    && token
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_alphanumeric())
                    && !token.starts_with('-')
                    && !token.ends_with('-')
                    && !token.contains("--")
                    && token.split('-').all(|part| !part.is_empty())
                    && (end == bytes.len() || bytes[end].is_ascii_whitespace());
                if valid && !names.iter().any(|name| name == token) {
                    names.push(token.to_string());
                }
                index = end.max(start);
            } else {
                index += 1;
            }
        }
    }
    names
}

/// The catalog decision given a step's computed state: replace, remove, or
/// keep the catalog message. Pure decision factored out of the async
/// listener for direct testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogDecision {
    /// Nothing to do.
    Keep,
    /// Remove the existing catalog message.
    Remove,
    /// Insert the first publication.
    PublishFirst { text: String },
    /// Insert a replacement catalog.
    PublishUpdate { text: String },
    /// Replace the existing catalog message with fresh content.
    Replace { first: bool, text: String },
}

pub fn decide_catalog(
    history: &CatalogHistory,
    entries: &[SkillCatalogEntry],
    incomplete: bool,
    existing: Option<(&SkillCatalogSource,)>,
) -> CatalogDecision {
    let digest = digest_catalog_entries(entries, incomplete);
    if history.visible_digest.as_deref() == Some(&digest) {
        return if existing.is_none() {
            CatalogDecision::Keep
        } else {
            CatalogDecision::Remove
        };
    }
    if let Some((source,)) = existing {
        if digest_catalog_entries(&source.entries, source.incomplete) == digest {
            return CatalogDecision::Keep;
        }
    }
    if !history.published && entries.is_empty() && !incomplete {
        return if existing.is_none() {
            CatalogDecision::Keep
        } else {
            CatalogDecision::Remove
        };
    }
    let first = !history.published;
    let text = if first {
        render_catalog_message(entries, incomplete)
    } else {
        render_catalog_update(entries, incomplete)
    };
    if existing.is_some() {
        CatalogDecision::Replace { first, text }
    } else if first {
        CatalogDecision::PublishFirst { text }
    } else {
        CatalogDecision::PublishUpdate { text }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<SkillCatalogEntry> {
        vec![SkillCatalogEntry {
            name: "office".to_string(),
            description: "Office workflows".to_string(),
        }]
    }

    #[test]
    fn description_truncates_with_ellipsis() {
        assert_eq!(catalog_description("a  b\n c", 100), "a b c");
        let long = "x".repeat(600);
        let truncated = catalog_description(&long, 500);
        assert_eq!(truncated.len(), 500);
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn gesture_scanning_is_exact() {
        assert_eq!(invoked_skill_names(&["use /office now"]), vec!["office"]);
        assert_eq!(
            invoked_skill_names(&["/usr/bin path"]),
            Vec::<String>::new()
        );
        assert_eq!(
            invoked_skill_names(&["fractions 5/8 stay"]),
            Vec::<String>::new()
        );
        assert_eq!(
            invoked_skill_names(&["/office and /office twice"]),
            vec!["office"]
        );
        assert_eq!(
            invoked_skill_names(&["mid-word a/office no"]),
            Vec::<String>::new()
        );
        assert_eq!(
            invoked_skill_names(&["/good-skill yes"]),
            vec!["good-skill"]
        );
    }

    #[test]
    fn first_catalog_renders_exact_shape() {
        let text = render_catalog_message(&entries(), false);
        assert!(text.starts_with(
            "<system-reminder>\nA skill is a reusable set of task-specific instructions."
        ));
        assert!(
            text.contains("<available_skills>\n- `office`: Office workflows\n</available_skills>")
        );
        assert!(text.ends_with("</system-reminder>"));
        let update = render_catalog_update(&entries(), true);
        assert!(update.contains("Skill discovery is incomplete."));
        assert!(update.contains(incomplete_catalog_notice()));
    }

    #[test]
    fn decision_matrix() {
        let entries = entries();
        let digest = digest_catalog_entries(&entries, false);
        let history = CatalogHistory {
            visible_digest: Some(digest),
            published: true,
        };
        // Visible digest matches and nothing claimed: keep.
        assert_eq!(
            decide_catalog(&history, &entries, false, None),
            CatalogDecision::Keep
        );
        // Visible digest matches but a stale catalog message exists: remove it.
        let source = SkillCatalogSource {
            update: false,
            incomplete: false,
            entries: entries.clone(),
        };
        assert_eq!(
            decide_catalog(&history, &entries, false, Some((&source,))),
            CatalogDecision::Remove
        );
        // Never published, empty complete catalog: keep.
        let empty_history = CatalogHistory::default();
        assert_eq!(
            decide_catalog(&empty_history, &[], false, None),
            CatalogDecision::Keep
        );
        // First publication.
        match decide_catalog(&empty_history, &entries, false, None) {
            CatalogDecision::PublishFirst { text } => {
                assert!(text.contains("available in this session"))
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
