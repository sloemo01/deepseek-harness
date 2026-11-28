//! The packaged `feishu` entry skill: DSH guidance, the index of the guides
//! embedded in lark-cli, and how to open them.

use super::FeishuError;
use dsh_prelude::{async_trait, yaml_rust2, yaml_rust2::Yaml, yaml_rust2::YamlLoader};
use dsh_skill_skill::units::u031c::{
    BUNDLED_SKILL_RANK, SkillCandidate, SkillDefinition, SkillInvocationPolicy, SkillLookupOptions,
    SkillProvider, SkillProviderObservation, SkillResourceBase, SkillSummary, is_skill_name,
};
use std::sync::Arc;

/// Exact packaged entry skill content, embedded so native builds do not depend
/// on a TypeScript source tree at runtime.
pub const PACKAGED_SKILL: &str = include_str!("skills/feishu/SKILL.md");

/// Logical locator used when the embedded packaged skill is registered without
/// materializing it as a file. The locator is provider-opaque catalog data.
pub const PACKAGED_SKILL_LOCATOR: &str = "embedded:feishu/skills/feishu/SKILL.md";

/// The guides are not files: the loaded entry tells the model to open them through lark-cli.
pub const RESOURCES: &str =
    "Embedded lark-cli guides; open them with the skills read command given in the loaded skill.";

fn frontmatter(raw: &str) -> Option<(&str, usize)> {
    let prefix = if raw.starts_with("---\r\n") {
        5
    } else if raw.starts_with("---\n") {
        4
    } else {
        return None;
    };
    let rest = &raw[prefix..];
    for (newline, _) in rest.match_indices('\n') {
        let after_newline = newline + 1;
        if !rest[after_newline..].starts_with("---") {
            continue;
        }
        let after_marker = after_newline + 3;
        let trailing = if after_marker == rest.len() {
            Some(0)
        } else if rest[after_marker..].starts_with("\r\n") {
            Some(2)
        } else if rest[after_marker..].starts_with('\n') {
            Some(1)
        } else {
            None
        };
        let Some(trailing) = trailing else {
            continue;
        };
        let capture_end = if newline > 0 && rest.as_bytes()[newline - 1] == b'\r' {
            newline - 1
        } else {
            newline
        };
        return Some((&rest[..capture_end], prefix + after_marker + trailing));
    }
    None
}

fn yaml_string(hash: &yaml_rust2::yaml::Hash, key: &str) -> Option<String> {
    hash.iter().find_map(|(name, value)| {
        if matches!(name, Yaml::String(name) if name == key) {
            match value {
                Yaml::String(value) => Some(value.clone()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn parse_frontmatter(entry: &str, raw: &str) -> Result<(String, String, String), FeishuError> {
    let Some((block, consumed)) = frontmatter(raw) else {
        return Err(FeishuError::new(format!(
            "feishu: {entry} has no YAML frontmatter"
        )));
    };
    let invalid = || {
        FeishuError::new(format!(
            "feishu: {entry} needs a skill name and a description in its frontmatter"
        ))
    };
    let documents = YamlLoader::load_from_str(block).map_err(|_| invalid())?;
    if documents.len() != 1 {
        return Err(invalid());
    }
    let Yaml::Hash(hash) = &documents[0] else {
        return Err(invalid());
    };
    let Some(name) = yaml_string(hash, "name").filter(|name| is_skill_name(name)) else {
        return Err(invalid());
    };
    let Some(description) =
        yaml_string(hash, "description").filter(|description| !description.is_empty())
    else {
        return Err(invalid());
    };
    Ok((name, description, raw[consumed..].trim().to_string()))
}

/// Lists the packaged entry without running lark-cli; the entry is read once,
/// when the provider is constructed.
#[derive(Debug)]
pub struct FeishuSkillProvider {
    candidate: SkillCandidate,
    content: String,
}

impl FeishuSkillProvider {
    /// Read an entry file whose YAML frontmatter gives the skill's name and description.
    pub fn new(entry: &str) -> Result<Self, FeishuError> {
        let raw =
            std::fs::read_to_string(entry).map_err(|error| FeishuError::new(error.to_string()))?;
        Self::from_content(entry, &raw)
    }

    /// Construct the provider from already-loaded entry content.
    pub fn from_content(locator: &str, raw: &str) -> Result<Self, FeishuError> {
        let (name, description, content) = parse_frontmatter(locator, raw)?;
        let candidate = SkillCandidate {
            summary: SkillSummary {
                path: None,
                name,
                description,
                when_to_use: None,
                invocation: SkillInvocationPolicy {
                    model_invocable: true,
                    user_invocable: true,
                },
                source: "bundled".into(),
                provider: "feishu".into(),
                resource_base: Some(SkillResourceBase::Opaque {
                    description: RESOURCES.into(),
                }),
            },
            rank: BUNDLED_SKILL_RANK,
            locator: Arc::new(locator.to_string()),
            metadata: None,
        };
        Ok(Self { candidate, content })
    }

    /// Construct the provider for the embedded packaged entry.
    pub fn packaged() -> Result<Self, FeishuError> {
        Self::from_content(PACKAGED_SKILL_LOCATOR, PACKAGED_SKILL)
    }

    /// The single catalog candidate, for tests and synchronous adapters.
    pub fn candidate(&self) -> SkillCandidate {
        self.candidate.clone()
    }

    /// The complete skill definition, for tests and synchronous adapters.
    pub fn definition(&self) -> SkillDefinition {
        SkillDefinition {
            summary: self.candidate.summary.clone(),
            content: self.content.clone(),
            metadata: None,
        }
    }
}

#[async_trait]
impl SkillProvider for FeishuSkillProvider {
    fn name(&self) -> &str {
        "feishu"
    }

    async fn list(
        &self,
        _options: &SkillLookupOptions,
    ) -> Result<SkillProviderObservation, dsh_skill_skill::units::u031c::SkillError> {
        Ok(SkillProviderObservation {
            candidates: vec![self.candidate.clone()],
            complete: true,
        })
    }

    async fn get(
        &self,
        _candidate: &SkillCandidate,
        _options: &SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, dsh_skill_skill::units::u031c::SkillError> {
        Ok(Some(self.definition()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_entry_matches_the_packaged_contract() {
        let provider = FeishuSkillProvider::packaged().unwrap();
        let candidate = provider.candidate();
        assert_eq!(candidate.summary.name, "feishu");
        assert_eq!(candidate.summary.provider, "feishu");
        assert_eq!(candidate.summary.source, "bundled");
        assert_eq!(candidate.rank, BUNDLED_SKILL_RANK);
        assert!(candidate.summary.invocation.model_invocable);
        assert!(candidate.summary.invocation.user_invocable);
        assert_eq!(
            candidate.summary.resource_base,
            Some(SkillResourceBase::Opaque {
                description: RESOURCES.into()
            })
        );
        let definition = provider.definition();
        assert!(definition.content.starts_with("# Feishu in DSH"));
        assert!(definition.content.contains(
            "open one with `lark-cli skills read <name>` in the Host Shell, not with the skill tool"
        ));
        assert!(!definition.content.contains("name: feishu"));
    }

    #[test]
    fn parses_crlf_frontmatter_and_trims_the_body() {
        let raw = "---\r\nname: feishu\r\ndescription: Use Feishu.\r\n---\r\n\r\nbody\r\n";
        let provider = FeishuSkillProvider::from_content("/tmp/SKILL.md", raw).unwrap();
        assert_eq!(provider.candidate().summary.description, "Use Feishu.");
        assert_eq!(provider.definition().content, "body");
    }

    #[test]
    fn refuses_missing_or_incomplete_frontmatter_with_exact_messages() {
        let missing =
            FeishuSkillProvider::from_content("/x/SKILL.md", "# No frontmatter\n").unwrap_err();
        assert_eq!(
            missing.message(),
            "feishu: /x/SKILL.md has no YAML frontmatter"
        );
        let invalid = FeishuSkillProvider::from_content(
            "/x/SKILL.md",
            "---\nname: Not A Skill\n---\n\nbody\n",
        )
        .unwrap_err();
        assert_eq!(
            invalid.message(),
            "feishu: /x/SKILL.md needs a skill name and a description in its frontmatter"
        );
    }

    #[test]
    fn indexes_every_lark_cli_1097_guide_exactly_once() {
        let expected = [
            "lark-approval",
            "lark-apps",
            "lark-attendance",
            "lark-base",
            "lark-calendar",
            "lark-contact",
            "lark-doc",
            "lark-drive",
            "lark-event",
            "lark-im",
            "lark-mail",
            "lark-markdown",
            "lark-meeting",
            "lark-minutes",
            "lark-note",
            "lark-okr",
            "lark-openapi-explorer",
            "lark-shared",
            "lark-sheets",
            "lark-skill-maker",
            "lark-slides",
            "lark-task",
            "lark-vc",
            "lark-vc-agent",
            "lark-whiteboard",
            "lark-wiki",
            "lark-workflow-meeting-summary",
            "lark-workflow-standup-report",
        ];
        let provider = FeishuSkillProvider::packaged().unwrap();
        let content = provider.definition().content;
        let mut indexed: Vec<&str> = content
            .lines()
            .filter_map(|line| {
                let line = line.strip_prefix("- `")?;
                Some(&line[..line.find("`:")?])
            })
            .collect();
        indexed.sort_unstable();
        assert_eq!(indexed, expected);
    }
}
