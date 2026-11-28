//! Include YAML 1.2 core-schema dialect with `!!js` expression scalars.
//!
//! This is the parse-only portion needed by bundle roster composition. It
//! preserves the same scalar resolution, custom-tag rejection, alias behavior,
//! and `{"__jsExpr": ...}` representation as the Cordis migration implementation.

use dsh_prelude::serde_json::{Map, Number, Value};
use dsh_prelude::yaml_rust2::{
    parser::{Event, MarkedEventReceiver, Parser, Tag},
    scanner::{Marker, TScalarStyle},
};
use std::collections::HashMap;
use std::fmt;

/// YAML parse failure with a 1-based source position when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlParseError {
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl fmt::Display for YamlParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => write!(
                f,
                "invalid cordis YAML: {} at {line}:{column}",
                self.message
            ),
            _ => write!(f, "invalid cordis YAML: {}", self.message),
        }
    }
}

impl std::error::Error for YamlParseError {}

/// Object key used to represent a parsed `!!js` scalar node.
pub const JS_EXPR_KEY: &str = "__jsExpr";

/// Construct a serialized `!!js` expression node (`{"__jsExpr": source}`).
pub fn js_expr_node(source: impl Into<String>) -> Value {
    let mut map = Map::with_capacity(1);
    map.insert(JS_EXPR_KEY.to_owned(), Value::String(source.into()));
    Value::Object(map)
}

/// Return the raw JavaScript expression source when `value` is a `JsExpr` node.
pub fn is_js_expr(value: &Value) -> Option<&str> {
    let map = value.as_object()?;
    map.get(JS_EXPR_KEY)?.as_str()
}

/// Parse text in Include's YAML dialect: YAML 1.2 core schema plus `!!js`.
///
/// - Empty documents return `Ok(None)`.
/// - `!!js` scalars become `{"__jsExpr": source}` and remain unevaluated.
/// - `!js`, unknown custom tags, `!!js` on non-scalars, and unresolved aliases
///   are rejected with `YamlParseError`.
pub fn parse_entry_yaml(content: &str) -> Result<Option<Value>, YamlParseError> {
    let mut parser = Parser::new_from_str(content);
    let mut builder = YamlTreeBuilder::default();
    parser.load(&mut builder, false).map_err(|err| {
        let marker = err.marker();
        YamlParseError {
            message: err.info().to_owned(),
            line: Some(marker.line()),
            column: Some(marker.col() + 1),
        }
    })?;
    if let Some(error) = builder.error {
        return Err(error);
    }
    Ok(builder.root)
}

#[derive(Debug)]
enum Container {
    Sequence {
        items: Vec<Value>,
        anchor_id: usize,
    },
    Mapping {
        entries: Map<String, Value>,
        pending_key: Option<String>,
        anchor_id: usize,
    },
}

#[derive(Default)]
struct YamlTreeBuilder {
    stack: Vec<Container>,
    anchors: HashMap<usize, Value>,
    root: Option<Value>,
    error: Option<YamlParseError>,
}

fn is_yaml_core_handle(handle: &str) -> bool {
    handle == "tag:yaml.org,2002:" || handle == "!!"
}

impl YamlTreeBuilder {
    fn fail(&mut self, marker: Marker, message: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(YamlParseError {
                message: message.into(),
                line: Some(marker.line()),
                column: Some(marker.col() + 1),
            });
        }
    }

    fn push_value(&mut self, value: Value, anchor_id: usize, marker: Marker) {
        if anchor_id > 0 {
            self.anchors.insert(anchor_id, value.clone());
        }
        match self.stack.last_mut() {
            None => self.root = Some(value),
            Some(Container::Sequence { items, .. }) => items.push(value),
            Some(Container::Mapping {
                entries,
                pending_key,
                ..
            }) => {
                if let Some(key) = pending_key.take() {
                    entries.insert(key, value);
                } else {
                    match value {
                        Value::String(key) => *pending_key = Some(key),
                        Value::Number(num) => *pending_key = Some(num.to_string()),
                        Value::Bool(b) => *pending_key = Some(b.to_string()),
                        Value::Null => *pending_key = Some("null".to_owned()),
                        _ => self.fail(marker, "mapping keys must be scalars"),
                    }
                }
            }
        }
    }

    fn validate_collection_tag(
        &mut self,
        tag: Option<&Tag>,
        expected_core: &str,
        marker: Marker,
    ) -> bool {
        let Some(tag) = tag else {
            return true;
        };
        if is_yaml_core_handle(&tag.handle) && tag.suffix == expected_core {
            return true;
        }
        if is_yaml_core_handle(&tag.handle) && tag.suffix == "js" {
            self.fail(marker, "!!js tag is only allowed on scalar values");
            return false;
        }
        self.fail(
            marker,
            format!("unsupported YAML tag {}{}", tag.handle, tag.suffix),
        );
        false
    }
}

impl MarkedEventReceiver for YamlTreeBuilder {
    fn on_event(&mut self, ev: Event, marker: Marker) {
        if self.error.is_some() {
            return;
        }
        match ev {
            Event::Nothing
            | Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart
            | Event::DocumentEnd => {}
            Event::Alias(anchor_id) => {
                if let Some(value) = self.anchors.get(&anchor_id).cloned() {
                    self.push_value(value, 0, marker);
                } else {
                    self.fail(marker, "unresolved YAML alias");
                }
            }
            Event::Scalar(raw, style, anchor_id, tag) => {
                let parsed = parse_scalar(&raw, style, tag.as_ref(), marker);
                match parsed {
                    Ok(value) => self.push_value(value, anchor_id, marker),
                    Err(err) => self.error = Some(err),
                }
            }
            Event::SequenceStart(anchor_id, tag) => {
                if self.validate_collection_tag(tag.as_ref(), "seq", marker) {
                    self.stack.push(Container::Sequence {
                        items: Vec::new(),
                        anchor_id,
                    });
                }
            }
            Event::SequenceEnd => {
                if let Some(Container::Sequence { items, anchor_id }) = self.stack.pop() {
                    self.push_value(Value::Array(items), anchor_id, marker);
                }
            }
            Event::MappingStart(anchor_id, tag) => {
                if self.validate_collection_tag(tag.as_ref(), "map", marker) {
                    self.stack.push(Container::Mapping {
                        entries: Map::new(),
                        pending_key: None,
                        anchor_id,
                    });
                }
            }
            Event::MappingEnd => {
                if let Some(Container::Mapping {
                    entries,
                    pending_key,
                    anchor_id,
                }) = self.stack.pop()
                {
                    if let Some(key) = pending_key {
                        let mut entries = entries;
                        entries.insert(key, Value::Null);
                        self.push_value(Value::Object(entries), anchor_id, marker);
                    } else {
                        self.push_value(Value::Object(entries), anchor_id, marker);
                    }
                }
            }
        }
    }
}

fn parse_scalar(
    raw: &str,
    style: TScalarStyle,
    tag: Option<&Tag>,
    marker: Marker,
) -> Result<Value, YamlParseError> {
    let loc = || (Some(marker.line()), Some(marker.col() + 1));

    if let Some(tag) = tag {
        if is_yaml_core_handle(&tag.handle) {
            match tag.suffix.as_str() {
                "js" => return Ok(js_expr_node(raw)),
                "str" => return Ok(Value::String(raw.to_owned())),
                "null" => return Ok(Value::Null),
                "bool" => {
                    return match raw {
                        "true" | "True" | "TRUE" => Ok(Value::Bool(true)),
                        "false" | "False" | "FALSE" => Ok(Value::Bool(false)),
                        _ => Err(YamlParseError {
                            message: format!("invalid !!bool scalar {raw:?}"),
                            line: loc().0,
                            column: loc().1,
                        }),
                    };
                }
                "int" => {
                    return parse_yaml_int(raw)
                        .map(Value::Number)
                        .ok_or_else(|| YamlParseError {
                            message: format!("invalid !!int scalar {raw:?}"),
                            line: loc().0,
                            column: loc().1,
                        });
                }
                "float" => {
                    return parse_yaml_float(raw).map(Value::Number).ok_or_else(|| {
                        YamlParseError {
                            message: format!("invalid !!float scalar {raw:?}"),
                            line: loc().0,
                            column: loc().1,
                        }
                    });
                }
                other => {
                    return Err(YamlParseError {
                        message: format!("unsupported YAML tag !!{other}"),
                        line: loc().0,
                        column: loc().1,
                    });
                }
            }
        }
        // `!js` (single exclamation) and all other custom tags are rejected.
        return Err(YamlParseError {
            message: if tag.handle == "!" && tag.suffix == "js" {
                "tag !js is not allowed; use !!js".to_owned()
            } else {
                format!("unsupported YAML tag {}{}", tag.handle, tag.suffix)
            },
            line: loc().0,
            column: loc().1,
        });
    }

    if style != TScalarStyle::Plain {
        return Ok(Value::String(raw.to_owned()));
    }

    // YAML 1.2 Core Schema plain scalar resolution.
    if raw.is_empty() || matches!(raw, "~" | "null" | "Null" | "NULL") {
        return Ok(Value::Null);
    }
    if matches!(raw, "true" | "True" | "TRUE") {
        return Ok(Value::Bool(true));
    }
    if matches!(raw, "false" | "False" | "FALSE") {
        return Ok(Value::Bool(false));
    }
    if let Some(num) = parse_yaml_int(raw) {
        return Ok(Value::Number(num));
    }
    if let Some(num) = parse_yaml_float(raw) {
        return Ok(Value::Number(num));
    }
    Ok(Value::String(raw.to_owned()))
}

fn parse_yaml_int(raw: &str) -> Option<Number> {
    if let Some(hex) = raw.strip_prefix("0x") {
        return i64::from_str_radix(hex, 16).ok().map(Number::from);
    }
    if let Some(oct) = raw.strip_prefix("0o") {
        return i64::from_str_radix(oct, 8).ok().map(Number::from);
    }
    if raw
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'+' || b == b'-')
        && let Ok(v) = raw.parse::<i64>()
    {
        return Some(Number::from(v));
    }
    None
}

fn parse_yaml_float(raw: &str) -> Option<Number> {
    if raw.contains('.') || raw.contains('e') || raw.contains('E') {
        let f = raw.parse::<f64>().ok()?;
        if f.is_finite() {
            return Number::from_f64(f);
        }
    }
    None
}
