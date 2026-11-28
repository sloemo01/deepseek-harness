//! JSON validation shared by model tool admission and the native object facade.
//!
//! Exact port of `packages/experimental/cua/src/protocol.ts`: the discriminated
//! `method` union, strict parameter objects, coordinate-mode variants, response
//! schemas and canonical base64 enforcement. Method and field names are wire
//! contracts and must not be renamed.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Stable validation failure surfaced before native dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtocolError(pub String);
impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ProtocolError {}

fn err(message: impl Into<String>) -> ProtocolError {
    ProtocolError(message.into())
}

/// Model-facing operations (SystemInputRequest includes the input extension).
pub const REQUEST_METHODS: &[&str] = &[
    "getCapabilities",
    "listApps",
    "findApps",
    "getApp",
    "activate",
    "show",
    "listWindows",
    "getState",
    "listActions",
    "getActionSchema",
    "performAction",
    "invoke",
    "toggleMouse",
    "mouseMove",
    "click",
    "setValue",
    "selectText",
    "typeText",
    "paste",
    "pressKey",
    "sendKeyEvent",
    "scroll",
    "drag",
    "screenshot",
];

/// Host-only launch, permission, and held-input operations; absent from model arguments.
pub const NATIVE_ONLY_METHODS: &[&str] = &[
    "launchApp",
    "permissionStatus",
    "applicationIcons",
    "requestPermission",
    "openPermissionSettings",
    "getHeldInputs",
    "releaseHeldInputs",
];

const MODIFIER_ENUM: &[&str] = &[
    "command", "control", "ctrl", "option", "alt", "shift", "win", "fn",
];

fn is_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn require_key(params: &Map<String, Value>, key: &str) -> Result<(), ProtocolError> {
    if params.contains_key(key) {
        Ok(())
    } else {
        Err(err(format!("Missing required parameter {key}")))
    }
}

fn string_min(params: &Map<String, Value>, key: &str, min: usize) -> Result<(), ProtocolError> {
    match params.get(key) {
        Some(Value::String(value)) if value.len() >= min => Ok(()),
        _ => Err(err(format!(
            "Expected {key} to be a string of at least {min} character(s)"
        ))),
    }
}

fn optional_string(params: &Map<String, Value>, key: &str) -> Result<(), ProtocolError> {
    match params.get(key) {
        None => Ok(()),
        Some(Value::String(_)) => Ok(()),
        _ => Err(err(format!("Expected {key} to be a string"))),
    }
}

fn optional_bool(params: &Map<String, Value>, key: &str) -> Result<(), ProtocolError> {
    match params.get(key) {
        None => Ok(()),
        Some(Value::Bool(_)) => Ok(()),
        _ => Err(err(format!("Expected {key} to be boolean"))),
    }
}

fn nonnegative_number(value: Option<&Value>, key: &str) -> Result<(), ProtocolError> {
    match value {
        Some(v) if number(v).is_some_and(|n| n >= 0.0) => Ok(()),
        _ => Err(err(format!("Expected {key} to be nonnegative"))),
    }
}

fn relative_point(value: Option<&Value>, key: &str) -> Result<(), ProtocolError> {
    match value.and_then(is_int) {
        Some(n) if (0..=999).contains(&n) => Ok(()),
        _ => Err(err(format!(
            "Expected {key} to be an integer from 0 to 999"
        ))),
    }
}

fn int_range(
    params: &Map<String, Value>,
    key: &str,
    min: i64,
    max: i64,
    required: bool,
) -> Result<(), ProtocolError> {
    match params.get(key) {
        None if !required => Ok(()),
        None => Err(err(format!("Missing required parameter {key}"))),
        Some(v) => match is_int(v) {
            Some(n) if (min..=max).contains(&n) => Ok(()),
            _ => Err(err(format!(
                "Expected {key} to be an integer between {min} and {max}"
            ))),
        },
    }
}

fn check_pointer(params: &Map<String, Value>, click_family: bool) -> Result<(), ProtocolError> {
    if let Some(button) = params.get("mouseButton") {
        match button.as_str() {
            Some("left" | "right" | "middle") => {}
            _ => return Err(err("Expected mouseButton to be left, right, or middle")),
        }
    }
    if let Some(modifiers) = params.get("modifiers") {
        let Some(items) = modifiers.as_array() else {
            return Err(err("Expected modifiers to be an array"));
        };
        for item in items {
            match item.as_str() {
                Some(name) if MODIFIER_ENUM.contains(&name) => {}
                _ => return Err(err("Expected modifier names to be valid strings")),
            }
        }
    }
    if click_family {
        if let Some(count) = params.get("clickCount") {
            if !matches!(count.as_u64(), Some(1 | 2)) {
                return Err(err("Expected clickCount to be 1 or 2"));
            }
        }
        if let Some(hold) = params.get("holdMs") {
            match is_int(hold) {
                Some(n) if n >= 0 => {}
                _ => return Err(err("Expected holdMs to be a nonnegative integer")),
            }
        }
    }
    Ok(())
}

fn check_system_input(params: &Map<String, Value>) -> Result<(), ProtocolError> {
    optional_bool(params, "useSystemInput")
}

fn app_params(params: &Map<String, Value>) -> Result<(), ProtocolError> {
    string_min(params, "appHandle", 1)
}
fn window_params(params: &Map<String, Value>) -> Result<(), ProtocolError> {
    app_params(params)?;
    string_min(params, "windowId", 1)
}
fn snapshot_params(params: &Map<String, Value>) -> Result<(), ProtocolError> {
    app_params(params)?;
    optional_string(params, "windowId")?;
    string_min(params, "snapshotId", 1)?;
    string_min(params, "elementId", 1)
}

/// Validate one coordinate target family exactly as the zod union does: snapshot
/// targets carry elementId; absolute targets omit `relative` or set it false and use
/// nonnegative points; relative targets set `relative: true` and use integer
/// thousandths 0..=999. `drag` selects the from/to field prefixes.
fn check_coordinate_target(params: &Map<String, Value>, drag: bool) -> Result<(), ProtocolError> {
    window_params(params)?;
    if params.contains_key("snapshotId") {
        string_min(params, "snapshotId", 1)?;
    }
    let (first, second) = if drag { ("from", "to") } else { ("", "") };
    let keys: Vec<String> = if drag {
        vec![
            format!("{first}X"),
            format!("{first}Y"),
            format!("{second}X"),
            format!("{second}Y"),
        ]
    } else {
        vec!["x".into(), "y".into()]
    };
    match params.get("relative") {
        Some(Value::Bool(true)) => {
            for key in &keys {
                relative_point(params.get(key), key)?;
            }
        }
        None | Some(Value::Bool(false)) => {
            for key in &keys {
                nonnegative_number(params.get(key), key)?;
            }
        }
        _ => return Err(err("Expected relative to be boolean")),
    }
    Ok(())
}

fn has_element_target(params: &Map<String, Value>) -> bool {
    params.contains_key("elementId")
}

fn check_json_value_present(params: &Map<String, Value>, key: &str) -> Result<(), ProtocolError> {
    if params.contains_key(key) {
        Ok(())
    } else {
        Err(err(format!("Missing required parameter {key}")))
    }
}

/// zod `.strict()` objects reject unrecognized keys; the allowed set depends on the
/// target variant selected by the operation's shape.
fn reject_unknown_keys(params: &Map<String, Value>, allowed: &[&str]) -> Result<(), ProtocolError> {
    for key in params.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(err(format!(
                "Unrecognized key in request parameters: {key}"
            )));
        }
    }
    Ok(())
}

fn input_keys(system_input: bool) -> Vec<&'static str> {
    if system_input {
        vec!["useSystemInput"]
    } else {
        vec![]
    }
}

const APP_KEYS: &[&str] = &["appHandle"];
const WINDOW_KEYS: &[&str] = &["appHandle", "windowId"];
const SNAPSHOT_KEYS: &[&str] = &["appHandle", "windowId", "snapshotId", "elementId"];

/// Validate one operation against the shared discriminated request union.
/// `system_input` selects the `SystemInputRequest` variant accepting `useSystemInput`
/// on pointer and key operations; providers without explicit system input reject it.
pub fn validate_request(
    method: &str,
    params: &Map<String, Value>,
    system_input: bool,
) -> Result<(), ProtocolError> {
    if !REQUEST_METHODS.contains(&method) && !NATIVE_ONLY_METHODS.contains(&method) {
        return Err(err(format!("Unknown CUA method {method}")));
    }
    let input = |params: &Map<String, Value>| -> Result<(), ProtocolError> {
        if system_input {
            check_system_input(params)
        } else if params.contains_key("useSystemInput") {
            Err(err("Unexpected parameter useSystemInput"))
        } else {
            Ok(())
        }
    };
    match method {
        "getCapabilities" | "listApps" | "permissionStatus" | "getHeldInputs"
        | "releaseHeldInputs" => {}
        "findApps" => {
            string_min(params, "query", 1)?;
            if params["query"]
                .as_str()
                .is_some_and(|query| query.trim().is_empty())
            {
                return Err(err("Expected a non-empty search string"));
            }
        }
        "getApp" => string_min(params, "selector", 1)?,
        "activate" | "listWindows" | "launchApp" => app_params(params)?,
        "show" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
        }
        "getState" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
            optional_bool(params, "includeMenus")?;
            optional_bool(params, "details")?;
            // traversalLimit: number min 1 multipleOf 1 (no upper bound).
            for key in ["maxElements", "maxDepth"] {
                if let Some(value) = params.get(key) {
                    match number(value) {
                        Some(n) if n >= 1.0 && n.fract() == 0.0 => {}
                        _ => return Err(err(format!("Expected {key} to be a positive integer"))),
                    }
                }
            }
        }
        "listActions" | "invoke" => snapshot_params(params)?,
        "getActionSchema" => string_min(params, "action", 1)?,
        "performAction" => {
            snapshot_params(params)?;
            string_min(params, "action", 1)?;
        }
        "setValue" => {
            snapshot_params(params)?;
            check_json_value_present(params, "value")?;
        }
        "selectText" => {
            snapshot_params(params)?;
            string_min(params, "text", 1)?;
            optional_string(params, "prefix")?;
            optional_string(params, "suffix")?;
            if let Some(kind) = params.get("selectionType") {
                if !matches!(
                    kind.as_str(),
                    Some("text" | "cursor_before" | "cursor_after")
                ) {
                    return Err(err("Invalid selectionType"));
                }
            }
        }
        "typeText" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
            if !params.get("text").is_some_and(Value::is_string) {
                return Err(err("Expected text to be a string"));
            }
        }
        "paste" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
            if !params.get("text").is_some_and(Value::is_string) {
                return Err(err("Expected text to be a string"));
            }
            if let Some(format) = params.get("format") {
                if !matches!(format.as_str(), Some("text" | "html")) {
                    return Err(err("Invalid paste format"));
                }
            }
        }
        "pressKey" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
            string_min(params, "key", 1)?;
            input(params)?;
            if let Some(modifiers) = params.get("modifiers") {
                // pressKey accepts arbitrary provider-defined modifier names.
                match modifiers.as_array() {
                    Some(items) if items.iter().all(Value::is_string) => {}
                    _ => return Err(err("Expected modifiers to be an array of strings")),
                }
            }
        }
        "sendKeyEvent" => {
            app_params(params)?;
            optional_string(params, "windowId")?;
            string_min(params, "key", 1)?;
            input(params)?;
            if !matches!(
                params.get("direction").and_then(Value::as_str),
                Some("down" | "up")
            ) {
                return Err(err("Expected direction to be down or up"));
            }
        }
        "toggleMouse" => {
            window_params(params)?;
            input(params)?;
            require_key(params, "mouseButton")?;
            check_pointer(params, false)?;
            if !matches!(
                params.get("direction").and_then(Value::as_str),
                Some("down" | "up")
            ) {
                return Err(err("Expected direction to be down or up"));
            }
        }
        "mouseMove" => {
            input(params)?;
            if has_element_target(params) {
                snapshot_params(params)?;
            } else {
                check_coordinate_target(params, false)?;
            }
            check_pointer(params, false)?;
        }
        "click" => {
            input(params)?;
            if has_element_target(params) {
                snapshot_params(params)?;
            } else {
                check_coordinate_target(params, false)?;
            }
            check_pointer(params, true)?;
        }
        "scroll" => {
            check_coordinate_target(params, false)?;
            int_range(params, "deltaLinesX", -10, 10, true)?;
            int_range(params, "deltaLinesY", -10, 10, true)?;
        }
        "drag" => {
            input(params)?;
            check_pointer(params, false)?;
            check_coordinate_target(params, true)?;
        }
        "screenshot" => window_params(params)?,
        "applicationIcons" => {
            let Some(paths) = params.get("paths").and_then(Value::as_array) else {
                return Err(err("Expected paths to be an array"));
            };
            if paths
                .iter()
                .any(|path| !path.as_str().is_some_and(|value| !value.is_empty()))
            {
                return Err(err("Expected every icon path to be a nonempty string"));
            }
        }
        "requestPermission" | "openPermissionSettings" => {
            if !matches!(
                params.get("permission").and_then(Value::as_str),
                Some("accessibility" | "screenRecording")
            ) {
                return Err(err("Invalid system permission"));
            }
        }
        _ => return Err(err(format!("Unknown CUA method {method}"))),
    }
    let mut input = input_keys(system_input);
    let snapshot_plus = |extra: &'static [&'static str]| -> Vec<&'static str> {
        let mut keys: Vec<&'static str> = SNAPSHOT_KEYS.to_vec();
        keys.extend_from_slice(extra);
        keys
    };
    let coordinate_keys = |extra: &'static [&'static str]| -> Vec<&'static str> {
        let mut keys: Vec<&'static str> =
            vec!["appHandle", "windowId", "snapshotId", "x", "y", "relative"];
        keys.extend_from_slice(extra);
        keys
    };
    let click_extra: &'static [&'static str] =
        &["mouseButton", "modifiers", "clickCount", "holdMs"];
    let allowed: Vec<&'static str> = match method {
        "getCapabilities" | "listApps" | "permissionStatus" | "getHeldInputs"
        | "releaseHeldInputs" => vec![],
        "findApps" => vec!["query"],
        "getApp" => vec!["selector"],
        "activate" | "listWindows" | "launchApp" => APP_KEYS.to_vec(),
        "show" => vec!["appHandle", "windowId"],
        "getState" => vec![
            "appHandle",
            "windowId",
            "includeMenus",
            "details",
            "maxElements",
            "maxDepth",
        ],
        "listActions" | "invoke" => SNAPSHOT_KEYS.to_vec(),
        "getActionSchema" => vec!["action"],
        "performAction" => snapshot_plus(&["action", "argument"]),
        "setValue" => snapshot_plus(&["value"]),
        "selectText" => snapshot_plus(&["text", "prefix", "suffix", "selectionType"]),
        "typeText" => vec!["appHandle", "windowId", "text"],
        "paste" => vec!["appHandle", "windowId", "text", "format"],
        "pressKey" => {
            let mut keys = vec!["appHandle", "windowId", "key", "modifiers"];
            keys.append(&mut input);
            keys
        }
        "sendKeyEvent" => {
            let mut keys = vec!["appHandle", "windowId", "key", "direction"];
            keys.append(&mut input);
            keys
        }
        "toggleMouse" => {
            let mut keys = vec!["appHandle", "windowId", "mouseButton", "direction"];
            keys.append(&mut input);
            keys
        }
        "mouseMove" => {
            let mut keys = if has_element_target(params) {
                SNAPSHOT_KEYS.to_vec()
            } else {
                coordinate_keys(&[])
            };
            keys.append(&mut input);
            keys
        }
        "click" => {
            let mut keys = if has_element_target(params) {
                snapshot_plus(click_extra)
            } else {
                coordinate_keys(click_extra)
            };
            keys.append(&mut input);
            keys
        }
        "scroll" => coordinate_keys(&["deltaLinesX", "deltaLinesY"]),
        "drag" => {
            let mut keys = vec![
                "appHandle",
                "windowId",
                "snapshotId",
                "relative",
                "fromX",
                "fromY",
                "toX",
                "toY",
                "mouseButton",
                "modifiers",
            ];
            keys.append(&mut input);
            keys
        }
        "screenshot" => WINDOW_KEYS.to_vec(),
        "applicationIcons" => vec!["paths"],
        "requestPermission" | "openPermissionSettings" => vec!["permission"],
        _ => vec![],
    };
    reject_unknown_keys(params, &allowed)?;
    Ok(())
}

/// Native resource fields supplied or completed by the Host before dispatch.
pub fn validate_native_resource_parameters(
    method: &str,
    params: &Map<String, Value>,
) -> Result<(), ProtocolError> {
    match method {
        "getState" => {
            int_range(params, "maxElements", 1, 10000, true)?;
            int_range(params, "maxDepth", 1, 100, true)?;
        }
        "drag" => {
            int_range(params, "durationMs", 1, 5000, true)?;
            int_range(params, "steps", 1, 240, true)?;
        }
        "paste" => {
            int_range(params, "maxClipboardBytes", 1024, i64::MAX, true)?;
            int_range(params, "pasteReadTimeoutMs", 1, (2i64.pow(31)) - 1, true)?;
            int_range(params, "maxElements", 1, 10000, true)?;
            int_range(params, "maxDepth", 1, 100, true)?;
        }
        "findApps" => {
            int_range(params, "maxAppMatches", 1, 1000, true)?;
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Canonical base64 (protocol.ts imageBase64): exact re-encoding rejects
// whitespace, missing padding and nonzero pad bits.
// ---------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Decode standard base64 with strict padding, or None when the alphabet or
/// padding is invalid. Mirrors `Buffer.from(value, 'base64')` closely enough for
/// the canonical re-encode check: any non-canonical input fails the round trip.
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let decode_char =
        |c: u8| -> Option<u8> { B64_ALPHABET.iter().position(|&x| x == c).map(|p| p as u8) };
    let chunks: Vec<&[u8]> = bytes.chunks(4).collect();
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let is_last_chunk = chunk_index + 1 == chunks.len();
        let chunk = *chunk;
        let last = chunk[3] == b'=';
        let second_last = chunk[2] == b'=';
        if second_last && !last {
            return None;
        }
        let mut vals = [0u8; 4];
        let count = if second_last {
            2
        } else if last {
            3
        } else {
            4
        };
        for (index, slot) in vals.iter_mut().enumerate() {
            if index < count {
                *slot = decode_char(chunk[index])?;
            } else if chunk[index] != b'=' {
                return None;
            }
        }
        let triple = ((vals[0] as u32) << 18)
            | ((vals[1] as u32) << 12)
            | ((vals[2] as u32) << 6)
            | vals[3] as u32;
        out.push((triple >> 16) as u8);
        if count > 2 {
            out.push((triple >> 8) as u8);
        }
        if count > 3 {
            out.push(triple as u8);
        }
        if count < 4 && !is_last_chunk {
            // Padding is legal only in the final quantum.
            return None;
        }
    }
    Some(out)
}

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let mut buf = [0u8; 3];
        buf[..chunk.len()].copy_from_slice(chunk);
        let triple = ((buf[0] as u32) << 16) | ((buf[1] as u32) << 8) | buf[2] as u32;
        out.push(B64_ALPHABET[(triple >> 18) as usize & 63] as char);
        out.push(B64_ALPHABET[(triple >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64_ALPHABET[(triple >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHABET[triple as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Canonical base64 image data: nonempty and exactly re-encodable.
pub fn is_canonical_base64_image(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    match base64_decode(value) {
        Some(decoded) => base64_encode(&decoded) == value,
        None => false,
    }
}

/// Bounded native PNG thumbnail for human presentation.
/// `data:image/png;base64,` prefix, base64 alphabet, at most 65536 characters.
pub fn is_application_icon(value: &str) -> bool {
    const PREFIX: &str = "data:image/png;base64,";
    if value.len() > 65536 || !value.starts_with(PREFIX) {
        return false;
    }
    let body = &value[PREFIX.len()..];
    if body.is_empty() {
        return false;
    }
    let padding = body.len() - body.trim_end_matches('=').len();
    padding <= 2
        && body[..body.len() - padding]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
}

// ---------------------------------------------------------------------------
// Response schemas (exact wire shapes)
// ---------------------------------------------------------------------------

fn type_error(name: &str) -> ProtocolError {
    err(format!("Invalid CUA native response: expected {name}"))
}

fn obj<'a>(value: &'a Value, name: &str) -> Result<&'a Map<String, Value>, ProtocolError> {
    value.as_object().ok_or_else(|| type_error(name))
}
fn req_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    name: &str,
) -> Result<&'a str, ProtocolError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| type_error(name))
}
fn req_string_min<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    min: usize,
    name: &str,
) -> Result<&'a str, ProtocolError> {
    let value = req_string(object, key, name)?;
    if value.len() >= min {
        Ok(value)
    } else {
        Err(type_error(name))
    }
}
fn req_bool(object: &Map<String, Value>, key: &str, name: &str) -> Result<bool, ProtocolError> {
    object
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| type_error(name))
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaBoundsWire {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn parse_bounds(
    value: &Value,
    positive_size: bool,
    name: &str,
) -> Result<CuaBoundsWire, ProtocolError> {
    let object = obj(value, name)?;
    let read = |key: &str| -> Result<f64, ProtocolError> {
        object
            .get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| type_error(name))
    };
    let bounds = CuaBoundsWire {
        x: read("x")?,
        y: read("y")?,
        width: read("width")?,
        height: read("height")?,
    };
    let valid = if positive_size {
        bounds.width > 0.0 && bounds.height > 0.0
    } else {
        bounds.width >= 0.0 && bounds.height >= 0.0
    };
    if valid {
        Ok(bounds)
    } else {
        Err(type_error(name))
    }
}

/// WindowsResult element: one current window and its global native bounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeWindow {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "appName")]
    pub app_name: String,
    pub title: String,
    pub bounds: CuaBoundsWire,
    #[serde(rename = "isOnScreen")]
    pub is_on_screen: bool,
    #[serde(rename = "onCurrentSpace")]
    pub on_current_space: Option<bool>,
    /// Host-private cache marker stripped before results reach a caller.
    #[serde(skip)]
    pub cache_only: bool,
}

pub fn parse_windows_result(value: &Value) -> Result<Vec<NativeWindow>, ProtocolError> {
    parse_native_windows(value, false)
}

/// Host-only decoding admission: listWindows/getState replies may carry cacheOnly records.
pub fn parse_native_windows(
    value: &Value,
    allow_cache_only: bool,
) -> Result<Vec<NativeWindow>, ProtocolError> {
    const NAME: &str = "WindowsResult";
    let Some(items) = value.as_array() else {
        return Err(type_error(NAME));
    };
    let mut windows = Vec::with_capacity(items.len());
    for item in items {
        let object = obj(item, NAME)?;
        let cache_only = matches!(object.get("cacheOnly"), Some(Value::Bool(true)));
        if cache_only && !allow_cache_only {
            return Err(type_error(NAME));
        }
        let on_current_space = match object.get("onCurrentSpace") {
            Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            _ => return Err(type_error(NAME)),
        };
        windows.push(NativeWindow {
            window_id: req_string_min(object, "windowId", 1, NAME)?.to_owned(),
            app_name: req_string(object, "appName", NAME)?.to_owned(),
            title: req_string(object, "title", NAME)?.to_owned(),
            bounds: parse_bounds(
                object.get("bounds").ok_or_else(|| type_error(NAME))?,
                false,
                NAME,
            )?,
            is_on_screen: req_bool(object, "isOnScreen", NAME)?,
            on_current_space,
            cache_only,
        });
    }
    Ok(windows)
}

/// StateResult: observed state for the selected application or window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeState {
    #[serde(rename = "appHandle")]
    pub app_handle: String,
    #[serde(rename = "windowId")]
    pub window_id: Option<String>,
    #[serde(rename = "focusedWindowId", default)]
    pub focused_window_id: Option<Option<String>>,
    #[serde(rename = "snapshotId")]
    pub snapshot_id: String,
    pub tree: String,
    pub windows: Vec<NativeWindow>,
    pub truncated: bool,
    #[serde(rename = "hasUnreadableElements", default)]
    pub has_unreadable_elements: Option<bool>,
}

pub fn parse_state_result(
    value: &Value,
    allow_cache_only: bool,
) -> Result<NativeState, ProtocolError> {
    const NAME: &str = "StateResult";
    let object = obj(value, NAME)?;
    let window_id = match object.get("windowId") {
        Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        _ => return Err(type_error(NAME)),
    };
    let focused_window_id = match object.get("focusedWindowId") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(id)) if !id.is_empty() => Some(Some(id.clone())),
        _ => return Err(type_error(NAME)),
    };
    let has_unreadable = match object.get("hasUnreadableElements") {
        None => None,
        Some(Value::Bool(value)) => Some(*value),
        _ => return Err(type_error(NAME)),
    };
    Ok(NativeState {
        app_handle: req_string_min(object, "appHandle", 1, NAME)?.to_owned(),
        window_id,
        focused_window_id,
        snapshot_id: req_string_min(object, "snapshotId", 1, NAME)?.to_owned(),
        tree: req_string(object, "tree", NAME)?.to_owned(),
        windows: parse_native_windows(
            object.get("windows").ok_or_else(|| type_error(NAME))?,
            allow_cache_only,
        )?,
        truncated: req_bool(object, "truncated", NAME)?,
        has_unreadable_elements: has_unreadable,
    })
}

/// AppResult: application selection returned only after a successful app selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppResult {
    #[serde(rename = "appHandle")]
    pub app_handle: String,
    pub name: String,
    #[serde(rename = "bundleId", default)]
    pub bundle_id: Option<String>,
    pub running: bool,
}

pub fn parse_app_result(value: &Value) -> Result<AppResult, ProtocolError> {
    const NAME: &str = "AppResult";
    let object = obj(value, NAME)?;
    Ok(AppResult {
        app_handle: req_string_min(object, "appHandle", 1, NAME)?.to_owned(),
        name: req_string(object, "name", NAME)?.to_owned(),
        bundle_id: match object.get("bundleId") {
            None => None,
            Some(Value::String(id)) => Some(id.clone()),
            _ => return Err(type_error(NAME)),
        },
        running: req_bool(object, "running", NAME)?,
    })
}

fn parse_process(object: &Map<String, Value>, name: &str) -> Result<Option<u32>, ProtocolError> {
    // discriminated union on isRunning: running entries may carry pid, stopped may not.
    match object.get("isRunning") {
        Some(Value::Bool(false)) => {
            if object.contains_key("pid") {
                return Err(type_error(name));
            }
            Ok(None)
        }
        Some(Value::Bool(true)) | None => match object.get("pid") {
            None => Ok(None),
            Some(value) => match is_int(value) {
                Some(pid) if pid > 0 && pid <= (2i64.pow(31)) - 1 => Ok(Some(pid as u32)),
                _ => Err(type_error(name)),
            },
        },
        _ => Err(type_error(name)),
    }
}

/// AppsResult element exposed for selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppInfo {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(rename = "bundleId", default)]
    pub bundle_id: Option<String>,
    pub is_running: bool,
    #[serde(default)]
    pub pid: Option<u32>,
}

pub fn parse_apps_result(value: &Value) -> Result<Vec<AppInfo>, ProtocolError> {
    const NAME: &str = "AppsResult";
    let Some(items) = value.as_array() else {
        return Err(type_error(NAME));
    };
    let mut apps = Vec::with_capacity(items.len());
    for item in items {
        let object = obj(item, NAME)?;
        let pid = parse_process(object, NAME)?;
        let is_running = object
            .get("isRunning")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let id = match object.get("id") {
            None => None,
            Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
            _ => return Err(type_error(NAME)),
        };
        apps.push(AppInfo {
            id,
            name: req_string(object, "name", NAME)?.to_owned(),
            bundle_id: match object.get("bundleId") {
                None => None,
                Some(Value::String(id)) => Some(id.clone()),
                _ => return Err(type_error(NAME)),
            },
            is_running,
            pid,
        });
    }
    Ok(apps)
}

/// FoundAppsResult element: an installed match with its current running state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundAppInfo {
    pub id: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    pub path: String,
    pub is_running: bool,
    #[serde(default)]
    pub pid: Option<u32>,
}

pub fn parse_found_apps_result(value: &Value) -> Result<Vec<FoundAppInfo>, ProtocolError> {
    const NAME: &str = "FoundAppsResult";
    let Some(items) = value.as_array() else {
        return Err(type_error(NAME));
    };
    let mut apps = Vec::with_capacity(items.len());
    for item in items {
        let object = obj(item, NAME)?;
        let pid = parse_process(object, NAME)?;
        let is_running = object
            .get("isRunning")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        apps.push(FoundAppInfo {
            id: req_string_min(object, "id", 1, NAME)?.to_owned(),
            display_name: req_string(object, "displayName", NAME)?.to_owned(),
            path: req_string_min(object, "path", 1, NAME)?.to_owned(),
            is_running,
            pid,
        });
    }
    Ok(apps)
}

pub fn parse_action_names_result(value: &Value) -> Result<Vec<String>, ProtocolError> {
    const NAME: &str = "ActionNamesResult";
    match value.as_array() {
        Some(items) if items.iter().all(Value::is_string) => Ok(items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()),
        _ => Err(type_error(NAME)),
    }
}

/// Validates CUA response fields and JSON values; the outer shape is strict.
pub fn parse_action_schema_result(value: &Value) -> Result<Value, ProtocolError> {
    const NAME: &str = "ActionSchemaResult";
    let object = obj(value, NAME)?;
    if object.get("type") != Some(&Value::String("object".into())) {
        return Err(type_error(NAME));
    }
    let properties = obj(
        object.get("properties").ok_or_else(|| type_error(NAME))?,
        NAME,
    )?;
    if !properties.contains_key("argument") || properties.len() != 1 {
        return Err(type_error(NAME));
    }
    match object.get("required") {
        Some(Value::Array(items)) if items.len() <= 1 => {
            if items.len() == 1 && items[0] != Value::String("argument".into()) {
                return Err(type_error(NAME));
            }
        }
        _ => return Err(type_error(NAME)),
    }
    if object.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Err(type_error(NAME));
    }
    Ok(value.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoordinateSpace {
    #[serde(rename = "window-points")]
    WindowPoints,
    #[serde(rename = "window-pixels")]
    WindowPixels,
    #[serde(rename = "screenshot-pixels")]
    ScreenshotPixels,
}

/// NativeScreenshotResult before Host image preparation.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeScreenshot {
    pub mime_type: String,
    pub data: String,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub window_id: String,
    pub bounds: CuaBoundsWire,
    pub coordinate_space: CoordinateSpace,
}

fn pixel_dimension(
    object: &Map<String, Value>,
    key: &str,
    name: &str,
) -> Result<u32, ProtocolError> {
    match object.get(key).and_then(is_int) {
        Some(value) if value > 0 && value <= (2i64.pow(32)) - 1 => Ok(value as u32),
        _ => Err(type_error(name)),
    }
}

fn parse_screenshot(value: &Value, native: bool) -> Result<NativeScreenshot, ProtocolError> {
    const NAME: &str = "ScreenshotResult";
    let object = obj(value, NAME)?;
    let mime = req_string(object, "mimeType", NAME)?;
    let valid_mime = if native {
        mime == "image/png"
    } else {
        matches!(
            mime,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        )
    };
    if !valid_mime {
        return Err(type_error(NAME));
    }
    let data = req_string(object, "data", NAME)?;
    if !is_canonical_base64_image(data) {
        return Err(err("Expected canonical base64 image data"));
    }
    let space = match req_string(object, "coordinateSpace", NAME)? {
        "window-points" if native => CoordinateSpace::WindowPoints,
        "window-pixels" if native => CoordinateSpace::WindowPixels,
        "screenshot-pixels" if !native => CoordinateSpace::ScreenshotPixels,
        _ => return Err(type_error(NAME)),
    };
    Ok(NativeScreenshot {
        mime_type: mime.to_owned(),
        data: data.to_owned(),
        pixel_width: pixel_dimension(object, "pixelWidth", NAME)?,
        pixel_height: pixel_dimension(object, "pixelHeight", NAME)?,
        window_id: req_string_min(object, "windowId", 1, NAME)?.to_owned(),
        bounds: parse_bounds(
            object.get("bounds").ok_or_else(|| type_error(NAME))?,
            true,
            NAME,
        )?,
        coordinate_space: space,
    })
}

pub fn parse_native_screenshot_result(value: &Value) -> Result<NativeScreenshot, ProtocolError> {
    parse_screenshot(value, true)
}
pub fn parse_screenshot_result(value: &Value) -> Result<NativeScreenshot, ProtocolError> {
    parse_screenshot(value, false)
}

/// CapabilitiesResult: permissions are reported without opening system dialogs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub platform: String,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub app_level_accessibility: bool,
    pub system_input: bool,
    pub keyboard: Vec<String>,
    pub session_locked: Option<bool>,
    pub methods: Vec<String>,
}

pub fn parse_capabilities_result(value: &Value) -> Result<Capabilities, ProtocolError> {
    const NAME: &str = "CapabilitiesResult";
    let object = obj(value, NAME)?;
    let permissions = obj(
        object.get("permissions").ok_or_else(|| type_error(NAME))?,
        NAME,
    )?;
    let keyboard = match object.get("keyboard").and_then(Value::as_array) {
        Some(items)
            if items
                .iter()
                .all(|item| matches!(item.as_str(), Some("app" | "window"))) =>
        {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        }
        _ => return Err(type_error(NAME)),
    };
    let methods = match object.get("methods").and_then(Value::as_array) {
        Some(items) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => return Err(type_error(NAME)),
    };
    if object.get("coordinateSpace") != Some(&Value::String("screenshot-pixels".into())) {
        return Err(type_error(NAME));
    }
    if object.get("browser") != Some(&Value::Bool(false)) {
        return Err(type_error(NAME));
    }
    Ok(Capabilities {
        platform: req_string(object, "platform", NAME)?.to_owned(),
        accessibility: req_bool(permissions, "accessibility", NAME)?,
        screen_recording: req_bool(permissions, "screenRecording", NAME)?,
        app_level_accessibility: req_bool(object, "appLevelAccessibility", NAME)?,
        system_input: object
            .get("systemInput")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        keyboard,
        session_locked: match object.get("sessionLocked") {
            Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            _ => return Err(type_error(NAME)),
        },
        methods,
    })
}

/// ActionResult: whether the provider successfully executed the requested operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionOutcome {
    pub dispatched: bool,
    #[serde(default)]
    pub foreground_changed: Option<Option<bool>>,
}

pub fn parse_action_result(value: &Value) -> Result<ActionOutcome, ProtocolError> {
    const NAME: &str = "ActionResult";
    let object = obj(value, NAME)?;
    Ok(ActionOutcome {
        dispatched: req_bool(object, "dispatched", NAME)?,
        foreground_changed: match object.get("foregroundChanged") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::Bool(v)) => Some(Some(*v)),
            _ => return Err(type_error(NAME)),
        },
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoverOutcome {
    pub dispatched: bool,
    pub foreground_changed: Option<Option<bool>>,
    pub hover_route: String,
    pub system_pointer_moved: bool,
}

pub fn parse_hover_result(value: &Value) -> Result<HoverOutcome, ProtocolError> {
    const NAME: &str = "HoverResult";
    let object = obj(value, NAME)?;
    let base = parse_action_result(value)?;
    let route = req_string(object, "hoverRoute", NAME)?;
    if !matches!(route, "accessibility" | "system-pointer") {
        return Err(type_error(NAME));
    }
    Ok(HoverOutcome {
        dispatched: base.dispatched,
        foreground_changed: base.foreground_changed,
        hover_route: route.to_owned(),
        system_pointer_moved: req_bool(object, "systemPointerMoved", NAME)?,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShowOutcome {
    pub dispatched: bool,
    pub window_id: Option<String>,
    pub foreground_changed: Option<bool>,
}

pub fn parse_show_result(value: &Value) -> Result<ShowOutcome, ProtocolError> {
    const NAME: &str = "ShowResult";
    let object = obj(value, NAME)?;
    let window_id = match object.get("windowId") {
        Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        _ => return Err(type_error(NAME)),
    };
    let foreground = match object.get("foregroundChanged") {
        Some(Value::Null) => None,
        Some(Value::Bool(v)) => Some(*v),
        _ => return Err(type_error(NAME)),
    };
    Ok(ShowOutcome {
        dispatched: req_bool(object, "dispatched", NAME)?,
        window_id,
        foreground_changed: foreground,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn params(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn canonical_base64_roundtrip() {
        assert!(is_canonical_base64_image("aGVsbG8="));
        assert!(!is_canonical_base64_image("aGVsbG8")); // missing padding
        assert!(!is_canonical_base64_image(""));
        assert!(!is_canonical_base64_image("aGVs bG8="));
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_decode("aGVsbG8="), Some(b"hello".to_vec()));
    }

    #[test]
    fn application_icon_shape() {
        assert!(is_application_icon("data:image/png;base64,aGVsbG8="));
        assert!(!is_application_icon("data:image/jpeg;base64,aGVsbG8="));
        assert!(!is_application_icon("data:image/png;base64,"));
        assert!(!is_application_icon("x"));
    }

    #[test]
    fn validates_click_targets() {
        let element = params(json!({
            "appHandle": "a", "snapshotId": "s", "elementId": "e"
        }));
        assert!(validate_request("click", &element, false).is_ok());
        let absolute = params(json!({
            "appHandle": "a", "windowId": "w", "x": 10.0, "y": 20.0
        }));
        assert!(validate_request("click", &absolute, false).is_ok());
        let relative = params(json!({
            "appHandle": "a", "windowId": "w", "relative": true, "x": 0, "y": 999
        }));
        assert!(validate_request("click", &relative, false).is_ok());
        let out_of_range = params(json!({
            "appHandle": "a", "windowId": "w", "relative": true, "x": 1000, "y": 0
        }));
        assert!(validate_request("click", &out_of_range, false).is_err());
    }

    #[test]
    fn system_input_extension_is_opt_in() {
        let key = params(json!({"appHandle": "a", "key": "return", "useSystemInput": true}));
        assert!(validate_request("pressKey", &key, false).is_err());
        assert!(validate_request("pressKey", &key, true).is_ok());
    }

    #[test]
    fn scroll_requires_line_deltas() {
        let scroll = params(json!({
            "appHandle": "a", "windowId": "w", "x": 1.0, "y": 1.0,
            "deltaLinesX": -10, "deltaLinesY": 10
        }));
        assert!(validate_request("scroll", &scroll, false).is_ok());
        let missing = params(json!({
            "appHandle": "a", "windowId": "w", "x": 1.0, "y": 1.0, "deltaLinesX": 1
        }));
        assert!(validate_request("scroll", &missing, false).is_err());
        let out = params(json!({
            "appHandle": "a", "windowId": "w", "x": 1.0, "y": 1.0,
            "deltaLinesX": 11, "deltaLinesY": 0
        }));
        assert!(validate_request("scroll", &out, false).is_err());
    }

    #[test]
    fn find_apps_rejects_blank_query() {
        let blank = params(json!({"query": "   "}));
        assert!(validate_request("findApps", &blank, false).is_err());
        let fine = params(json!({"query": "Finder"}));
        assert!(validate_request("findApps", &fine, false).is_ok());
    }

    #[test]
    fn parses_state_result() {
        let value = json!({
            "appHandle": "h", "windowId": null, "snapshotId": "s", "tree": "tree",
            "windows": [{
                "windowId": "w", "appName": "A", "title": "t",
                "bounds": {"x": 0.0, "y": 0.0, "width": 100.0, "height": 100.0},
                "isOnScreen": true, "onCurrentSpace": null
            }],
            "truncated": false
        });
        let state = parse_state_result(&value, false).unwrap();
        assert_eq!(state.app_handle, "h");
        assert_eq!(state.windows.len(), 1);
        assert_eq!(state.windows[0].on_current_space, None);
    }

    #[test]
    fn capabilities_enforces_literals() {
        let value = json!({
            "platform": "darwin",
            "permissions": {"accessibility": true, "screenRecording": false},
            "appLevelAccessibility": true, "keyboard": ["app", "window"],
            "sessionLocked": null, "methods": ["getCapabilities"],
            "coordinateSpace": "screenshot-pixels", "browser": false
        });
        let caps = parse_capabilities_result(&value).unwrap();
        assert!(!caps.system_input);
        assert_eq!(caps.methods, vec!["getCapabilities"]);
    }

    #[test]
    fn screenshot_requires_canonical_data() {
        let value = json!({
            "mimeType": "image/png", "data": "aGVsbG8=", "pixelWidth": 10, "pixelHeight": 10,
            "windowId": "w", "bounds": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0},
            "coordinateSpace": "window-pixels"
        });
        assert!(parse_native_screenshot_result(&value).is_ok());
        let mut bad = value.clone();
        bad["data"] = json!("aGVsbG8");
        assert!(parse_native_screenshot_result(&bad).is_err());
    }

    // Oracle-mirrored admission cases from protocol.spec.ts.
    #[test]
    fn oracle_rejected_requests() {
        let cases: Vec<Value> = vec![
            json!({"pid": 17, "text": "hello"}), // raw pid for typeText
            json!({"appHandle": "app", "maxElements": 0}), // zero node budget (wrong method shape anyway)
            json!({"appHandle": "app", "snapshotId": "snapshot", "elementId": 0}), // numeric element id
            json!({"appHandle": "app", "key": "a", "direction": "down", "modifiers": []}), // sendKeyEvent modifiers
        ];
        // typeText with pid instead of appHandle
        assert!(validate_request("typeText", &params(cases[0].clone()), false).is_err());
        assert!(validate_request("getState", &params(cases[1].clone()), false).is_err());
        assert!(validate_request("click", &params(cases[2].clone()), false).is_err());
        assert!(validate_request("sendKeyEvent", &params(cases[3].clone()), false).is_err());
        // unknown method
        assert!(validate_request("shutdown", &params(json!({})), false).is_err());
        // extra tool argument rejected by strict keys
        assert!(validate_request("listApps", &params(json!({"helperPath": "/x"})), false).is_err());
        // element click without an observed snapshot
        assert!(
            validate_request(
                "click",
                &params(json!({"appHandle": "app", "elementId": "0"})),
                false
            )
            .is_err()
        );
        // coordinate click without a window
        assert!(
            validate_request(
                "click",
                &params(json!({"appHandle": "app", "x": 1, "y": 2})),
                false
            )
            .is_err()
        );
        // mixed element and coordinate click
        assert!(
            validate_request(
                "click",
                &params(json!({
                    "appHandle": "app", "snapshotId": "snapshot", "elementId": "0",
                    "windowId": "23", "x": 1, "y": 2
                })),
                false
            )
            .is_err()
        );
        // non-string pressKey modifier
        assert!(
            validate_request(
                "pressKey",
                &params(json!({"appHandle": "app", "key": "a", "modifiers": ["command", 7]})),
                false
            )
            .is_err()
        );
        // sendKeyEvent without/invalid direction and empty key
        assert!(
            validate_request(
                "sendKeyEvent",
                &params(json!({"appHandle": "app", "key": "a"})),
                false
            )
            .is_err()
        );
        assert!(
            validate_request(
                "sendKeyEvent",
                &params(json!({"appHandle": "app", "key": "a", "direction": "press"})),
                false
            )
            .is_err()
        );
        assert!(
            validate_request(
                "sendKeyEvent",
                &params(json!({"appHandle": "app", "key": "", "direction": "down"})),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn oracle_admitted_requests() {
        // shared pointer modifiers on click/drag
        for (method, base) in [
            (
                "click",
                json!({"appHandle": "app", "windowId": "1", "x": 1, "y": 2}),
            ),
            (
                "drag",
                json!({"appHandle": "app", "windowId": "1", "fromX": 1, "fromY": 2, "toX": 3, "toY": 4}),
            ),
        ] {
            let mut value = base.as_object().unwrap().clone();
            value.insert("modifiers".into(), json!(["ctrl", "alt", "win"]));
            assert!(validate_request(method, &value, false).is_ok(), "{method}");
            for bad in ["cmd", "unknown"] {
                let mut bad_value = base.as_object().unwrap().clone();
                bad_value.insert("modifiers".into(), json!([bad]));
                assert!(validate_request(method, &bad_value, false).is_err());
            }
        }
        // arbitrary provider-defined pressKey modifier names
        assert!(validate_request(
            "pressKey",
            &params(json!({"appHandle": "app", "key": "PlatformKey", "modifiers": ["platform-modifier", "shift"]})),
            false
        )
        .is_ok());
        // toggleMouse without coordinates, for both directions
        for direction in ["down", "up"] {
            assert!(validate_request(
                "toggleMouse",
                &params(json!({"appHandle": "app", "windowId": "23", "mouseButton": "left", "direction": direction})),
                false
            )
            .is_ok());
        }
        // useSystemInput only for capable providers
        let toggle = json!({"appHandle": "a", "windowId": "1", "mouseButton": "left", "direction": "down", "useSystemInput": true});
        assert!(validate_request("toggleMouse", &params(toggle.clone()), false).is_err());
        assert!(validate_request("toggleMouse", &params(toggle), true).is_ok());
        // toggleMouse rejects coordinates, elements, modifiers
        for extra in [
            json!({"x": 1}),
            json!({"elementId": "0"}),
            json!({"snapshotId": "snapshot"}),
            json!({"modifiers": []}),
        ] {
            let mut value = params(
                json!({"appHandle": "app", "windowId": "23", "mouseButton": "left", "direction": "down"}),
            );
            for (key, v) in extra.as_object().unwrap() {
                value.insert(key.clone(), v.clone());
            }
            assert!(validate_request("toggleMouse", &value, false).is_err());
        }
        // hold duration validation
        for hold in [0, 1, 800, 5000, 7000] {
            assert!(
                validate_request(
                    "click",
                    &params(
                        json!({"appHandle": "app", "windowId": "1", "x": 1, "y": 2, "holdMs": hold})
                    ),
                    false
                )
                .is_ok()
            );
        }
        for hold in [json!(-1), json!(1.5), json!("800"), json!(null)] {
            assert!(
                validate_request(
                    "click",
                    &params(
                        json!({"appHandle": "app", "windowId": "1", "x": 1, "y": 2, "holdMs": hold})
                    ),
                    false
                )
                .is_err()
            );
        }
    }

    #[test]
    fn oracle_noncanonical_base64() {
        for data in [
            "",
            "not base64!",
            "AQ",
            "AQ===",
            "AQ==\n",
            "A Q==",
            "AQ-_",
            "AB==",
            "AAF=",
        ] {
            assert!(!is_canonical_base64_image(data), "{data}");
        }
        assert!(is_canonical_base64_image("AQ=="));
    }
}
