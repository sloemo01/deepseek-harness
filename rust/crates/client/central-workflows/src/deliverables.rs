//! Turn-scoped deliverables Conversation Definition wiring.
//!
//! Exact port of the oracle `deliverablesDefinition` composition, delegating
//! every mutation/presentation rule to the `dsh-client-ui-deliverables`
//! unit's public fold API. The Definition is state-only: it publishes no
//! view node. Its turn data is read through
//! [`deliverables_turn_data`], the typed seam standing in for the oracle
//! `buildLocationData` publication until the conversation-engine lane owns
//! the Location-data store.

use std::any::Any;
use std::rc::Rc;

use dsh_client_ui_deliverables::units::u167a::{
    turn::{DeliverablesState, DeliverablesTurnData},
    wire::{is_changes_event, is_presented_data},
};
use dsh_prelude::serde_json::Value;

use crate::definition::{
    CentralLocationFacts, CentralMatch, CentralMatchResult, CentralNodeContextSnapshot,
    CentralNodeDefinition, CentralViewNode, DefinitionError, MatchRole,
};
use crate::engine::CentralConversationEngine;
use crate::event::CentralEvent;

/// Oracle Definition kind.
pub const DELIVERABLES_KIND: &str = "deliverables";

/// Oracle Location-data key the turn data publishes under.
pub const DELIVERABLES_TURN_KEY: &str = "deliverables";

/// Turn-local successful-mutation accumulator; publishes no view node.
pub struct DeliverablesDefinition;

impl DeliverablesDefinition {
    /// Shared instance; the Definition is stateless.
    pub fn shared() -> Rc<Self> {
        Rc::new(Self)
    }
}

/// Oracle `String(event.data.turn)` coercion: numeric and string spellings
/// both produce their decimal text, and — exactly as the JavaScript
/// coercion — an absent or non-scalar turn stringifies to `"undefined"`,
/// which simply never pairs with a `turn/start` in well-formed logs.
pub fn turn_id(data: &Value) -> String {
    match data.get("turn") {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(text)) => text.clone(),
        _ => "undefined".to_owned(),
    }
}

fn downcast_state(state: Box<dyn Any>) -> Result<DeliverablesState, DefinitionError> {
    state
        .downcast::<DeliverablesState>()
        .map(|boxed| *boxed)
        .map_err(|_| {
            DefinitionError::StateTypeMismatch(
                "deliverables: engine handed foreign state to update".to_owned(),
            )
        })
}

impl CentralNodeDefinition for DeliverablesDefinition {
    fn kind(&self) -> &str {
        DELIVERABLES_KIND
    }

    fn target(&self) -> Option<&str> {
        None
    }

    fn matches(&self, event: &CentralEvent) -> Option<CentralMatchResult> {
        let type_name = event.type_name.as_str();
        let data = &event.data;
        let matched = match type_name {
            "turn/start" => Some(MatchRole::Start),
            "tool/call" => Some(MatchRole::Update),
            "deliverables/presented" if is_presented_data(data) => Some(MatchRole::Update),
            "workspace/changes" if is_changes_event(data) => Some(MatchRole::Update),
            // Oracle: `tool/result` matches only as an append-surface event;
            // replacement copies stay model-only and never enter the
            // human-transcript projection.
            "tool/result" if event.is_append_surface() => Some(MatchRole::Update),
            _ => None,
        }?;
        Some(CentralMatchResult {
            id: turn_id(data),
            role: matched,
            exclusive: false,
        })
    }

    fn start(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        start_match: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        if start_match.event.type_name != "turn/start" {
            // Oracle: `throw new Error('deliverables start requires turn/start')`.
            return Err(DefinitionError::Lifecycle(
                "deliverables start requires turn/start".to_owned(),
            ));
        }
        let turn = start_match
            .event
            .data
            .get("turn")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                DefinitionError::Lifecycle(
                    "deliverables: turn/start payload carries no numeric turn".to_owned(),
                )
            })?;
        Ok(Box::new(DeliverablesState::start(turn)))
    }

    fn update(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        state: Box<dyn Any>,
        match_: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        let mut state = downcast_state(state)?;
        let data = &match_.event.data;
        match match_.event.type_name.as_str() {
            "workspace/changes" => {
                state.workspace_changes(data, match_.event.seq as i64);
            }
            "deliverables/presented" => {
                state.presented(data, match_.event.seq as i64);
            }
            "tool/call" => {
                let call_id = data
                    .get("callId")
                    .map(string_coerce)
                    .unwrap_or_default();
                let name = data.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = data.get("arguments").and_then(Value::as_str).unwrap_or("");
                state.tool_call(call_id, name, arguments);
            }
            "tool/result" => {
                let is_error = data
                    .get("message")
                    .and_then(|message| message.get("isError"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if !is_error {
                    let call_id = data
                        .get("message")
                        .and_then(|message| message.get("source"))
                        .and_then(|source| source.get("callId"))
                        .map(string_coerce)
                        .unwrap_or_default();
                    state.tool_result(&call_id, false, data.get("meta"));
                }
            }
            _ => {}
        }
        Ok(Box::new(state))
    }

    fn build_view_node(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        _state: &dyn Any,
        _facts: &dyn CentralLocationFacts,
    ) -> Option<CentralViewNode> {
        // State-only Definition: the oracle never declares a target and the
        // turn-tail seats read the published turn data instead.
        None
    }
}

/// JavaScript `String(value)` coercion for the wire shapes the oracle
/// stringifies: numbers render decimal, strings pass through, everything
/// else is empty.
fn string_coerce(value: &Value) -> String {
    match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => String::new(),
    }
}

/// Read the turn data one Turn assembled, the typed stand-in for the oracle
/// `turn.data.get('deliverables')` read. `turn` is the engine's turn number.
pub fn deliverables_turn_data(
    engine: &CentralConversationEngine,
    turn: u64,
) -> Option<DeliverablesTurnData> {
    engine
        .context_state::<DeliverablesState>(DELIVERABLES_KIND, &turn.to_string())
        .map(DeliverablesState::turn_data)
}
