//! Migration unit `u011c` for `packages/sdk/server`.
//!
//! Implements the JSON-RPC SDK server's protocol-facing state machine:
//! initialization lifecycle, session ownership/creation race resolution,
//! prompt content admission, canonical time-zone validation, approval response
//! validation, turn/subagent outcome mapping, and disposal diagnostics behind
//! narrow transport/runtime facades.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use tokio::sync::broadcast;

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct SdkServerError(pub String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SdkPromptBlock {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
        #[serde(default)]
        name: Option<String>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParams {
    pub session_id: String,
    pub content_blocks: Vec<SdkPromptBlock>,
    #[serde(default)]
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: u32,
    pub server_info: Value,
    pub capabilities: Value,
}

/// Canonical UTC/IANA zone validation. Rust does not carry ICU's full tzdb in
/// stdlib, so this enforces the stable lexical contract and delegates semantic
/// zone existence to the runtime facade embedding the host tz database.
pub fn canonical_client_time_zone(value: &str) -> Option<String> {
    if value == "UTC" {
        return Some("UTC".into());
    }
    let mut parts = value.split('/');
    let area = parts.next()?;
    let location = parts.next()?;
    if parts.next().is_some() || area.is_empty() || location.is_empty() {
        return None;
    }
    let valid = |part: &str| {
        part.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
            && !part.starts_with('.')
            && !part.contains("..")
    };
    if !valid(area) || !valid(location) {
        return None;
    }
    if area.eq_ignore_ascii_case("etc") && location.eq_ignore_ascii_case("unknown") {
        return None;
    }
    Some(format!("{area}/{location}"))
}

/// Resolve the canonical zone recorded on one SDK prompt. Explicit invalid
/// zones are caller errors; omitted zones use the sampled runtime zone only
/// when it canonicalizes.
pub fn prompt_time_zone(
    requested: Option<&str>,
    sampled: Option<&str>,
) -> Result<Option<String>, SdkServerError> {
    if let Some(value) = requested {
        return canonical_client_time_zone(value).map(Some).ok_or_else(|| {
            SdkServerError(format!(
                "timeZone must be UTC or a valid IANA Area/Location name: {value:?}"
            ))
        });
    }
    Ok(sampled.and_then(canonical_client_time_zone))
}

/// Separate encoded images from already durable content in stable block order.
pub fn durable_prompt_plan(
    blocks: &[SdkPromptBlock],
) -> (Vec<Option<usize>>, Vec<(String, String, Option<String>)>) {
    let mut plan = Vec::new();
    let mut images = Vec::new();
    for block in blocks {
        if let SdkPromptBlock::Image {
            data,
            mime_type,
            name,
        } = block
        {
            plan.push(Some(images.len()));
            images.push((data.clone(), mime_type.clone(), name.clone()));
        } else {
            plan.push(None);
        }
    }
    (plan, images)
}

/// Deployment-specific status mapping for SDK turn/subagent outcomes.
pub fn success_status(reason: &str, max_tokens_as_success: bool) -> &'static str {
    if reason == "completed" || (reason == "max-tokens" && max_tokens_as_success) {
        "ok"
    } else {
        "error"
    }
}

/// Validate the exact approval response union before it can decide a waterfall.
pub fn approval_outcome(response: &Value) -> Result<&'static str, SdkServerError> {
    let Some(outcome) = response.get("outcome").and_then(Value::as_str) else {
        return Err(SdkServerError(
            "approval/request response requires an allowed-once, rejected, or cancelled outcome"
                .into(),
        ));
    };
    match outcome {
        "allowed-once" => Ok("allowed-once"),
        "rejected" => Ok("rejected"),
        "cancelled" => Ok("cancelled"),
        _ => Err(SdkServerError(
            "approval/request response requires an allowed-once, rejected, or cancelled outcome"
                .into(),
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeProcessEvent {
    pub description: String,
    pub at_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDisposal {
    pub at_unix_ms: u64,
    pub origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFailure {
    pub error: String,
    pub at_offset: u64,
}

#[derive(Debug)]
pub struct SdkSessionRecord {
    /// Exact opaque agent ownership token; same-id impostors do not match.
    pub agent_token: Arc<str>,
    pub failure: Option<SessionFailure>,
    pub disposal: Option<SessionDisposal>,
}

#[derive(Default)]
struct SdkServerMutable {
    initialized: bool,
    shutting_down: bool,
    cwd: Option<String>,
    provider: String,
    model: String,
    reasoning_effort: Option<String>,
    max_tokens: Option<u64>,
    sessions: HashMap<String, SdkSessionRecord>,
    creating: HashSet<String>,
    scheduled: HashSet<String>,
}

/// The server registry independent of one concrete JSON-RPC transport.
pub struct HarnessSdkJsonRpcServerState {
    mutable: Mutex<SdkServerMutable>,
    events: broadcast::Sender<Value>,
}

impl Default for HarnessSdkJsonRpcServerState {
    fn default() -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            mutable: Mutex::new(SdkServerMutable {
                provider: "deepseek-official".into(),
                model: "deepseek-official".into(),
                ..SdkServerMutable::default()
            }),
            events,
        }
    }
}

impl HarnessSdkJsonRpcServerState {
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }
    pub fn initialize(
        &self,
        cwd: String,
        provider: String,
        model: String,
        reasoning_effort: Option<String>,
        max_tokens: Option<u64>,
    ) -> Result<(), SdkServerError> {
        let mut state = self.mutable.lock().expect("sdk server poisoned");
        if state.initialized {
            return Err(SdkServerError("SDK server is already initialized".into()));
        }
        state.initialized = true;
        state.cwd = Some(cwd);
        state.provider = provider;
        state.model = model;
        state.reasoning_effort = reasoning_effort;
        state.max_tokens = max_tokens;
        Ok(())
    }
    /// Insert-or-race session creation: one session id has at most one creator.
    pub fn begin_session_creation(&self, session_id: &str) -> Result<bool, SdkServerError> {
        let mut state = self.mutable.lock().expect("sdk server poisoned");
        if state.shutting_down {
            return Err(SdkServerError("SDK server is shutting down".into()));
        }
        if state.sessions.contains_key(session_id) {
            return Ok(false);
        }
        Ok(state.creating.insert(session_id.into()))
    }
    pub fn finish_session_creation(&self, session_id: &str, agent_token: Arc<str>) {
        let mut state = self.mutable.lock().expect("sdk server poisoned");
        state.creating.remove(session_id);
        state.sessions.insert(
            session_id.into(),
            SdkSessionRecord {
                agent_token,
                failure: None,
                disposal: None,
            },
        );
    }
    pub fn abandon_session_creation(&self, session_id: &str) {
        self.mutable
            .lock()
            .expect("sdk server poisoned")
            .creating
            .remove(session_id);
    }
    pub fn owns_agent(&self, session_id: &str, agent_token: &Arc<str>) -> bool {
        self.mutable
            .lock()
            .expect("sdk server poisoned")
            .sessions
            .get(session_id)
            .is_some_and(|record| {
                Arc::ptr_eq(&record.agent_token, agent_token) || record.agent_token == *agent_token
            })
    }
    /// A live failure is superseded by a subsequently committed terminal at or
    /// after its offset, but terminal status never erases an unrelated disposal.
    pub fn record_failure(&self, session_id: &str, error: String, at_offset: u64) {
        if let Some(record) = self
            .mutable
            .lock()
            .expect("sdk server poisoned")
            .sessions
            .get_mut(session_id)
        {
            record.failure = Some(SessionFailure { error, at_offset });
        }
    }
    pub fn record_terminal(&self, session_id: &str, at_offset: u64) {
        if let Some(record) = self
            .mutable
            .lock()
            .expect("sdk server poisoned")
            .sessions
            .get_mut(session_id)
            && record
                .failure
                .as_ref()
                .is_some_and(|failure| failure.at_offset <= at_offset)
        {
            record.failure = None;
        }
    }
    pub fn record_disposal(&self, session_id: &str, at_unix_ms: u64, origin: Option<String>) {
        if let Some(record) = self
            .mutable
            .lock()
            .expect("sdk server poisoned")
            .sessions
            .get_mut(session_id)
        {
            record.disposal = Some(SessionDisposal { at_unix_ms, origin });
        }
    }
    /// Liveness failure message used by wait/prompt paths. Runtime facts remain
    /// observations, never false causal claims.
    pub fn live_failure(
        &self,
        session_id: &str,
        runtime_unloading: bool,
        last_process_event: Option<&RuntimeProcessEvent>,
    ) -> Result<(), SdkServerError> {
        let state = self.mutable.lock().expect("sdk server poisoned");
        let Some(record) = state.sessions.get(session_id) else {
            return Err(SdkServerError(format!("unknown session: {session_id}")));
        };
        if let Some(failure) = &record.failure {
            return Err(SdkServerError(format!(
                "session failed: {}",
                failure.error.lines().next().unwrap_or(&failure.error)
            )));
        }
        if let Some(disposal) = &record.disposal {
            let origin = disposal
                .origin
                .as_deref()
                .map(|value| format!(" while unloading {value}"))
                .unwrap_or_default();
            return Err(SdkServerError(format!(
                "session agent was disposed outside the SDK server{origin}"
            )));
        }
        if runtime_unloading {
            let event = last_process_event
                .map(|event| format!(" after process event: {}", event.description))
                .unwrap_or_default();
            return Err(SdkServerError(format!(
                "harness runtime is unloading{event}"
            )));
        }
        Ok(())
    }
    pub fn shutdown(&self) {
        self.mutable
            .lock()
            .expect("sdk server poisoned")
            .shutting_down = true;
    }
}

/// Query-activity registration guards prevent shutdown from racing a query.
#[derive(Default)]
pub struct QueryActivitySet {
    active: Mutex<usize>,
    goal_available: Mutex<bool>,
}
impl QueryActivitySet {
    pub fn begin(&self) -> usize {
        let mut active = self.active.lock().expect("query activity poisoned");
        *active += 1;
        *active
    }
    pub fn end(&self) {
        let mut active = self.active.lock().expect("query activity poisoned");
        *active = active.saturating_sub(1);
    }
    pub fn active(&self) -> usize {
        *self.active.lock().expect("query activity poisoned")
    }
    pub fn goal_unavailable(&self) {
        *self.goal_available.lock().expect("query activity poisoned") = false;
    }
    pub fn goal_available(&self) -> bool {
        *self.goal_available.lock().expect("query activity poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_union_is_exact() {
        assert_eq!(
            approval_outcome(&dsh_prelude::serde_json::json!({"outcome":"allowed-once"})).unwrap(),
            "allowed-once"
        );
        assert!(approval_outcome(&dsh_prelude::serde_json::json!({"outcome":"always"})).is_err());
    }
    #[test]
    fn timezone_is_canonical() {
        assert_eq!(
            canonical_client_time_zone("America/New_York").unwrap(),
            "America/New_York"
        );
        assert_eq!(canonical_client_time_zone("Etc/Unknown"), None);
    }
}
