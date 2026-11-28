//! Include's YAML 1.2 core-schema dialect with `!!js` expression scalars,
//! matching `vendor/include/src/index.ts` and `vendor/loader/src/config/utils.ts`.

use crate::js_bridge::{JsBridgeError, SourceLocation, ValidationIssue};
use serde_json::{Map, Number, Value};
use std::collections::HashMap;
use yaml_rust2::{
    parser::{Event, MarkedEventReceiver, Parser, Tag},
    scanner::{Marker, TScalarStyle},
};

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

/// Return true if `value` is a `JsExpr` node or recursively contains one.
pub fn contains_js_expr(value: &Value) -> bool {
    if is_js_expr(value).is_some() {
        return true;
    }
    match value {
        Value::Array(items) => items.iter().any(contains_js_expr),
        Value::Object(map) => map.values().any(contains_js_expr),
        _ => false,
    }
}

/// Parse text in Include's YAML dialect: YAML 1.2 core schema plus `!!js`.
///
/// - Empty documents return `Ok(None)`.
/// - `!!js` scalars become `{"__jsExpr": source}` and remain unevaluated.
/// - `!js`, unknown custom tags, `!!js` on non-scalars, and unresolved aliases
///   are rejected with `JsBridgeError::YamlParse`.
pub fn parse_entry_yaml(content: &str) -> Result<Option<Value>, JsBridgeError> {
    let mut parser = Parser::new_from_str(content);
    let mut builder = YamlTreeBuilder::default();
    parser.load(&mut builder, false).map_err(|err| {
        let marker = err.marker();
        JsBridgeError::YamlParse {
            message: err.info().to_owned(),
            location: Some(SourceLocation {
                filename: None,
                line: marker.line(),
                column: marker.col() + 1,
            }),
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
    error: Option<JsBridgeError>,
}

fn is_yaml_core_handle(handle: &str) -> bool {
    handle == "tag:yaml.org,2002:" || handle == "!!"
}

impl YamlTreeBuilder {
    fn fail(&mut self, marker: Marker, message: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(JsBridgeError::YamlParse {
                message: message.into(),
                location: Some(SourceLocation {
                    filename: None,
                    line: marker.line(),
                    column: marker.col() + 1,
                }),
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
) -> Result<Value, JsBridgeError> {
    let loc = || {
        Some(SourceLocation {
            filename: None,
            line: marker.line(),
            column: marker.col() + 1,
        })
    };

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
                        _ => Err(JsBridgeError::YamlParse {
                            message: format!("invalid !!bool scalar {raw:?}"),
                            location: loc(),
                        }),
                    };
                }
                "int" => {
                    return parse_yaml_int(raw).map(Value::Number).ok_or_else(|| {
                        JsBridgeError::YamlParse {
                            message: format!("invalid !!int scalar {raw:?}"),
                            location: loc(),
                        }
                    });
                }
                "float" => {
                    return parse_yaml_float(raw).map(Value::Number).ok_or_else(|| {
                        JsBridgeError::YamlParse {
                            message: format!("invalid !!float scalar {raw:?}"),
                            location: loc(),
                        }
                    });
                }
                other => {
                    return Err(JsBridgeError::YamlParse {
                        message: format!("unsupported YAML tag !!{other}"),
                        location: loc(),
                    });
                }
            }
        }
        // `!js` (single exclamation) and all other custom tags are rejected.
        return Err(JsBridgeError::YamlParse {
            message: if tag.handle == "!" && tag.suffix == "js" {
                "tag !js is not allowed; use !!js".to_owned()
            } else {
                format!("unsupported YAML tag {}{}", tag.handle, tag.suffix)
            },
            location: loc(),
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

/// Serialize a value in Include's YAML dialect.
///
/// `{"__jsExpr": source}` nodes are emitted as `!!js` scalars; output never
/// contains anchors or aliases and always ends with a trailing newline.
pub fn stringify_entry_yaml(value: &Value) -> String {
    let mut out = String::new();
    write_yaml_value(value, 0, &mut out);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn write_yaml_value(value: &Value, indent: usize, out: &mut String) {
    if let Some(expr) = is_js_expr(value) {
        out.push_str("!!js ");
        out.push_str(&format_yaml_string(expr));
        return;
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => out.push_str(&format_yaml_string(s)),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push('\n');
                    push_indent(out, indent);
                }
                out.push('-');
                if is_inline_scalar(item) {
                    out.push(' ');
                    write_yaml_value(item, indent + 2, out);
                } else if let Value::Object(map) = item {
                    if map.is_empty() {
                        out.push_str(" {}");
                    } else {
                        out.push(' ');
                        write_yaml_object(map, indent + 2, true, out);
                    }
                } else {
                    out.push('\n');
                    push_indent(out, indent + 2);
                    write_yaml_value(item, indent + 2, out);
                }
            }
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
            } else {
                write_yaml_object(map, indent, false, out);
            }
        }
    }
}

fn write_yaml_object(
    map: &Map<String, Value>,
    indent: usize,
    first_inline: bool,
    out: &mut String,
) {
    for (idx, (key, val)) in map.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
            push_indent(out, indent);
        } else if !first_inline {
            // caller already indented
        }
        out.push_str(&format_yaml_key(key));
        out.push(':');
        if is_inline_scalar(val) {
            out.push(' ');
            write_yaml_value(val, indent + 2, out);
        } else if matches!(val, Value::Array(items) if items.is_empty()) {
            out.push_str(" []");
        } else if matches!(val, Value::Object(entries) if entries.is_empty()) {
            out.push_str(" {}");
        } else {
            out.push('\n');
            push_indent(out, indent + 2);
            write_yaml_value(val, indent + 2, out);
        }
    }
}

fn is_inline_scalar(value: &Value) -> bool {
    is_js_expr(value).is_some()
        || matches!(
            value,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
        )
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

fn format_yaml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !matches!(key, "true" | "false" | "null" | "~")
    {
        key.to_owned()
    } else {
        format_yaml_string(key)
    }
}

fn format_yaml_string(s: &str) -> String {
    let needs_quotes = s.is_empty()
        || s.starts_with(' ')
        || s.ends_with(' ')
        || s.contains('\n')
        || s.contains('\r')
        || s.contains('\t')
        || s.contains(": ")
        || s.contains(" #")
        || s.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%',
            '@', '`',
        ])
        || matches!(
            s,
            "true" | "True" | "TRUE" | "false" | "False" | "FALSE" | "null" | "Null" | "NULL" | "~"
        )
        || parse_yaml_int(s).is_some()
        || parse_yaml_float(s).is_some();

    if !needs_quotes {
        return s.to_owned();
    }
    if !s.contains(['\n', '\r', '\t']) && !s.contains('\'') {
        return format!("'{s}'");
    }
    serde_json::to_string(s).unwrap_or_else(|_| format!("{s:?}"))
}

fn is_plain_object(value: &Value) -> bool {
    value.is_object() && is_js_expr(value).is_none()
}

/// Validate loader entry options before creation or update, matching
/// `vendor/loader/src/config/utils.ts:validateOptions`.
///
/// Only `disabled` (at the entry level) and `config` (inside plugin config)
/// may contain `!!js` expression nodes; all other metadata stays literal.
pub fn validate_entry_options(options: &Value, deep: bool) -> Vec<ValidationIssue> {
    if !is_plain_object(options) {
        return vec![ValidationIssue {
            message: "entry must be an object".to_owned(),
            path: Vec::new(),
        }];
    }
    let map = options.as_object().expect("checked plain object");
    let mut issues = Vec::new();

    fn check_field(
        map: &Map<String, Value>,
        issues: &mut Vec<ValidationIssue>,
        key: &str,
        expected: &str,
        valid: fn(&Value) -> bool,
        required: bool,
    ) {
        match map.get(key) {
            None | Some(Value::Null) => {
                if required {
                    issues.push(ValidationIssue {
                        message: format!("{key} is required"),
                        path: vec![key.to_owned()],
                    });
                }
            }
            Some(val) if !valid(val) => {
                issues.push(ValidationIssue {
                    message: format!("{key} must be {expected}"),
                    path: vec![key.to_owned()],
                });
            }
            Some(_) => {}
        }
    }

    check_field(map, &mut issues, "id", "a string", Value::is_string, false);
    check_field(map, &mut issues, "name", "a string", Value::is_string, true);
    check_field(
        map,
        &mut issues,
        "group",
        "a boolean",
        Value::is_boolean,
        false,
    );
    check_field(
        map,
        &mut issues,
        "disabled",
        "a boolean",
        |v| v.is_boolean() || is_js_expr(v).is_some(),
        false,
    );

    if map.get("group") == Some(&Value::Bool(true)) {
        check_field(
            map,
            &mut issues,
            "config",
            "an array",
            Value::is_array,
            true,
        );
    }

    check_field(
        map,
        &mut issues,
        "inject",
        "an array or an object",
        |v| v.is_array() || is_plain_object(v),
        false,
    );
    if let Some(Value::Array(inject_list)) = map.get("inject") {
        for (index, item) in inject_list.iter().enumerate() {
            if !item.is_string() {
                issues.push(ValidationIssue {
                    message: format!("inject.{index} must be a string"),
                    path: vec!["inject".to_owned(), index.to_string()],
                });
            }
        }
    }

    check_field(
        map,
        &mut issues,
        "intercept",
        "an object",
        is_plain_object,
        false,
    );
    check_field(
        map,
        &mut issues,
        "isolate",
        "an object",
        is_plain_object,
        false,
    );
    if let Some(Value::Object(isolate)) = map.get("isolate")
        && is_js_expr(map.get("isolate").expect("present")).is_none()
    {
        for (name, label) in isolate {
            if label != &Value::Bool(true) && !label.is_string() {
                issues.push(ValidationIssue {
                    message: format!("isolate.{name} must be true or a string"),
                    path: vec!["isolate".to_owned(), name.clone()],
                });
            }
        }
    }

    if deep
        && map.get("group") == Some(&Value::Bool(true))
        && let Some(Value::Array(children)) = map.get("config")
    {
        for (index, child) in children.iter().enumerate() {
            for issue in validate_entry_options(child, true) {
                let mut path = vec!["config".to_owned(), index.to_string()];
                path.extend(issue.path);
                issues.push(ValidationIssue {
                    message: issue.message,
                    path,
                });
            }
        }
    }

    issues
}
