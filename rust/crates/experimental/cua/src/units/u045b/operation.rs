use std::collections::BTreeSet;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// One operation sent through an authorized and logged host dispatcher.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaOperation {
    pub method: String,
    pub params: Map<String, Value>,
}

/// Stable validation failure surfaced before native dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuaOperationValidationError(pub String);
impl std::fmt::Display for CuaOperationValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CuaOperationValidationError {}

fn err(message: impl Into<String>) -> CuaOperationValidationError {
    CuaOperationValidationError(message.into())
}

pub const METHODS: &[&str] = &[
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
    "getScreenshot",
    "permissionStatus",
    "requestPermission",
    "openPermissionSettings",
    "applicationIcons",
];

fn string(
    params: &Map<String, Value>,
    key: &str,
    min: usize,
) -> Result<(), CuaOperationValidationError> {
    match params.get(key).and_then(Value::as_str) {
        Some(value) if value.len() >= min => Ok(()),
        _ => Err(err(format!(
            "Expected {key} to be a string of at least {min} character(s)"
        ))),
    }
}
fn optional_string(
    params: &Map<String, Value>,
    key: &str,
) -> Result<(), CuaOperationValidationError> {
    if params.get(key).is_some_and(|v| !v.is_string()) {
        Err(err(format!("Expected {key} to be a string")))
    } else {
        Ok(())
    }
}
fn boolean(params: &Map<String, Value>, key: &str) -> Result<(), CuaOperationValidationError> {
    if params.get(key).is_some_and(|v| !v.is_boolean()) {
        Err(err(format!("Expected {key} to be boolean")))
    } else {
        Ok(())
    }
}
fn nonnegative_number(
    params: &Map<String, Value>,
    key: &str,
) -> Result<(), CuaOperationValidationError> {
    match params.get(key).and_then(Value::as_f64) {
        Some(v) if v >= 0.0 => Ok(()),
        _ => Err(err(format!("Expected {key} to be nonnegative"))),
    }
}
fn integer_range(
    params: &Map<String, Value>,
    key: &str,
    min: i64,
    max: i64,
    required: bool,
) -> Result<(), CuaOperationValidationError> {
    match params.get(key) {
        None if !required => Ok(()),
        Some(Value::Number(n)) => {
            let value = n
                .as_i64()
                .ok_or_else(|| err(format!("Expected {key} to be an integer")))?;
            if (min..=max).contains(&value) {
                Ok(())
            } else {
                Err(err(format!("Expected {key} to be between {min} and {max}")))
            }
        }
        _ => Err(err(format!("Expected {key} to be an integer"))),
    }
}
fn require(params: &Map<String, Value>, keys: &[&str]) -> Result<(), CuaOperationValidationError> {
    for key in keys {
        if !params.contains_key(*key) {
            return Err(err(format!("Missing required parameter {key}")));
        }
    }
    Ok(())
}
fn app(params: &Map<String, Value>) -> Result<(), CuaOperationValidationError> {
    string(params, "appHandle", 1)
}
fn window(params: &Map<String, Value>) -> Result<(), CuaOperationValidationError> {
    app(params)?;
    string(params, "windowId", 1)
}
fn snapshot(params: &Map<String, Value>) -> Result<(), CuaOperationValidationError> {
    app(params)?;
    optional_string(params, "windowId")?;
    string(params, "snapshotId", 1)?;
    string(params, "elementId", 1)
}
fn pointer(params: &Map<String, Value>) -> Result<(), CuaOperationValidationError> {
    if let Some(button) = params.get("mouseButton").and_then(Value::as_str) {
        if !["left", "right", "middle"].contains(&button) {
            return Err(err("Expected mouseButton to be left, right, or middle"));
        }
    } else if params.contains_key("mouseButton") {
        return Err(err("Expected mouseButton to be a string"));
    }
    if let Some(modifiers) = params.get("modifiers") {
        let Some(items) = modifiers.as_array() else {
            return Err(err("Expected modifiers to be an array"));
        };
        for item in items {
            let Some(name) = item.as_str() else {
                return Err(err("Expected modifier names to be strings"));
            };
            if ![
                "command", "control", "ctrl", "option", "alt", "shift", "win", "fn",
            ]
            .contains(&name)
            {
                return Err(err(format!("Unknown modifier {name}")));
            }
        }
    }
    Ok(())
}
fn coordinate_fields(
    params: &Map<String, Value>,
    prefix: &str,
    relative: bool,
) -> Result<(), CuaOperationValidationError> {
    for axis in ["X", "Y"] {
        let key = format!("{prefix}{axis}");
        if relative {
            integer_range(params, &key, 0, 999, true)?;
        } else {
            nonnegative_number(params, &key)?;
        }
    }
    Ok(())
}
fn coordinate_target(
    params: &Map<String, Value>,
    drag: bool,
) -> Result<bool, CuaOperationValidationError> {
    window(params)?;
    if params.contains_key("snapshotId") {
        string(params, "snapshotId", 1)?;
    }
    let relative = params.get("relative") == Some(&Value::Bool(true));
    if params.contains_key("relative") && !params["relative"].is_boolean() {
        return Err(err("Expected relative to be boolean"));
    }
    if drag {
        coordinate_fields(params, "from", relative)?;
        coordinate_fields(params, "to", relative)?;
    } else {
        coordinate_fields(params, "", relative)?;
    }
    Ok(relative)
}

/// Validate the wire operation schema used by tool admission and the native object facade.
/// It enforces method names, required identifiers, strict target shape families, modifier
/// names, integer ratio bounds, nonnegative coordinates, click counts and direction values.
pub fn validate_operation(operation: &CuaOperation) -> Result<(), CuaOperationValidationError> {
    if !METHODS.contains(&operation.method.as_str()) {
        return Err(err(format!("Unknown CUA method {}", operation.method)));
    }
    let p = &operation.params;
    match operation.method.as_str() {
        "getCapabilities" | "listApps" | "permissionStatus" => {}
        "findApps" => {
            string(p, "query", 1)?;
            if p["query"].as_str().is_some_and(|q| q.trim().is_empty()) {
                return Err(err("Expected a non-empty search string"));
            }
        }
        "getApp" => string(p, "selector", 1)?,
        "activate" => app(p)?,
        "show" => {
            app(p)?;
            optional_string(p, "windowId")?;
        }
        "listWindows" => app(p)?,
        "getState" => {
            app(p)?;
            optional_string(p, "windowId")?;
            boolean(p, "includeMenus")?;
            boolean(p, "details")?;
            integer_range(p, "maxElements", 1, 10000, false)?;
            integer_range(p, "maxDepth", 1, 100, false)?;
        }
        "listActions" | "invoke" => snapshot(p)?,
        "getActionSchema" => string(p, "action", 1)?,
        "performAction" => {
            snapshot(p)?;
            string(p, "action", 1)?;
        }
        "setValue" => {
            snapshot(p)?;
            require(p, &["value"])?;
        }
        "selectText" => {
            snapshot(p)?;
            string(p, "text", 1)?;
            optional_string(p, "prefix")?;
            optional_string(p, "suffix")?;
            if let Some(kind) = p.get("selectionType") {
                if !matches!(
                    kind.as_str(),
                    Some("text" | "cursor_before" | "cursor_after")
                ) {
                    return Err(err("Invalid selectionType"));
                }
            }
        }
        "typeText" => {
            app(p)?;
            optional_string(p, "windowId")?;
            require(p, &["text"])?;
            if !p["text"].is_string() {
                return Err(err("Expected text to be a string"));
            }
        }
        "paste" => {
            app(p)?;
            optional_string(p, "windowId")?;
            require(p, &["text"])?;
            if !p["text"].is_string() {
                return Err(err("Expected text to be a string"));
            }
            if let Some(format) = p.get("format") {
                if !matches!(format.as_str(), Some("text" | "html")) {
                    return Err(err("Invalid paste format"));
                }
            }
        }
        "pressKey" => {
            app(p)?;
            optional_string(p, "windowId")?;
            string(p, "key", 1)?;
            pointer(p)?;
            boolean(p, "useSystemInput")?;
        }
        "sendKeyEvent" => {
            app(p)?;
            optional_string(p, "windowId")?;
            string(p, "key", 1)?;
            pointer(p)?;
            boolean(p, "useSystemInput")?;
            if !matches!(
                p.get("direction").and_then(Value::as_str),
                Some("down" | "up")
            ) {
                return Err(err("Expected direction to be down or up"));
            }
        }
        "toggleMouse" => {
            window(p)?;
            pointer(p)?;
            require(p, &["mouseButton"])?;
            if !matches!(
                p.get("direction").and_then(Value::as_str),
                Some("down" | "up")
            ) {
                return Err(err("Expected direction to be down or up"));
            }
            boolean(p, "useSystemInput")?;
        }
        "mouseMove" => {
            pointer(p)?;
            boolean(p, "useSystemInput")?;
            if p.contains_key("elementId") {
                snapshot(p)?;
            } else {
                coordinate_target(p, false)?;
            }
        }
        "click" => {
            pointer(p)?;
            boolean(p, "useSystemInput")?;
            if let Some(count) = p.get("clickCount") {
                if !matches!(count.as_u64(), Some(1 | 2)) {
                    return Err(err("Expected clickCount to be 1 or 2"));
                }
            }
            integer_range(p, "holdMs", 0, i32::MAX as i64, false)?;
            if p.contains_key("elementId") {
                snapshot(p)?;
            } else {
                coordinate_target(p, false)?;
            }
        }
        "scroll" => {
            coordinate_target(p, false)?;
            integer_range(p, "deltaX", -100000, 100000, false)?;
            integer_range(p, "deltaY", -100000, 100000, false)?;
            if p.get("deltaX").and_then(Value::as_i64).unwrap_or(0) == 0
                && p.get("deltaY").and_then(Value::as_i64).unwrap_or(0) == 0
            {
                return Err(err("At least one scroll delta must be nonzero"));
            }
        }
        "drag" => {
            pointer(p)?;
            boolean(p, "useSystemInput")?;
            coordinate_target(p, true)?;
        }
        "getScreenshot" => window(p)?,
        "requestPermission" | "openPermissionSettings" => {
            if !matches!(
                p.get("permission").and_then(Value::as_str),
                Some("accessibility" | "screenRecording")
            ) {
                return Err(err("Invalid system permission"));
            }
            string(p, "locale", 1)?;
        }
        "applicationIcons" => {
            let Some(paths) = p.get("paths").and_then(Value::as_array) else {
                return Err(err("Expected paths to be an array"));
            };
            if paths.iter().any(|path| !path.is_string()) {
                return Err(err("Expected every icon path to be a string"));
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// Strictly reject keys outside the method's admitted surface. Platform providers may
/// extend values but never silently accept misspelled host-controlled options.
pub fn validate_strict_keys(operation: &CuaOperation) -> Result<(), CuaOperationValidationError> {
    let common: BTreeSet<&str> = [
        "appHandle",
        "windowId",
        "snapshotId",
        "elementId",
        "useSystemInput",
    ]
    .into_iter()
    .collect();
    let allowed: BTreeSet<&str> = match operation.method.as_str() {
        "getCapabilities" | "listApps" | "permissionStatus" => Default::default(),
        "findApps" => ["query"].into_iter().collect(),
        "getApp" => ["selector"].into_iter().collect(),
        "activate" => ["appHandle"].into_iter().collect(),
        "show" => ["appHandle", "windowId"].into_iter().collect(),
        "listWindows" => ["appHandle"].into_iter().collect(),
        "getState" => [
            "appHandle",
            "windowId",
            "includeMenus",
            "details",
            "maxElements",
            "maxDepth",
        ]
        .into_iter()
        .collect(),
        "listActions" | "invoke" => common.clone(),
        "getActionSchema" => ["action"].into_iter().collect(),
        "performAction" => common
            .union(&["action", "argument"].into_iter().collect())
            .copied()
            .collect(),
        "setValue" => common
            .union(&["value"].into_iter().collect())
            .copied()
            .collect(),
        "selectText" => common
            .union(
                &["text", "prefix", "suffix", "selectionType"]
                    .into_iter()
                    .collect(),
            )
            .copied()
            .collect(),
        "typeText" | "paste" => ["appHandle", "windowId", "text", "format"]
            .into_iter()
            .collect(),
        "pressKey" | "sendKeyEvent" => common
            .union(&["key", "direction", "modifiers"].into_iter().collect())
            .copied()
            .collect(),
        "toggleMouse" => common
            .union(&["mouseButton", "direction"].into_iter().collect())
            .copied()
            .collect(),
        "mouseMove" | "click" => common
            .union(
                &[
                    "x",
                    "y",
                    "relative",
                    "mouseButton",
                    "clickCount",
                    "holdMs",
                    "modifiers",
                ]
                .into_iter()
                .collect(),
            )
            .copied()
            .collect(),
        "scroll" => common
            .union(
                &["x", "y", "relative", "deltaX", "deltaY"]
                    .into_iter()
                    .collect(),
            )
            .copied()
            .collect(),
        "drag" => common
            .union(
                &[
                    "fromX",
                    "fromY",
                    "toX",
                    "toY",
                    "relative",
                    "mouseButton",
                    "modifiers",
                ]
                .into_iter()
                .collect(),
            )
            .copied()
            .collect(),
        "getScreenshot" => ["appHandle", "windowId"].into_iter().collect(),
        "requestPermission" | "openPermissionSettings" => {
            ["permission", "locale"].into_iter().collect()
        }
        "applicationIcons" => ["paths"].into_iter().collect(),
        _ => Default::default(),
    };
    for key in operation.params.keys() {
        if !allowed.contains(key.as_str()) {
            return Err(err(format!(
                "Unexpected parameter {key} for {}",
                operation.method
            )));
        }
    }
    validate_operation(operation)
}
