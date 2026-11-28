//! Conversation-definition behavior producing the performance target's nodes.
//!
//! The conversation registry itself belongs to another migration lane. This
//! module therefore exposes the exact pure match/start/update/build behavior
//! and a narrow registration facade; integration only has to forward these
//! methods into the real registry.

use super::compaction::{
    compaction_event_id, compaction_metrics, fold_compaction, new_compaction_state,
};
use super::contract::{
    ConversationLocation, SessionEventLike, StatsCompactionState, StatsContribution,
    StatsEventMetrics, StatsStepState, StatsViewNode,
};
use super::event::{event_metrics, location_turn_step};
use super::fold::{
    CALL_LIMIT, fallback_state, fold_event, is_code_mode, new_state, prompt_of, step_metrics,
    trigger_sender_of,
};
use dsh_prelude::serde_json::Value;

/// Target name shared by every Definition and the view builder.
pub const TARGET: &str = "stats";
/// Definition kind of one measured step.
pub const STEP_KIND: &str = "stats-step";
/// Definition kind of one user prompt.
pub const PROMPT_KIND: &str = "stats-prompt";
/// Definition kind of a turn's end marker.
pub const END_KIND: &str = "stats-turn-end";
/// Definition kind of one Code-Mode root call's inner dispatches.
pub const CODE_MODE_KIND: &str = "stats-code-mode";
/// Definition kind of one compaction transaction.
pub const COMPACTION_KIND: &str = "stats-compaction";
/// Definition kind of one non-step event row.
pub const EVENT_KIND: &str = "stats-event";
/// Marker ids never collide with a step number.
pub const PROMPT_STEP: f64 = 0.0;
pub const END_STEP: f64 = 100_000.0;

/// Role one matched event plays in its definition context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchRole {
    Start,
    Update,
}

/// Identifier and role emitted by a definition match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionMatch {
    pub id: String,
    pub role: MatchRole,
}

/// Matched event together with the engine-resolved location.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchRecord {
    pub event: SessionEventLike,
    pub location: Option<ConversationLocation>,
}

/// Narrow node context needed by the statistics builders.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsNodeContext<State> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub state: Option<State>,
    pub start: Option<MatchRecord>,
    pub matches: Vec<MatchRecord>,
}

/// Publication policy of one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    None,
    Immediate,
}

/// Location a published node carries: the start match's, else the newest match's.
pub fn node_location<State>(context: &StatsNodeContext<State>) -> ConversationLocation {
    context
        .start
        .as_ref()
        .and_then(|start| start.location.clone())
        .or_else(|| {
            context
                .matches
                .last()
                .and_then(|last| last.location.clone())
        })
        .unwrap_or(ConversationLocation::Unresolved)
}

/// Wrap one contribution in the target's node envelope.
pub fn stats_node<State>(
    context: &StatsNodeContext<State>,
    anchor_seq: f64,
    data: StatsContribution,
) -> StatsViewNode {
    StatsViewNode {
        key: context.key.clone(),
        kind: context.kind.clone(),
        id: context.id.clone(),
        target: TARGET.to_owned(),
        anchor_seq,
        location: node_location(context),
        data,
    }
}

fn events_of(matches: &[MatchRecord]) -> Vec<SessionEventLike> {
    matches
        .iter()
        .map(|matched| matched.event.clone())
        .collect()
}

/// State a step-like Context folds from the matches a trimmed window still holds.
pub fn step_state(context: &StatsNodeContext<StatsStepState>) -> Option<StatsStepState> {
    context
        .state
        .clone()
        .or_else(|| fallback_state(&events_of(&context.matches)))
}

/// Match events for one measured step per `step/start`.
pub fn step_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    match event.event_type() {
        "step/start" => Some(DefinitionMatch {
            id: format!(
                "{}:{}",
                event
                    .data
                    .get("turn")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                event
                    .data
                    .get("step")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            ),
            role: MatchRole::Start,
        }),
        "step/end"
        | "assistant/live-chunk"
        | "assistant/attempt"
        | "assistant/message"
        | "llm/retry"
        | "tool/call"
        | "tool/result" => Some(DefinitionMatch {
            id: format!(
                "{}:{}",
                event
                    .data
                    .get("turn")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                event
                    .data
                    .get("step")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            ),
            role: MatchRole::Update,
        }),
        _ => None,
    }
}

/// Start state of a measured step.
pub fn step_start_state(event: &SessionEventLike) -> StatsStepState {
    assert_eq!(
        event.event_type(),
        "step/start",
        "stats-step start requires step/start"
    );
    let mut state = new_state(
        event
            .data
            .get("turn")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        event
            .data
            .get("step")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        None,
    );
    state.start_seq = Some(event.seq);
    state.start_time = Some(event.time);
    state
}

/// Fold an update into a step state.
pub fn step_update_state(state: StatsStepState, event: &SessionEventLike) -> StatsStepState {
    fold_event(Some(state.clone()), event).unwrap_or(state)
}

/// Step publication policy: stream deltas drive no column of this table.
pub fn step_publication(event: &SessionEventLike) -> Publication {
    if matches!(
        event.event_type(),
        "step/start" | "assistant/live-chunk" | "assistant/attempt"
    ) {
        Publication::None
    } else {
        Publication::Immediate
    }
}

/// Build the measured-step contribution.
pub fn step_build_view_node(context: &StatsNodeContext<StatsStepState>) -> Option<StatsViewNode> {
    let state = step_state(context)?;
    let anchor = state
        .start_seq
        .or_else(|| context.start.as_ref().map(|start| start.event.seq))
        .unwrap_or(0.0);
    Some(stats_node(
        context,
        anchor,
        StatsContribution::Step {
            metrics: step_metrics(&state),
        },
    ))
}

/// Match a user message as the trigger of one turn.
pub fn prompt_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    (event.event_type() == "user/message").then(|| DefinitionMatch {
        id: format!("{}", event.seq),
        role: MatchRole::Start,
    })
}

/// Start state of one turn trigger.
pub fn prompt_start_state(
    event: &SessionEventLike,
    location: Option<&ConversationLocation>,
) -> StatsStepState {
    assert_eq!(
        event.event_type(),
        "user/message",
        "stats-prompt start requires user/message"
    );
    let located = location_turn_step(location);
    let (prompt, images) = prompt_of(&event.data);
    let mut state = new_state(
        located.map(|located| located.0).unwrap_or(0.0),
        PROMPT_STEP,
        Some("prompt".to_owned()),
    );
    state.prompt = prompt;
    state.images = images;
    state.trigger = event
        .data
        .get("source")
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    state.trigger_sender = trigger_sender_of(&event.data);
    state
}

/// Build the prompt contribution.
pub fn prompt_build_view_node(context: &StatsNodeContext<StatsStepState>) -> Option<StatsViewNode> {
    let state = context.state.as_ref()?;
    let located = location_turn_step(Some(&node_location(context)))?;
    let anchor = context
        .start
        .as_ref()
        .map(|start| start.event.seq)
        .unwrap_or(0.0);
    Some(stats_node(
        context,
        anchor,
        StatsContribution::Prompt {
            turn: located.0,
            prompt: state.prompt.clone(),
            images: state.images.clone(),
            source: state.trigger.clone().unwrap_or_else(|| "other".to_owned()),
            sender: state.trigger_sender.clone(),
        },
    ))
}

/// Match a turn end.
pub fn end_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    (event.event_type() == "turn/end").then(|| DefinitionMatch {
        id: format!(
            "{}:{}",
            event
                .data
                .get("turn")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            END_STEP
        ),
        role: MatchRole::Start,
    })
}

/// Start state of a turn end marker.
pub fn end_start_state(event: &SessionEventLike) -> StatsStepState {
    assert_eq!(
        event.event_type(),
        "turn/end",
        "stats-turn-end start requires turn/end"
    );
    let mut state = new_state(
        event
            .data
            .get("turn")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        END_STEP,
        Some("end".to_owned()),
    );
    state.ended = true;
    state.end_time = Some(event.time);
    state.closed = true;
    state.close_kind = event
        .data
        .get("reason")
        .and_then(|reason| reason.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    state
}

/// Build the end-marker contribution.
pub fn end_build_view_node(context: &StatsNodeContext<StatsStepState>) -> Option<StatsViewNode> {
    let state = context.state.as_ref()?;
    let anchor = context
        .start
        .as_ref()
        .map(|start| start.event.seq)
        .unwrap_or(0.0);
    Some(stats_node(
        context,
        anchor,
        StatsContribution::End {
            turn: state.turn,
            close_kind: state.close_kind.clone(),
            end_time: state.end_time,
        },
    ))
}

/// Match a Code-Mode dispatch context.
pub fn code_mode_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    if event.event_type() != "tool/ptc-dispatch-start" && event.event_type() != "tool/ptc-dispatch"
    {
        return None;
    }
    let root = event
        .data
        .get("rootCallId")
        .and_then(Value::as_str)
        .unwrap_or("");
    Some(DefinitionMatch {
        id: format!("code:{root}"),
        role: if event.event_type() == "tool/ptc-dispatch-start" {
            MatchRole::Start
        } else {
            MatchRole::Update
        },
    })
}

/// Start a Code-Mode dispatch state using turn/step from the engine location.
pub fn code_mode_start_state(
    event: &SessionEventLike,
    location: Option<&ConversationLocation>,
) -> StatsStepState {
    assert_eq!(
        event.event_type(),
        "tool/ptc-dispatch-start",
        "stats-code-mode start requires tool/ptc-dispatch-start"
    );
    let located = location_turn_step(location);
    let base = match located.and_then(|located| located.1.map(|step| (located.0, step))) {
        Some((turn, step)) => new_state(turn, step, None),
        None => new_state(0.0, 0.0, None),
    };
    fold_event(Some(base.clone()), event).unwrap_or(base)
}

/// Build the inner-dispatch contribution.
pub fn code_mode_build_view_node(
    context: &StatsNodeContext<StatsStepState>,
) -> Option<StatsViewNode> {
    let state = step_state(context)?;
    let location = node_location(context);
    let located = location_turn_step(Some(&location))?;
    let step = located.1?;
    let mut calls: Vec<_> = step_metrics(&state)
        .calls
        .into_iter()
        .filter(|call| !is_code_mode(call.name.as_deref()))
        .collect();
    calls.truncate(CALL_LIMIT);
    let anchor = context
        .start
        .as_ref()
        .map(|start| start.event.seq)
        .unwrap_or(0.0);
    Some(stats_node(
        context,
        anchor,
        StatsContribution::Inner {
            turn: located.0,
            step,
            calls,
        },
    ))
}

/// Start one compaction transaction state.
pub fn compaction_start_state(event: &SessionEventLike) -> StatsCompactionState {
    new_compaction_state(event)
}

/// Fold one compaction summary/end update.
pub fn compaction_update_state(
    state: StatsCompactionState,
    event: &SessionEventLike,
) -> StatsCompactionState {
    fold_compaction(state, event)
}

/// Match one compaction transaction event.
pub fn compaction_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    compaction_event_id(event).map(|id| DefinitionMatch {
        id,
        role: if event.event_type() == "compaction/start" {
            MatchRole::Start
        } else {
            MatchRole::Update
        },
    })
}

/// Build one compaction contribution.
pub fn compaction_build_view_node(
    context: &StatsNodeContext<StatsCompactionState>,
) -> Option<StatsViewNode> {
    let state = context.state.as_ref()?;
    Some(StatsViewNode {
        key: context.key.clone(),
        kind: context.kind.clone(),
        id: context.id.clone(),
        target: TARGET.to_owned(),
        anchor_seq: state.start_seq,
        location: context
            .start
            .as_ref()
            .and_then(|start| start.location.clone())
            .unwrap_or(ConversationLocation::Unresolved),
        data: StatsContribution::Compaction {
            metrics: compaction_metrics(state),
        },
    })
}

/// Match one non-step event that explains request, prompt, tool, or prune changes.
pub fn event_match(event: &SessionEventLike) -> Option<DefinitionMatch> {
    (event_metrics(event, None).is_some()).then(|| DefinitionMatch {
        id: format!("{}:{}", event.event_type(), event.seq),
        role: MatchRole::Start,
    })
}

/// Start metrics of one event row.
pub fn event_start_state(
    event: &SessionEventLike,
    location: Option<&ConversationLocation>,
) -> StatsEventMetrics {
    event_metrics(event, location).expect("stats-event start requires a supported event")
}

/// Build one event-row contribution.
pub fn event_build_view_node(
    context: &StatsNodeContext<StatsEventMetrics>,
) -> Option<StatsViewNode> {
    let state = context.state.as_ref()?;
    let start = context.start.as_ref()?;
    Some(StatsViewNode {
        key: context.key.clone(),
        kind: context.kind.clone(),
        id: context.id.clone(),
        target: TARGET.to_owned(),
        anchor_seq: start.event.seq,
        location: start
            .location
            .clone()
            .unwrap_or(ConversationLocation::Unresolved),
        data: StatsContribution::Event {
            metrics: state.clone(),
        },
    })
}

/// Static registration record used by the integration adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatsDefinitionDescriptor {
    pub kind: &'static str,
    pub target: &'static str,
}

/// The six definitions in exact registration order.
pub const STAT_DEFINITIONS: &[StatsDefinitionDescriptor] = &[
    StatsDefinitionDescriptor {
        kind: STEP_KIND,
        target: TARGET,
    },
    StatsDefinitionDescriptor {
        kind: PROMPT_KIND,
        target: TARGET,
    },
    StatsDefinitionDescriptor {
        kind: END_KIND,
        target: TARGET,
    },
    StatsDefinitionDescriptor {
        kind: CODE_MODE_KIND,
        target: TARGET,
    },
    StatsDefinitionDescriptor {
        kind: COMPACTION_KIND,
        target: TARGET,
    },
    StatsDefinitionDescriptor {
        kind: EVENT_KIND,
        target: TARGET,
    },
];

/// Narrow registry seam consumed by the future conversation integration.
pub trait StatsDefinitionRegistry {
    fn register_stats_definition(&mut self, descriptor: StatsDefinitionDescriptor);
}

/// Register the six Definitions in source order through the narrow facade.
pub fn register_stats_definitions(registry: &mut impl StatsDefinitionRegistry) {
    for descriptor in STAT_DEFINITIONS {
        registry.register_stats_definition(*descriptor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn definitions_match_exact_event_sets() {
        let start = SessionEventLike::new("step/start", 1.0, 1.0, json!({"turn":2,"step":3}));
        assert_eq!(step_match(&start).unwrap().id, "2:3");
        assert!(
            step_match(&SessionEventLike::new(
                "assistant/live-chunk",
                2.0,
                2.0,
                json!({"turn":2,"step":3,"chunk":{}})
            ))
            .is_some()
        );
        assert!(
            step_match(&SessionEventLike::new(
                "turn/end",
                3.0,
                3.0,
                json!({"turn":2,"reason":{"kind":"settled"}})
            ))
            .is_none()
        );
        assert_eq!(STAT_DEFINITIONS.len(), 6);
    }
}
