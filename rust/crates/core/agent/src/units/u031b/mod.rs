//! Agent registry, handles, model-selection projection, turn-boundary projection,
//! archive admission, and consumed-work tracking.
//!
//! Ported from `packages/core/agent/src/{index,types,runtime-types,model-selection,projection,dispatch,archive-admission,consumed-work}.ts`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Live operational status of an Agent. Disposal is not a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum AgentRuntimeStatus {
    #[default]
    Idle,
    Running,
}

/// Source reason passed to `agent/created`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionStartSource {
    Startup,
    Resume,
    Clear,
    Compact,
}

/// Delivery target for `Agent::send`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SendTarget {
    NextTurn,
    NextStep,
}

/// Fixed send presets (`followup`, `steer`, `inject`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendPreset {
    pub target: SendTarget,
    pub wakeup: bool,
}

impl SendPreset {
    pub const FOLLOWUP: Self = Self {
        target: SendTarget::NextTurn,
        wakeup: true,
    };
    pub const STEER: Self = Self {
        target: SendTarget::NextStep,
        wakeup: true,
    };
    pub const INJECT: Self = Self {
        target: SendTarget::NextStep,
        wakeup: false,
    };
}

/// Per-agent model and generation options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

impl AgentOptions {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(mt) = self.max_tokens
            && (mt == 0 || mt > MAX_SAFE_INTEGER)
        {
            return Err("AgentOptions.maxTokens must be a positive safe integer".into());
        }
        Ok(())
    }
}

/// Complete model selection record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Model-selection projection state (`lastUsed`, `pending`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelectionProjectionState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<ModelSelection>,
}

impl ModelSelectionProjectionState {
    /// Fold `model/selection` and `request/header` events.
    pub fn apply(&mut self, event: &EventEnvelope) {
        match event.kind.as_str() {
            "model/selection" => {
                if let (Some(provider), Some(model)) = (
                    event.data.get("provider").and_then(Value::as_str),
                    event.data.get("model").and_then(Value::as_str),
                ) {
                    self.pending = Some(ModelSelection {
                        provider: provider.to_owned(),
                        model: model.to_owned(),
                        reasoning_effort: event
                            .data
                            .get("reasoningEffort")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    });
                }
            }
            "request/header" => {
                let header = event.data.get("header").unwrap_or(&event.data);
                let cfg = header.get("config").unwrap_or(header);
                if let (Some(provider), Some(model)) = (
                    cfg.get("provider").and_then(Value::as_str),
                    cfg.get("model").and_then(Value::as_str),
                ) {
                    let adapter_defaulted_effort = header
                        .get("adapterDefaults")
                        .and_then(|defaults| defaults.get("reasoningEffort"))
                        .and_then(Value::as_bool)
                        == Some(true);
                    let used = ModelSelection {
                        provider: provider.to_owned(),
                        model: model.to_owned(),
                        reasoning_effort: if adapter_defaulted_effort {
                            None
                        } else {
                            cfg.get("reasoningEffort")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned)
                        },
                    };
                    if self.pending.as_ref() == Some(&used) {
                        self.pending = None;
                    }
                    self.last_used = Some(used);
                }
            }
            _ => {}
        }
    }

    /// Precedence: recorded pending choice > last request > live options.
    pub fn current(&self, live_options: &AgentOptions) -> Option<ModelSelection> {
        if let Some(p) = &self.pending {
            return Some(p.clone());
        }
        if let Some(last) = &self.last_used {
            return Some(last.clone());
        }
        match (&live_options.provider, &live_options.model) {
            (Some(provider), Some(model)) => Some(ModelSelection {
                provider: provider.clone(),
                model: model.clone(),
                reasoning_effort: live_options.reasoning_effort.clone(),
            }),
            _ => None,
        }
    }
}

/// Latest step boundary recorded in the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct StepBoundary {
    pub kind: StepBoundaryKind,
    pub seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum StepBoundaryKind {
    Start,
    End,
}

/// Turn-boundary projection readable without a live Agent (`turnBoundaryOf(session)`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TurnBoundaryProjection {
    pub open_turn_start_seq: Option<u64>,
    pub last_step_start_seq: Option<u64>,
    pub last_step_boundary: Option<StepBoundary>,
    /// Zero until a turn is recorded; this is a nonnegative counter, not an Option.
    pub last_turn: u64,
}

impl TurnBoundaryProjection {
    pub fn from_events(events: &[EventEnvelope]) -> Self {
        let mut proj = Self::default();
        for ev in events {
            proj.apply(ev);
        }
        proj
    }

    pub fn apply(&mut self, event: &EventEnvelope) {
        match event.kind.as_str() {
            "turn/start" => {
                self.open_turn_start_seq = Some(event.seq.get());
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    self.last_turn = turn;
                }
            }
            "turn/end" => {
                self.open_turn_start_seq = None;
            }
            "step/start" => {
                self.last_step_start_seq = Some(event.seq.get());
                self.last_step_boundary = Some(StepBoundary {
                    kind: StepBoundaryKind::Start,
                    seq: event.seq.get(),
                });
            }
            "step/end" => {
                self.last_step_boundary = Some(StepBoundary {
                    kind: StepBoundaryKind::End,
                    seq: event.seq.get(),
                });
            }
            _ => {}
        }
    }
}

/// Entry tracked inside `AgentRegistry`.
#[derive(Debug, Clone)]
pub struct RegisteredAgent {
    pub id: SessionId,
    pub status: AgentRuntimeStatus,
    pub options: AgentOptions,
    pub start_source: SessionStartSource,
    pub maintenance_active: bool,
}

/// Registry owning active Agents, archive admission checks, and idempotent disposal.
#[derive(Clone, Default)]
pub struct AgentRegistry {
    agents: Arc<RwLock<HashMap<SessionId, RegisteredAgent>>>,
}

impl AgentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, agent: RegisteredAgent) -> Result<(), String> {
        agent.options.validate()?;
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if guard.contains_key(&agent.id) {
            return Err(format!("agent already registered: {}", agent.id));
        }
        guard.insert(agent.id.clone(), agent);
        Ok(())
    }

    pub fn get(&self, id: &SessionId) -> Option<RegisteredAgent> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .get(id)
            .cloned()
    }

    pub fn set_status(&self, id: &SessionId, status: AgentRuntimeStatus) -> bool {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if let Some(agent) = guard.get_mut(id) {
            agent.status = status;
            true
        } else {
            false
        }
    }

    /// Maintenance runs only when the agent is idle and no other maintenance task owns it.
    pub fn try_begin_maintenance(&self, id: &SessionId) -> Result<(), String> {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        let agent = guard
            .get_mut(id)
            .ok_or_else(|| format!("agent not found: {id}"))?;
        if agent.status != AgentRuntimeStatus::Idle {
            return Err("cannot run maintenance while agent is running".into());
        }
        if agent.maintenance_active {
            return Err("another maintenance task already owns this agent".into());
        }
        agent.maintenance_active = true;
        Ok(())
    }

    pub fn end_maintenance(&self, id: &SessionId) {
        let mut guard = self.agents.write().expect("agent registry poisoned");
        if let Some(agent) = guard.get_mut(id) {
            agent.maintenance_active = false;
        }
    }

    /// Archive admission: a session with a running or maintenance-owned agent cannot be archived.
    pub fn can_archive(&self, id: &SessionId) -> Result<(), String> {
        let guard = self.agents.read().expect("agent registry poisoned");
        if let Some(agent) = guard.get(id)
            && (agent.status == AgentRuntimeStatus::Running || agent.maintenance_active)
        {
            return Err(format!("cannot archive active session {id}"));
        }
        Ok(())
    }

    /// Idempotent disposal: removes the agent from the registry.
    pub fn dispose(&self, id: &SessionId) -> Option<RegisteredAgent> {
        self.agents
            .write()
            .expect("agent registry poisoned")
            .remove(id)
    }

    pub fn list(&self) -> Vec<RegisteredAgent> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .values()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use dsh_prelude::serde_json::json;

    #[test]
    fn model_selection_precedence_and_clear_on_matching_header() {
        let mut state = ModelSelectionProjectionState::default();
        let live = AgentOptions {
            provider: Some("deepseek".into()),
            model: Some("deepseek-chat".into()),
            reasoning_effort: None,
            max_tokens: Some(4096),
        };
        assert_eq!(state.current(&live).unwrap().model, "deepseek-chat");

        state.apply(&EventEnvelope {
            kind: "model/selection".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1,
            data: json!({ "provider": "deepseek", "model": "deepseek-reasoner" }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        });
        assert_eq!(state.current(&live).unwrap().model, "deepseek-reasoner");
        assert!(state.pending.is_some());

        state.apply(&EventEnvelope {
            kind: "request/header".into(),
            seq: SessionSeq::try_from(1).unwrap(),
            time: 2,
            data: json!({ "header": { "config": { "provider": "deepseek", "model": "deepseek-reasoner" } } }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        });
        assert!(state.pending.is_none());
        assert_eq!(state.last_used.as_ref().unwrap().model, "deepseek-reasoner");
    }

    #[test]
    fn registry_maintenance_and_archive_admission() {
        let reg = AgentRegistry::new();
        let id = SessionId::from("s-1");
        reg.register(RegisteredAgent {
            id: id.clone(),
            status: AgentRuntimeStatus::Idle,
            options: AgentOptions::default(),
            start_source: SessionStartSource::Startup,
            maintenance_active: false,
        })
        .unwrap();
        assert!(reg.can_archive(&id).is_ok());
        reg.try_begin_maintenance(&id).unwrap();
        assert!(reg.try_begin_maintenance(&id).is_err());
        assert!(reg.can_archive(&id).is_err());
        reg.end_maintenance(&id);
        assert!(reg.can_archive(&id).is_ok());
    }
}
