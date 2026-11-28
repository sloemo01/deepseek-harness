//! Recover cards from `action-card` blocks in answers, and decisions from
//! `action-cards/decision` events and earlier plugin records.
//! Port of `packages/interaction/action-cards/src/projection.ts`.
//!
//! Cross-lane facade: the TypeScript original folds `dsh-session` events and
//! reads `dsh-llm` assistant messages. Until those crates land in Rust, the
//! fold consumes [`CardSessionEvent`], a narrow mirror of exactly the event
//! data this projection reads. Integration replaces the mirror with the real
//! session event types without changing the fold itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u011a::fence::action_card_fences;
use crate::units::u011a::types::{
    ActionCardDecision, ActionCardFields, ActionCardId, ActionCardProposal, ActionCardView,
    OrderedMap,
};

/// State version of the fold's checkpoint format.
pub const STATE_VERSION: u32 = 4;

/// Content of one assistant message as the fold reads it: only text blocks
/// carry cards; reasoning is not read.
#[derive(Clone, Debug, PartialEq)]
pub enum CardContentBlock {
    Text(String),
    /// Reasoning, tool calls and every other non-text block.
    NonText,
}

/// Narrow mirror of the session event data this projection folds.
#[derive(Clone, Debug)]
pub enum CardSessionEvent {
    /// `user/message`; `action_card_through` is the source's `through` seq when
    /// its kind is `action-cards`.
    UserMessage {
        seq: u64,
        source_kind: String,
        action_card_through: Option<u64>,
    },
    /// `assistant/message`.
    AssistantMessage {
        seq: u64,
        turn: u64,
        interrupted: bool,
        message_id: String,
        content: Vec<CardContentBlock>,
    },
    /// `action-cards/decision` with its raw payload.
    Decision { seq: u64, data: Value },
    /// A plugin record fallback: decisions written before the event existed.
    PluginRecord {
        seq: u64,
        record_type: String,
        data: Value,
    },
    /// Every other event; only its seq participates in inheritance skipping.
    Other { seq: u64 },
}

impl CardSessionEvent {
    pub fn seq(&self) -> u64 {
        match self {
            Self::UserMessage { seq, .. }
            | Self::AssistantMessage { seq, .. }
            | Self::Decision { seq, .. }
            | Self::PluginRecord { seq, .. }
            | Self::Other { seq } => *seq,
        }
    }
}

/// Fold state; `view` is also the Client wire value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCardState {
    /// Fork-inherited prefix length; inherited events create no proposals or
    /// decisions.
    pub inherited_event_count: u64,
    /// False in a subagent Session: its answers offer no card, because only a
    /// live root can act on one.
    pub offers: bool,
    pub view: ActionCardView,
    /// Turn of the latest admitted proposal; later blocks of that turn create
    /// no card.
    pub admitted_turn: Option<u64>,
    /// Decisions not yet reported to the model, by card id, with the seq of
    /// their record.
    pub pending_status: OrderedMap<u64>,
}

impl ActionCardState {
    /// Initial state. `subagent_origin` mirrors `header.origin === 'subagent'`.
    pub fn init(inherited_event_count: u64, subagent_origin: bool) -> Self {
        Self {
            inherited_event_count,
            offers: !subagent_origin,
            view: ActionCardView::default(),
            admitted_turn: None,
            pending_status: OrderedMap::new(),
        }
    }
}

/// Validated fields of an `action-card` block; blank titles and briefs create
/// no card. Mirrors `cardFieldsSchema`: `title` and `brief` are trimmed.
struct CardFields {
    action: String,
    title: String,
    brief: String,
    details: ActionCardFields,
}

fn as_nonempty_string(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    if text.is_empty() { None } else { Some(text) }
}

fn as_trimmed_nonempty_string(value: &Value) -> Option<String> {
    let trimmed = value.as_str()?.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn as_fields(value: &Value) -> Option<ActionCardFields> {
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

/// Parse card fields with `cardFieldsSchema` semantics: unknown keys are
/// ignored, missing or invalid keys reject the block.
fn parse_card_fields(value: &Value) -> Option<CardFields> {
    let object = value.as_object()?;
    Some(CardFields {
        action: as_nonempty_string(object.get("action")?)?.to_string(),
        title: as_trimmed_nonempty_string(object.get("title")?)?,
        brief: as_trimmed_nonempty_string(object.get("brief")?)?,
        details: as_fields(object.get("details")?)?,
    })
}

/// Validate a recorded decision payload with strict `decisionSchema`
/// semantics: unknown keys reject the payload.
fn parse_decision(value: &Value) -> Option<ActionCardDecision> {
    let object = value.as_object()?;
    for key in object.keys() {
        if !matches!(key.as_str(), "cardId" | "action" | "phase" | "data") {
            return None;
        }
    }
    let card_id = as_nonempty_string(object.get("cardId")?)?.to_string();
    let action = as_nonempty_string(object.get("action")?)?.to_string();
    let phase = as_nonempty_string(object.get("phase")?)?.to_string();
    let data = match object.get("data") {
        None => None,
        Some(value) => Some(as_fields(value)?),
    };
    Some(ActionCardDecision {
        card_id: ActionCardId(card_id),
        action,
        phase,
        data,
    })
}

/// Parse model-written JSON; malformed text yields no value, which no card
/// schema accepts.
fn parsed_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// Fields of the first valid `action-card` block in an answer's text blocks;
/// reasoning is not read.
fn card_fields_of(content: &[CardContentBlock]) -> Option<CardFields> {
    for block in content {
        let CardContentBlock::Text(text) = block else {
            continue;
        };
        for fence in action_card_fences(text) {
            if let Some(fields) = parsed_json(&fence).as_ref().and_then(parse_card_fields) {
                return Some(fields);
            }
        }
    }
    None
}

/// Fold one recorded decision; a malformed payload is skipped, because
/// throwing would fail every later read of this Session.
fn decided(state: &mut ActionCardState, data: &Value, seq: u64) {
    let Some(decision) = parse_decision(data) else {
        return;
    };
    let key = decision.card_id.0.clone();
    state.view.decisions.insert(key.clone(), decision);
    state.pending_status.insert(key, seq);
}

/// One fold step of `actionCardProjection.apply`.
pub fn apply(mut state: ActionCardState, event: &CardSessionEvent) -> ActionCardState {
    if event.seq() < state.inherited_event_count {
        return state;
    }
    match event {
        CardSessionEvent::UserMessage {
            source_kind,
            action_card_through,
            ..
        } => {
            if source_kind != "action-cards" {
                return state;
            }
            let through = action_card_through.unwrap_or(0);
            state.pending_status.retain(|_, seq| *seq > through);
            state
        }
        CardSessionEvent::AssistantMessage {
            turn,
            interrupted,
            message_id,
            content,
            ..
        } => {
            if !state.offers || *interrupted || state.admitted_turn == Some(*turn) {
                return state;
            }
            let Some(fields) = card_fields_of(content) else {
                return state;
            };
            let card_id = ActionCardId(message_id.clone());
            let proposal = ActionCardProposal {
                card_id: card_id.clone(),
                turn: *turn,
                action: fields.action,
                title: fields.title,
                brief: fields.brief,
                details: fields.details,
            };
            state.admitted_turn = Some(*turn);
            state.view.proposals.insert(card_id.0, proposal);
            state
        }
        CardSessionEvent::Decision { data, seq } => {
            decided(&mut state, data, *seq);
            state
        }
        // Decisions written before the event existed are ignorable plugin records.
        CardSessionEvent::PluginRecord {
            record_type,
            data,
            seq,
        } => {
            if record_type == "plugin:action-cards/decision" {
                decided(&mut state, data, *seq);
            }
            state
        }
        CardSessionEvent::Other { .. } => state,
    }
}

/// Fold a sequence of events, mirroring `events.reduce(projection.apply, state)`.
pub fn fold(events: &[CardSessionEvent], mut state: ActionCardState) -> ActionCardState {
    for event in events {
        state = apply(state, event);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ACTION: &str = "test_action";

    fn args() -> Value {
        json!({ "action": ACTION, "title": "Counter", "brief": "Keep count visible", "details": { "value": "a" } })
    }

    /// A fenced block of the given language holding the JSON of `value`, or
    /// the string as written.
    fn block(value: &str, language: &str) -> String {
        format!("```{language}\n{value}\n```")
    }

    fn json_block(language: &str) -> String {
        block(&serde_json::to_string(&args()).unwrap(), language)
    }

    struct Seq(u64);

    impl Seq {
        fn next(&mut self) -> u64 {
            let seq = self.0;
            self.0 += 1;
            seq
        }
    }

    fn answer(
        seq: &mut Seq,
        content: &str,
        turn: u64,
        interrupted: bool,
        id: &str,
    ) -> CardSessionEvent {
        CardSessionEvent::AssistantMessage {
            seq: seq.next(),
            turn,
            interrupted,
            message_id: id.to_string(),
            content: vec![CardContentBlock::Text(content.to_string())],
        }
    }

    #[test]
    fn admits_only_first_valid_block_of_a_turn_named_by_message_id() {
        let mut seq = Seq(0);
        let offered = answer(
            &mut seq,
            &format!("Here is an option.\n\n{}\n", json_block("action-card")),
            1,
            false,
            "m1",
        );
        let state = fold(
            &[
                offered,
                answer(&mut seq, &json_block("action-card"), 1, false, "m2"),
            ],
            ActionCardState::init(0, false),
        );
        assert_eq!(state.view.proposals.len(), 1);
        let proposal = state.view.proposals.get("m1").unwrap();
        assert_eq!(proposal.turn, 1);
        assert_eq!(proposal.action, ACTION);
        assert_eq!(proposal.title, "Counter");

        // Broken JSON and blank titles are skipped; the first valid block wins
        // and its title is trimmed.
        let mut seq = Seq(10);
        let second = answer(
            &mut seq,
            &format!(
                "{}\n{}\n{}\n{}",
                block("{broken", "action-card"),
                block(&serde_json::to_string(&json!({ "action": ACTION, "title": " ", "brief": "b", "details": {} })).unwrap(), "action-card"),
                block(&serde_json::to_string(&json!({ "action": ACTION, "title": "  Second  ", "brief": "b", "details": {} })).unwrap(), "action-card"),
                json_block("action-card"),
            ),
            2,
            false,
            "m3",
        );
        let state = fold(&[second], ActionCardState::init(0, false));
        assert_eq!(state.view.proposals.get("m3").unwrap().title, "Second");
    }

    #[test]
    fn rejects_non_object_details_blank_briefs_and_missing_keys() {
        for content in [
            "Plain answer.".to_string(),
            block(&serde_json::to_string(&args()).unwrap(), "json"),
            block(
                &serde_json::to_string(
                    &json!({ "action": ACTION, "title": "t", "brief": "b", "details": "text" }),
                )
                .unwrap(),
                "action-card",
            ),
            block(
                &serde_json::to_string(
                    &json!({ "action": ACTION, "title": "t", "brief": "", "details": {} }),
                )
                .unwrap(),
                "action-card",
            ),
            block(
                &serde_json::to_string(&json!({ "title": "Counter", "brief": "b", "details": {} }))
                    .unwrap(),
                "action-card",
            ),
        ] {
            let mut seq = Seq(0);
            let state = ActionCardState::init(0, false);
            let event = answer(&mut seq, &content, 1, false, "m");
            let folded = fold(&[event], state.clone());
            assert_eq!(folded, state);
        }
    }

    #[test]
    fn skips_reasoning_blocks() {
        let mut seq = Seq(0);
        let event = CardSessionEvent::AssistantMessage {
            seq: seq.next(),
            turn: 1,
            interrupted: false,
            message_id: "m".to_string(),
            content: vec![
                CardContentBlock::NonText,
                CardContentBlock::Text("Answer without a card.".to_string()),
            ],
        };
        let state = fold(&[event], ActionCardState::init(0, false));
        assert!(state.view.proposals.is_empty());
    }

    #[test]
    fn creates_no_card_from_interrupted_answer_or_subagent_session() {
        let mut seq = Seq(0);
        let state = ActionCardState::init(0, false);
        let event = answer(&mut seq, &json_block("action-card"), 1, true, "m1");
        assert_eq!(fold(&[event], state.clone()), state);

        let interrupted = answer(&mut seq, &json_block("action-card"), 1, true, "m2");
        let offered = answer(&mut seq, &json_block("action-card"), 2, false, "m3");
        let state = fold(&[interrupted, offered], ActionCardState::init(0, false));
        assert_eq!(state.view.proposals.keys().collect::<Vec<_>>(), ["m3"]);

        let subagent = ActionCardState::init(0, true);
        let event = answer(&mut seq, &json_block("action-card"), 1, false, "m4");
        assert_eq!(fold(&[event], subagent.clone()), subagent);
    }

    #[test]
    fn ignores_events_a_forked_session_inherits() {
        let mut seq = Seq(0);
        let inherited_answer = answer(&mut seq, &json_block("action-card"), 1, false, "m1");
        // Every event created so far precedes the fork point.
        let inherited = ActionCardState::init(seq.0, false);
        assert_eq!(fold(&[inherited_answer], inherited.clone()), inherited);
        let own = answer(&mut seq, &json_block("action-card"), 2, false, "m2");
        let forked = fold(&[own], inherited);
        assert_eq!(forked.view.proposals.keys().collect::<Vec<_>>(), ["m2"]);
        assert!(forked.view.decisions.is_empty());
    }

    #[test]
    fn records_valid_decisions_as_pending_until_notice_acknowledges() {
        let created = CardSessionEvent::Decision {
            seq: 0,
            data: json!({ "cardId": "a", "action": ACTION, "phase": "creating", "data": { "value": 1 } }),
        };
        let malformed = CardSessionEvent::Decision {
            seq: 1,
            data: json!({ "cardId": "a", "action": ACTION, "phase": "" }),
        };
        let extra_keys = CardSessionEvent::Decision {
            seq: 2,
            data: json!({ "cardId": "x", "action": ACTION, "phase": "p", "extra": 1 }),
        };
        let dismissed = CardSessionEvent::Decision {
            seq: 3,
            data: json!({ "cardId": "b", "action": ACTION, "phase": "dismissed" }),
        };
        let state = fold(
            &[created, malformed, extra_keys, dismissed],
            ActionCardState::init(0, false),
        );
        assert_eq!(state.view.decisions.keys().collect::<Vec<_>>(), ["a", "b"]);
        let a = state.view.decisions.get("a").unwrap();
        assert_eq!(a.phase, "creating");
        assert_eq!(a.data.as_ref().unwrap().get("value").unwrap(), &json!(1));
        assert_eq!(state.pending_status.get("a"), Some(&0));
        assert_eq!(state.pending_status.get("b"), Some(&3));

        let notice = CardSessionEvent::UserMessage {
            seq: 99,
            source_kind: "action-cards".to_string(),
            action_card_through: Some(0),
        };
        let state = apply(state, &notice);
        assert!(state.pending_status.get("a").is_none());
        assert_eq!(state.pending_status.get("b"), Some(&3));

        let user = CardSessionEvent::UserMessage {
            seq: 100,
            source_kind: "user".to_string(),
            action_card_through: None,
        };
        let unchanged = apply(state.clone(), &user);
        assert_eq!(unchanged, state);
    }

    #[test]
    fn reads_decisions_recorded_as_plugin_records() {
        let record = CardSessionEvent::PluginRecord {
            seq: 5,
            record_type: "plugin:action-cards/decision".to_string(),
            data: json!({ "cardId": "a", "action": ACTION, "phase": "dismissed" }),
        };
        let state = fold(&[record], ActionCardState::init(0, false));
        assert_eq!(state.view.decisions.get("a").unwrap().phase, "dismissed");
        assert_eq!(state.pending_status.get("a"), Some(&5));

        let other = CardSessionEvent::PluginRecord {
            seq: 6,
            record_type: "plugin:other".to_string(),
            data: json!({}),
        };
        let unchanged = apply(state.clone(), &other);
        assert_eq!(unchanged, state);
    }

    #[test]
    fn plugin_records_ignore_malformed_payloads() {
        let record = CardSessionEvent::PluginRecord {
            seq: 1,
            record_type: "plugin:action-cards/decision".to_string(),
            data: json!({ "cardId": "", "action": ACTION, "phase": "dismissed" }),
        };
        let state = fold(&[record], ActionCardState::init(0, false));
        assert!(state.view.decisions.is_empty());
    }
}
