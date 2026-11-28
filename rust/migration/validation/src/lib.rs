use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

pub const GOLDENS: &str = include_str!("../fixtures/backend.v1.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Corpus {
    schema_version: u32,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub source: Source,
    pub input: Input,
    expected: Observations,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub file: String,
    pub test: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    AgentRun {
        user: String,
        model: Vec<ModelReply>,
        action: Option<AgentAction>,
    },
    JsonlRoundtrip {
        session_id: String,
        events: Vec<Value>,
    },
    RestoreRecordedJsonl,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelReply {
    Text { text: String },
    HangAfterPartialText,
    ThrowFailure { code: String, message: String },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAction {
    CancelWhileStreamHangs,
    CancelThenReturnRetry,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Probe {
    Boundaries,
    FirstEvent,
    LastEvent,
    MessageRoles,
    AssistantText,
    AssistantUsage,
    RestoreExactEvents,
    TurnReasons,
    LastStreamEnd,
    RequestCount,
    TurnStartCount,
    FrameTypes,
    FrameRevisions,
    FrameChunkIndices,
    EndReferencesCommittedMessage,
    MessagePresentWhenEndPublished,
    StandaloneChunkEvents,
    DurableChunksMatchLive,
    DurableChunkTypes,
    DurableDeltaTexts,
    LiveErrors,
    LiveTurnReasonKinds,
    DurableTurnReasonKinds,
    Recorded,
}

pub type Observations = BTreeMap<Probe, Value>;

pub struct ReplayRequest<'a> {
    pub case_id: &'a str,
    pub source: &'a Source,
    pub input: &'a Input,
    pub probes: &'a [Probe],
}

pub enum Replay {
    Observed(Observations),
    Pending(String),
}

pub trait BackendAdapter {
    fn replay(&mut self, request: ReplayRequest<'_>) -> Result<Replay, String>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Passed,
    Pending(String),
    Failed(Vec<String>),
}

#[derive(Debug, Error)]
pub enum FixtureError {
    #[error("invalid fixture JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported fixture schema version {0}")]
    Version(u32),
    #[error("invalid fixture corpus: {0}")]
    Invalid(String),
}

impl Corpus {
    pub fn load(json: &str) -> Result<Self, FixtureError> {
        let corpus: Self = serde_json::from_str(json)?;
        if corpus.schema_version != 1 {
            return Err(FixtureError::Version(corpus.schema_version));
        }
        if corpus.cases.is_empty() {
            return Err(FixtureError::Invalid("no cases".into()));
        }
        let mut ids = BTreeSet::new();
        for case in &corpus.cases {
            if case.id.trim().is_empty() || !ids.insert(&case.id) {
                return Err(FixtureError::Invalid(format!(
                    "empty or duplicate case id: {:?}",
                    case.id
                )));
            }
            case.validate()
                .map_err(|reason| FixtureError::Invalid(format!("{}: {reason}", case.id)))?;
        }
        Ok(corpus)
    }

    pub fn cases(&self) -> &[Case] {
        &self.cases
    }
}

impl Case {
    fn validate(&self) -> Result<(), String> {
        if self.source.test.trim().is_empty()
            || self.source.file.trim().is_empty()
            || Path::new(&self.source.file)
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err("source must name a repository-relative file and test".into());
        }
        if self.expected.is_empty() {
            return Err("no expected observations".into());
        }
        use Input::*;
        use Probe::*;
        match &self.input {
            AgentRun { model, action, .. } => {
                if self
                    .expected
                    .keys()
                    .any(|probe| matches!(probe, RestoreExactEvents | Recorded))
                {
                    return Err("agent runs cannot assert persistence-only observations".into());
                }
                let valid_action = match action {
                    None => true,
                    Some(AgentAction::CancelWhileStreamHangs) => {
                        matches!(model.last(), Some(ModelReply::HangAfterPartialText))
                    }
                    Some(AgentAction::CancelThenReturnRetry) => {
                        matches!(model.first(), Some(ModelReply::ThrowFailure { .. }))
                    }
                };
                if !valid_action {
                    return Err("cancellation action is incompatible with the model script".into());
                }
            }
            JsonlRoundtrip { session_id, events } => {
                if session_id.trim().is_empty()
                    || events.is_empty()
                    || events.iter().enumerate().any(|(seq, event)| {
                        event["seq"].as_u64() != Some(seq as u64)
                            || event["type"].as_str().is_none_or(str::is_empty)
                            || !event["time"].is_u64()
                            || !event["data"].is_object()
                    })
                {
                    return Err(
                        "JSONL input needs a session id and dense ordered event envelopes".into(),
                    );
                }
                if self.expected.len() != 1
                    || self.expected.get(&RestoreExactEvents) != Some(&Value::Bool(true))
                {
                    return Err("JSONL roundtrip must assert exact restored events".into());
                }
            }
            RestoreRecordedJsonl => {
                if !self.source.file.ends_with(".jsonl")
                    || self.expected.len() != 1
                    || !self.expected.contains_key(&Recorded)
                {
                    return Err(
                        "recorded restore needs a JSONL source and its expected projection".into(),
                    );
                }
            }
        }
        for (&probe, value) in &self.expected {
            if !probe.valid_expected(value) {
                return Err(format!("invalid expected value for {probe:?}"));
            }
        }
        if let (Some(types), Some(revisions), Some(indices)) = (
            self.expected.get(&FrameTypes).and_then(Value::as_array),
            self.expected.get(&FrameRevisions).and_then(Value::as_array),
            self.expected
                .get(&FrameChunkIndices)
                .and_then(Value::as_array),
        ) {
            let chunk_count = types.iter().filter(|typ| *typ == "chunk").count();
            if types.first().is_none_or(|typ| typ != "start")
                || types.last().is_none_or(|typ| typ != "end")
                || chunk_count + 2 != types.len()
                || revisions.len() != types.len()
                || indices.len() != chunk_count
            {
                return Err("live attempt must have one start, indexed chunks and one end".into());
            }
        }
        Ok(())
    }

    pub fn check(&self, adapter: &mut impl BackendAdapter) -> Status {
        let probes: Vec<_> = self.expected.keys().copied().collect();
        let mut actual = match adapter.replay(ReplayRequest {
            case_id: &self.id,
            source: &self.source,
            input: &self.input,
            probes: &probes,
        }) {
            Ok(Replay::Pending(reason)) if !reason.trim().is_empty() => {
                return Status::Pending(reason);
            }
            Ok(Replay::Pending(_)) => {
                return Status::Failed(vec!["pending without a reason".into()]);
            }
            Ok(Replay::Observed(actual)) => actual,
            Err(error) => return Status::Failed(vec![format!("adapter failed: {error}")]),
        };
        let mut failures = Vec::new();
        for (&probe, expected) in &self.expected {
            let Some(observed) = actual.remove(&probe) else {
                failures.push(format!("{probe:?}: observation missing"));
                continue;
            };
            let compared_to = match (&self.input, probe) {
                (Input::JsonlRoundtrip { events, .. }, Probe::RestoreExactEvents) => {
                    &Value::Array(events.clone())
                }
                _ => expected,
            };
            if &observed != compared_to {
                failures.push(format!(
                    "{probe:?}: expected {compared_to}, observed {observed}"
                ));
            }
        }
        if failures.is_empty() {
            Status::Passed
        } else {
            Status::Failed(failures)
        }
    }
}

impl Probe {
    fn valid_expected(self, value: &Value) -> bool {
        use Probe::*;
        let strings = |value: &Value| {
            value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string))
        };
        let dense = |start| {
            value.as_array().is_some_and(|items| {
                items
                    .iter()
                    .enumerate()
                    .all(|(i, item)| item.as_u64() == Some(i as u64 + start))
            })
        };
        let failure = |value: &Value| value["code"].is_string() && value["message"].is_string();
        let reason = |value: &Value| value["kind"].is_string();
        match self {
            Boundaries => {
                let mut stack = Vec::new();
                let Some(items) = value.as_array() else {
                    return false;
                };
                !items.is_empty()
                    && items
                        .iter()
                        .all(|item| match (item.as_str(), stack.as_slice()) {
                            (Some("turn/start"), []) => {
                                stack.push("turn");
                                true
                            }
                            (Some("step/start"), ["turn"]) => {
                                stack.push("step");
                                true
                            }
                            (Some("step/end"), ["turn", "step"]) | (Some("turn/end"), ["turn"]) => {
                                stack.pop();
                                true
                            }
                            _ => false,
                        })
                    && stack.is_empty()
            }
            FirstEvent | LastEvent | AssistantText => value.is_string(),
            MessageRoles
            | FrameTypes
            | DurableChunkTypes
            | DurableDeltaTexts
            | LiveTurnReasonKinds
            | DurableTurnReasonKinds => strings(value),
            AssistantUsage => value["inputTokens"].is_u64() && value["outputTokens"].is_u64(),
            RestoreExactEvents
            | EndReferencesCommittedMessage
            | MessagePresentWhenEndPublished
            | DurableChunksMatchLive => value.is_boolean(),
            TurnReasons => value
                .as_array()
                .is_some_and(|items| items.iter().all(reason)),
            LastStreamEnd => {
                value["event_type"].is_string() && value["index_matches_chunk_count"].is_boolean()
            }
            RequestCount | TurnStartCount | StandaloneChunkEvents => value.is_u64(),
            FrameRevisions => dense(1),
            FrameChunkIndices => dense(0),
            LiveErrors => value.as_array().is_some_and(|items| {
                items
                    .iter()
                    .all(|item| item["class"].is_string() && failure(&item["failure"]))
            }),
            Recorded => {
                value["format_version"].is_u64()
                    && strings(&value["event_types"])
                    && failure(&value["retry_failure"])
                    && value["retry_ordinal"].is_u64()
                    && value["started_matches_retry"].is_boolean()
                    && reason(&value["turn_reason"])
            }
        }
    }
}
