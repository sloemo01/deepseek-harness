//! The `plan` session projection fold and wire view.

use serde::Deserialize;
use serde_json::Value;

use super::types::{
    CommandId, PlanProjection, PlanUnitState, RunningPlanCommand, plan_unit_initial_state,
};

/// Projection key in the Session projection registry.
pub const PLAN_PROJECTION_KEY: &str = "plan";

/// Log-only Session event type recording committed plan state.
pub const PLAN_MODE_EVENT_TYPE: &str = "plan/mode";

/// Durable projection state version of the TypeScript oracle.
pub const PLAN_PROJECTION_STATE_VERSION: u32 = 5;

/// Settlement kind of a command. Only the exact string `success` is a success;
/// every other spelling settles without carrying a selection forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSettlement {
    Success,
    ErrorOrOther,
}

impl CommandSettlement {
    pub fn from_wire(kind: &str) -> Self {
        if kind == "success" {
            Self::Success
        } else {
            Self::ErrorOrOther
        }
    }
}

/// The projection-relevant subset of Session events. Other event kinds are
/// deliberately absent and fold to the unchanged state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanProjectionEvent {
    CommandRun {
        command_id: CommandId,
        name: String,
        args: Option<String>,
    },
    CommandDone {
        command_id: CommandId,
        settlement: CommandSettlement,
    },
    PlanMode {
        active: bool,
    },
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandRunData {
    command_id: CommandId,
    name: String,
    #[serde(default)]
    args: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandDoneData {
    command_id: CommandId,
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanModeData {
    active: bool,
}

/// Durable payload of one `plan/mode` append.
pub fn plan_mode_event_data(active: bool) -> Value {
    serde_json::json!({ "active": active })
}

/// Decode one raw Session event envelope into this projection's typed input.
///
/// This is a parser boundary: malformed relevant payloads fail loudly, while
/// unrelated event types are ignored exactly as the TypeScript fold does.
pub fn decode_projection_event(
    kind: &str,
    data: &Value,
) -> serde_json::Result<PlanProjectionEvent> {
    match kind {
        "command/run" => serde_json::from_value::<CommandRunData>(data.clone()).map(|event| {
            PlanProjectionEvent::CommandRun {
                command_id: event.command_id,
                name: event.name,
                args: event.args,
            }
        }),
        "command/done" => serde_json::from_value::<CommandDoneData>(data.clone()).map(|event| {
            PlanProjectionEvent::CommandDone {
                command_id: event.command_id,
                settlement: CommandSettlement::from_wire(&event.kind),
            }
        }),
        "plan/mode" => serde_json::from_value::<PlanModeData>(data.clone()).map(|event| {
            PlanProjectionEvent::PlanMode {
                active: event.active,
            }
        }),
        _ => Ok(PlanProjectionEvent::Other),
    }
}

fn trim_js_whitespace(value: &str) -> &str {
    value.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
}

/// Apply one logged event by whole-value immutable update.
pub fn apply_plan_projection(state: &PlanUnitState, event: &PlanProjectionEvent) -> PlanUnitState {
    match event {
        PlanProjectionEvent::CommandRun {
            command_id,
            name,
            args: Some(args),
        } if name == "plan" => {
            let wanted = trim_js_whitespace(args) != "off";
            PlanUnitState {
                running: Some(RunningPlanCommand {
                    command_id: command_id.clone(),
                    wanted,
                }),
                ..state.clone()
            }
        }
        PlanProjectionEvent::CommandRun { .. } => state.clone(),
        PlanProjectionEvent::CommandDone {
            command_id,
            settlement,
        } => {
            let Some(running) = &state.running else {
                return state.clone();
            };
            if running.command_id.as_str() != command_id.as_str() {
                return state.clone();
            }
            let wanted =
                if *settlement == CommandSettlement::Success && running.wanted != state.active {
                    Some(running.wanted)
                } else {
                    None
                };
            PlanUnitState {
                wanted,
                running: None,
                ..state.clone()
            }
        }
        PlanProjectionEvent::PlanMode { active } => PlanUnitState {
            active: *active,
            wanted: None,
            entered: state.entered || *active,
            ..state.clone()
        },
        PlanProjectionEvent::Other => state.clone(),
    }
}

/// Derive the cropped wire view. A running command's target wins over the
/// settled outstanding selection, mirroring `running?.wanted ?? wanted`.
pub fn plan_projection_view(state: &PlanUnitState) -> PlanProjection {
    let wanted = state
        .running
        .as_ref()
        .map(|running| running.wanted)
        .or(state.wanted);
    PlanProjection {
        active: state.active,
        pending: wanted.is_some_and(|wanted| wanted != state.active),
    }
}

/// Fold a sequence of typed events, optionally stopping before index `end`.
pub fn fold_plan_events(events: &[PlanProjectionEvent], end: Option<usize>) -> PlanUnitState {
    let mut state = plan_unit_initial_state();
    for event in events.iter().take(end.unwrap_or(events.len())) {
        state = apply_plan_projection(&state, event);
    }
    state
}

/// Validate one durable projection-state payload using the strict wire schema
/// (`{ active, wanted, running, entered }`, no additional keys).
pub fn parse_plan_unit_state(value: &Value) -> serde_json::Result<PlanUnitState> {
    if let Some(object) = value.as_object() {
        for required in ["active", "wanted", "running", "entered"] {
            if !object.contains_key(required) {
                return Err(<serde_json::Error as serde::de::Error>::custom(format!(
                    "missing required plan state field `{required}`"
                )));
            }
        }
    }
    serde_json::from_value(value.clone())
}

/// Validate one cropped wire view payload using the strict wire schema
/// (`{ active, pending }`, no additional keys).
pub fn parse_plan_projection(value: &Value) -> serde_json::Result<PlanProjection> {
    serde_json::from_value(value.clone())
}

/// Object form of the oracle's projection definition. Integrators register
/// this value with the session-projection lane and connect its callbacks to
/// the registry's event stream.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlanProjectionDefinition;

impl PlanProjectionDefinition {
    pub const KEY: &'static str = PLAN_PROJECTION_KEY;
    pub const STATE_VERSION: u32 = PLAN_PROJECTION_STATE_VERSION;

    pub fn init(self) -> PlanUnitState {
        plan_unit_initial_state()
    }

    pub fn apply(self, state: &PlanUnitState, event: &PlanProjectionEvent) -> PlanUnitState {
        apply_plan_projection(state, event)
    }

    pub fn view(self, state: &PlanUnitState) -> PlanProjection {
        plan_projection_view(state)
    }
}

/// The canonical projection definition singleton.
pub const PLAN_PROJECTION_DEFINITION: PlanProjectionDefinition = PlanProjectionDefinition;

/// Fold only `plan/mode` events, as the oracle's local test helper does:
/// inactive in the empty prefix and the last logged value otherwise.
pub fn fold_plan_mode(events: &[PlanProjectionEvent], end: Option<usize>) -> bool {
    events
        .iter()
        .take(end.unwrap_or(events.len()))
        .filter_map(|event| match event {
            PlanProjectionEvent::PlanMode { active } => Some(*active),
            _ => None,
        })
        .last()
        .unwrap_or(false)
}
