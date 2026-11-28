//! Durable `subagent/descriptor` payloads and their strict persisted schema.

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// The current descriptor format version.
pub const SUBAGENT_DESCRIPTOR_VERSION: u64 = 3;

/// Child tool scoping reapplied on resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolRestriction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<Vec<String>>,
}

/// A session-backed subagent that cannot be cold-resumed after its run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OneShotSubagentDescriptorData {
    pub version: u64,
    pub mode: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A session-backed subagent whose declared composition supports cold resume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ContinuableSubagentDescriptorData {
    pub version: u64,
    pub mode: String,
    pub provider: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_filter: Option<ToolRestriction>,
}

/// The supported durable subagent identity and optional continuation composition.
#[derive(Debug, Clone, PartialEq)]
pub enum SubagentDescriptorData {
    OneShot(OneShotSubagentDescriptorData),
    Continuable(ContinuableSubagentDescriptorData),
}

impl SubagentDescriptorData {
    pub fn mode(&self) -> &'static str {
        match self {
            Self::OneShot(_) => "one-shot",
            Self::Continuable(_) => "continuable",
        }
    }

    pub fn provider(&self) -> &str {
        match self {
            Self::OneShot(data) => &data.provider,
            Self::Continuable(data) => &data.provider,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::OneShot(data) => data.label.as_deref(),
            Self::Continuable(data) => Some(&data.label),
        }
    }
}

/// Continuable composition fields before the snapshot stamps their format version.
#[derive(Debug, Clone, PartialEq)]
pub struct ContinuableSubagentDescriptorInput {
    pub mode: String,
    pub provider: String,
    pub label: String,
    pub agent_provider: Option<String>,
    pub agent_model: Option<String>,
    pub agent_reasoning_effort: Option<String>,
    pub persona: Option<String>,
    pub tool_filter: Option<ToolRestriction>,
}

const BASE_KEYS: [&str; 4] = ["version", "mode", "provider", "label"];
const CONTINUABLE_EXTRA_KEYS: [&str; 5] = [
    "agentProvider",
    "agentModel",
    "agentReasoningEffort",
    "persona",
    "toolFilter",
];

fn is_integer_version(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|number| number.fract() == 0.0 && *number >= 0.0)
            .map(|number| number as u64)
    })
}

fn assert_known_keys(
    value: &dsh_prelude::serde_json::Map<String, Value>,
    keys: &[&str],
    path: &str,
) -> Result<(), String> {
    for key in value.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(format!(
                "persisted subagent descriptor {path} has unknown field \"{key}\""
            ));
        }
    }
    Ok(())
}

fn optional_string(
    value: &dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match value.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        _ => Err(format!(
            "persisted subagent descriptor {key} must be a string"
        )),
    }
}

fn optional_string_array(
    value: &dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, String> {
    match value.get(key) {
        None => Ok(None),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => Ok(Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect(),
        )),
        _ => Err(format!(
            "persisted subagent descriptor toolFilter.{key} must be an array of strings"
        )),
    }
}

fn parse_tool_filter(value: &Value) -> Result<ToolRestriction, String> {
    let Some(object) = value.as_object() else {
        return Err("persisted subagent descriptor toolFilter must be an object".to_owned());
    };
    assert_known_keys(
        value.as_object().expect("object"),
        &["allow", "deny"],
        "toolFilter",
    )?;
    let allow = optional_string_array(object, "allow")?;
    let deny = optional_string_array(object, "deny")?;
    if allow.is_none() && deny.is_none() {
        return Err(
            "persisted subagent descriptor toolFilter must declare allow and/or deny".to_owned(),
        );
    }
    let _ = object;
    Ok(ToolRestriction { allow, deny })
}

/// Validate one persisted descriptor payload for the current runtime.
pub fn parse_subagent_descriptor(value: &Value) -> Result<Option<SubagentDescriptorData>, String> {
    let Some(object) = value.as_object() else {
        return Err("persisted subagent descriptor payload must be an object".to_owned());
    };
    let Some(version_value) = object.get("version") else {
        return Err("persisted subagent descriptor version must be a number".to_owned());
    };
    let Some(version) = is_integer_version(version_value) else {
        return Err("persisted subagent descriptor version must be a number".to_owned());
    };
    if version != SUBAGENT_DESCRIPTOR_VERSION {
        return Ok(None);
    }

    let mode = object.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode != "one-shot" && mode != "continuable" {
        return Err(
            "persisted subagent descriptor mode must be \"one-shot\" or \"continuable\"".to_owned(),
        );
    }
    let keys: Vec<&str> = if mode == "one-shot" {
        BASE_KEYS.to_vec()
    } else {
        BASE_KEYS
            .iter()
            .copied()
            .chain(CONTINUABLE_EXTRA_KEYS.iter().copied())
            .collect()
    };
    assert_known_keys(object, &keys, "payload")?;

    let provider = object
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| "persisted subagent descriptor provider must be a string".to_owned())?;
    if mode == "one-shot" {
        return Ok(Some(SubagentDescriptorData::OneShot(
            OneShotSubagentDescriptorData {
                version: SUBAGENT_DESCRIPTOR_VERSION,
                mode: mode.to_owned(),
                provider: provider.to_owned(),
                label: optional_string(object, "label")?,
            },
        )));
    }
    let label = object
        .get("label")
        .and_then(Value::as_str)
        .ok_or_else(|| "persisted subagent descriptor label must be a string".to_owned())?;
    Ok(Some(SubagentDescriptorData::Continuable(
        ContinuableSubagentDescriptorData {
            version: SUBAGENT_DESCRIPTOR_VERSION,
            mode: mode.to_owned(),
            provider: provider.to_owned(),
            label: label.to_owned(),
            agent_provider: optional_string(object, "agentProvider")?,
            agent_model: optional_string(object, "agentModel")?,
            agent_reasoning_effort: optional_string(object, "agentReasoningEffort")?,
            persona: optional_string(object, "persona")?,
            tool_filter: match object.get("toolFilter") {
                None => None,
                Some(filter) => Some(parse_tool_filter(filter)?),
            },
        },
    )))
}

/// Validate and detach a continuable descriptor input.
pub fn snapshot_subagent_descriptor(
    input: ContinuableSubagentDescriptorInput,
) -> Result<ContinuableSubagentDescriptorData, String> {
    if input.mode != "continuable" {
        return Err("subagent descriptor is not losslessly JSON-serializable".to_owned());
    }
    Ok(ContinuableSubagentDescriptorData {
        version: SUBAGENT_DESCRIPTOR_VERSION,
        mode: input.mode,
        provider: input.provider,
        label: input.label,
        agent_provider: input.agent_provider,
        agent_model: input.agent_model,
        agent_reasoning_effort: input.agent_reasoning_effort,
        persona: input.persona,
        tool_filter: input.tool_filter,
    })
}

/// Fold a persisted child log to its supported descriptor. The first
/// `subagent/descriptor` event is authoritative.
pub fn fold_subagent_descriptor(
    events: &[EventEnvelope],
) -> Result<Option<SubagentDescriptorData>, String> {
    let Some(event) = events
        .iter()
        .find(|event| event.kind == "subagent/descriptor")
    else {
        return Ok(None);
    };
    parse_subagent_descriptor(&event.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_current_strict_descriptor() {
        let parsed = parse_subagent_descriptor(&json!({
            "version": 3,
            "mode": "continuable",
            "provider": "spawn",
            "label": "research",
            "toolFilter": {"allow": ["read_file"]}
        }))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.label(), Some("research"));
    }

    #[test]
    fn rejects_unknown_keys_and_ignores_other_versions() {
        assert!(
            parse_subagent_descriptor(
                &json!({"version":3,"mode":"one-shot","provider":"x","extra":1})
            )
            .unwrap_err()
            .contains("unknown field")
        );
        assert!(
            parse_subagent_descriptor(&json!({"version":2,"mode":"one-shot","provider":"x"}))
                .unwrap()
                .is_none()
        );
    }
}
