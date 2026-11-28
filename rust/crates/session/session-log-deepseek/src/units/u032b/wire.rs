//! JSON wire encoding with JavaScript `JSON.stringify` byte semantics.
//!
//! The oracle measures and enforces its byte budget on `JSON.stringify` output,
//! so this module owns a small serializer matching it exactly for every value
//! the session log can hold:
//!
//! - object members in insertion order (JSON object order is not semantically
//!   significant, but the oracle emits members in construction order),
//! - integral f64 values within the safe-integer range print without a
//!   decimal point (`JSON.stringify(5.0)` is `"5"`; `serde_json` prints `5.0`),
//! - `-0` prints as `0`,
//! - strings use the JSON minimal escapes both implementations share.
//!
//! Known edge divergence (documented, not hit by realistic session data):
//! non-integral magnitudes large enough for JavaScript's exponential notation
//! (`>= 1e21` or `< 1e-6`) print in Rust's plain decimal shortest form instead.

use serde_json::{Map, Value};

use super::types::{
    ASSISTANT_MESSAGE_EVENT_TYPE, DeepSeekSessionLogWireEvent, DeepSeekSessionLogWireHeader,
    SURFACE_EVENT_TYPES_WITH_SOURCES, SessionEventView, SessionHeaderView, SessionLogSource,
    SurfaceOp, is_known_session_event_type,
};

/// Insertion-ordered JSON object under construction. Members are pushed in the
/// oracle's exact construction order and serialize in that order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsObject {
    members: Vec<(String, Value)>,
}

impl JsObject {
    pub fn new() -> Self {
        Self {
            members: Vec::new(),
        }
    }

    pub fn push_string(&mut self, key: &str, value: &str) {
        self.members
            .push((key.to_owned(), Value::String(value.to_owned())));
    }

    /// Push a JSON number using JavaScript number semantics on the wire.
    pub fn push_number(&mut self, key: &str, value: f64) {
        self.members.push((key.to_owned(), js_number_value(value)));
    }

    pub fn push_bool(&mut self, key: &str, value: bool) {
        self.members.push((key.to_owned(), Value::Bool(value)));
    }

    pub fn push_value(&mut self, key: &str, value: Value) {
        self.members.push((key.to_owned(), value));
    }

    pub fn push_object(&mut self, key: &str, object: JsObject) {
        self.members.push((key.to_owned(), object.to_value()));
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.members
            .iter()
            .find(|(member, _)| member == key)
            .map(|(_, value)| value)
    }

    /// Materialize as a `serde_json` object for consumers of the extension registry.
    /// Member order survives when the build enables serde_json's `preserve_order`
    /// (the workspace already does); either way the byte count is identical.
    pub fn to_value(&self) -> Value {
        let mut map = Map::with_capacity(self.members.len());
        for (key, value) in &self.members {
            map.insert(key.clone(), value.clone());
        }
        Value::Object(map)
    }

    /// The members as a serde_json map, preserving insertion order under `preserve_order`.
    pub fn inner(&self) -> Map<String, Value> {
        let mut map = Map::with_capacity(self.members.len());
        for (key, value) in &self.members {
            map.insert(key.clone(), value.clone());
        }
        map
    }

    /// Serialize exactly as `JSON.stringify` would.
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        write_object(&self.members, &mut out);
        out
    }
}

/// A JSON number value serialized with JavaScript semantics: integral finite
/// values print without a fractional part. `serde_json::Number` cannot
/// represent non-finite floats, matching `JSON.stringify`'s `null` output
/// being unreachable for session data.
fn js_number_value(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        // Safe integral values print as plain integers in JavaScript.
        return Value::Number((value as i64).into());
    }
    match serde_json::Number::from_f64(value) {
        Some(number) => Value::Number(number),
        None => Value::Null,
    }
}

/// Serialize one f64 the way `JSON.stringify` renders it for values a session
/// log can carry. Integral safe values print as integers; other finite values
/// use the shortest round-trip decimal form.
fn write_number(value: f64, out: &mut String) {
    if !value.is_finite() {
        out.push_str("null");
        return;
    }
    if value == 0.0 {
        // JavaScript prints both 0 and -0 as "0".
        out.push('0');
        return;
    }
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        out.push_str(&(value as i64).to_string());
        return;
    }
    out.push_str(&format!("{value}"));
}

fn write_json_string(text: &str, out: &mut String) {
    // serde_json's string escaping matches JSON.stringify exactly for valid
    // UTF-8 input: minimal short escapes plus \u00XX for other control chars.
    out.push_str(&serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned()));
}

fn write_value(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                out.push_str(&int.to_string());
            } else if let Some(uint) = number.as_u64() {
                out.push_str(&uint.to_string());
            } else if let Some(float) = number.as_f64() {
                write_number(float, out);
            } else {
                out.push_str("null");
            }
        }
        Value::String(text) => write_json_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            write_object_members(map.iter(), out);
        }
    }
}

fn write_object(members: &[(String, Value)], out: &mut String) {
    write_object_members(members.iter().map(|(k, v)| (k, v)), out);
}

fn write_object_members<'a>(
    members: impl Iterator<Item = (&'a String, &'a Value)>,
    out: &mut String,
) {
    out.push('{');
    for (index, (key, value)) in members.enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_json_string(key, out);
        out.push(':');
        write_value(value, out);
    }
    out.push('}');
}

/// Serialize one JSON value exactly as `JSON.stringify` would. Returns `None`
/// when serialization cannot complete, mirroring the oracle's `Infinity`
/// byte count for unserializable values; with `serde_json::Value` input this
/// cannot happen in practice, but the budget logic retains the oracle's
/// defensive infinite-size path.
pub fn js_json_stringify(value: &Value) -> Option<String> {
    let mut out = String::new();
    write_value(value, &mut out);
    Some(out)
}

/// UTF-8 length of one value's JSON text as the request body encodes it.
/// Returns `f64::INFINITY` when the value fails to serialize, which counts as
/// exceeding every limit.
pub fn json_bytes(value: &Value) -> f64 {
    match js_json_stringify(value) {
        Some(text) => text.len() as f64,
        None => f64::INFINITY,
    }
}

/// Translate logical Session metadata to raw external request fields.
pub fn wire_header(session: &dyn SessionLogSource) -> DeepSeekSessionLogWireHeader {
    let header: SessionHeaderView = session.header();
    DeepSeekSessionLogWireHeader {
        version: header.version,
        id: header.id,
        created_at: header.created_at,
        cwd: header.cwd,
        parent_session: header.parent_session,
        seed_length: if header.is_seeded {
            Some(session.inherited_event_count())
        } else {
            None
        },
        origin: header.origin,
        delegation_depth: header.delegation_depth,
        agent_preset: header.agent_preset,
    }
}

/// Encode the wire form of a typed surface operation:
/// `"append"` or `{"op":"replace","startSeq":…,"endSeq":…}`.
fn wire_surface_op_value(op: SurfaceOp) -> Value {
    match op {
        SurfaceOp::Append => Value::String("append".to_owned()),
        SurfaceOp::Replace { start_seq, end_seq } => {
            let mut object = JsObject::new();
            object.push_string("op", "replace");
            object.push_number("startSeq", start_seq as f64);
            object.push_number("endSeq", end_seq as f64);
            object.to_value()
        }
    }
}

/// Translate compile-time sequence brands to raw numeric request fields,
/// reproducing the oracle's conditional member behavior exactly.
pub fn wire_event(event: &SessionEventView) -> DeepSeekSessionLogWireEvent {
    let mut object = JsObject::new();
    object.push_number("seq", event.seq as f64);
    object.push_number("time", event.time);
    object.push_value("data", event.data.clone());
    if event.ignorable {
        object.push_bool("ignorable", true);
    }
    object.push_string("type", &event.event_type);
    if SURFACE_EVENT_TYPES_WITH_SOURCES.contains(&event.event_type.as_str()) {
        if let Some(op) = event.surface_op {
            object.push_value("surfaceOp", wire_surface_op_value(op));
        }
        if let Some(sources) = &event.source_event_seqs {
            let list = sources
                .iter()
                .map(|seq| js_number_value(*seq as f64))
                .collect();
            object.push_value("sourceEventSeqs", Value::Array(list));
        }
    } else if event.event_type == ASSISTANT_MESSAGE_EVENT_TYPE {
        if let Some(op) = event.surface_op {
            object.push_value("surfaceOp", wire_surface_op_value(op));
        }
    } else if !is_known_session_event_type(&event.event_type) && event.ignorable {
        // Restored unknown ignorable records are opaque, not current surface events.
        if let Some(raw) = &event.raw_surface_op {
            object.push_value("surfaceOp", raw.clone());
        }
        if let Some(raw) = &event.raw_source_event_seqs {
            object.push_value("sourceEventSeqs", raw.clone());
        }
    }
    DeepSeekSessionLogWireEvent { object }
}

/// Decimal digit count of a non-negative sequence number, matching
/// `String(event.seq).length` for safe integers.
pub fn seq_digit_count(seq: i64) -> f64 {
    debug_assert!(seq >= 0);
    seq.to_string().len() as f64
}
