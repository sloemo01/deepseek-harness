//! Incremental Conversation assembly (`conversation/assembler.ts`).
//!
//! Folds Session event envelopes in `seq` order into finalized
//! [`ConversationNode`]s plus live overlays (streaming assistant output and
//! preparing tool calls). Node identity is the stable `(kind, id)` context
//! key, so repeated events update a node in place instead of appending.

use std::collections::HashMap;

use serde_json::Value;

use crate::conversation::records::{
    AssistantBlock, AssistantTiming, CommandCompaction, CommandOutcome, CompactionProgress,
    ConversationNode, PartialAssistant, RetryState, ToolCallBlock, ToolFailure, ToolPhase,
    ToolResult, json_id,
};

/// Minimal envelope read by the assembler (mirrors `dsh_core::EventEnvelope`).
#[derive(Clone, Debug)]
pub struct Event {
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
    /// Surface placement carried by message-producing Session events. Compaction
    /// checkpoints are recognized only from an explicit replacement operation.
    pub surface_op: Option<Value>,
}

/// Snapshot handed to target views after each publication.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConversationSnapshot {
    pub nodes: Vec<ConversationNode>,
    pub streaming: Option<PartialAssistant>,
    pub running: bool,
    pub revision: u64,
}

#[derive(Default)]
pub struct ConversationAssembler {
    nodes: Vec<ConversationNode>,
    /// `(kind, id)` → index into `nodes`.
    contexts: HashMap<(&'static str, String), usize>,
    /// Child call id → parent call id (PTC nested calls).
    parents: HashMap<String, String>,
    streaming: Option<PartialAssistant>,
    step_start: Option<i64>,
    first_token: Option<i64>,
    turn_open: bool,
    revision: u64,
    last_seq: Option<u64>,
    compactions: HashMap<String, CompactionTransaction>,
    manual_compactions: HashMap<String, ManualCompactionTransaction>,
}

#[derive(Clone, Debug)]
struct CompactionAnchor {
    seq: u64,
    time: i64,
    turn: Option<u64>,
}

#[derive(Clone, Debug)]
struct CompactionEnd {
    seq: u64,
    time: i64,
    error: Option<String>,
}

/// Lean automatic-compaction evidence. Summary Markdown and checkpoint content
/// stay in the durable event log; the assembler retains only correlation ids,
/// counts, anchors, and the terminal error needed by transcript rows.
#[derive(Default, Debug)]
struct CompactionTransaction {
    start: Option<CompactionAnchor>,
    summary_seq: Option<u64>,
    shadowed_item_count: Option<u64>,
    shadowed_token_count: Option<u64>,
    checkpoint: Option<(u64, i64)>,
    end: Option<CompactionEnd>,
    interrupted: bool,
}

#[derive(Clone, Debug)]
struct ManualCommandState {
    seq: u64,
    time: i64,
    name: Option<String>,
    args: Option<String>,
    outcome: Option<CommandOutcome>,
}

/// Lean manual `/compact` transaction keyed by `sourceCommandId`. It carries no
/// replacement message or summary Markdown, only counts and correlation anchors.
#[derive(Clone, Debug)]
struct ManualCompactionTransaction {
    command: ManualCommandState,
    summary_seq: Option<u64>,
    shadowed_item_count: Option<u64>,
    shadowed_token_count: Option<u64>,
    checkpoint: Option<(u64, i64)>,
}

fn nonnegative_integer(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number
            .as_u64()
            .filter(|value| *value <= 9_007_199_254_740_991)
            .or_else(|| {
                number.as_f64().and_then(|value| {
                    (value.is_finite()
                        && value >= 0.0
                        && value.fract() == 0.0
                        && value <= 9_007_199_254_740_991.0)
                        .then_some(value as u64)
                })
            }),
        _ => None,
    }
}

fn valid_seq_array_len(value: Option<&Value>) -> Option<u64> {
    let seqs = value?.as_array()?;
    if seqs
        .iter()
        .all(|seq| nonnegative_integer(Some(seq)).is_some())
    {
        Some(seqs.len() as u64)
    } else {
        None
    }
}

fn valid_shadowed_item_count(data: &Value) -> Option<u64> {
    valid_seq_array_len(data.get("shadowedSeqs"))
}

fn replacement_surface(surface_op: Option<&Value>) -> bool {
    surface_op
        .and_then(|op| op.get("op"))
        .and_then(Value::as_str)
        == Some("replace")
}

fn compact_checkpoint(e: &Event) -> Option<(String, Option<String>)> {
    if e.kind != "user/message" || !replacement_surface(e.surface_op.as_ref()) {
        return None;
    }
    let source = e.data.get("source")?;
    if source.get("kind").and_then(Value::as_str) != Some("compact-checkpoint") {
        return None;
    }
    let compaction_id = source
        .get("compactionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    let source_command_id = source
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some((compaction_id.to_owned(), source_command_id))
}

fn automatic_compaction_id(e: &Event) -> Option<&str> {
    if !matches!(
        e.kind.as_str(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) || e.data.get("sourceCommandId").is_some()
    {
        return None;
    }
    e.data
        .get("compactionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

fn manual_compaction_command_id(e: &Event) -> Option<&str> {
    if !matches!(
        e.kind.as_str(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) {
        return None;
    }
    e.data
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

fn command_outcome(data: &Value) -> CommandOutcome {
    CommandOutcome {
        success: data.get("kind").and_then(Value::as_str) == Some("success"),
        text: s(data, "text"),
        source_event_seq: data.get("sourceEventSeq").and_then(Value::as_u64),
    }
}

fn u(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}
fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}
fn arr(v: &Value, k: &str) -> Vec<Value> {
    v.get(k)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

impl ConversationAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold a whole loaded window (initial page or reload).
    pub fn load(events: impl IntoIterator<Item = Event>) -> Self {
        let mut a = Self::new();
        for e in events {
            a.apply(&e);
        }
        a
    }

    pub fn snapshot(&self) -> ConversationSnapshot {
        ConversationSnapshot {
            nodes: self.nodes.clone(),
            streaming: self.streaming.clone(),
            running: self.turn_open,
            revision: self.revision,
        }
    }

    pub fn nodes(&self) -> &[ConversationNode] {
        &self.nodes
    }

    /// Apply one durable or live event; out-of-order durable seqs are ignored.
    /// Returns whether the published snapshot changed.
    pub fn apply(&mut self, e: &Event) -> bool {
        let live = e.kind.starts_with("assistant/live") || e.kind == "tool/call-delta";
        if !live {
            if self.last_seq.is_some_and(|last| e.seq <= last) {
                return false;
            }
            self.last_seq = Some(e.seq);
        }
        let changed = self.fold(e);
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn push(&mut self, key: Option<(&'static str, String)>, node: ConversationNode) {
        if let Some(key) = key {
            if let Some(&i) = self.contexts.get(&key) {
                self.nodes[i] = node;
                return;
            }
            self.contexts.insert(key, self.nodes.len());
        }
        self.nodes.push(node);
    }

    fn fold(&mut self, e: &Event) -> bool {
        let d = &e.data;
        match e.kind.as_str() {
            "turn/start" => {
                self.turn_open = true;
                true
            }
            "turn/end" => {
                self.turn_open = false;
                self.streaming = None;
                self.settle_unfinished(e);
                self.interrupt_compactions_for_turn(u(d, "turn"));
                true
            }
            "step/start" => {
                self.step_start = Some(e.time);
                self.first_token = None;
                self.streaming = Some(PartialAssistant {
                    turn: u(d, "turn"),
                    step: u(d, "step"),
                    blocks: vec![],
                });
                true
            }
            "assistant/live-chunk" | "assistant/live" => self.live_chunk(e),
            "user/message" => {
                let content = arr(d, "content");
                let source = d.get("source").cloned().unwrap_or(Value::Null);
                let kind = source.get("kind").and_then(Value::as_str).unwrap_or("user");
                let id = d.get("id").map(json_id);
                if let Some((compaction_id, source_command_id)) = compact_checkpoint(e) {
                    if let Some(command_id) = source_command_id {
                        self.ensure_manual_compaction(&command_id, e.seq, e.time);
                        if let Some(transaction) = self.manual_compactions.get_mut(&command_id) {
                            transaction.checkpoint = Some((e.seq, e.time));
                        }
                        self.refresh_manual_compaction(&command_id, true);
                    } else {
                        let transaction =
                            self.compactions.entry(compaction_id.clone()).or_default();
                        transaction.checkpoint = Some((e.seq, e.time));
                        self.refresh_compaction(&compaction_id, true);
                    }
                    return true;
                }
                let node = match kind {
                    "steering" | "steer" => ConversationNode::Steering {
                        message_id: id.clone().unwrap_or_default(),
                        seq: e.seq,
                        time: e.time,
                        content,
                        source,
                    },
                    "context" => ConversationNode::Context {
                        seq: e.seq,
                        time: e.time,
                        producer: s(&source, "producer"),
                        content,
                        source,
                    },
                    _ => ConversationNode::User {
                        message_id: id.clone(),
                        seq: e.seq,
                        time: e.time,
                        content,
                        source,
                    },
                };
                self.push(id.map(|i| ("message", i)), node);
                true
            }
            "assistant/message" => {
                let msg = d.get("message").cloned().unwrap_or(Value::Null);
                let blocks: Vec<AssistantBlock> = arr(&msg, "content")
                    .iter()
                    .map(AssistantBlock::from_wire)
                    .collect();
                let id = msg.get("id").map(json_id);
                self.streaming = None;
                let timing = Some(AssistantTiming {
                    step_start_time: self.step_start,
                    first_token_time: self.first_token,
                    completed_time: e.time,
                });
                self.push(
                    id.clone().map(|i| ("assistant", i)),
                    ConversationNode::Assistant {
                        seq: e.seq,
                        message_id: id,
                        time: e.time,
                        turn: u(d, "turn"),
                        step: u(d, "step"),
                        blocks,
                        usage: d.get("usage").cloned(),
                        request_config: None,
                        timing,
                        interrupted: d
                            .get("interrupted")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    },
                );
                true
            }
            "tool/call" => {
                let call_id = d.get("callId").map(json_id).unwrap_or_default();
                let parent = s(d, "parentCallId");
                if let Some(p) = &parent {
                    self.parents.insert(call_id.clone(), p.clone());
                }
                let block = ToolCallBlock {
                    call_id: call_id.clone(),
                    parent_call_id: parent,
                    name: s(d, "name").unwrap_or_default(),
                    turn: u(d, "turn"),
                    step: u(d, "step"),
                    time: e.time,
                    args_raw: s(d, "arguments").unwrap_or_default(),
                    phase: ToolPhase::Started,
                    sub_calls: vec![],
                };
                self.upsert_tool(e.seq, block);
                true
            }
            "tool/result" => {
                let msg = d.get("message").cloned().unwrap_or(Value::Null);
                let call_id = msg
                    .get("source")
                    .and_then(|s| s.get("callId"))
                    .or_else(|| msg.get("callId"))
                    .map(json_id)
                    .unwrap_or_default();
                let result = ToolResult {
                    seq: e.seq,
                    time: e.time,
                    content: arr(&msg, "content"),
                    is_error: msg.get("isError").and_then(Value::as_bool).unwrap_or(false),
                    error: d.get("error").map(|er| ToolFailure {
                        name: s(er, "name").unwrap_or_default(),
                        code: s(er, "code").unwrap_or_default(),
                        reason: s(er, "reason"),
                    }),
                    meta: d.get("meta").cloned(),
                };
                if let Some(block) = self.find_tool_mut(&call_id) {
                    block.phase = ToolPhase::Settled(result);
                } else {
                    // Result without a visible call (window starts mid-call).
                    self.upsert_tool(
                        e.seq,
                        ToolCallBlock {
                            call_id,
                            parent_call_id: None,
                            name: s(&msg, "toolName").unwrap_or_default(),
                            turn: u(d, "turn"),
                            step: u(d, "step"),
                            time: e.time,
                            args_raw: String::new(),
                            phase: ToolPhase::Settled(result),
                            sub_calls: vec![],
                        },
                    );
                }
                true
            }
            "turn/error" | "llm/error" => {
                self.streaming = None;
                let err = d.get("error").unwrap_or(d);
                self.push(
                    None,
                    ConversationNode::TurnError {
                        seq: e.seq,
                        time: e.time,
                        turn: u(d, "turn"),
                        step: u(d, "step"),
                        message: s(err, "message")
                            .or_else(|| s(err, "reason"))
                            .unwrap_or_default(),
                        code: s(err, "code"),
                    },
                );
                true
            }
            "turn/max-tokens" | "llm/max-tokens" => {
                self.push(
                    None,
                    ConversationNode::TurnMaxTokens {
                        seq: e.seq,
                        time: e.time,
                        turn: u(d, "turn"),
                        step: u(d, "step"),
                    },
                );
                true
            }
            "llm/retry" | "llm/retry-started" | "llm/retry-cancelled" => {
                let id = d
                    .get("retryId")
                    .or_else(|| d.get("attempt"))
                    .map(json_id)
                    .unwrap_or_else(|| e.seq.to_string());
                let state = match e.kind.as_str() {
                    "llm/retry" => RetryState::Scheduled,
                    "llm/retry-started" => RetryState::Started,
                    _ => RetryState::Cancelled,
                };
                let (seq, time, data) = match self
                    .contexts
                    .get(&("retry", id.clone()))
                    .map(|&i| &self.nodes[i])
                {
                    Some(ConversationNode::ModelRetry {
                        seq, time, data, ..
                    }) => (*seq, *time, data.clone()),
                    _ => (e.seq, e.time, d.clone()),
                };
                self.push(
                    Some(("retry", id)),
                    ConversationNode::ModelRetry {
                        seq,
                        time,
                        data,
                        retry_state: state,
                    },
                );
                true
            }
            "command/run" => {
                let id = d.get("commandId").map(json_id).unwrap_or_default();
                let name = s(d, "name");
                let args = s(d, "args");
                if name.as_deref() == Some("compact") {
                    let transaction =
                        self.manual_compactions
                            .entry(id.clone())
                            .or_insert_with(|| ManualCompactionTransaction {
                                command: ManualCommandState {
                                    seq: e.seq,
                                    time: e.time,
                                    name: name.clone(),
                                    args: args.clone(),
                                    outcome: None,
                                },
                                summary_seq: None,
                                shadowed_item_count: None,
                                shadowed_token_count: None,
                                checkpoint: None,
                            });
                    transaction.command.seq = e.seq;
                    transaction.command.time = e.time;
                    transaction.command.name = name;
                    transaction.command.args = args;
                    self.refresh_manual_compaction(&id, false);
                } else {
                    self.push(
                        Some(("command", id.clone())),
                        ConversationNode::Command {
                            seq: e.seq,
                            time: e.time,
                            command_id: id,
                            name,
                            args,
                            outcome: None,
                            compaction: None,
                        },
                    );
                }
                true
            }
            "command/done" => {
                let id = d.get("commandId").map(json_id).unwrap_or_default();
                let outcome = command_outcome(d);
                if self.manual_compactions.contains_key(&id) {
                    if let Some(transaction) = self.manual_compactions.get_mut(&id) {
                        transaction.command.outcome = Some(outcome);
                    }
                    self.refresh_manual_compaction(&id, false);
                } else if let Some(&i) = self.contexts.get(&("command", id.clone())) {
                    if let ConversationNode::Command {
                        outcome: existing, ..
                    } = &mut self.nodes[i]
                    {
                        *existing = Some(outcome);
                    }
                } else {
                    self.push(
                        Some(("command", id.clone())),
                        ConversationNode::Command {
                            seq: e.seq,
                            time: e.time,
                            command_id: id,
                            name: None,
                            args: None,
                            outcome: Some(outcome),
                            compaction: None,
                        },
                    );
                }
                true
            }
            "compaction/start" | "compaction/summary" | "compaction/end"
                if manual_compaction_command_id(e).is_some() =>
            {
                let command_id = manual_compaction_command_id(e)
                    .unwrap_or_default()
                    .to_owned();
                self.ensure_manual_compaction(&command_id, e.seq, e.time);
                if e.kind == "compaction/summary"
                    && let Some(transaction) = self.manual_compactions.get_mut(&command_id)
                {
                    transaction.summary_seq = Some(e.seq);
                    transaction.shadowed_item_count = valid_shadowed_item_count(d);
                    transaction.shadowed_token_count =
                        nonnegative_integer(d.get("shadowedTokenCount"));
                }
                self.refresh_manual_compaction(&command_id, false);
                true
            }
            "compaction/start" | "compaction/summary" | "compaction/end"
                if automatic_compaction_id(e).is_some() =>
            {
                let compaction_id = automatic_compaction_id(e).unwrap_or_default().to_owned();
                let transaction = self.compactions.entry(compaction_id.clone()).or_default();
                match e.kind.as_str() {
                    "compaction/start" => {
                        transaction.start = Some(CompactionAnchor {
                            seq: e.seq,
                            time: e.time,
                            turn: d.get("turn").and_then(Value::as_u64),
                        });
                    }
                    "compaction/summary" => {
                        transaction.summary_seq = Some(e.seq);
                        transaction.shadowed_item_count = valid_shadowed_item_count(d);
                        transaction.shadowed_token_count =
                            nonnegative_integer(d.get("shadowedTokenCount"));
                    }
                    "compaction/end" => {
                        transaction.end = Some(CompactionEnd {
                            seq: e.seq,
                            time: e.time,
                            error: s(d, "error"),
                        });
                    }
                    _ => {}
                }
                self.refresh_compaction(&compaction_id, false);
                true
            }
            // Log-only lifecycle families with no transcript presentation.
            k if k.starts_with("step/")
                || k.starts_with("compaction/")
                || k.starts_with("llm/")
                || k.starts_with("session/")
                || k.starts_with("tool/") =>
            {
                false
            }
            _ => {
                self.push(
                    None,
                    ConversationNode::Unknown {
                        seq: e.seq,
                        time: e.time,
                        kind: e.kind.clone(),
                        data: d.clone(),
                    },
                );
                true
            }
        }
    }

    fn move_key_to_end(&mut self, key: (&'static str, String), node: ConversationNode) {
        let Some(index) = self.contexts.get(&key).copied() else {
            self.push(Some(key), node);
            return;
        };
        self.nodes.remove(index);
        let new_index = self.nodes.len();
        for existing in self.contexts.values_mut() {
            if *existing == index {
                *existing = new_index;
            } else if *existing > index {
                *existing -= 1;
            }
        }
        self.nodes.push(node);
    }

    fn ensure_manual_compaction(&mut self, command_id: &str, seq: u64, time: i64) {
        if self.manual_compactions.contains_key(command_id) {
            return;
        }
        let existing = self
            .contexts
            .get(&("command", command_id.to_owned()))
            .and_then(|index| self.nodes.get(*index))
            .and_then(|node| match node {
                ConversationNode::Command {
                    seq,
                    time,
                    name,
                    args,
                    outcome,
                    ..
                } => Some((*seq, *time, name.clone(), args.clone(), outcome.clone())),
                _ => None,
            });
        let (seq, time, name, args, outcome) =
            existing.unwrap_or((seq, time, Some("compact".to_owned()), None, None));
        self.manual_compactions.insert(
            command_id.to_owned(),
            ManualCompactionTransaction {
                command: ManualCommandState {
                    seq,
                    time,
                    name: name.or_else(|| Some("compact".to_owned())),
                    args,
                    outcome,
                },
                summary_seq: None,
                shadowed_item_count: None,
                shadowed_token_count: None,
                checkpoint: None,
            },
        );
    }

    fn refresh_manual_compaction(&mut self, command_id: &str, move_checkpoint_to_end: bool) {
        let Some(transaction) = self.manual_compactions.get(command_id) else {
            return;
        };
        let compaction = transaction.checkpoint.map(|(seq, time)| {
            Box::new(CommandCompaction {
                seq,
                time,
                summary_event_seq: transaction.summary_seq,
                shadowed_item_count: transaction.shadowed_item_count,
                shadowed_token_count: transaction.shadowed_token_count,
            })
        });
        let anchor_seq = compaction
            .as_ref()
            .map_or(transaction.command.seq, |node| node.seq);
        let anchor_time = compaction
            .as_ref()
            .map_or(transaction.command.time, |node| node.time);
        let node = ConversationNode::Command {
            seq: anchor_seq,
            time: anchor_time,
            command_id: command_id.to_owned(),
            name: transaction.command.name.clone(),
            args: transaction.command.args.clone(),
            outcome: transaction.command.outcome.clone(),
            compaction,
        };
        let key = ("command", command_id.to_owned());
        if move_checkpoint_to_end {
            self.move_key_to_end(key, node);
        } else {
            self.push(Some(key), node);
        }
    }

    fn refresh_compaction(&mut self, compaction_id: &str, move_checkpoint_to_end: bool) {
        let Some(transaction) = self.compactions.get(compaction_id) else {
            return;
        };
        let (seq, time, progress) = if let Some((seq, time)) = transaction.checkpoint {
            (seq, time, None)
        } else {
            let anchor = transaction
                .start
                .as_ref()
                .map(|anchor| (anchor.seq, anchor.time))
                .or_else(|| transaction.end.as_ref().map(|end| (end.seq, end.time)));
            let Some((seq, time)) = anchor else {
                return;
            };
            let progress = if let Some(end) = transaction.end.as_ref() {
                CompactionProgress::Ended {
                    error: end.error.clone(),
                }
            } else if transaction.interrupted {
                CompactionProgress::Interrupted
            } else {
                CompactionProgress::Running
            };
            (seq, time, Some(progress))
        };
        let node = ConversationNode::Compaction {
            seq,
            time,
            summary_event_seq: transaction.summary_seq,
            shadowed_item_count: transaction.shadowed_item_count,
            shadowed_token_count: transaction.shadowed_token_count,
            progress,
        };
        let key = ("compaction", compaction_id.to_owned());
        if move_checkpoint_to_end {
            self.move_key_to_end(key, node);
        } else {
            self.push(Some(key), node);
        }
    }

    fn interrupt_compactions_for_turn(&mut self, turn: u64) {
        let mut interrupted = Vec::new();
        for (id, transaction) in &mut self.compactions {
            if transaction.checkpoint.is_none()
                && transaction.end.is_none()
                && transaction.start.as_ref().and_then(|anchor| anchor.turn) == Some(turn)
            {
                transaction.interrupted = true;
                interrupted.push(id.clone());
            }
        }
        for id in interrupted {
            self.refresh_compaction(&id, false);
        }
    }

    fn live_chunk(&mut self, e: &Event) -> bool {
        let chunk = e.data.get("chunk").unwrap_or(&e.data);
        let p = self.streaming.get_or_insert_with(PartialAssistant::default);
        let kind = chunk
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let index = chunk.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let text = chunk
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if self.first_token.is_none()
            && matches!(kind, "text-delta" | "reasoning-delta" | "tool-call-delta")
        {
            self.first_token = Some(e.time);
        }
        while p.blocks.len() <= index
            && matches!(
                kind,
                "text-delta" | "reasoning-delta" | "tool-call-delta" | "block-end"
            )
        {
            p.blocks.push(AssistantBlock::Text(String::new()));
        }
        match kind {
            "text-delta" => match &mut p.blocks[index] {
                AssistantBlock::Text(t) => t.push_str(text),
                other => *other = AssistantBlock::Text(text.into()),
            },
            "reasoning-delta" => match &mut p.blocks[index] {
                AssistantBlock::Reasoning(t) => t.push_str(text),
                other => *other = AssistantBlock::Reasoning(text.into()),
            },
            "tool-call-delta" => {
                let id = chunk.get("id").map(json_id).unwrap_or_default();
                let delta = chunk
                    .get("argumentsDelta")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let name = s(chunk, "name");
                match &mut p.blocks[index] {
                    AssistantBlock::ToolCall {
                        args_raw, name: n, ..
                    } => {
                        args_raw.push_str(delta);
                        if let Some(name) = name {
                            *n = name;
                        }
                    }
                    other => {
                        *other = AssistantBlock::ToolCall {
                            call_id: id,
                            name: name.unwrap_or_default(),
                            args_raw: delta.into(),
                        }
                    }
                }
            }
            "block-end" => {
                if let Some(b) = chunk.get("block") {
                    p.blocks[index] = AssistantBlock::from_wire(b);
                }
            }
            "block-start" => {}
            _ => return false,
        }
        true
    }

    fn upsert_tool(&mut self, seq: u64, block: ToolCallBlock) {
        if let Some(parent) = block.parent_call_id.clone() {
            if let Some(p) = self.find_tool_mut(&parent) {
                if let Some(existing) = p.sub_calls.iter_mut().find(|c| c.call_id == block.call_id)
                {
                    let subs = std::mem::take(&mut existing.sub_calls);
                    *existing = ToolCallBlock {
                        sub_calls: subs,
                        ..block
                    };
                } else {
                    p.sub_calls.push(block);
                }
                return;
            }
        }
        let key = ("tool", block.call_id.clone());
        if let Some(&i) = self.contexts.get(&key) {
            if let ConversationNode::Tool {
                block: existing, ..
            } = &mut self.nodes[i]
            {
                let subs = std::mem::take(&mut existing.sub_calls);
                *existing = ToolCallBlock {
                    sub_calls: subs,
                    ..block
                };
            }
            return;
        }
        self.push(Some(key), ConversationNode::Tool { seq, block });
    }

    fn find_tool_mut(&mut self, call_id: &str) -> Option<&mut ToolCallBlock> {
        let mut chain = vec![call_id.to_string()];
        while let Some(p) = self.parents.get(chain.last().unwrap()) {
            chain.push(p.clone());
        }
        let root = chain.pop().unwrap();
        let &i = self.contexts.get(&("tool", root))?;
        let ConversationNode::Tool { block, .. } = &mut self.nodes[i] else {
            return None;
        };
        let mut cur = block;
        while let Some(id) = chain.pop() {
            cur = cur.sub_calls.iter_mut().find(|c| c.call_id == id)?;
        }
        Some(cur)
    }

    /// A turn that ends while calls are unsettled interrupts them visibly.
    fn settle_unfinished(&mut self, e: &Event) {
        fn walk(b: &mut ToolCallBlock, e: &Event) {
            if b.is_running() {
                b.phase = ToolPhase::Settled(ToolResult {
                    seq: e.seq,
                    time: e.time,
                    content: vec![],
                    is_error: true,
                    error: Some(ToolFailure {
                        name: "AbortError".into(),
                        code: "INTERRUPTED".into(),
                        reason: None,
                    }),
                    meta: None,
                });
            }
            b.sub_calls.iter_mut().for_each(|c| walk(c, e));
        }
        for n in &mut self.nodes {
            if let ConversationNode::Tool { block, .. } = n {
                walk(block, e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(seq: u64, kind: &str, data: Value) -> Event {
        Event {
            kind: kind.into(),
            seq,
            time: seq as i64 * 10,
            data,
            surface_op: None,
        }
    }

    #[test]
    fn folds_a_turn_with_nested_tool_calls() {
        let a = ConversationAssembler::load([
            ev(1, "turn/start", json!({"turn":1})),
            ev(
                2,
                "user/message",
                json!({"id":"m1","content":[{"type":"text","text":"hi"}],"source":{"kind":"user"}}),
            ),
            ev(3, "step/start", json!({"turn":1,"step":1})),
            ev(
                4,
                "assistant/message",
                json!({"turn":1,"step":1,"message":{"id":"a1","content":[{"type":"text","text":"ok"}]}}),
            ),
            ev(
                5,
                "tool/call",
                json!({"turn":1,"step":1,"callId":"c1","name":"run_code","arguments":"{}"}),
            ),
            ev(
                6,
                "tool/call",
                json!({"turn":1,"step":1,"callId":"c2","parentCallId":"c1","name":"bash","arguments":"{\"command\":\"ls\"}"}),
            ),
            ev(
                7,
                "tool/result",
                json!({"turn":1,"step":1,"message":{"source":{"callId":"c2"},"content":[],"isError":false}}),
            ),
            ev(8, "turn/end", json!({"turn":1,"reason":"completed"})),
        ]);
        let nodes = a.nodes();
        assert_eq!(nodes.len(), 3);
        let ConversationNode::Tool { block, .. } = &nodes[2] else {
            panic!()
        };
        assert_eq!(block.sub_calls.len(), 1);
        assert!(!block.sub_calls[0].is_running());
        assert!(
            matches!(&block.phase, ToolPhase::Settled(r) if r.error.as_ref().unwrap().code == "INTERRUPTED")
        );
        assert!(!a.snapshot().running);
    }

    #[test]
    fn compaction_marker_waits_for_checkpoint_and_counts_shadowed_sequences() {
        let mut checkpoint = ev(
            4,
            "user/message",
            json!({"id":"checkpoint","content":[],"source":{"kind":"compact-checkpoint","compactionId":"c1"}}),
        );
        checkpoint.surface_op = Some(json!({"op":"replace","startSeq":1,"endSeq":2}));
        let a = ConversationAssembler::load([
            ev(1, "compaction/start", json!({"compactionId":"c1","turn":1})),
            ev(
                2,
                "compaction/summary",
                json!({"compactionId":"c1","shadowedSeqs":[1,2,3],"shadowedTokenCount":42}),
            ),
            checkpoint,
            ev(5, "compaction/end", json!({"compactionId":"c1","turn":1})),
        ]);
        assert_eq!(a.nodes().len(), 1);
        let ConversationNode::Compaction {
            seq,
            summary_event_seq,
            shadowed_item_count,
            shadowed_token_count,
            progress,
            ..
        } = &a.nodes()[0]
        else {
            panic!("expected compaction node")
        };
        assert_eq!(*seq, 4);
        assert_eq!(*summary_event_seq, Some(2));
        assert_eq!(*shadowed_item_count, Some(3));
        assert_eq!(*shadowed_token_count, Some(42));
        assert_eq!(*progress, None);
    }

    #[test]
    fn compaction_progress_distinguishes_running_interrupted_and_ended() {
        let mut running = ConversationAssembler::new();
        running.apply(&ev(
            1,
            "compaction/start",
            json!({"compactionId":"run","turn":1}),
        ));
        assert!(matches!(
            running.nodes(),
            [ConversationNode::Compaction {
                progress: Some(CompactionProgress::Running),
                ..
            }]
        ));
        running.apply(&ev(2, "turn/end", json!({"turn":1})));
        assert!(matches!(
            running.nodes(),
            [ConversationNode::Compaction {
                progress: Some(CompactionProgress::Interrupted),
                ..
            }]
        ));

        let ended = ConversationAssembler::load([
            ev(
                1,
                "compaction/start",
                json!({"compactionId":"end","turn":2}),
            ),
            ev(
                2,
                "compaction/end",
                json!({"compactionId":"end","turn":2,"error":"failed"}),
            ),
        ]);
        assert!(matches!(
            ended.nodes(),
            [ConversationNode::Compaction {
                progress: Some(CompactionProgress::Ended { error: Some(error) }),
                ..
            }] if error == "failed"
        ));
    }

    #[test]
    fn manual_compaction_checkpoint_integrates_with_compact_command() {
        let mut checkpoint = ev(
            5,
            "user/message",
            json!({"id":"checkpoint","content":[],"source":{"kind":"compact-checkpoint","compactionId":"c1","sourceCommandId":"cmd-1"}}),
        );
        checkpoint.surface_op = Some(json!({"op":"replace","startSeq":1,"endSeq":3}));
        let a = ConversationAssembler::load([
            ev(
                1,
                "command/run",
                json!({"commandId":"cmd-1","name":"compact","args":null}),
            ),
            ev(
                3,
                "compaction/summary",
                json!({"sourceCommandId":"cmd-1","compactionId":"c1","shadowedSeqs":[2,3],"shadowedTokenCount":17}),
            ),
            checkpoint,
            ev(
                6,
                "command/done",
                json!({"commandId":"cmd-1","kind":"success","text":"compressed","sourceEventSeq":5}),
            ),
        ]);
        assert_eq!(a.nodes().len(), 1);
        let ConversationNode::Command {
            seq,
            command_id,
            outcome,
            compaction,
            ..
        } = &a.nodes()[0]
        else {
            panic!("expected integrated command node")
        };
        assert_eq!(*seq, 5);
        assert_eq!(command_id, "cmd-1");
        assert_eq!(
            outcome
                .as_ref()
                .and_then(|outcome| outcome.source_event_seq),
            Some(5)
        );
        let compaction = compaction.as_ref().expect("checkpoint compaction");
        assert_eq!(compaction.summary_event_seq, Some(3));
        assert_eq!(compaction.shadowed_item_count, Some(2));
        assert_eq!(compaction.shadowed_token_count, Some(17));
    }

    #[test]
    fn compaction_summary_before_checkpoint_is_not_a_transcript_row() {
        let a = ConversationAssembler::load([ev(
            4,
            "compaction/summary",
            json!({"compactionId":"cmp","shadowedSeqs":[1],"shadowedTokenCount":10}),
        )]);
        assert!(a.nodes().is_empty());
    }

    #[test]
    fn compaction_counts_follow_safe_integer_validation() {
        assert_eq!(valid_seq_array_len(Some(&json!([0, 1, 2]))), Some(3));
        assert_eq!(valid_seq_array_len(Some(&json!([0, -1]))), None);
        assert_eq!(valid_seq_array_len(Some(&json!([0, 1.5]))), None);
        assert_eq!(
            nonnegative_integer(Some(&json!(9_007_199_254_740_991_u64))),
            Some(9_007_199_254_740_991)
        );
        assert_eq!(
            nonnegative_integer(Some(&json!(9_007_199_254_740_992_u64))),
            None
        );
    }

    #[test]
    fn streams_live_chunks_and_drops_duplicates() {
        let mut a = ConversationAssembler::new();
        a.apply(&ev(1, "step/start", json!({"turn":1,"step":1})));
        a.apply(&ev(
            1,
            "assistant/live-chunk",
            json!({"chunk":{"type":"text-delta","index":0,"text":"he"}}),
        ));
        a.apply(&ev(
            1,
            "assistant/live-chunk",
            json!({"chunk":{"type":"text-delta","index":0,"text":"llo"}}),
        ));
        assert_eq!(
            a.snapshot().streaming.unwrap().blocks[0],
            AssistantBlock::Text("hello".into())
        );
        assert!(!a.apply(&ev(1, "turn/start", json!({}))));
    }
}
