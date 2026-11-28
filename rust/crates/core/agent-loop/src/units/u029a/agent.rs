//! Pure helpers ported from `packages/core/agent-loop/src/agent.ts` and the
//! configuration-validation surface of `packages/core/agent-loop/src/index.ts`.
//!
//! `abortedCancelCause` has no separate port: the oracle copies the cancel
//! cause because JavaScript objects accrete a `stack` the durable log cannot
//! hold, while this workspace's `CancelCause` is already plain data, so
//! `Cancellation::cause()` returns exactly the fields `turn/end` records.

use dsh_prelude::serde_json::{Map, Value};

/// Safe-integer bound shared with the oracle (`Number.MAX_SAFE_INTEGER`).
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Remove adapter-derived values before plugins propose the next request
/// config (`requestProposal`). The oracle's `LlmCallConfig` is an open object;
/// the port operates on the plain JSON object exactly as the wire carries it.
///
/// `adapter_defaults_reasoning_effort` / `adapter_defaults_max_tokens` are the
/// header's `adapterDefaults` flags; absent flags keep the configured value.
pub fn request_proposal(
    config: &Map<String, Value>,
    adapter_defaults_reasoning_effort: bool,
    adapter_defaults_max_tokens: bool,
) -> Map<String, Value> {
    let mut proposal = config.clone();
    if adapter_defaults_reasoning_effort {
        proposal.remove("reasoningEffort");
    }
    if adapter_defaults_max_tokens {
        proposal.remove("maxTokens");
    }
    proposal
}

/// Reject an output-token cap that cannot be represented exactly on the
/// request wire (`assertAgentOptions`). The exact TypeError message is part of
/// the oracle's behavior.
pub fn assert_agent_max_tokens(max_tokens: Option<u64>) -> Result<(), AgentOptionsError> {
    if let Some(max_tokens) = max_tokens
        && (max_tokens == 0 || max_tokens > MAX_SAFE_INTEGER)
    {
        return Err(AgentOptionsError);
    }
    Ok(())
}

/// Exact `TypeError` the oracle raises for a non-representable cap.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("agent maxTokens must be a positive safe integer")]
pub struct AgentOptionsError;

/// One configured agent entry's identity inputs (`Config['agents']` rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredAgentIdentity<'a> {
    /// Stable config label used in logs and as the fresh combined-id prefix.
    pub id: &'a str,
    /// Optional stable identity for materialization-on-remount.
    pub session_id: Option<&'a str>,
    /// Optional persisted session to resume instead.
    pub resume_session_id: Option<&'a str>,
}

/// Identity validation failures with the oracle's exact messages.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfiguredAgentsError {
    #[error("agent \"{0}\": sessionId and resumeSessionId are mutually exclusive")]
    MutuallyExclusive(String),
    #[error(
        "agents \"{first}\" and \"{second}\" use duplicate exact session identity \"{identity}\""
    )]
    DuplicateIdentity {
        first: String,
        second: String,
        identity: String,
    },
}

/// Reject self-contained identity conflicts before any configured agent
/// starts (`validateConfiguredAgents`). `sessionId` conflicts with a non-empty
/// `resumeSessionId`; an empty resume id is treated as absent, exactly as the
/// oracle's `!== ''` guard.
pub fn validate_configured_agents(
    agents: &[ConfiguredAgentIdentity<'_>],
) -> Result<(), ConfiguredAgentsError> {
    let mut exact_identities: Vec<(&str, &str)> = Vec::new();
    for agent in agents {
        let resume = agent.resume_session_id.filter(|id| !id.is_empty());
        if agent.session_id.is_some() && resume.is_some() {
            return Err(ConfiguredAgentsError::MutuallyExclusive(
                agent.id.to_owned(),
            ));
        }
        let exact = resume.or(agent.session_id);
        let Some(exact) = exact else { continue };
        if let Some((first, _)) = exact_identities
            .iter()
            .find(|(_, identity)| *identity == exact)
        {
            return Err(ConfiguredAgentsError::DuplicateIdentity {
                first: (*first).to_owned(),
                second: agent.id.to_owned(),
                identity: exact.to_owned(),
            });
        }
        exact_identities.push((agent.id, exact));
    }
    Ok(())
}

/// Which launcher-owned identity key replaces a configured agent's identity
/// (`applyLauncherIdentities`): a launcher-supplied identity always replaces
/// both config keys so a config-supplied identity can never survive alongside
/// a launcher-supplied one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherIdentityApplication<'a> {
    /// `resumeSessionId` is set to this exact id; `sessionId` is dropped.
    Resume(&'a str),
    /// `sessionId` is set to this exact id; `resumeSessionId` is dropped.
    Fresh(&'a str),
}

/// Resolve how one configured entry's identity keys are rewritten, or `None`
/// when the launcher did not name the entry.
pub fn apply_launcher_identity<'a>(
    configured_id: &str,
    launcher_identities: &[(&str, &'a str, bool)],
) -> Option<LauncherIdentityApplication<'a>> {
    launcher_identities
        .iter()
        .find(|(id, _, _)| *id == configured_id)
        .map(|(_, session, resume)| {
            if *resume {
                LauncherIdentityApplication::Resume(session)
            } else {
                LauncherIdentityApplication::Fresh(session)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_drops_only_adapter_owned_keys() {
        let mut config = Map::new();
        config.insert("provider".into(), Value::from("deepseek"));
        config.insert("reasoningEffort".into(), Value::from("high"));
        config.insert("maxTokens".into(), Value::from(4096));
        let proposal = request_proposal(&config, true, false);
        assert!(proposal.contains_key("maxTokens"));
        assert!(!proposal.contains_key("reasoningEffort"));
        let proposal = request_proposal(&config, true, true);
        assert!(!proposal.contains_key("maxTokens"));
        assert!(proposal.contains_key("provider"));
    }

    #[test]
    fn max_tokens_validation_matches_safe_integer_rule() {
        assert!(assert_agent_max_tokens(None).is_ok());
        assert!(assert_agent_max_tokens(Some(1)).is_ok());
        assert!(assert_agent_max_tokens(Some(MAX_SAFE_INTEGER)).is_ok());
        assert_eq!(
            assert_agent_max_tokens(Some(0)).unwrap_err().to_string(),
            "agent maxTokens must be a positive safe integer"
        );
        assert!(assert_agent_max_tokens(Some(MAX_SAFE_INTEGER + 1)).is_err());
    }

    #[test]
    fn configured_identity_conflicts_carry_exact_messages() {
        let agents = [ConfiguredAgentIdentity {
            id: "main",
            session_id: Some("s1"),
            resume_session_id: Some("s2"),
        }];
        assert_eq!(
            validate_configured_agents(&agents).unwrap_err().to_string(),
            "agent \"main\": sessionId and resumeSessionId are mutually exclusive"
        );
        let agents = [
            ConfiguredAgentIdentity {
                id: "a",
                session_id: Some("same"),
                resume_session_id: None,
            },
            ConfiguredAgentIdentity {
                id: "b",
                session_id: None,
                resume_session_id: Some("same"),
            },
        ];
        assert_eq!(
            validate_configured_agents(&agents).unwrap_err().to_string(),
            "agents \"a\" and \"b\" use duplicate exact session identity \"same\""
        );
        // An empty resume id is absent, so no conflict arises.
        let agents = [ConfiguredAgentIdentity {
            id: "a",
            session_id: Some("x"),
            resume_session_id: Some(""),
        }];
        assert!(validate_configured_agents(&agents).is_ok());
    }

    #[test]
    fn launcher_identity_replaces_both_keys() {
        let identities = [("main", "exact-id", true)];
        assert_eq!(
            apply_launcher_identity("main", &identities),
            Some(LauncherIdentityApplication::Resume("exact-id"))
        );
        let identities = [("main", "exact-id", false)];
        assert_eq!(
            apply_launcher_identity("main", &identities),
            Some(LauncherIdentityApplication::Fresh("exact-id"))
        );
        assert_eq!(apply_launcher_identity("other", &identities), None);
    }
}
