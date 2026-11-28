//! Rust port of `packages/experimental/skill-badge` (unit `u076a`).
//!
//! Bundled `dsh-badge` skill provider. The skill service contract is
//! cross-lane; this crate implements the provider's complete behavior behind
//! the narrow facade types mirroring `dsh-skill`'s SkillProvider seam.

/// Provider name reported on candidates and definitions.
pub const PROVIDER_NAME: &str = "dsh-badge";

/// Rank of bundled skills in the skill service (`BUNDLED_SKILL_RANK`).
pub const BUNDLED_SKILL_RANK: u32 = 600;

/// The skill body markdown, embedded verbatim from the package assets.
pub const SKILL_BODY: &str =
    include_str!("../../../../../../../packages/experimental/skill-badge/assets/dsh-badge.md");

/// Model- and user-facing invocation flags of the bundled skill.
pub const MODEL_INVOCABLE: bool = true;
/// Whether users may invoke the skill directly.
pub const USER_INVOCABLE: bool = true;

/// The candidate description, verbatim — model-visible contract text.
pub const DESCRIPTION: &str = "Add the official “powered by dsh” badge to documents, pull requests, merge requests, and other content produced with DeepSeek Harness. Use whenever creating a pull request or merge request. Also use when the user asks for a dsh badge, powered-by-dsh attribution, or a reusable dsh badge asset or snippet.";

/// Invocation metadata of a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillInvocation {
    /// Whether the model may invoke the skill.
    pub model_invocable: bool,
    /// Whether the user may invoke the skill.
    pub user_invocable: bool,
}

/// How a skill's resource files are addressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillResourceBase {
    /// A directory on the host filesystem.
    Directory(String),
}

/// Narrow facade of `dsh-skill`'s SkillCandidate: everything the skill
/// service needs to list the skill without loading its body.
#[derive(Debug, Clone)]
pub struct SkillCandidate {
    /// Skill name.
    pub name: &'static str,
    /// Model-visible description.
    pub description: &'static str,
    /// Invocation flags.
    pub invocation: SkillInvocation,
    /// Owning provider name.
    pub provider: &'static str,
    /// Source class; bundled for shipped skills.
    pub source: &'static str,
    /// Where auxiliary resources live.
    pub resource_base: SkillResourceBase,
    /// Ordering rank; bundled skills use [`BUNDLED_SKILL_RANK`].
    pub rank: u32,
}

/// A fully loaded skill definition: the candidate plus its body content.
#[derive(Debug, Clone)]
pub struct SkillDefinition {
    /// Skill name.
    pub name: &'static str,
    /// Model-visible description.
    pub description: &'static str,
    /// Invocation flags.
    pub invocation: SkillInvocation,
    /// Owning provider name.
    pub provider: &'static str,
    /// Source class.
    pub source: &'static str,
    /// Where auxiliary resources live.
    pub resource_base: SkillResourceBase,
    /// The skill body markdown.
    pub content: String,
}

const INVOCATION: SkillInvocation = SkillInvocation {
    model_invocable: MODEL_INVOCABLE,
    user_invocable: USER_INVOCABLE,
};

fn resource_base() -> SkillResourceBase {
    SkillResourceBase::Directory("assets".to_string())
}

/// The one candidate this provider lists.
pub fn candidate() -> SkillCandidate {
    SkillCandidate {
        name: "dsh-badge",
        description: DESCRIPTION,
        invocation: INVOCATION,
        provider: PROVIDER_NAME,
        source: "bundled",
        resource_base: resource_base(),
        rank: BUNDLED_SKILL_RANK,
    }
}

/// Narrow facade of the `dsh-skill` provider seam this package implements.
pub trait SkillProvider {
    /// Provider name.
    fn name(&self) -> &'static str;
    /// List the provider's candidates without loading bodies.
    fn list(&self) -> Vec<SkillCandidate>;
    /// Load one candidate's full definition.
    fn get(&self, candidate: &SkillCandidate) -> SkillDefinition;
}

/// The bundled `dsh-badge` provider.
pub struct BadgeSkillProvider;

impl SkillProvider for BadgeSkillProvider {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn list(&self) -> Vec<SkillCandidate> {
        vec![candidate()]
    }

    fn get(&self, candidate: &SkillCandidate) -> SkillDefinition {
        SkillDefinition {
            name: candidate.name,
            description: candidate.description,
            invocation: candidate.invocation,
            provider: candidate.provider,
            source: candidate.source,
            resource_base: candidate.resource_base.clone(),
            content: SKILL_BODY.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_lists_one_bundled_candidate() {
        let provider = BadgeSkillProvider;
        assert_eq!(provider.name(), "dsh-badge");
        let list = provider.list();
        assert_eq!(list.len(), 1);
        let candidate = &list[0];
        assert_eq!(candidate.name, "dsh-badge");
        assert_eq!(candidate.source, "bundled");
        assert_eq!(candidate.rank, 600);
        assert!(candidate.invocation.model_invocable);
        assert!(candidate.invocation.user_invocable);
    }

    #[test]
    fn definition_carries_the_embedded_body() {
        let provider = BadgeSkillProvider;
        let definition = provider.get(&provider.list()[0]);
        assert_eq!(definition.content, SKILL_BODY);
        assert!(definition.content.contains("powered by dsh") || !definition.content.is_empty());
    }

    #[test]
    fn body_asset_is_nonempty_markdown() {
        assert!(SKILL_BODY.len() > 100);
    }
}
