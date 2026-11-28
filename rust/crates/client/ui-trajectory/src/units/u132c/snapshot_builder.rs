//! Stage-oriented Trajectory snapshot builder.
//!
//! Behavior-faithful port of `trajectory-snapshot-builder.ts`.

use std::collections::HashMap;
use std::collections::HashSet;

#[cfg(test)]
use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::copy_codes::COMPACTION_INTERRUPTED_ERROR;

use crate::units::u132b::contract::{
    AssistantRequestView, ConversationLocation, ConversationNode, RequestPromptChange,
    RequestStatus, RequestView, ToolCallBlock, ToolSchema, TrajectoryContribution,
    TrajectoryConversationViewNode, TrajectoryPartialAssistant, TrajectoryRequestHeaderState,
    TrajectorySnapshot, TrajectoryViewDefinitionFace, empty_trajectory_snapshot, json_str,
};

/// Stable empty target used until a session has assembled trajectory records.
pub const EMPTY_TRAJECTORY_SNAPSHOT_KIND: &str = "trajectory";

fn step_key(turn: u32, step: u32) -> String {
    format!("{turn}\u{0}{step}")
}

fn header_step_key(header: &TrajectoryRequestHeaderState) -> Option<String> {
    match &header.location {
        ConversationLocation::Step { turn, step } => Some(step_key(turn.turn, step.step)),
        _ => None,
    }
}

/// Latest full request snapshot in a step plus the latest actual prompt change.
#[derive(Clone, Debug)]
pub struct StepHeaders {
    /// Latest full request snapshot.
    pub latest: TrajectoryRequestHeaderState,
    /// Latest actual prompt change retained across later series snapshots.
    pub change: Option<RequestPromptChange>,
}

fn header_for(
    request: &AssistantRequestView,
    headers_by_step: &HashMap<String, StepHeaders>,
    previous: Option<&TrajectoryRequestHeaderState>,
) -> Option<StepHeaders> {
    if let Some(header) = headers_by_step.get(&step_key(request.turn, request.step)) {
        return Some(header.clone());
    }
    if let Some(previous) = previous {
        if previous.seq < request.base.start_seq {
            return Some(StepHeaders {
                latest: previous.clone(),
                change: previous.change.clone(),
            });
        }
    }
    None
}

fn apply_header(
    request: &AssistantRequestView,
    header: Option<&StepHeaders>,
    include_change: bool,
) -> AssistantRequestView {
    let Some(header) = header else {
        return request.clone();
    };
    let mut out = request.clone();
    out.prompt = Some(header.latest.prompt.clone());
    out.base.request_config = Some(header.latest.prompt.config.clone());
    if include_change {
        out.prompt_change = header.change.clone();
    }
    out
}

fn with_request_config(
    node: &crate::units::u132b::contract::AssistantMessageNode,
    prompt: Option<&crate::units::u132b::contract::ConversationPromptSnapshot>,
) -> crate::units::u132b::contract::AssistantMessageNode {
    let mut out = node.clone();
    if let Some(prompt) = prompt {
        out.request_config = Some(prompt.config.clone());
    }
    out
}

fn capture_schemas(
    block: &ToolCallBlock,
    tools_by_name: &HashMap<String, ToolSchema>,
    output: &mut HashMap<String, ToolSchema>,
) {
    if let Some(name) = block.schema_name() {
        if let Some(schema) = tools_by_name.get(name) {
            output.insert(block.call_id().to_string(), schema.clone());
        }
    }
    for child in block.sub_calls() {
        capture_schemas(child, tools_by_name, output);
    }
}

fn index_tools(tools: &[ToolSchema]) -> HashMap<String, ToolSchema> {
    tools
        .iter()
        .filter_map(|tool| json_str(tool, "name").map(|name| (name.to_string(), tool.clone())))
        .collect()
}

fn interrupt_compactions(
    requests: &mut [RequestView],
    boundaries: &[crate::units::u132b::contract::LocationBoundary],
) {
    let mut next_request = 0usize;
    let mut running_compactions: Vec<usize> = Vec::new();
    for boundary in boundaries {
        while next_request < requests.len() {
            let request = &requests[next_request];
            if request.start_seq() >= boundary.seq {
                break;
            }
            if matches!(request, RequestView::Compaction(compaction) if compaction.base.status == RequestStatus::Running)
            {
                running_compactions.push(next_request);
            }
            next_request += 1;
        }
        let mut index = running_compactions.pop();
        while let Some(candidate) = index {
            let still_running = requests
                .get(candidate)
                .is_some_and(|request| request.base().status == RequestStatus::Running);
            if still_running {
                break;
            }
            index = running_compactions.pop();
        }
        let Some(index) = index else {
            continue;
        };
        let RequestView::Compaction(compaction) = &requests[index] else {
            continue;
        };
        let mut replacement = compaction.clone();
        replacement.base.completed_at = Some(boundary.time);
        replacement.base.status = RequestStatus::Error;
        replacement.base.error = Some(COMPACTION_INTERRUPTED_ERROR.to_string());
        requests[index] = RequestView::Compaction(replacement);
    }
}

fn apply_turn_errors(requests: &mut [RequestView], endings: &[TurnEnding]) {
    let mut last_assistant_by_turn: HashMap<u32, usize> = HashMap::new();
    for (index, request) in requests.iter().enumerate() {
        if let RequestView::Assistant(assistant) = request {
            last_assistant_by_turn.insert(assistant.turn, index);
        }
    }
    for ending in endings {
        let Some(error) = &ending.error else {
            continue;
        };
        let Some(index) = last_assistant_by_turn.get(&ending.turn).copied() else {
            continue;
        };
        let RequestView::Assistant(request) = &requests[index] else {
            continue;
        };
        let mut replacement = request.clone();
        replacement.base.completed_at = replacement.base.completed_at.or(Some(ending.time));
        replacement.base.status = RequestStatus::Error;
        replacement.base.error = Some(error.clone());
        if let Some(error_code) = &ending.error_code {
            replacement.base.error_code = Some(error_code.clone());
        }
        requests[index] = RequestView::Assistant(replacement);
    }
}

#[derive(Clone, Debug)]
struct TurnEnding {
    turn: u32,
    time: f64,
    error: Option<String>,
    error_code: Option<String>,
}

/// Simple keyed adapter retaining the Trajectory snapshot and stage layout.
pub struct TrajectorySnapshotBuilder {
    nodes: HashMap<String, TrajectoryConversationViewNode>,
    positions: HashMap<String, usize>,
    contributions: Vec<TrajectoryConversationViewNode>,
}

impl Default for TrajectorySnapshotBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TrajectorySnapshotBuilder {
    /// Create an empty builder.
    pub fn new() -> Self {
        Self {
            nodes: HashMap::new(),
            positions: HashMap::new(),
            contributions: Vec::new(),
        }
    }

    /// The stable empty target snapshot.
    pub fn empty(&self) -> TrajectorySnapshot {
        empty_trajectory_snapshot()
    }

    /// Replace the low-frequency complete materialized node set.
    pub fn replace(&mut self, nodes: &[TrajectoryConversationViewNode]) -> TrajectorySnapshot {
        self.nodes.clear();
        for node in nodes {
            self.nodes.insert(node.key.clone(), node.clone());
        }
        self.rebuild_contributions();
        self.snapshot()
    }

    /// Apply only nodes whose materialized values changed in one transaction.
    pub fn apply(&mut self, upserts: &[TrajectoryConversationViewNode]) -> TrajectorySnapshot {
        let mut structural = false;
        for node in upserts {
            let previous = self.nodes.get(&node.key).cloned();
            self.nodes.insert(node.key.clone(), node.clone());
            if previous
                .as_ref()
                .is_none_or(|previous| previous.anchor_seq != node.anchor_seq)
            {
                structural = true;
                continue;
            }
            if let Some(position) = self.positions.get(&node.key).copied() {
                if position < self.contributions.len() {
                    self.contributions[position] = node.clone();
                } else {
                    structural = true;
                }
            } else {
                structural = true;
            }
        }
        if structural {
            self.rebuild_contributions();
        }
        self.snapshot()
    }

    fn snapshot(&self) -> TrajectorySnapshot {
        let mut headers_by_step: HashMap<String, StepHeaders> = HashMap::new();
        for contribution in &self.contributions {
            let TrajectoryContribution::RequestHeader { header } = &contribution.data else {
                continue;
            };
            let Some(key) = header_step_key(header) else {
                continue;
            };
            let previous = headers_by_step.get(&key);
            headers_by_step.insert(
                key,
                StepHeaders {
                    latest: header.clone(),
                    change: header
                        .change
                        .clone()
                        .or_else(|| previous.and_then(|previous| previous.change.clone())),
                },
            );
        }

        let mut represented_prompts: HashSet<u64> = HashSet::new();
        for contribution in &self.contributions {
            if let TrajectoryContribution::RequestHeader { header } = &contribution.data {
                if let Some(change) = &header.change {
                    represented_prompts.insert(change.seq as u64);
                }
            }
        }

        let mut system_prompts = Vec::new();
        let mut finalized: Vec<ConversationNode> = Vec::new();
        let mut event_locations = HashMap::new();
        let mut requests: Vec<RequestView> = Vec::new();
        let mut boundaries = Vec::new();
        let mut turn_endings = Vec::new();
        let mut call_schemas = HashMap::new();
        let mut consumed_prompt_changes: HashSet<u64> = HashSet::new();
        let mut previous_header: Option<TrajectoryRequestHeaderState> = None;
        let mut previous_tools: HashMap<String, ToolSchema> = HashMap::new();
        let mut partial: Option<TrajectoryPartialAssistant> = None;
        let mut running_calls = Vec::new();

        for contribution in &self.contributions {
            match &contribution.data {
                TrajectoryContribution::SystemPrompt { prompt } => {
                    if !represented_prompts.contains(&(prompt.seq as u64)) {
                        system_prompts.push(prompt.clone());
                    }
                }
                TrajectoryContribution::RequestHeader { header } => {
                    previous_header = Some(header.clone());
                    previous_tools = index_tools(&header.prompt.tools);
                }
                TrajectoryContribution::Node { node } => {
                    finalized.push(node.clone());
                    event_locations.insert(node.seq() as u64, contribution.location.clone());
                }
                TrajectoryContribution::Assistant {
                    node,
                    partial: contribution_partial,
                    request,
                } => {
                    let header = request.as_ref().and_then(|request| {
                        header_for(request, &headers_by_step, previous_header.as_ref())
                    });
                    if let Some(node) = node {
                        finalized.push(ConversationNode::Assistant(with_request_config(
                            node,
                            header.as_ref().map(|header| &header.latest.prompt),
                        )));
                    }
                    if let Some(contribution_partial) = contribution_partial {
                        partial = Some(contribution_partial.clone());
                    }
                    if let Some(request) = request {
                        let change = header.as_ref().and_then(|header| header.change.clone());
                        let include_change = change.as_ref().is_some_and(|change| {
                            !consumed_prompt_changes.contains(&(change.seq as u64))
                        });
                        requests.push(RequestView::Assistant(apply_header(
                            request,
                            header.as_ref(),
                            include_change,
                        )));
                        if include_change {
                            if let Some(change) = change {
                                consumed_prompt_changes.insert(change.seq as u64);
                            }
                        }
                    }
                }
                TrajectoryContribution::Tool { root } => {
                    match root {
                        ToolCallBlock::Settled(result) => {
                            finalized.push(ConversationNode::ToolResult(result.clone()));
                        }
                        ToolCallBlock::Running(call) => running_calls.push(call.clone()),
                    }
                    if let Some(header) = &previous_header {
                        if header.seq < contribution.anchor_seq {
                            capture_schemas(root, &previous_tools, &mut call_schemas);
                        }
                    }
                }
                TrajectoryContribution::Compaction { request } => {
                    requests.push(RequestView::Compaction(request.clone()));
                }
                TrajectoryContribution::SessionEnd { seq, time } => {
                    boundaries.push(crate::units::u132b::contract::LocationBoundary {
                        seq: *seq,
                        time: *time,
                    });
                }
                TrajectoryContribution::TurnEnd {
                    turn,
                    time,
                    error,
                    error_code,
                } => {
                    turn_endings.push(TurnEnding {
                        turn: *turn,
                        time: *time,
                        error: error.clone(),
                        error_code: error_code.clone(),
                    });
                }
            }
        }

        requests.sort_by(|left, right| {
            left.start_seq()
                .partial_cmp(&right.start_seq())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        interrupt_compactions(&mut requests, &boundaries);
        apply_turn_errors(&mut requests, &turn_endings);
        finalized.sort_by(|left, right| {
            left.seq()
                .partial_cmp(&right.seq())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        TrajectorySnapshot {
            system_prompts: (!system_prompts.is_empty()).then_some(system_prompts),
            event_nodes: finalized,
            event_locations,
            requests,
            call_schemas,
            partial,
            running_calls,
        }
    }

    fn rebuild_contributions(&mut self) {
        self.contributions = self.nodes.values().cloned().collect();
        self.contributions.sort_by(|left, right| {
            left.anchor_seq
                .partial_cmp(&right.anchor_seq)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.key.cmp(&right.key))
        });
        self.positions.clear();
        for (index, contribution) in self.contributions.iter().enumerate() {
            self.positions.insert(contribution.key.clone(), index);
        }
    }
}

/// Trajectory target factory preserving the stage-oriented view model.
pub struct TrajectoryViewDefinition;

impl TrajectoryViewDefinition {
    /// View target.
    pub const TARGET: &'static str = "trajectory";

    /// Address a tool call in the inspector with its persisted identity.
    pub fn tool_call_focus_impl(call_id: &str) -> String {
        call_id.to_string()
    }

    /// Create a session-owned incremental builder.
    pub fn create(&self) -> TrajectorySnapshotBuilder {
        TrajectorySnapshotBuilder::new()
    }
}

impl TrajectoryViewDefinitionFace for TrajectoryViewDefinition {
    fn target(&self) -> &'static str {
        Self::TARGET
    }

    fn tool_call_focus(&self, call_id: &str) -> String {
        Self::tool_call_focus_impl(call_id)
    }
}

/// Register the stage-oriented trajectory target builder.
pub fn register_trajectory_conversation_view(
    registrar: &mut dyn crate::units::u132b::contract::TrajectoryDefinitionRegistrar,
) {
    registrar.register_view_definition(Box::new(TrajectoryViewDefinition));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u132b::contract::{
        ConversationPromptSnapshot, LocationStatus, RequestViewBase, StepLocation, TurnLocation,
    };

    fn prompt(system: &str, tools: Vec<JsonValue>) -> ConversationPromptSnapshot {
        ConversationPromptSnapshot {
            config: dsh_prelude::serde_json::json!({"provider":"test","model":"test"}),
            system: system.to_string(),
            tools,
        }
    }

    fn contribution(
        key: &str,
        anchor: f64,
        data: TrajectoryContribution,
    ) -> TrajectoryConversationViewNode {
        TrajectoryConversationViewNode {
            key: key.to_string(),
            kind: "test".to_string(),
            id: key.to_string(),
            target: "trajectory".to_string(),
            anchor_seq: anchor,
            location: ConversationLocation::Step {
                turn: TurnLocation {
                    turn: 1,
                    end: None,
                    status: LocationStatus::Open,
                },
                step: StepLocation {
                    turn: 1,
                    step: 1,
                    end: None,
                    status: LocationStatus::Open,
                },
            },
            data,
        }
    }

    #[test]
    fn empty_builder_projects_empty_snapshot() {
        let mut builder = TrajectorySnapshotBuilder::new();
        let snapshot = builder.replace(&[]);
        assert!(snapshot.event_nodes.is_empty());
        assert!(snapshot.requests.is_empty());
        assert!(snapshot.partial.is_none());
    }

    #[test]
    fn orphan_compaction_is_interrupted_at_session_boundary() {
        let request = crate::units::u132b::contract::CompactionRequestView {
            base: RequestViewBase {
                start_seq: 1.0,
                started_at: 10.0,
                completed_at: None,
                status: RequestStatus::Running,
                error: None,
                error_code: None,
                provider_metadata: None,
                request_config: None,
                usage: None,
                result_seq: None,
            },
            turn: None,
            step: 0,
            replacement_seq: None,
            summary: None,
            raw_output: None,
        };
        let mut builder = TrajectorySnapshotBuilder::new();
        let snapshot = builder.replace(&[
            contribution(
                "compaction",
                1.0,
                TrajectoryContribution::Compaction { request },
            ),
            contribution(
                "end",
                6.0,
                TrajectoryContribution::SessionEnd {
                    seq: 6.0,
                    time: 60.0,
                },
            ),
        ]);
        let RequestView::Compaction(compaction) = &snapshot.requests[0] else {
            panic!("expected compaction");
        };
        assert_eq!(compaction.base.status, RequestStatus::Error);
        assert_eq!(compaction.base.completed_at, Some(60.0));
        assert_eq!(
            compaction.base.error.as_deref(),
            Some(COMPACTION_INTERRUPTED_ERROR)
        );
    }

    #[test]
    fn request_header_change_is_consumed_once_and_prompt_is_inherited() {
        let header = TrajectoryRequestHeaderState {
            seq: 2.0,
            time: 20.0,
            prompt: prompt("system", vec![]),
            change: Some(RequestPromptChange {
                seq: 2.0,
                time: 20.0,
                kind: crate::units::u132b::contract::RequestPromptChangeKind::Initial,
                previous: None,
            }),
            location: contribution(
                "x",
                0.0,
                TrajectoryContribution::SessionEnd {
                    seq: 0.0,
                    time: 0.0,
                },
            )
            .location,
        };
        let assistant = |seq| AssistantRequestView {
            base: RequestViewBase {
                start_seq: seq,
                started_at: seq,
                completed_at: None,
                status: RequestStatus::Running,
                error: None,
                error_code: None,
                provider_metadata: None,
                request_config: None,
                usage: None,
                result_seq: None,
            },
            turn: 1,
            step: 1,
            prompt: None,
            prompt_change: None,
            retry: None,
            max_retries: None,
            retry_delay_ms: None,
        };
        let mut builder = TrajectorySnapshotBuilder::new();
        let snapshot = builder.replace(&[
            contribution(
                "header",
                2.0,
                TrajectoryContribution::RequestHeader { header },
            ),
            contribution(
                "assistant-1",
                3.0,
                TrajectoryContribution::Assistant {
                    node: None,
                    partial: None,
                    request: Some(assistant(3.0)),
                },
            ),
            contribution(
                "assistant-2",
                4.0,
                TrajectoryContribution::Assistant {
                    node: None,
                    partial: None,
                    request: Some(assistant(4.0)),
                },
            ),
        ]);
        let changes: Vec<bool> = snapshot
            .requests
            .iter()
            .map(
                |request| matches!(request, RequestView::Assistant(a) if a.prompt_change.is_some()),
            )
            .collect();
        assert_eq!(changes, vec![true, false]);
        assert!(snapshot.requests.iter().all(|request| {
            matches!(request, RequestView::Assistant(a) if a.prompt.as_ref().is_some_and(|p| p.system == "system"))
        }));
    }
}
