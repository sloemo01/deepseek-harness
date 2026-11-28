//! Migration unit `u032b`: the `turnOutline` session projection.
//!
//! This is a native port of `packages/session/session-turn-outline`: a pure
//! fold of `turn/start`, first human `user/message`, text-bearing
//! `assistant/message`, and `turn/end` records into bounded whole-log turn
//! previews. The projection-registry service itself belongs to the
//! `dsh-session-session-projection` lane. Until that seam lands, this unit
//! exposes the narrow [`SessionProjectionRegistryFacade`] used by
//! [`TurnOutlinePlugin`]; integrators should replace that facade with the real
//! registry interface rather than duplicating the fold.

use std::borrow::Cow;
use std::sync::Arc;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::SessionSeq;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror;

/// Cordis plugin name exported by the TypeScript package.
pub const PLUGIN_NAME: &str = "session-turn-outline";
/// Projection key owned by this unit.
pub const PROJECTION_KEY: &str = "turnOutline";
/// Persisted-state invalidation version declared by the TypeScript unit.
pub const STATE_VERSION: u64 = 2;
/// Cordis injection required by the plugin.
pub const SESSION_PROJECTIONS_SERVICE_KEY: &str = "sessionProjections";
/// Prompt budget: one rail-card line, counted in JavaScript UTF-16 units.
pub const PROMPT_PREVIEW_LIMIT: usize = 50;
/// Response budget: three rail-card lines, counted in JavaScript UTF-16 units.
pub const RESPONSE_PREVIEW_LIMIT: usize = 120;

/// One started turn's outline facts, independent of the client's paged window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnOutlineEntry {
    /// Host-assigned turn number from `turn/start`.
    pub turn: u64,
    /// Seq of that turn's `turn/start` event.
    pub seq: SessionSeq,
    /// Bounded first-human-prompt preview, or empty until one lands.
    pub prompt: String,
    /// Bounded final-response preview, or empty until the turn ends with text.
    pub response: String,
}

/// Shared immutable wire view. Sharing the allocation is semantic: draft-only
/// state changes keep the view allocation stable, matching the TypeScript
/// identity gate that suppresses projection-change publication.
pub type TurnOutlineView = Arc<Vec<TurnOutlineEntry>>;

/// Fold state: served entries plus the open turn's response draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutlineState {
    /// Started turns in strictly ascending turn order.
    pub turns: TurnOutlineView,
    /// Newest text-bearing assistant preview of the open turn.
    pub draft: String,
}

impl Default for TurnOutlineState {
    fn default() -> Self {
        Self {
            turns: Arc::new(Vec::new()),
            draft: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TurnOutlineStateJson {
    turns: Vec<TurnOutlineEntry>,
    draft: String,
}

impl Serialize for TurnOutlineState {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        TurnOutlineStateJson {
            turns: self.turns.as_slice().to_vec(),
            draft: self.draft.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TurnOutlineState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let json = TurnOutlineStateJson::deserialize(deserializer)?;
        Ok(Self {
            turns: Arc::new(json.turns),
            draft: json.draft,
        })
    }
}

/// Errors produced when a recognized session-event payload violates the typed
/// event contract at the durable/parser boundary.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TurnOutlineEventError {
    #[error("session event `{kind}` field `{field}` must be {expected}")]
    InvalidField {
        kind: &'static str,
        field: &'static str,
        expected: &'static str,
    },
}

fn invalid_field(
    kind: &'static str,
    field: &'static str,
    expected: &'static str,
) -> TurnOutlineEventError {
    TurnOutlineEventError::InvalidField {
        kind,
        field,
        expected,
    }
}

/// Validation failures matching the TypeScript zod state/view schemas.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TurnOutlineSchemaError {
    #[error("turn outline entries must be strictly increasing by turn")]
    NonIncreasingTurns,
    #[error(
        "turn outline entry {index} prompt must contain at most {PROMPT_PREVIEW_LIMIT} UTF-16 units"
    )]
    PromptTooLong { index: usize },
    #[error(
        "turn outline entry {index} response must contain at most {RESPONSE_PREVIEW_LIMIT} UTF-16 units"
    )]
    ResponseTooLong { index: usize },
    #[error("turn outline draft must contain at most {RESPONSE_PREVIEW_LIMIT} UTF-16 units")]
    DraftTooLong,
    #[error("turn outline JSON shape is invalid: {0}")]
    Shape(String),
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn is_js_whitespace(unit: u16) -> bool {
    matches!(
        unit,
        0x0009..=0x000d
            | 0x0020
            | 0x00a0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
            | 0xfeff
    )
}

/// Return the first `cap` UTF-16 units plus whether the source exceeded `cap`.
///
/// This preserves the TypeScript implementation's important boundedness: a
/// multi-megabyte text block is never concatenated or normalized whole for a
/// fifty- or hundred-twenty-unit preview. JavaScript slices may split a
/// surrogate pair; Rust strings cannot represent the resulting isolated code
/// unit. Conversion to `String` below uses the standard lossy replacement in
/// that pathological edge case.
fn utf16_prefix(text: &str, cap: usize) -> (Vec<u16>, bool) {
    let mut units = Vec::with_capacity(cap.min(256));
    let mut total = 0usize;
    let mut encoded = [0u16; 2];
    for ch in text.chars() {
        let chunk = ch.encode_utf16(&mut encoded);
        total += chunk.len();
        for unit in chunk {
            if units.len() < cap {
                units.push(*unit);
            }
        }
        if total > cap {
            return (units, true);
        }
    }
    (units, false)
}

fn append_js_text(text: &mut Vec<u16>, chunk: &[u16]) {
    if !text.is_empty() {
        text.push(u16::from(b' '));
    }
    text.extend_from_slice(chunk);
}

/// Implement JavaScript `text.replace(/\s+/g, ' ').trim()` over UTF-16 units.
fn normalize_js_whitespace(units: &[u16]) -> Vec<u16> {
    let mut normalized = Vec::with_capacity(units.len());
    let mut saw_text = false;
    let mut in_whitespace = false;
    for &unit in units {
        if is_js_whitespace(unit) {
            in_whitespace = true;
            continue;
        }
        if saw_text && in_whitespace {
            normalized.push(u16::from(b' '));
        }
        normalized.push(unit);
        saw_text = true;
        in_whitespace = false;
    }
    normalized
}

fn trim_js_end(mut units: Vec<u16>) -> Vec<u16> {
    while units.last().is_some_and(|unit| is_js_whitespace(*unit)) {
        units.pop();
    }
    units
}

fn utf16_string_lossy(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Space-join text blocks, collapse JavaScript whitespace, and cap at `limit`
/// UTF-16 units with a trailing ellipsis when clipped.
///
/// `content` is the durable message-content JSON array. Non-`text` blocks are
/// ignored exactly as in the TypeScript fold. A text block without a string
/// `text` member violates the typed event contract and is reported by the
/// caller before this function is invoked.
pub fn preview_content(content: &[Value], limit: usize) -> Result<String, TurnOutlineEventError> {
    preview_content_for_event(content, limit, "user/message")
}

fn preview_content_for_event(
    content: &[Value],
    limit: usize,
    kind: &'static str,
) -> Result<String, TurnOutlineEventError> {
    let cap = limit * 2;
    let mut text = Vec::<u16>::new();
    let mut unread = false;

    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        if text.len() >= cap {
            unread = true;
            break;
        }
        let block_text = block
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_field(kind, "content[].text", "a string on every text block"))?;
        let (chunk, clipped) = utf16_prefix(block_text, cap);
        append_js_text(&mut text, &chunk);
        if clipped {
            unread = true;
            break;
        }
    }

    let normalized = normalize_js_whitespace(&text);
    if normalized.len() > limit - 1 {
        let clipped = trim_js_end(normalized[..limit - 1].to_vec());
        return Ok(format!("{}…", utf16_string_lossy(&clipped)));
    }
    let normalized = utf16_string_lossy(&normalized);
    if unread {
        Ok(format!("{normalized}…"))
    } else {
        Ok(normalized)
    }
}

fn event_turn(event: &EventEnvelope) -> Result<u64, TurnOutlineEventError> {
    event
        .data
        .get("turn")
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid_field("turn/start", "turn", "a non-negative integer"))
}

fn user_message_parts(event: &EventEnvelope) -> Result<(&str, &[Value]), TurnOutlineEventError> {
    let source_kind = event
        .data
        .get("source")
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_field("user/message", "source.kind", "a string"))?;
    let content = event
        .data
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_field("user/message", "content", "an array"))?;
    Ok((source_kind, content.as_slice()))
}

fn assistant_message_content(event: &EventEnvelope) -> Result<&[Value], TurnOutlineEventError> {
    event
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_field("assistant/message", "message.content", "an array"))
        .map(Vec::as_slice)
}

/// Pure transition for one committed session event.
///
/// A borrowed result means the event could not affect the projection, exactly
/// like returning the same object reference in TypeScript. Draft-only owned
/// results reuse the `turns` allocation, preserving the wire-view identity
/// gate. Malformed recognized payloads are loud parser-boundary failures;
/// unrelated event types are ignored without inspecting their payloads.
pub fn apply_event<'a>(
    state: &'a TurnOutlineState,
    event: &EventEnvelope,
) -> Result<Cow<'a, TurnOutlineState>, TurnOutlineEventError> {
    match event.kind.as_str() {
        "turn/start" => {
            let turn = event_turn(event)?;
            if state.turns.last().is_some_and(|last| turn <= last.turn) {
                return Ok(Cow::Borrowed(state));
            }
            let mut turns = state.turns.as_slice().to_vec();
            turns.push(TurnOutlineEntry {
                turn,
                seq: event.seq,
                prompt: String::new(),
                response: String::new(),
            });
            Ok(Cow::Owned(TurnOutlineState {
                turns: Arc::new(turns),
                draft: String::new(),
            }))
        }
        "user/message" => {
            let (source_kind, content) = user_message_parts(event)?;
            if source_kind != "user" {
                return Ok(Cow::Borrowed(state));
            }
            let Some(last) = state.turns.last().cloned() else {
                return Ok(Cow::Borrowed(state));
            };
            if !last.prompt.is_empty() {
                return Ok(Cow::Borrowed(state));
            }
            let prompt = preview_content_for_event(content, PROMPT_PREVIEW_LIMIT, "user/message")?;
            if prompt.is_empty() {
                return Ok(Cow::Borrowed(state));
            }
            let mut turns = state.turns.as_slice().to_vec();
            let index = turns.len() - 1;
            turns[index].prompt = prompt;
            Ok(Cow::Owned(TurnOutlineState {
                turns: Arc::new(turns),
                draft: state.draft.clone(),
            }))
        }
        "assistant/message" => {
            let content = assistant_message_content(event)?;
            let draft =
                preview_content_for_event(content, RESPONSE_PREVIEW_LIMIT, "assistant/message")?;
            if draft.is_empty() || draft == state.draft {
                return Ok(Cow::Borrowed(state));
            }
            Ok(Cow::Owned(TurnOutlineState {
                turns: Arc::clone(&state.turns),
                draft,
            }))
        }
        "turn/end" => {
            if state.draft.is_empty() {
                return Ok(Cow::Borrowed(state));
            }
            let Some(last) = state.turns.last().cloned() else {
                return Ok(Cow::Owned(TurnOutlineState {
                    turns: Arc::clone(&state.turns),
                    draft: String::new(),
                }));
            };
            if last.response == state.draft {
                return Ok(Cow::Owned(TurnOutlineState {
                    turns: Arc::clone(&state.turns),
                    draft: String::new(),
                }));
            }
            let mut turns = state.turns.as_slice().to_vec();
            let index = turns.len() - 1;
            turns[index].response = state.draft.clone();
            Ok(Cow::Owned(TurnOutlineState {
                turns: Arc::new(turns),
                draft: String::new(),
            }))
        }
        _ => Ok(Cow::Borrowed(state)),
    }
}

/// In-place convenience over [`apply_event`] for drivers that keep mutable state.
/// Returns whether the state changed.
pub fn apply_event_in_place(
    state: &mut TurnOutlineState,
    event: &EventEnvelope,
) -> Result<bool, TurnOutlineEventError> {
    match apply_event(state, event)? {
        Cow::Borrowed(_) => Ok(false),
        Cow::Owned(next) => {
            *state = next;
            Ok(true)
        }
    }
}

/// Validate the strict increasing-order and UTF-16 length invariants of the
/// wire entry array. Called after serde has enforced object shape and seq bounds.
pub fn validate_entries(entries: &[TurnOutlineEntry]) -> Result<(), TurnOutlineSchemaError> {
    let mut previous = None;
    for (index, entry) in entries.iter().enumerate() {
        if previous.is_some_and(|previous_turn| entry.turn <= previous_turn) {
            return Err(TurnOutlineSchemaError::NonIncreasingTurns);
        }
        previous = Some(entry.turn);
        if utf16_len(&entry.prompt) > PROMPT_PREVIEW_LIMIT {
            return Err(TurnOutlineSchemaError::PromptTooLong { index });
        }
        if utf16_len(&entry.response) > RESPONSE_PREVIEW_LIMIT {
            return Err(TurnOutlineSchemaError::ResponseTooLong { index });
        }
    }
    Ok(())
}

/// Validate internal state with the same invariants as `stateSchema`.
pub fn validate_state(state: &TurnOutlineState) -> Result<(), TurnOutlineSchemaError> {
    validate_entries(state.turns.as_slice())?;
    if utf16_len(&state.draft) > RESPONSE_PREVIEW_LIMIT {
        return Err(TurnOutlineSchemaError::DraftTooLong);
    }
    Ok(())
}

/// Decode and validate persisted projection state.
pub fn decode_state(value: &Value) -> Result<TurnOutlineState, TurnOutlineSchemaError> {
    let state: TurnOutlineState = serde_json::from_value(value.clone())
        .map_err(|error| TurnOutlineSchemaError::Shape(error.to_string()))?;
    validate_state(&state)?;
    Ok(state)
}

/// Decode and validate the client wire payload.
pub fn decode_view(value: &Value) -> Result<TurnOutlineView, TurnOutlineSchemaError> {
    let entries: Vec<TurnOutlineEntry> = serde_json::from_value(value.clone())
        .map_err(|error| TurnOutlineSchemaError::Shape(error.to_string()))?;
    validate_entries(&entries)?;
    Ok(Arc::new(entries))
}

/// The state-driven computation unit registered under `turnOutline`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TurnOutlineProjectionDefinition;

impl TurnOutlineProjectionDefinition {
    pub const fn key(self) -> &'static str {
        PROJECTION_KEY
    }

    pub const fn state_version(self) -> u64 {
        STATE_VERSION
    }

    /// State for an empty log. Header and inherited-prefix inputs are
    /// intentionally absent: the TypeScript unit ignores both.
    pub fn init(self) -> TurnOutlineState {
        TurnOutlineState::default()
    }

    pub fn apply<'a>(
        self,
        state: &'a TurnOutlineState,
        event: &EventEnvelope,
    ) -> Result<Cow<'a, TurnOutlineState>, TurnOutlineEventError> {
        apply_event(state, event)
    }

    /// Read-side projection. Cloning the `Arc` is allocation-free and keeps
    /// raw-view identity stable across draft-only state updates.
    pub fn view(self, state: &TurnOutlineState) -> TurnOutlineView {
        Arc::clone(&state.turns)
    }

    /// This outline grows with the whole log and is excluded from Session
    /// summary payloads.
    pub const fn summary(self) -> bool {
        false
    }

    pub fn validate_state(self, state: &TurnOutlineState) -> Result<(), TurnOutlineSchemaError> {
        validate_state(state)
    }

    pub fn validate_view(self, view: &[TurnOutlineEntry]) -> Result<(), TurnOutlineSchemaError> {
        validate_entries(view)
    }
}

/// Metadata constants of the function plugin in `index.ts`.
pub const PLUGIN_INJECT: &[&str] = &[SESSION_PROJECTIONS_SERVICE_KEY];

/// Narrow cross-lane facade for the missing session-projection registry.
///
/// The implementing registry lane must make registration effect-owned on
/// `ctx`: unloading the plugin fiber must remove the `turnOutline` key. The
/// definition is passed by value so the registry can retain the pure unit.
/// Integrators should mount [`SessionProjectionRegistryService`] under
/// [`SESSION_PROJECTIONS_SERVICE_KEY`] and replace this facade when the real
/// projection-registry crate lands.
#[dsh_prelude::async_trait]
pub trait SessionProjectionRegistryFacade: Send + Sync {
    async fn register_turn_outline(
        &self,
        ctx: &dsh_cordis::Context,
        definition: TurnOutlineProjectionDefinition,
    ) -> anyhow::Result<()>;
}

/// Concrete service wrapper mounted on Cordis, avoiding a trait-object
/// downcast at the service boundary.
pub struct SessionProjectionRegistryService {
    inner: Arc<dyn SessionProjectionRegistryFacade>,
}

impl SessionProjectionRegistryService {
    pub fn new(inner: Arc<dyn SessionProjectionRegistryFacade>) -> Self {
        Self { inner }
    }

    pub async fn register_turn_outline(
        &self,
        ctx: &dsh_cordis::Context,
        definition: TurnOutlineProjectionDefinition,
    ) -> anyhow::Result<()> {
        self.inner.register_turn_outline(ctx, definition).await
    }
}

/// Native function plugin equivalent of the TypeScript package root.
pub struct TurnOutlinePlugin;

#[dsh_prelude::async_trait]
impl dsh_cordis::Plugin for TurnOutlinePlugin {
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
        let registry = ctx
            .get::<SessionProjectionRegistryService>(SESSION_PROJECTIONS_SERVICE_KEY)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "session-turn-outline requires the `{SESSION_PROJECTIONS_SERVICE_KEY}` service"
                )
            })?;
        registry
            .register_turn_outline(ctx, TurnOutlineProjectionDefinition)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, to_value};

    fn event(kind: &str, seq: u64, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 0,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn turn_start(seq: u64, turn: u64) -> EventEnvelope {
        event("turn/start", seq, json!({"turn": turn}))
    }

    fn user_message(seq: u64, source_kind: &str, blocks: Value) -> EventEnvelope {
        event(
            "user/message",
            seq,
            json!({
                "id":"m",
                "role":"user",
                "source":{"kind":source_kind},
                "content":blocks,
            }),
        )
    }

    fn assistant_message(seq: u64, blocks: Value) -> EventEnvelope {
        event(
            "assistant/message",
            seq,
            json!({
                "turn":1,
                "step":1,
                "message":{
                    "id":"a",
                    "role":"assistant",
                    "source":{"kind":"model"},
                    "content":blocks,
                },
                "stream":[],
            }),
        )
    }

    fn text(text: &str) -> Value {
        json!([{"type":"text","text":text}])
    }

    fn values(value: &Value) -> &[Value] {
        value.as_array().unwrap().as_slice()
    }

    #[test]
    fn folds_turn_boundaries_prompts_drafts_and_responses() {
        let definition = TurnOutlineProjectionDefinition;
        let mut state = definition.init();

        assert!(apply_event_in_place(&mut state, &turn_start(0, 1)).unwrap());
        assert_eq!(state.turns.len(), 1);
        assert_eq!(state.turns[0].turn, 1);
        assert_eq!(state.turns[0].seq.get(), 0);
        assert_eq!(state.turns[0].prompt, "");
        assert_eq!(state.turns[0].response, "");

        assert!(
            apply_event_in_place(
                &mut state,
                &user_message(1, "user", text("  first\n\tprompt   words  ")),
            )
            .unwrap()
        );
        assert_eq!(state.turns[0].prompt, "first prompt words");

        // Steering and synthetic messages never replace the opening human prompt.
        assert!(
            !apply_event_in_place(&mut state, &user_message(2, "user", text("steering")),).unwrap()
        );
        assert!(
            !apply_event_in_place(
                &mut state,
                &user_message(3, "system-prompt", text("ignored")),
            )
            .unwrap()
        );

        let before_draft_view = definition.view(&state);
        assert!(
            apply_event_in_place(&mut state, &assistant_message(4, text("answer draft"))).unwrap()
        );
        assert_eq!(state.draft, "answer draft");
        assert!(Arc::ptr_eq(&before_draft_view, &state.turns));

        assert!(
            apply_event_in_place(
                &mut state,
                &event(
                    "turn/end",
                    5,
                    json!({"turn":1,"reason":{"kind":"completed"}})
                )
            )
            .unwrap()
        );
        assert_eq!(state.draft, "");
        assert_eq!(state.turns[0].response, "answer draft");

        assert!(apply_event_in_place(&mut state, &turn_start(6, 2)).unwrap());
        assert_eq!(state.turns.len(), 2);
        assert_eq!(state.turns[1].response, "");

        // A repeated or rewound boundary cannot disorder the outline.
        assert!(!apply_event_in_place(&mut state, &turn_start(7, 2)).unwrap());
        assert!(!apply_event_in_place(&mut state, &turn_start(8, 1)).unwrap());
        assert_eq!(state.turns.len(), 2);
    }

    #[test]
    fn empty_prompt_stays_open_for_a_later_human_message() {
        let mut state = TurnOutlineState::default();
        apply_event_in_place(&mut state, &turn_start(0, 1)).unwrap();
        assert!(
            !apply_event_in_place(&mut state, &user_message(1, "user", text("   \n\t  "))).unwrap()
        );
        assert!(
            apply_event_in_place(&mut state, &user_message(2, "user", text("real prompt")))
                .unwrap()
        );
        assert_eq!(state.turns[0].prompt, "real prompt");
    }

    #[test]
    fn response_draft_newest_text_wins_and_end_without_text_is_quiet() {
        let mut state = TurnOutlineState::default();
        apply_event_in_place(&mut state, &turn_start(0, 1)).unwrap();
        apply_event_in_place(&mut state, &assistant_message(1, text("old"))).unwrap();
        apply_event_in_place(&mut state, &assistant_message(2, text("new"))).unwrap();
        assert_eq!(state.draft, "new");
        assert!(!apply_event_in_place(&mut state, &assistant_message(3, text("new"))).unwrap());

        let unchanged = apply_event(
            &state,
            &event(
                "turn/end",
                4,
                json!({"turn":1,"reason":{"kind":"completed"}}),
            ),
        )
        .unwrap();
        assert!(matches!(unchanged, Cow::Owned(_)));

        let mut empty_draft = state.clone();
        empty_draft.draft.clear();
        assert!(matches!(
            apply_event(&empty_draft, &event("turn/end", 4, json!({"turn":1}))).unwrap(),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn preview_collapses_whitespace_and_bounds_utf16_output() {
        let content = text("alpha\u{00a0}\u{3000}beta\n gamma");
        assert_eq!(
            preview_content(values(&content), 50).unwrap(),
            "alpha beta gamma"
        );

        let long = text(&"x".repeat(200));
        let preview = preview_content(values(&long), 50).unwrap();
        assert_eq!(preview, format!("{}…", "x".repeat(49)));
        assert_eq!(preview.encode_utf16().count(), 50);
    }

    #[test]
    fn preview_unread_marker_survives_when_whitespace_collapses() {
        let whitespace_overflow = text(&" ".repeat(101));
        assert_eq!(
            preview_content(values(&whitespace_overflow), 50).unwrap(),
            "…"
        );

        let full_then_more = json!([
            {"type":"text","text":format!("{}a", " ".repeat(99))},
            {"type":"text","text":"unread"},
        ]);
        assert_eq!(preview_content(values(&full_then_more), 50).unwrap(), "a…");
    }

    #[test]
    fn airy_blocks_keep_unread_marker_below_the_normalized_budget() {
        // Oracle regression: forty short blocks with twenty spaces each cross
        // the raw 240-unit reading cap, while whitespace collapse leaves a
        // short draft. The unread remainder still earns the ellipsis.
        let airy = (0..40)
            .map(|index| json!({"type":"text","text":format!("w{index}{}", " ".repeat(20))}))
            .collect::<Vec<_>>();
        let mut content = vec![json!({"type":"tool-call"})];
        content.extend(airy);
        let preview = preview_content(&content, 120).unwrap();
        assert!(preview.starts_with("w0 w1 "));
        assert!(preview.ends_with('…'));
        assert!(preview.encode_utf16().count() < 120);
    }

    #[test]
    fn non_text_blocks_are_ignored_and_malformed_text_is_loud() {
        let content = json!([
            {"type":"image","attachment":{"id":"x"}},
            {"type":"text","text":"visible"},
        ]);
        assert_eq!(preview_content(values(&content), 50).unwrap(), "visible");

        let malformed = json!([{"type":"text"}]);
        assert!(matches!(
            preview_content(values(&malformed), 50),
            Err(TurnOutlineEventError::InvalidField { .. })
        ));
    }

    #[test]
    fn persisted_state_decode_enforces_strict_shape_and_order() {
        let duplicate = json!({
            "turns":[
                {"turn":2,"seq":1,"prompt":"","response":""},
                {"turn":2,"seq":4,"prompt":"","response":""}
            ],
            "draft":""
        });
        assert_eq!(
            decode_state(&duplicate),
            Err(TurnOutlineSchemaError::NonIncreasingTurns)
        );

        let extra = json!({"turns":[],"draft":"","unexpected":true});
        assert!(matches!(
            decode_state(&extra),
            Err(TurnOutlineSchemaError::Shape(_))
        ));
    }

    #[test]
    fn serialized_state_and_view_match_the_wire_shape() {
        let mut state = TurnOutlineState::default();
        apply_event_in_place(&mut state, &turn_start(0, 1)).unwrap();
        apply_event_in_place(&mut state, &user_message(1, "user", text("prompt"))).unwrap();
        apply_event_in_place(&mut state, &assistant_message(2, text("response"))).unwrap();

        assert_eq!(
            to_value(&state).unwrap(),
            json!({
                "turns":[{"turn":1,"seq":0,"prompt":"prompt","response":""}],
                "draft":"response",
            })
        );
        assert_eq!(
            to_value(state.turns.as_slice()).unwrap(),
            json!([{"turn":1,"seq":0,"prompt":"prompt","response":""}])
        );
    }

    #[test]
    fn schema_validation_enforces_order_and_utf16_budgets() {
        let entry = |turn, prompt, response| TurnOutlineEntry {
            turn,
            seq: SessionSeq::try_from(0).unwrap(),
            prompt,
            response,
        };
        assert_eq!(
            validate_entries(&[
                entry(2, String::new(), String::new()),
                entry(2, String::new(), String::new())
            ]),
            Err(TurnOutlineSchemaError::NonIncreasingTurns)
        );
        assert_eq!(
            validate_entries(&[entry(1, "x".repeat(51), String::new())]),
            Err(TurnOutlineSchemaError::PromptTooLong { index: 0 })
        );
        assert_eq!(
            validate_entries(&[entry(1, String::new(), "x".repeat(121))]),
            Err(TurnOutlineSchemaError::ResponseTooLong { index: 0 })
        );

        // One astral character is two JavaScript UTF-16 units.
        assert_eq!(
            validate_entries(&[entry(1, "😀".repeat(26), String::new())]),
            Err(TurnOutlineSchemaError::PromptTooLong { index: 0 })
        );
    }

    struct FakeRegistry {
        registered: Arc<std::sync::Mutex<usize>>,
        disposed: Arc<std::sync::Mutex<usize>>,
    }

    #[dsh_prelude::async_trait]
    impl SessionProjectionRegistryFacade for FakeRegistry {
        async fn register_turn_outline(
            &self,
            ctx: &dsh_cordis::Context,
            definition: TurnOutlineProjectionDefinition,
        ) -> anyhow::Result<()> {
            assert_eq!(definition.key(), PROJECTION_KEY);
            assert_eq!(definition.state_version(), STATE_VERSION);
            assert!(!definition.summary());
            *self.registered.lock().unwrap() += 1;
            let disposed = Arc::clone(&self.disposed);
            ctx.effect(move || async move {
                *disposed.lock().unwrap() += 1;
            })?;
            Ok(())
        }
    }

    struct RegistryProvider {
        facade: Arc<FakeRegistry>,
    }

    #[dsh_prelude::async_trait]
    impl dsh_cordis::Plugin for RegistryProvider {
        fn name(&self) -> &'static str {
            "test-projection-registry"
        }

        async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
            ctx.provide(
                SESSION_PROJECTIONS_SERVICE_KEY,
                Arc::new(SessionProjectionRegistryService::new(self.facade.clone())),
            )?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn plugin_registers_through_the_projection_facade_and_unloads_with_effects() {
        let facade = Arc::new(FakeRegistry {
            registered: Arc::new(std::sync::Mutex::new(0)),
            disposed: Arc::new(std::sync::Mutex::new(0)),
        });
        let registered = Arc::clone(&facade.registered);
        let disposed = Arc::clone(&facade.disposed);
        let mut runtime = dsh_cordis::Runtime::new();
        runtime.mount(&RegistryProvider { facade }).await.unwrap();
        runtime.mount(&TurnOutlinePlugin).await.unwrap();
        assert_eq!(*registered.lock().unwrap(), 1);
        assert_eq!(*disposed.lock().unwrap(), 0);
        runtime.shutdown().await;
        assert_eq!(*disposed.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn plugin_fails_loud_without_the_projection_registry_injection() {
        let mut runtime = dsh_cordis::Runtime::new();
        let error = runtime.mount(&TurnOutlinePlugin).await.unwrap_err();
        assert!(format!("{error:#}").contains("sessionProjections"));
    }
}
