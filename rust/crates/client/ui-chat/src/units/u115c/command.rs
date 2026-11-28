//! Slash-command lifecycle and integrated manual compaction folding
//! (`conversation-nodes/command.ts`).

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u115a::model::{
    CommandNode, CommandOutcome, CommandOutcomeKind, CompactionSummaryNode,
    ManualCompactionChatData,
};
use crate::units::u115c::events::{
    ConversationMatch, ConversationMatchResult, ConversationMatchRole, SessionEvent,
};

const COMPACT_KIND: &str = "compact-checkpoint";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandProjectionError {
    WrongStartType(String),
    WrongUpdateType(String),
}

impl std::fmt::Display for CommandProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongStartType(_kind) => {
                write!(f, "command start requires command/run")
            }
            Self::WrongUpdateType(_kind) => {
                write!(f, "command update requires command/done")
            }
        }
    }
}

impl std::error::Error for CommandProjectionError {}

fn json_id(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

fn string_field(data: &Value, key: &str) -> Option<String> {
    data.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn nullable_string_field(data: &Value, key: &str) -> Option<String> {
    data.get(key)
        .filter(|value| !value.is_null())
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Create the running command node from its `command/run` anchor.
pub fn command_from_run(match_: &ConversationMatch) -> Result<CommandNode, CommandProjectionError> {
    let event = &match_.event;
    if event.event_type != "command/run" {
        return Err(CommandProjectionError::WrongStartType(
            event.event_type.clone(),
        ));
    }
    let data = &event.data;
    Ok(CommandNode {
        seq: event.seq,
        time: event.time,
        command_id: data.get("commandId").map(json_id).unwrap_or_default(),
        name: nullable_string_field(data, "name"),
        args: nullable_string_field(data, "args"),
        outcome: None,
    })
}

/// Fold `command/done`, retaining run identity when it is inside the window.
pub fn command_from_done(
    match_: &ConversationMatch,
    previous: Option<&CommandNode>,
) -> Result<CommandNode, CommandProjectionError> {
    let event = &match_.event;
    if event.event_type != "command/done" {
        return Err(CommandProjectionError::WrongUpdateType(
            event.event_type.clone(),
        ));
    }
    let data = &event.data;
    let source_event_seq = (data.get("kind").and_then(Value::as_str) == Some("success"))
        .then(|| {
            data.get("sourceEventSeq")
                .and_then(Value::as_u64)
                .filter(|seq| *seq <= 9_007_199_254_740_991)
        })
        .flatten();
    let kind = match data.get("kind").and_then(Value::as_str) {
        Some("success") => CommandOutcomeKind::Success,
        _ => CommandOutcomeKind::Error,
    };
    Ok(CommandNode {
        seq: previous.map_or(event.seq, |node| node.seq),
        time: previous.map_or(event.time, |node| node.time),
        command_id: data
            .get("commandId")
            .map(json_id)
            .unwrap_or_else(|| previous.map_or_else(String::new, |node| node.command_id.clone())),
        name: previous.and_then(|node| node.name.clone()),
        args: previous.and_then(|node| node.args.clone()),
        outcome: Some(CommandOutcome {
            kind,
            text: nullable_string_field(data, "text"),
            source_event_seq,
        }),
    })
}

/// Correlation identity read from a compaction replacement checkpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactSource {
    pub compaction_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<String>,
}

/// Read correlation identity from a compaction replacement checkpoint.
pub fn compact_source(event: &SessionEvent) -> Option<CompactSource> {
    if event.event_type != "user/message" || !event.is_replacement_surface_event() {
        return None;
    }
    let source = event.data.get("source")?;
    if source.get("kind").and_then(Value::as_str) != Some(COMPACT_KIND) {
        return None;
    }
    let compaction_id = source.get("compactionId").and_then(Value::as_str)?;
    let source_command_id = source
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some(CompactSource {
        compaction_id: compaction_id.to_owned(),
        source_command_id,
    })
}

/// Build the visible summary marker from optional lifecycle evidence.
pub fn compact_summary(
    match_: Option<&ConversationMatch>,
    checkpoint: &ConversationMatch,
) -> CompactionSummaryNode {
    let mut shadowed_item_count = None;
    let mut shadowed_token_count = None;
    if let Some(summary) = match_
        && summary.event.event_type == "compaction/summary"
    {
        let data = &summary.event.data;
        if let Some(seqs) = data.get("shadowedSeqs").and_then(Value::as_array)
            && seqs.iter().all(|seq| {
                seq.as_u64()
                    .is_some_and(|value| value <= 9_007_199_254_740_991)
            })
        {
            shadowed_item_count = Some(seqs.len() as u64);
        }
        shadowed_token_count = data.get("shadowedTokenCount").and_then(Value::as_u64);
    }
    CompactionSummaryNode {
        seq: checkpoint.event.seq,
        time: checkpoint.event.time,
        summary_event_seq: match_.map(|summary| summary.event.seq),
        shadowed_item_count,
        shadowed_token_count,
    }
}

/// Definition-owned state for one command lifecycle.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandState {
    pub command: CommandNode,
    pub summary: Option<ConversationMatch>,
    pub checkpoint: Option<ConversationMatch>,
}

/// Optional compaction evidence folded into a lifecycle state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactionEvidence {
    pub summary: Option<ConversationMatch>,
    pub checkpoint: Option<ConversationMatch>,
}

/// Generic evidence-container operations mirroring the TypeScript object spread.
pub trait CompactionEvidenceOps: Clone {
    fn summary(&self) -> Option<&ConversationMatch>;
    fn checkpoint(&self) -> Option<&ConversationMatch>;
    fn with_summary(&self, summary: ConversationMatch) -> Self;
    fn with_checkpoint(&self, checkpoint: ConversationMatch) -> Self;
}

impl CompactionEvidenceOps for CompactionEvidence {
    fn summary(&self) -> Option<&ConversationMatch> {
        self.summary.as_ref()
    }
    fn checkpoint(&self) -> Option<&ConversationMatch> {
        self.checkpoint.as_ref()
    }
    fn with_summary(&self, summary: ConversationMatch) -> Self {
        Self {
            summary: Some(summary),
            checkpoint: self.checkpoint.clone(),
        }
    }
    fn with_checkpoint(&self, checkpoint: ConversationMatch) -> Self {
        Self {
            summary: self.summary.clone(),
            checkpoint: Some(checkpoint),
        }
    }
}

impl CompactionEvidenceOps for CommandState {
    fn summary(&self) -> Option<&ConversationMatch> {
        self.summary.as_ref()
    }
    fn checkpoint(&self) -> Option<&ConversationMatch> {
        self.checkpoint.as_ref()
    }
    fn with_summary(&self, summary: ConversationMatch) -> Self {
        Self {
            command: self.command.clone(),
            summary: Some(summary),
            checkpoint: self.checkpoint.clone(),
        }
    }
    fn with_checkpoint(&self, checkpoint: ConversationMatch) -> Self {
        Self {
            command: self.command.clone(),
            summary: self.summary.clone(),
            checkpoint: Some(checkpoint),
        }
    }
}

/// Fold shared compaction evidence, preserving the input value when the match
/// adds no evidence.
pub fn update_compaction_state<State: CompactionEvidenceOps>(
    state: &State,
    match_: &ConversationMatch,
) -> State {
    if match_.event.event_type == "compaction/summary" {
        return state.with_summary(match_.clone());
    }
    if compact_source(&match_.event).is_some() {
        return state.with_checkpoint(match_.clone());
    }
    state.clone()
}

/// Recover a displayable state when the window starts after `command/run`.
pub fn fallback_state(matches: &[ConversationMatch]) -> Option<CommandState> {
    let done = matches
        .iter()
        .find(|match_| match_.event.event_type == "command/done");
    let checkpoint = matches
        .iter()
        .find(|match_| compact_source(&match_.event).is_some());
    let summary = matches
        .iter()
        .find(|match_| match_.event.event_type == "compaction/summary");
    let Some(checkpoint) = checkpoint else {
        let done = done?;
        return Some(CommandState {
            command: command_from_done(done, None).ok()?,
            summary: None,
            checkpoint: None,
        });
    };
    let source = compact_source(&checkpoint.event)?;
    if source.source_command_id.is_none() {
        let done = done?;
        return Some(CommandState {
            command: command_from_done(done, None).ok()?,
            summary: None,
            checkpoint: None,
        });
    }
    let fallback_command = match done {
        None => CommandNode {
            seq: checkpoint.event.seq,
            time: checkpoint.event.time,
            command_id: source.source_command_id.clone().unwrap_or_default(),
            name: Some("compact".to_owned()),
            args: None,
            outcome: None,
        },
        Some(done) => {
            let mut command = command_from_done(done, None).ok()?;
            command.name = Some("compact".to_owned());
            command
        }
    };
    Some(CommandState {
        command: fallback_command,
        summary: summary.cloned(),
        checkpoint: Some(checkpoint.clone()),
    })
}

/// Match a durable event into the command lifecycle.
pub fn match_command_event(event: &SessionEvent) -> Option<ConversationMatchResult> {
    if event.event_type == "command/run" {
        return Some(ConversationMatchResult {
            id: event.data.get("commandId").map(json_id).unwrap_or_default(),
            role: ConversationMatchRole::Start,
        });
    }
    if event.event_type == "command/done" {
        return Some(ConversationMatchResult {
            id: event.data.get("commandId").map(json_id).unwrap_or_default(),
            role: ConversationMatchRole::Update,
        });
    }
    if let Some(checkpoint) = compact_source(event)
        && let Some(command_id) = checkpoint.source_command_id
    {
        return Some(ConversationMatchResult {
            id: command_id,
            role: ConversationMatchRole::Update,
        });
    }
    if matches!(
        event.event_type.as_str(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) && let Some(command_id) = string_field(&event.data, "sourceCommandId")
    {
        return Some(ConversationMatchResult {
            id: command_id,
            role: ConversationMatchRole::Update,
        });
    }
    None
}

/// Apply one update to command state with exact command/done and compaction rules.
pub fn update_command_state(state: &CommandState, match_: &ConversationMatch) -> CommandState {
    if match_.event.event_type == "command/done" {
        if let Ok(command) = command_from_done(match_, Some(&state.command)) {
            return CommandState {
                command,
                summary: state.summary.clone(),
                checkpoint: state.checkpoint.clone(),
            };
        }
    }
    update_compaction_state(state, match_)
}

/// View payload emitted by the command definition.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandViewData {
    Command(CommandNode),
    ManualCompaction(ManualCompactionChatData),
}

impl CommandViewData {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Command(_) => "command",
            Self::ManualCompaction(_) => "manual-compaction",
        }
    }

    pub fn anchor_seq(&self) -> u64 {
        match self {
            Self::Command(command) => command.seq,
            Self::ManualCompaction(data) => data
                .compaction
                .as_ref()
                .map_or(data.command.seq, |compaction| compaction.seq),
        }
    }
}

/// Build the Chat command row or combined manual-compaction row.
pub fn build_command_view(state: &CommandState) -> CommandViewData {
    if state.command.name.as_deref() != Some("compact") {
        return CommandViewData::Command(state.command.clone());
    }
    let compaction = state
        .checkpoint
        .as_ref()
        .map(|checkpoint| compact_summary(state.summary.as_ref(), checkpoint));
    CommandViewData::ManualCompaction(ManualCompactionChatData {
        command: state.command.clone(),
        compaction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(kind: &str, seq: u64, data: Value) -> SessionEvent {
        SessionEvent::new(kind, seq, 1_000 + seq, data)
    }

    #[test]
    fn done_without_run_soft_falls_with_null_name_and_args() {
        let done = ConversationMatch::update(event(
            "command/done",
            8,
            json!({"commandId":"c","kind":"success","text":"ok","sourceEventSeq":4}),
        ));
        let state = fallback_state(std::slice::from_ref(&done)).unwrap();
        assert_eq!(state.command.seq, 8);
        assert_eq!(state.command.name, None);
        assert_eq!(state.command.outcome.unwrap().source_event_seq, Some(4));
    }

    #[test]
    fn compact_checkpoint_builds_combined_manual_compaction() {
        let checkpoint = ConversationMatch::update(
            event(
                "user/message",
                10,
                json!({"source":{"kind":"compact-checkpoint","compactionId":"compact-1","sourceCommandId":"cmd-1"}}),
            )
            .with_surface_op(json!({"op":"replace","startSeq":1,"endSeq":2})),
        );
        let summary = ConversationMatch::update(event(
            "compaction/summary",
            9,
            json!({"shadowedSeqs":[1,2],"shadowedTokenCount":42,"sourceCommandId":"cmd-1"}),
        ));
        let state = fallback_state(&[summary.clone(), checkpoint.clone()]).unwrap();
        assert_eq!(state.command.name.as_deref(), Some("compact"));
        let view = build_command_view(&state);
        assert_eq!(view.kind(), "manual-compaction");
        assert_eq!(view.anchor_seq(), 10);
        let CommandViewData::ManualCompaction(data) = view else {
            panic!("expected manual compaction")
        };
        let compaction = data.compaction.unwrap();
        assert_eq!(compaction.summary_event_seq, Some(9));
        assert_eq!(compaction.shadowed_item_count, Some(2));
        assert_eq!(compaction.shadowed_token_count, Some(42));
    }

    #[test]
    fn matcher_correlates_compaction_lifecycle_to_source_command() {
        let matched = match_command_event(&event(
            "compaction/start",
            2,
            json!({"sourceCommandId":"cmd-9"}),
        ))
        .unwrap();
        assert_eq!(matched.id, "cmd-9");
        assert_eq!(matched.role, ConversationMatchRole::Update);
    }
}
