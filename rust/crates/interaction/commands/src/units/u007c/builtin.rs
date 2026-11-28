//! First-party command identities and input spellings shared by Host and
//! Client adapters. Mirrors `packages/interaction/commands/src/builtin.ts`.

use serde::{Deserialize, Serialize};

use super::brand::CommandDefinitionId;
use super::types::CommandDescriptor;

/// Stable first-party capabilities, independent of their registered command
/// names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuiltinCommandName {
    Goal,
    Plan,
    Feedback,
    Compact,
    Permission,
    Export,
}

impl BuiltinCommandName {
    pub const ALL: [BuiltinCommandName; 6] = [
        Self::Goal,
        Self::Plan,
        Self::Feedback,
        Self::Compact,
        Self::Permission,
        Self::Export,
    ];

    /// The first-party plugin identity owning this capability.
    pub fn definition_id(self) -> &'static str {
        match self {
            Self::Goal => "@deepseek-ai/dsh-command-goal",
            Self::Plan => "@deepseek-ai/dsh-plan-mode",
            Self::Feedback => "@deepseek-ai/dsh-command-feedback",
            Self::Compact => "@deepseek-ai/dsh-command-compact",
            Self::Permission => "@deepseek-ai/dsh-permission-presets",
            Self::Export => "@deepseek-ai/dsh-session-log-export",
        }
    }

    /// English spelling recognized by command input.
    pub fn token_en(self) -> &'static str {
        match self {
            Self::Goal => "goal",
            Self::Plan => "plan",
            Self::Feedback => "feedback",
            Self::Compact => "compact",
            Self::Permission => "permission",
            Self::Export => "export",
        }
    }

    /// Simplified Chinese spelling recognized by command input.
    pub fn token_zh(self) -> &'static str {
        match self {
            Self::Goal => "目标",
            Self::Plan => "计划",
            Self::Feedback => "反馈",
            Self::Compact => "压缩",
            Self::Permission => "权限",
            Self::Export => "导出",
        }
    }
}

/// Identify a first-party definition after scoped shadowing.
///
/// Returns its capability name, or `None` for another definition.
pub fn builtin_command_name(descriptor: &CommandDescriptor) -> Option<BuiltinCommandName> {
    let definition_id = descriptor.definition_id.as_ref()?;
    BuiltinCommandName::ALL
        .into_iter()
        .find(|name| definition_id.as_str() == name.definition_id())
}

/// Resolve a typed spelling through the first-party token aliases, without
/// consulting the catalog. Both the English and Simplified Chinese spellings
/// select the same capability.
pub fn builtin_token_alias(token: &str) -> Option<BuiltinCommandName> {
    BuiltinCommandName::ALL
        .into_iter()
        .find(|name| name.token_en() == token || name.token_zh() == token)
}

/// Resolve typed spelling without overriding an exact scoped command name.
///
/// `token` is the typed name without its leading slash; `descriptors` are the
/// effective descriptors in the receiving Agent's catalog. Aliases only
/// select their first-party definition.
pub fn resolve_command(
    token: &str,
    descriptors: &[CommandDescriptor],
) -> Option<CommandDescriptor> {
    if let Some(exact) = descriptors.iter().find(|d| d.name == token) {
        return Some(exact.clone());
    }
    let name = builtin_token_alias(token)?;
    let id = CommandDefinitionId::new(name.definition_id());
    descriptors
        .iter()
        .find(|d| d.definition_id.as_ref() == Some(&id))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(definition_id: Option<&str>, name: &str) -> CommandDescriptor {
        CommandDescriptor {
            definition_id: definition_id.map(CommandDefinitionId::new),
            name: name.to_owned(),
            description: "d".to_owned(),
            input: None,
        }
    }

    #[test]
    fn exact_name_wins_over_alias() {
        // A scoped command literally named "plan" shadows the builtin alias.
        let descriptors = vec![descriptor(None, "plan")];
        let resolved = resolve_command("plan", &descriptors).unwrap();
        assert_eq!(resolved.definition_id, None);
    }

    #[test]
    fn zh_alias_selects_first_party_definition() {
        let descriptors = vec![descriptor(Some("@deepseek-ai/dsh-plan-mode"), "plan")];
        let resolved = resolve_command("计划", &descriptors).unwrap();
        assert_eq!(
            builtin_command_name(&resolved),
            Some(BuiltinCommandName::Plan)
        );
    }

    #[test]
    fn unknown_token_resolves_nothing() {
        let descriptors = vec![descriptor(Some("@deepseek-ai/dsh-plan-mode"), "plan")];
        assert!(resolve_command("nope", &descriptors).is_none());
    }

    #[test]
    fn alias_without_first_party_definition_resolves_nothing() {
        let descriptors = vec![descriptor(None, "other")];
        assert!(resolve_command("plan", &descriptors).is_none());
    }
}
