//! Canonical model-visible session surface fold.
//!
//! Ported from `packages/core/session/src/surface.ts`. The append-only event
//! log remains the source of truth; this module validates exact surface
//! metadata, replacement provenance, system-head/tool-result rewrite rules,
//! plugin-owned pure message projections, and incremental append admission.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, RwLock};

use dsh_core::events::is_known_session_event_type;
use dsh_core::ids::{SessionLogOffset, SessionSeq};
use dsh_prelude::serde_json::Value;

use super::types::{SURFACE_EVENT_TYPES, SessionEvent, SessionEventPayload};

/// Model messages are provider/plugin-extensible JSON at this layer.
pub type Message = Value;
/// Projected messages keyed by the original event sequence.
pub type ProjectedMessages = BTreeMap<SessionSeq, Message>;

/// Event types whose model-visible effects require an explicit interpreter.
pub const MESSAGE_PROJECTION_EVENT_TYPES: &[&str] = &["image/offload"];

/// Readonly history immediately before a message-projection event.
#[derive(Debug, Clone)]
pub struct SessionMessageProjectionContext {
    /// Current message-producing event sequences in model-visible order.
    pub nodes: Vec<SessionSeq>,
    /// Contiguous event window, including prepared candidates when present.
    pub events: Vec<SessionEvent>,
    /// Absolute sequence of the window's first event.
    pub base_seq: SessionLogOffset,
    /// Previously projected messages keyed by their original event sequences.
    pub messages: ProjectedMessages,
}

/// Pure interpretation of one plugin-owned event that changes existing content.
///
/// This is the narrow cross-lane projection seam: plugin crates implement this
/// trait and register one `Arc` with the session/surface owner. Returning an
/// error is the native equivalent of the TypeScript projection throwing.
pub trait SessionMessageProjection: Send + Sync {
    /// Event type interpreted by this definition.
    fn event_type(&self) -> &str;
    /// Validate the durable decision and return changed current messages.
    fn project(
        &self,
        event: &SessionEvent,
        context: &SessionMessageProjectionContext,
    ) -> Result<ProjectedMessages, String>;
}

/// Shared registered projection definition.
pub type SharedMessageProjection = Arc<dyn SessionMessageProjection>;

/// Live borrowed projection registry. The TypeScript manager retains the
/// caller's array object, so removal/replacement is observable even after
/// construction; the Rust owner uses this shared mutable registry for the same
/// lifecycle semantics without violating aliasing rules.
pub type SharedMessageProjectionRegistry = Arc<RwLock<Vec<SharedMessageProjection>>>;

/// Create a live projection registry from initial definitions.
pub fn shared_message_projections(
    projections: Vec<SharedMessageProjection>,
) -> SharedMessageProjectionRegistry {
    Arc::new(RwLock::new(projections))
}

/// Conversion accepted by `SurfaceManager::new`: either an initial detached
/// definition list or the live registry shared with its owning session store.
pub trait IntoMessageProjectionRegistry {
    /// Convert into the live registry representation.
    fn into_message_projection_registry(self) -> SharedMessageProjectionRegistry;
}

impl IntoMessageProjectionRegistry for Vec<SharedMessageProjection> {
    fn into_message_projection_registry(self) -> SharedMessageProjectionRegistry {
        shared_message_projections(self)
    }
}

impl IntoMessageProjectionRegistry for SharedMessageProjectionRegistry {
    fn into_message_projection_registry(self) -> SharedMessageProjectionRegistry {
        self
    }
}

/// Whether an event type can join the model-visible surface.
pub fn is_surface_eligible_type(kind: &str) -> bool {
    SURFACE_EVENT_TYPES.contains(&kind)
}

/// Whether an event is both surface-eligible and carrying its required marker.
pub fn is_surface_event(event: &SessionEvent) -> bool {
    is_surface_eligible_type(&event.kind) && event.surface_op.is_some()
}

/// Whether the event appended to the surface tail.
pub fn is_append_surface_event(event: &SessionEvent) -> bool {
    is_surface_event(event) && event.surface_op.as_ref().and_then(Value::as_str) == Some("append")
}

/// Whether the event replaced an existing surface range.
pub fn is_replacement_surface_event(event: &SessionEvent) -> bool {
    is_surface_event(event)
        && event
            .surface_op
            .as_ref()
            .is_some_and(|op| op.as_str() != Some("append"))
}

/// Project one event into the message it derives to, or `None` when it produces none.
pub fn derive_event_message(
    event: &SessionEvent,
    projected_messages: Option<&ProjectedMessages>,
) -> Option<Message> {
    if let Some(projected) = projected_messages.and_then(|messages| messages.get(&event.seq)) {
        return (!projected.is_null()).then(|| projected.clone());
    }
    match event.kind.as_str() {
        "user/message" => (!event.data.is_null()).then(|| event.data.clone()),
        "system/message" | "developer/message" | "assistant/message" => {
            let message = event.data.get("message")?.clone();
            if message.is_null()
                || message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
            {
                None
            } else {
                Some(message)
            }
        }
        "tool/result" => event
            .data
            .get("message")
            .filter(|message| !message.is_null())
            .cloned(),
        _ => None,
    }
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn has_own(value: &Value, key: &str) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.contains_key(key))
}

fn is_event_seq(value: &Value) -> bool {
    let Some(number) = value.as_f64() else {
        return false;
    };
    number.is_finite()
        && number.fract() == 0.0
        && number >= 0.0
        && number <= dsh_core::ids::MAX_SAFE_INTEGER as f64
        && !(number == 0.0 && number.is_sign_negative())
}

fn as_event_seq(value: &Value) -> Option<SessionSeq> {
    is_event_seq(value)
        .then(|| {
            SessionSeq::try_from(
                value
                    .as_u64()
                    .unwrap_or(value.as_f64().unwrap_or(0.0) as u64),
            )
            .ok()
        })
        .flatten()
}

fn is_replace_op(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() == 3
        && object.contains_key("op")
        && object.contains_key("startSeq")
        && object.contains_key("endSeq")
        && object.get("op").and_then(Value::as_str) == Some("replace")
        && object.get("startSeq").is_some_and(is_event_seq)
        && object.get("endSeq").is_some_and(is_event_seq)
}

/// Reject noncanonical request-header fields, developer roles/content, and
/// contradictory tool failure metadata.
pub fn validate_session_event_data(
    event_type: &str,
    data: &Value,
    subject: &str,
) -> Result<(), String> {
    if let Err(error) = SessionEventPayload::from_value(event_type, data.clone()) {
        return Err(format!("{subject} has invalid data: {error}"));
    }
    if is_surface_eligible_type(event_type) && is_record(data) {
        let message = if event_type == "user/message" {
            data
        } else {
            data.get("message").unwrap_or(&Value::Null)
        };
        if is_record(message) {
            let developer_role = message.get("role").and_then(Value::as_str) == Some("developer");
            if (event_type == "developer/message") != developer_role {
                return Err(format!(
                    "{subject} developer/message and developer role must occur together"
                ));
            }
            if !developer_role
                && message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(|blocks| {
                        blocks.iter().any(|block| {
                            matches!(
                                block.get("type").and_then(Value::as_str),
                                Some("tool-addition" | "tool-removal")
                            )
                        })
                    })
            {
                return Err(format!(
                    "{subject} tool-change blocks require developer role"
                ));
            }
            if event_type == "developer/message"
                && let Some(blocks) = message.get("content").and_then(Value::as_array)
            {
                let mut has_additions = false;
                for block in blocks {
                    let Some(block_type) = block.get("type").and_then(Value::as_str) else {
                        continue;
                    };
                    if block_type != "tool-addition" && block_type != "tool-removal" {
                        continue;
                    }
                    if block
                        .get("toolName")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        return Err(format!(
                            "{subject} {block_type} requires a nonempty toolName"
                        ));
                    }
                    if block_type == "tool-addition" {
                        has_additions = true;
                        if has_own(block, "tool") {
                            return Err(format!(
                                "{subject} tool-addition must omit inline tool definitions"
                            ));
                        }
                    }
                }
                let invalid = if has_additions {
                    !data.get("headerSeq").is_some_and(is_event_seq)
                } else {
                    has_own(data, "headerSeq")
                };
                if invalid {
                    return Err(format!(
                        "{subject} requires headerSeq exactly when tool additions are present"
                    ));
                }
            }
        }
    }

    if event_type == "request/header" {
        if !is_record(data) {
            return Err(format!("{subject} data must be an object"));
        }
        let header = data.get("header").unwrap_or(&Value::Null);
        if !is_record(header) {
            return Err(format!("{subject} header must be an object"));
        }
        if has_own(header, "system") {
            return Err(format!(
                "{subject} must omit header.system; use system/message"
            ));
        }
        if header
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            return Err(format!("{subject} must omit empty tools"));
        }
        if header.get("adapterDefaults").is_some_and(|defaults| {
            is_record(defaults) && defaults.as_object().is_some_and(|o| o.is_empty())
        }) {
            return Err(format!("{subject} must omit empty adapterDefaults"));
        }
    } else if event_type == "tool/result" {
        if !is_record(data) {
            return Err(format!("{subject} data must be an object"));
        }
        if !has_own(data, "error") {
            return Ok(());
        }
        let valid = data
            .get("message")
            .and_then(|message| message.get("isError"))
            .and_then(Value::as_bool)
            == Some(true);
        if !valid {
            return Err(format!("{subject} error requires message.isError === true"));
        }
    }
    Ok(())
}

fn assert_source_event_references(
    event: &SessionEvent,
    shadowed_seqs: &[SessionSeq],
) -> Result<(), String> {
    if event.kind == "assistant/message" && event.source_event_seqs.is_some() {
        return Err(
            "assistant/message embeds its source stream and cannot carry sourceEventSeqs".into(),
        );
    }
    let mut sources = HashSet::new();
    if let Some(raw) = &event.source_event_seqs {
        let Some(array) = raw.as_array() else {
            return Err(format!(
                "sourceEventSeqs on event at seq {} must be an array when present",
                event.seq.get()
            ));
        };
        if array.is_empty() {
            return Err("sourceEventSeqs must not be empty".into());
        }
        let mut non_earlier_source = None;
        for source in array {
            if !is_event_seq(source) {
                return Err(format!(
                    "session event \"{}\" sourceEventSeqs must densely contain non-negative safe integers",
                    event.kind
                ));
            }
            let seq = as_event_seq(source).expect("validated event seq");
            sources.insert(seq);
            if non_earlier_source.is_none() && seq >= event.seq {
                non_earlier_source = Some(seq);
            }
        }
        if sources.len() != array.len() {
            return Err("sourceEventSeqs must not contain duplicates".into());
        }
        if let Some(seq) = non_earlier_source {
            return Err(format!(
                "sourceEventSeqs must reference earlier events: {} >= current seq {}",
                seq.get(),
                event.seq.get()
            ));
        }
    }
    let missing: Vec<SessionSeq> = shadowed_seqs
        .iter()
        .copied()
        .filter(|seq| !sources.contains(seq))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "surface replace: sourceEventSeqs must include every shadowed surface node; missing {}",
            missing
                .iter()
                .map(|seq| seq.get().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

fn read_window_event<'a>(
    seq: u64,
    events: &'a [SessionEvent],
    base_seq: SessionLogOffset,
    candidates: Option<&'a [SessionEvent]>,
) -> Option<&'a SessionEvent> {
    let base = base_seq.get() as i128;
    let index = seq as i128 - base;
    if index < 0 {
        return None;
    }
    let index = index as usize;
    if index < events.len() {
        events.get(index)
    } else {
        candidates.and_then(|candidates| candidates.get(index.saturating_sub(events.len())))
    }
}

/// Resolve tool additions against their immutable historical request header.
fn assert_developer_header(
    event: &SessionEvent,
    events: &[SessionEvent],
    base_seq: SessionLogOffset,
    candidates: Option<&[SessionEvent]>,
) -> Result<(), String> {
    if event.kind != "developer/message" {
        return Ok(());
    }
    validate_session_event_data(
        &event.kind,
        &event.data,
        &format!("developer/message at seq {}", event.seq.get()),
    )?;
    let Some(header_seq_value) = event.data.get("headerSeq") else {
        return Ok(());
    };
    let Some(header_seq) = as_event_seq(header_seq_value) else {
        return Ok(());
    };
    let header_event = read_window_event(header_seq.get(), events, base_seq, candidates);
    if header_seq >= event.seq || header_event.is_none_or(|header| header.kind != "request/header")
    {
        return Err("developer/message headerSeq must reference an earlier request/header".into());
    }
    let header_event = header_event.expect("checked above");
    let tools = header_event
        .data
        .get("header")
        .and_then(|header| header.get("tools"))
        .and_then(Value::as_array);
    let content = event
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array);
    let Some(content) = content else {
        return Ok(());
    };
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("tool-addition") {
            continue;
        }
        let tool_name = block.get("toolName").and_then(Value::as_str).unwrap_or("");
        let definitions: Vec<&Value> = tools
            .map(|tools| {
                tools
                    .iter()
                    .filter(|tool| tool.get("name").and_then(Value::as_str) == Some(tool_name))
                    .collect()
            })
            .unwrap_or_default();
        if definitions.len() != 1 {
            return Err(format!(
                "developer/message tool-addition \"{tool_name}\" must name exactly one tool in headerSeq {}",
                header_seq.get()
            ));
        }
        let definition = definitions[0];
        if !definition.get("description").is_some_and(Value::is_string)
            || !definition.get("parameters").is_some_and(is_record)
        {
            return Err(format!(
                "developer/message tool-addition \"{tool_name}\" requires a complete tool definition in headerSeq {}",
                header_seq.get()
            ));
        }
        if has_own(definition, "deferLoading")
            && definition.get("deferLoading").and_then(Value::as_bool) != Some(true)
        {
            return Err(
                "developer/message referenced tool deferLoading must be true when present".into(),
            );
        }
    }
    Ok(())
}

/// Validate event-local surface eligibility and return its JSON operation.
pub fn validate_surface_metadata(event: &SessionEvent) -> Result<Option<Value>, String> {
    if !is_surface_eligible_type(&event.kind) {
        if !is_known_session_event_type(&event.kind) && event.ignorable == Some(true) {
            return Ok(None);
        }
        if event.surface_op.is_some() {
            return Err(format!(
                "session event \"{}\" is not surface-eligible and cannot carry surfaceOp",
                event.kind
            ));
        }
        if event.source_event_seqs.is_some() {
            return Err(format!(
                "session event \"{}\" is not surface-eligible and cannot carry sourceEventSeqs",
                event.kind
            ));
        }
        return Ok(None);
    }
    let Some(op) = &event.surface_op else {
        return Err(format!(
            "session event \"{}\" is surface-eligible and requires a surfaceOp marker",
            event.kind
        ));
    };
    if op.as_str() == Some("append") {
        assert_source_event_references(event, &[])?;
        return Ok(Some(op.clone()));
    }
    if !op.is_object() {
        return Err(format!(
            "session event \"{}\" carries an invalid surfaceOp",
            event.kind
        ));
    }
    if !is_replace_op(op) {
        return Err(format!(
            "session event \"{}\" carries an invalid replace surfaceOp",
            event.kind
        ));
    }
    let object = op.as_object().expect("replace object");
    let start = as_event_seq(object.get("startSeq").expect("replace op")).expect("replace op");
    let end = as_event_seq(object.get("endSeq").expect("replace op")).expect("replace op");
    if start >= event.seq || end >= event.seq {
        return Err(format!(
            "surface replace at seq {}: startSeq and endSeq must reference earlier events",
            event.seq.get()
        ));
    }
    assert_source_event_references(event, &[])?;
    Ok(Some(op.clone()))
}

/// One replacement operation observed while folding a session surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceFoldReplacement {
    pub seq: SessionSeq,
    pub start: SessionSeq,
    pub end: SessionSeq,
    pub shadowed_seqs: Vec<SessionSeq>,
}

/// Complete result of replaying surface operations in a session log.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceFoldResult {
    pub nodes: Vec<SessionSeq>,
    pub replacements: Vec<SurfaceFoldReplacement>,
    pub projected_messages: ProjectedMessages,
}

/// One system node on the current surface, including an empty head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemSurfaceNode {
    pub seq: SessionSeq,
    pub is_empty: bool,
}

#[derive(Clone)]
struct SurfaceFoldState {
    nodes: Vec<SessionSeq>,
    replace_generation: u64,
    content_generation: u64,
    projected_messages: ProjectedMessages,
    projections: Vec<SharedMessageProjection>,
}

impl Default for SurfaceFoldState {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            replace_generation: 0,
            content_generation: 0,
            projected_messages: BTreeMap::new(),
            projections: Vec::new(),
        }
    }
}

#[derive(Clone)]
enum SurfacePlan {
    Append {
        seq: SessionSeq,
    },
    Replace {
        replacement: SurfaceFoldReplacement,
        start_idx: usize,
        end_idx: usize,
    },
    Project {
        projection: SharedMessageProjection,
        messages: ProjectedMessages,
    },
}

fn replacement_range(
    state: &SurfaceFoldState,
    op: &Value,
) -> Result<(usize, usize, Vec<SessionSeq>), String> {
    let object = op.as_object().expect("validated replace op");
    let start = as_event_seq(object.get("startSeq").expect("replace op")).expect("replace op");
    let end = as_event_seq(object.get("endSeq").expect("replace op")).expect("replace op");
    let start_idx = state
        .nodes
        .iter()
        .position(|seq| *seq == start)
        .ok_or_else(|| {
            format!(
                "surface replace: start seq {} not found in surface",
                start.get()
            )
        })?;
    let end_idx = state
        .nodes
        .iter()
        .position(|seq| *seq == end)
        .ok_or_else(|| {
            format!(
                "surface replace: end seq {} not found in surface",
                end.get()
            )
        })?;
    if start_idx > end_idx {
        return Err(format!(
            "surface replace: start seq {} (index {start_idx}) is after end seq {} (index {end_idx})",
            start.get(),
            end.get()
        ));
    }
    Ok((
        start_idx,
        end_idx,
        state.nodes[start_idx..=end_idx].to_vec(),
    ))
}

fn structural_json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        // JavaScript has one numeric type: JSON spellings such as `1` and
        // `1.0` are the same value before structural comparison.
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| structural_json_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, left_value)| {
                    right
                        .get(key)
                        .is_some_and(|right_value| structural_json_equal(left_value, right_value))
                })
        }
        _ => false,
    }
}

fn spread_json_object(value: Option<&Value>) -> dsh_prelude::serde_json::Map<String, Value> {
    let mut object = dsh_prelude::serde_json::Map::new();
    match value {
        Some(Value::Object(entries)) => {
            for (key, value) in entries {
                object.insert(key.clone(), value.clone());
            }
        }
        Some(Value::Array(entries)) => {
            for (index, value) in entries.iter().enumerate() {
                object.insert(index.to_string(), value.clone());
            }
        }
        Some(Value::String(text)) => {
            for (index, unit) in text.encode_utf16().enumerate() {
                object.insert(
                    index.to_string(),
                    Value::String(String::from_utf16_lossy(&[unit])),
                );
            }
        }
        _ => {}
    }
    object
}

fn normalized_tool_message(value: Option<&Value>) -> Value {
    let mut object = spread_json_object(value);
    object.insert("content".into(), Value::Null);
    Value::Object(object)
}

fn assert_tool_result_rewrite(
    event: &SessionEvent,
    shadowed_seqs: &[SessionSeq],
    events: &[SessionEvent],
    base_seq: SessionLogOffset,
    candidates: Option<&[SessionEvent]>,
) -> Result<(), String> {
    if event.kind != "tool/result" {
        return Ok(());
    }
    if shadowed_seqs.len() != 1 {
        return Err("tool/result surface replacement must rewrite exactly one current node".into());
    }
    for original_seq in shadowed_seqs {
        let original = read_window_event(original_seq.get(), events, base_seq, candidates);
        if original.is_none_or(|original| original.kind != "tool/result") {
            return Err("tool/result surface replacement must target a current tool/result".into());
        }
        let original = original.expect("checked above");
        let mut original_rest = spread_json_object(Some(&original.data));
        let mut replacement_rest = spread_json_object(Some(&event.data));
        original_rest.insert(
            "message".into(),
            normalized_tool_message(original.data.get("message")),
        );
        replacement_rest.insert(
            "message".into(),
            normalized_tool_message(event.data.get("message")),
        );
        if !structural_json_equal(
            &Value::Object(original_rest),
            &Value::Object(replacement_rest),
        ) {
            return Err("tool/result surface replacement may change only content".into());
        }
    }
    Ok(())
}

fn assert_system_head_rewrite(
    event: &SessionEvent,
    state: &SurfaceFoldState,
    start_idx: usize,
    shadowed_seqs: &[SessionSeq],
    events: &[SessionEvent],
    base_seq: SessionLogOffset,
    candidates: Option<&[SessionEvent]>,
) -> Result<(), String> {
    if start_idx != 0 {
        return Ok(());
    }
    let Some(head_seq) = state.nodes.first().copied() else {
        return Ok(());
    };
    let head = read_window_event(head_seq.get(), events, base_seq, candidates);
    if head.is_none_or(|head| head.kind != "system/message") {
        return Ok(());
    }
    if event.kind != "system/message" || shadowed_seqs.len() != 1 {
        return Err(
            "surface replace: node 0 holds the system prompt and may be rewritten only by a system/message over exactly that node".into(),
        );
    }
    Ok(())
}

fn find_projection<'a>(
    projections: &'a [SharedMessageProjection],
    kind: &str,
) -> Option<&'a SharedMessageProjection> {
    projections
        .iter()
        .find(|projection| projection.event_type() == kind)
}

fn plan_surface_event(
    state: &SurfaceFoldState,
    event: &SessionEvent,
    expected_seq: SessionSeq,
    events: &[SessionEvent],
    base_seq: SessionLogOffset,
    projections: &[SharedMessageProjection],
    candidates: Option<&[SessionEvent]>,
) -> Result<Option<SurfacePlan>, String> {
    if event.seq != expected_seq {
        return Err(format!(
            "session event seq {} is not contiguous; expected {}",
            event.seq.get(),
            expected_seq.get()
        ));
    }
    let surface_op = validate_surface_metadata(event)?;
    assert_developer_header(event, events, base_seq, candidates)?;
    if let Some(projection) = find_projection(projections, &event.kind) {
        let mut context_events = events.to_vec();
        if let Some(candidates) = candidates {
            context_events.extend_from_slice(candidates);
        }
        let context = SessionMessageProjectionContext {
            nodes: state.nodes.clone(),
            events: context_events,
            base_seq,
            messages: state.projected_messages.clone(),
        };
        return Ok(Some(SurfacePlan::Project {
            projection: projection.clone(),
            messages: projection.project(event, &context)?,
        }));
    }
    if MESSAGE_PROJECTION_EVENT_TYPES.contains(&event.kind.as_str()) {
        return Err(format!(
            "session event \"{}\" requires a message projection; load its owning plugin or supply its projection definition",
            event.kind
        ));
    }
    let Some(surface_op) = surface_op else {
        return Ok(None);
    };
    if surface_op.as_str() == Some("append") {
        return Ok(Some(SurfacePlan::Append { seq: event.seq }));
    }
    let (start_idx, end_idx, shadowed_seqs) = replacement_range(state, &surface_op)?;
    assert_source_event_references(event, &shadowed_seqs)?;
    assert_tool_result_rewrite(event, &shadowed_seqs, events, base_seq, candidates)?;
    assert_system_head_rewrite(
        event,
        state,
        start_idx,
        &shadowed_seqs,
        events,
        base_seq,
        candidates,
    )?;
    let object = surface_op.as_object().expect("validated replace");
    let start = as_event_seq(object.get("startSeq").expect("replace")).expect("replace");
    let end = as_event_seq(object.get("endSeq").expect("replace")).expect("replace");
    Ok(Some(SurfacePlan::Replace {
        replacement: SurfaceFoldReplacement {
            seq: event.seq,
            start,
            end,
            shadowed_seqs,
        },
        start_idx,
        end_idx,
    }))
}

fn apply_surface_plan(
    state: &mut SurfaceFoldState,
    plan: Option<&SurfacePlan>,
) -> Option<SurfaceFoldReplacement> {
    match plan {
        Some(SurfacePlan::Append { seq }) => state.nodes.push(*seq),
        Some(SurfacePlan::Replace {
            replacement,
            start_idx,
            end_idx,
        }) => {
            state.nodes.splice(*start_idx..=*end_idx, [replacement.seq]);
            state.replace_generation += 1;
            state.content_generation += 1;
            return Some(replacement.clone());
        }
        Some(SurfacePlan::Project {
            projection,
            messages,
        }) => {
            for (seq, message) in messages {
                state.projected_messages.insert(*seq, message.clone());
            }
            if !state
                .projections
                .iter()
                .any(|item| Arc::ptr_eq(item, projection))
            {
                state.projections.push(projection.clone());
            }
            state.content_generation += 1;
        }
        None => {}
    }
    None
}

fn apply_surface_event(
    state: &mut SurfaceFoldState,
    event: &SessionEvent,
    expected_seq: SessionSeq,
    events: &[SessionEvent],
    base_seq: SessionLogOffset,
    projections: &[SharedMessageProjection],
) -> Result<Option<SurfaceFoldReplacement>, String> {
    let plan = plan_surface_event(
        state,
        event,
        expected_seq,
        events,
        base_seq,
        projections,
        None,
    )?;
    Ok(apply_surface_plan(state, plan.as_ref()))
}

/// Replay a complete session log through the canonical surface fold.
pub fn fold_surface(
    events: &[SessionEvent],
    projections: &[SharedMessageProjection],
) -> Result<SurfaceFoldResult, String> {
    let mut state = SurfaceFoldState::default();
    let mut replacements = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let expected = SessionSeq::try_from(index as u64).map_err(str::to_owned)?;
        if let Some(replacement) = apply_surface_event(
            &mut state,
            event,
            expected,
            events,
            SessionLogOffset::ZERO,
            projections,
        )? {
            replacements.push(replacement);
        }
    }
    Ok(SurfaceFoldResult {
        nodes: state.nodes,
        replacements,
        projected_messages: state.projected_messages,
    })
}

/// Shared mutable contiguous event window read by a `SurfaceManager`.
pub type SharedSessionLog = Arc<RwLock<Vec<SessionEvent>>>;

/// Create the shared log owner used by construction validation and the manager.
pub fn shared_session_log() -> SharedSessionLog {
    Arc::new(RwLock::new(Vec::new()))
}

struct PendingSurfacePlan {
    event: SessionEvent,
    expected_seq: SessionSeq,
    plan: Option<SurfacePlan>,
}

/// A validated batch prepared against an isolated surface fold.
pub struct PreparedSurfaceBatch {
    plans: Vec<Option<SurfacePlan>>,
    last_processed_seq: i64,
}

/// Incremental ordered surface view and append-boundary validator.
pub struct SurfaceManager {
    log: SharedSessionLog,
    base_seq: SessionLogOffset,
    projections: SharedMessageProjectionRegistry,
    state: SurfaceFoldState,
    last_processed_seq: i64,
    pending_plan: Option<PendingSurfacePlan>,
}

impl SurfaceManager {
    /// Construct an incremental surface over a shared contiguous log window.
    pub fn new(
        log: SharedSessionLog,
        base_seq: SessionLogOffset,
        projections: impl IntoMessageProjectionRegistry,
    ) -> Self {
        let last_processed_seq = if base_seq.get() == 0 {
            -1
        } else {
            base_seq.get() as i64 - 1
        };
        Self {
            log,
            base_seq,
            projections: projections.into_message_projection_registry(),
            state: SurfaceFoldState::default(),
            last_processed_seq,
            pending_plan: None,
        }
    }

    fn read_log(&self) -> Result<Vec<SessionEvent>, String> {
        self.log
            .read()
            .map(|log| log.clone())
            .map_err(|_| "session surface log lock poisoned".to_owned())
    }

    fn registered_projections(&self) -> Result<Vec<SharedMessageProjection>, String> {
        self.projections
            .read()
            .map(|projections| projections.clone())
            .map_err(|_| "session message projection registry lock poisoned".to_owned())
    }

    /// Validate the next candidate without mutating the committed surface.
    pub fn validate_next(&mut self, event: &SessionEvent) -> Result<(), String> {
        self.assert_projections()?;
        self.process_delta()?;
        let len = self
            .log
            .read()
            .map_err(|_| "session surface log lock poisoned".to_owned())?
            .len() as u64;
        let expected_seq =
            SessionSeq::try_from(self.base_seq.get() + len).map_err(str::to_owned)?;
        let events = self.read_log()?;
        let registered = self.registered_projections()?;
        let plan = plan_surface_event(
            &self.state,
            event,
            expected_seq,
            &events,
            self.base_seq,
            &registered,
            None,
        )?;
        self.pending_plan = Some(PendingSurfacePlan {
            event: event.clone(),
            expected_seq,
            plan,
        });
        Ok(())
    }

    /// Validate consecutive candidates against an isolated surface fold.
    pub fn prepare_batch(
        &mut self,
        candidates: &[SessionEvent],
    ) -> Result<PreparedSurfaceBatch, String> {
        self.assert_projections()?;
        self.process_delta()?;
        let events = self.read_log()?;
        let registered = self.registered_projections()?;
        let len = events.len() as u64;
        let raw_last_processed =
            self.base_seq.get() as i128 + len as i128 + candidates.len() as i128 - 1;
        let last_processed_seq = super::types::session_seq(raw_last_processed as f64)?.get() as i64;
        let fast_path = candidates.iter().all(|event| {
            (event.surface_op.is_none()
                || event.surface_op.as_ref().and_then(Value::as_str) == Some("append"))
                && !registered
                    .iter()
                    .any(|projection| projection.event_type() == event.kind)
        });
        if fast_path {
            let mut plans = Vec::new();
            for (index, event) in candidates.iter().enumerate() {
                let expected = SessionSeq::try_from(self.base_seq.get() + len + index as u64)
                    .map_err(str::to_owned)?;
                plans.push(plan_surface_event(
                    &self.state,
                    event,
                    expected,
                    &events,
                    self.base_seq,
                    &registered,
                    Some(candidates),
                )?);
            }
            return Ok(PreparedSurfaceBatch {
                plans,
                last_processed_seq,
            });
        }

        let mut state = self.state.clone();
        let mut plans = Vec::new();
        for (index, event) in candidates.iter().enumerate() {
            let expected = SessionSeq::try_from(self.base_seq.get() + len + index as u64)
                .map_err(str::to_owned)?;
            let plan = plan_surface_event(
                &state,
                event,
                expected,
                &events,
                self.base_seq,
                &registered,
                Some(candidates),
            )?;
            apply_surface_plan(&mut state, plan.as_ref());
            plans.push(plan);
        }
        Ok(PreparedSurfaceBatch {
            plans,
            last_processed_seq,
        })
    }

    /// Adopt a batch after all candidates have entered the shared log.
    pub fn commit_prepared_batch(&mut self, batch: PreparedSurfaceBatch) {
        for plan in &batch.plans {
            apply_surface_plan(&mut self.state, plan.as_ref());
        }
        self.last_processed_seq = batch.last_processed_seq;
        self.pending_plan = None;
    }

    /// Monotonic count of folded positional replacements.
    pub fn replace_generation(&mut self) -> Result<u64, String> {
        self.assert_projections()?;
        self.process_delta()?;
        Ok(self.state.replace_generation)
    }

    /// Monotonic count of committed changes to existing model-visible content.
    pub fn content_generation(&mut self) -> Result<u64, String> {
        self.assert_projections()?;
        self.process_delta()?;
        Ok(self.state.content_generation)
    }

    /// Project one message with every committed message projection applied.
    pub fn derive_event_message(
        &mut self,
        event: &SessionEvent,
    ) -> Result<Option<Message>, String> {
        self.assert_projections()?;
        self.process_delta()?;
        Ok(derive_event_message(
            event,
            Some(&self.state.projected_messages),
        ))
    }

    /// Surface event sequences in model-visible order.
    pub fn nodes(&mut self) -> Result<Vec<SessionSeq>, String> {
        self.assert_projections()?;
        self.process_delta()?;
        Ok(self.state.nodes.clone())
    }

    /// System nodes in surface order, including nodes whose content array is empty.
    pub fn system_nodes(&mut self) -> Result<Vec<SystemSurfaceNode>, String> {
        let nodes = self.nodes()?;
        let events = self.read_log()?;
        let mut systems = Vec::new();
        for seq in nodes {
            let index = seq
                .get()
                .checked_sub(self.base_seq.get())
                .unwrap_or(usize::MAX as u64) as usize;
            if let Some(event) = events.get(index)
                && event.kind == "system/message"
            {
                let is_empty = event
                    .data
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty);
                systems.push(SystemSurfaceNode { seq, is_empty });
            }
        }
        Ok(systems)
    }

    /// Fold events appended since the previous access.
    fn process_delta(&mut self) -> Result<(), String> {
        let events = self.read_log()?;
        let registered = self.registered_projections()?;
        let tail_seq = self.base_seq.get() as i64 + events.len() as i64 - 1;
        let mut seq = self.last_processed_seq + 1;
        while seq <= tail_seq {
            let absolute = seq as u64;
            let index = (absolute - self.base_seq.get()) as usize;
            let Some(event) = events.get(index).cloned() else {
                break;
            };
            let pending_matches = self.pending_plan.as_ref().is_some_and(|pending| {
                pending.event == event && pending.expected_seq.get() == absolute
            });
            if pending_matches {
                let plan = self
                    .pending_plan
                    .as_ref()
                    .and_then(|pending| pending.plan.clone());
                apply_surface_plan(&mut self.state, plan.as_ref());
            } else {
                let expected = SessionSeq::try_from(absolute).map_err(str::to_owned)?;
                apply_surface_event(
                    &mut self.state,
                    &event,
                    expected,
                    &events,
                    self.base_seq,
                    &registered,
                )?;
            }
            if self
                .pending_plan
                .as_ref()
                .is_some_and(|pending| pending.expected_seq.get() <= absolute)
            {
                self.pending_plan = None;
            }
            self.last_processed_seq = seq;
            seq += 1;
        }
        Ok(())
    }

    /// Cached messages cannot outlive the definitions that interpreted their log.
    fn assert_projections(&self) -> Result<(), String> {
        let events = self
            .log
            .read()
            .map_err(|_| "session surface log lock poisoned".to_owned())?;
        let registered = self.registered_projections()?;
        let mut required: Vec<SharedMessageProjection> = self.state.projections.clone();
        if let Some(pending) = &self.pending_plan {
            let index = pending
                .expected_seq
                .get()
                .checked_sub(self.base_seq.get())
                .unwrap_or(u64::MAX) as usize;
            let pending_is_committed = events.get(index) == Some(&pending.event);
            if pending_is_committed
                && let Some(SurfacePlan::Project { projection, .. }) = &pending.plan
                && !required.iter().any(|item| Arc::ptr_eq(item, projection))
            {
                required.push(projection.clone());
            }
        }
        for projection in required {
            if !registered
                .iter()
                .any(|candidate| Arc::ptr_eq(candidate, &projection))
            {
                return Err(format!(
                    "session message projection \"{}\" was removed or replaced; restore the session with its owning plugin",
                    projection.event_type()
                ));
            }
        }
        Ok(())
    }
}

/// Derive active model-visible messages from a valid event slice.
pub fn derive_messages(
    events: &[SessionEvent],
    projections: &[SharedMessageProjection],
) -> Result<Vec<Message>, String> {
    let fold = fold_surface(events, projections)?;
    let mut out = Vec::new();
    for seq in fold.nodes {
        if let Some(event) = events.get(seq.get() as usize)
            && let Some(message) = derive_event_message(event, Some(&fold.projected_messages))
        {
            out.push(message);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn ev(
        kind: &str,
        seq: u64,
        data: Value,
        op: Option<Value>,
        sources: Option<Value>,
    ) -> SessionEvent {
        SessionEvent {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            surface_op: op,
            source_event_seqs: sources,
            ignorable: None,
        }
    }

    fn user(seq: u64, text: &str) -> SessionEvent {
        ev(
            "user/message",
            seq,
            json!({"id": format!("u{seq}"), "role": "user", "source": {"kind":"test"}, "content": [{"type":"text","text":text}]}),
            Some(json!("append")),
            None,
        )
    }

    #[test]
    fn folds_replacements_with_exact_shadowing() {
        let replacement = ev(
            "user/message",
            1,
            json!({"id":"u1","role":"user","source":{"kind":"test"},"content":[{"type":"text","text":"new"}]}),
            Some(json!({"op":"replace","startSeq":0,"endSeq":0})),
            Some(json!([0])),
        );
        let fold = fold_surface(&[user(0, "old"), replacement], &[]).unwrap();
        assert_eq!(
            fold.nodes.iter().map(|seq| seq.get()).collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(fold.replacements[0].shadowed_seqs[0].get(), 0);
    }

    #[test]
    fn rejects_tool_result_rewrite_outside_content() {
        let original = ev(
            "tool/result",
            0,
            json!({"turn":1,"step":1,"message":{"id":"t","role":"tool","source":{"kind":"tool","callId":"c"},"toolCallId":"c","content":[],"isError":false}}),
            Some(json!("append")),
            None,
        );
        let mut changed = original.data.clone();
        changed["turn"] = json!(2);
        let replacement = ev(
            "tool/result",
            1,
            changed,
            Some(json!({"op":"replace","startSeq":0,"endSeq":0})),
            Some(json!([0])),
        );
        assert_eq!(
            fold_surface(&[original, replacement], &[]).unwrap_err(),
            "tool/result surface replacement may change only content"
        );
    }

    #[test]
    fn tool_result_rewrite_compares_numbers_as_javascript_numbers() {
        let original = ev(
            "tool/result",
            0,
            json!({"turn":1,"step":1,"message":{"id":"t","role":"tool","source":{"kind":"tool","callId":"c"},"toolCallId":"c","content":[],"isError":false}}),
            Some(json!("append")),
            None,
        );
        let mut changed = original.data.clone();
        changed["turn"] = json!(1.0);
        changed["message"]["content"] = json!([{"type":"text","text":"rewritten"}]);
        let replacement = ev(
            "tool/result",
            1,
            changed,
            Some(json!({"op":"replace","startSeq":0,"endSeq":0})),
            Some(json!([0])),
        );
        assert!(fold_surface(&[original, replacement], &[]).is_ok());
    }

    #[test]
    fn validates_next_before_commit_and_processes_delta() {
        let log = shared_session_log();
        let mut manager = SurfaceManager::new(
            log.clone(),
            SessionLogOffset::ZERO,
            shared_message_projections(Vec::new()),
        );
        let candidate = user(0, "hello");
        manager.validate_next(&candidate).unwrap();
        assert!(manager.nodes().unwrap().is_empty());
        log.write().unwrap().push(candidate);
        assert_eq!(manager.nodes().unwrap()[0].get(), 0);
    }

    struct TestProjection;

    impl SessionMessageProjection for TestProjection {
        fn event_type(&self) -> &str {
            "test/project"
        }

        fn project(
            &self,
            event: &SessionEvent,
            context: &SessionMessageProjectionContext,
        ) -> Result<ProjectedMessages, String> {
            if event.data.get("text").and_then(Value::as_str) == Some("reject") {
                return Err("rejected decision".into());
            }
            let source_seq = event.data.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let index = (source_seq - context.base_seq.get()) as usize;
            let source = context.events.get(index).expect("test source");
            let mut message =
                derive_event_message(source, Some(&context.messages)).expect("message");
            message["content"] = json!([{"type":"text","text":event.data.get("text").and_then(Value::as_str).unwrap_or("")}]);
            let mut messages = BTreeMap::new();
            messages.insert(source.seq, message);
            Ok(messages)
        }
    }

    #[test]
    fn empty_batch_on_empty_log_uses_session_seq_constructor_error() {
        let log = shared_session_log();
        let mut manager = SurfaceManager::new(
            log,
            SessionLogOffset::ZERO,
            shared_message_projections(Vec::new()),
        );
        assert_eq!(
            manager.prepare_batch(&[]).err().unwrap(),
            "SessionSeq must be a non-negative safe integer, got -1"
        );
    }

    #[test]
    fn applies_projections_atomically_and_replays_detached_folds() {
        let projection: SharedMessageProjection = Arc::new(TestProjection);
        let source = user(0, "original");
        let reject = ev(
            "test/project",
            1,
            json!({"seq":0,"text":"reject"}),
            None,
            None,
        );
        assert_eq!(
            fold_surface(&[source.clone(), reject], std::slice::from_ref(&projection)).unwrap_err(),
            "rejected decision"
        );
        let decision = ev(
            "test/project",
            1,
            json!({"seq":0,"text":"projected"}),
            None,
            None,
        );
        let events = [source.clone(), decision];
        let fold = fold_surface(&events, std::slice::from_ref(&projection)).unwrap();
        let projected = fold.projected_messages.get(&source.seq).unwrap();
        assert_eq!(projected["content"][0]["text"], "projected");
        assert_eq!(source.data["content"][0]["text"], "original");
    }

    #[test]
    fn uncommitted_projection_is_not_retained_but_committed_pending_is_required() {
        let projection: SharedMessageProjection = Arc::new(TestProjection);
        let registry = shared_message_projections(vec![projection]);
        let log = shared_session_log();
        let source = user(0, "original");
        log.write().unwrap().push(source.clone());
        let mut manager =
            SurfaceManager::new(log.clone(), SessionLogOffset::ZERO, registry.clone());
        let candidate = ev(
            "test/project",
            1,
            json!({"seq":0,"text":"changed"}),
            None,
            None,
        );
        manager.validate_next(&candidate).unwrap();
        registry.write().unwrap().clear();
        assert_eq!(
            manager.derive_event_message(&source).unwrap(),
            Some(source.data.clone())
        );
        log.write().unwrap().push(candidate);
        assert!(
            manager
                .derive_event_message(&source)
                .unwrap_err()
                .contains("was removed or replaced")
        );
    }
}
