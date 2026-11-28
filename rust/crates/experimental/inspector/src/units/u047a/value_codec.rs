//! Exact wire decoder for Client Runtime results and RemoteObject data.
//!
//! Cross-lane facade: `shared/bridge/messages/runtime/value-codec.ts` is owned by
//! unit u046a in the migration manifest, but that unit landed only the type
//! vocabulary. The Client Console and Runtime command codecs owned by this unit
//! cannot parse without these exact decoders, so they are ported here verbatim.
//! When u046a lands its own copy the integrator should deduplicate to one owner.

use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{
    ClientRuntimeCompletion, ClientRuntimeExceptionDetails,
    ClientRuntimeInternalPropertyDescriptor, ClientRuntimePropertyDescriptor,
    ClientRuntimeRemoteObject, ClientRuntimeResult, RuntimeBackendObjectReference,
    RuntimeCallFrame, RuntimeObjectPreview, RuntimePropertyPreview, RuntimePropertyPreviewType,
    RuntimeRemoteObjectDescriptor, RuntimeRemoteObjectSubtype, RuntimeRemoteObjectType,
    RuntimeStackTrace,
};
use crate::units::u046a::cordis::parse_inspector_object_reference;
use crate::units::u046a::ids::{ClientRemoteObjectHandle, RuntimeScriptKey};
use crate::units::u046a::validation::{ProtocolResult, exact_keys, exact_object};

fn wire_string<'a>(object: &'a Map<String, Value>, key: &str) -> ProtocolResult<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {key} must be a string"))
}

fn optional_string(object: &Map<String, Value>, key: &str) -> ProtocolResult<Option<String>> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .map(str::to_owned)
            .map(Some)
            .ok_or_else(|| format!("inspector protocol: {key} must be a string")),
    }
}

fn optional_boolean(object: &Map<String, Value>, key: &str) -> ProtocolResult<Option<bool>> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("inspector protocol: {key} must be a boolean")),
    }
}

fn remote_type(value: &str) -> Option<RuntimeRemoteObjectType> {
    Some(match value {
        "object" => RuntimeRemoteObjectType::Object,
        "function" => RuntimeRemoteObjectType::Function,
        "undefined" => RuntimeRemoteObjectType::Undefined,
        "string" => RuntimeRemoteObjectType::String,
        "number" => RuntimeRemoteObjectType::Number,
        "boolean" => RuntimeRemoteObjectType::Boolean,
        "symbol" => RuntimeRemoteObjectType::Symbol,
        "bigint" => RuntimeRemoteObjectType::Bigint,
        _ => return None,
    })
}

fn remote_subtype(value: &str) -> Option<RuntimeRemoteObjectSubtype> {
    Some(match value {
        "array" => RuntimeRemoteObjectSubtype::Array,
        "null" => RuntimeRemoteObjectSubtype::Null,
        "node" => RuntimeRemoteObjectSubtype::Node,
        "regexp" => RuntimeRemoteObjectSubtype::Regexp,
        "date" => RuntimeRemoteObjectSubtype::Date,
        "map" => RuntimeRemoteObjectSubtype::Map,
        "set" => RuntimeRemoteObjectSubtype::Set,
        "weakmap" => RuntimeRemoteObjectSubtype::Weakmap,
        "weakset" => RuntimeRemoteObjectSubtype::Weakset,
        "iterator" => RuntimeRemoteObjectSubtype::Iterator,
        "generator" => RuntimeRemoteObjectSubtype::Generator,
        "error" => RuntimeRemoteObjectSubtype::Error,
        "proxy" => RuntimeRemoteObjectSubtype::Proxy,
        "promise" => RuntimeRemoteObjectSubtype::Promise,
        "typedarray" => RuntimeRemoteObjectSubtype::Typedarray,
        "arraybuffer" => RuntimeRemoteObjectSubtype::Arraybuffer,
        "dataview" => RuntimeRemoteObjectSubtype::Dataview,
        "webassemblymemory" => RuntimeRemoteObjectSubtype::Webassemblymemory,
        "wasmvalue" => RuntimeRemoteObjectSubtype::Wasmvalue,
        _ => return None,
    })
}

fn non_negative_safe_integer(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|number| *number <= 9_007_199_254_740_991)
}

/// Parse and rebuild one successful Client Runtime result.
pub fn parse_client_runtime_result(value: &Value) -> ProtocolResult<ClientRuntimeResult> {
    let object = value
        .as_object()
        .filter(|object| object.get("op").is_some_and(Value::is_string))
        .ok_or_else(|| "inspector protocol: Client Runtime result must have an op".to_owned())?;
    let op = object.get("op").and_then(Value::as_str).unwrap_or_default();
    match op {
        "evaluate" | "call-function" | "await-promise" => {
            exact_keys(object, &["op", "completion"], &format!("{op} result"))?;
            let completion =
                parse_completion(object.get("completion").ok_or_else(|| {
                    "inspector protocol: completion must be an object".to_owned()
                })?)?;
            Ok(match op {
                "evaluate" => ClientRuntimeResult::Evaluate { completion },
                "call-function" => ClientRuntimeResult::CallFunction { completion },
                _ => ClientRuntimeResult::AwaitPromise { completion },
            })
        }
        "get-properties" => {
            exact_keys(
                object,
                &["op", "properties", "internalProperties", "exceptionDetails"],
                "get-properties result",
            )?;
            let properties = object
                .get("properties")
                .and_then(Value::as_array)
                .ok_or_else(|| "inspector protocol: properties must be an array".to_owned())?;
            let internal = match object.get("internalProperties") {
                None => None,
                Some(value) => Some(
                    value
                        .as_array()
                        .ok_or_else(|| {
                            "inspector protocol: internalProperties must be an array".to_owned()
                        })?
                        .clone(),
                ),
            };
            Ok(ClientRuntimeResult::GetProperties {
                properties: properties
                    .iter()
                    .map(parse_property_descriptor)
                    .collect::<ProtocolResult<Vec<_>>>()?,
                internal_properties: match internal {
                    None => None,
                    Some(items) => Some(
                        items
                            .iter()
                            .map(parse_internal_property_descriptor)
                            .collect::<ProtocolResult<Vec<_>>>()?,
                    ),
                },
                exception_details: match object.get("exceptionDetails") {
                    None => None,
                    Some(details) => Some(parse_client_runtime_exception_details(details)?),
                },
            })
        }
        "release-object" | "release-object-group" => {
            exact_keys(object, &["op"], &format!("{op} result"))?;
            Ok(if op == "release-object" {
                ClientRuntimeResult::ReleaseObject
            } else {
                ClientRuntimeResult::ReleaseObjectGroup
            })
        }
        "global-lexical-scope-names" => {
            exact_keys(
                object,
                &["op", "names"],
                "global-lexical-scope-names result",
            )?;
            let names = object
                .get("names")
                .and_then(Value::as_array)
                .filter(|names| names.iter().all(Value::is_string))
                .ok_or_else(|| {
                    "inspector protocol: lexical scope names must be strings".to_owned()
                })?;
            Ok(ClientRuntimeResult::GlobalLexicalScopeNames {
                names: names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect(),
            })
        }
        other => Err(format!(
            "inspector protocol: unknown Client Runtime result {}",
            Value::String(other.to_owned())
        )),
    }
}

fn parse_completion(value: &Value) -> ProtocolResult<ClientRuntimeCompletion> {
    let record = exact_object(
        value,
        &["result", "exceptionDetails"],
        "Client Runtime completion",
    )?;
    let result = record.get("result").ok_or_else(|| {
        "inspector protocol: Client Runtime completion must be an object".to_owned()
    })?;
    Ok(ClientRuntimeCompletion {
        result: parse_client_runtime_remote_object(result)?,
        exception_details: match record.get("exceptionDetails") {
            None => None,
            Some(details) => Some(parse_client_runtime_exception_details(details)?),
        },
    })
}

/// Decode one Client Runtime object carrying an optional session-local handle.
pub fn parse_client_runtime_remote_object(
    value: &Value,
) -> ProtocolResult<ClientRuntimeRemoteObject> {
    let record = exact_object(
        value,
        &["descriptor", "object", "semanticReference"],
        "Client Runtime object",
    )?;
    let descriptor_value = record.get("descriptor").ok_or_else(|| {
        "inspector protocol: Runtime object descriptor must be an object".to_owned()
    })?;
    let descriptor = parse_remote_object_descriptor(descriptor_value)?;
    let object = match record.get("object") {
        None => None,
        Some(value) => {
            let reference = exact_object(value, &["handle"], "Client Runtime object reference")?;
            Some(RuntimeBackendObjectReference {
                handle: ClientRemoteObjectHandle::new(wire_string(reference, "handle")?)
                    .map_err(|error| error)?,
            })
        }
    };
    let remote = ClientRuntimeRemoteObject {
        descriptor,
        object,
        semantic_reference: match record.get("semanticReference") {
            None => None,
            Some(reference) => Some(parse_inspector_object_reference(reference)?),
        },
    };
    validate_remote_object(&remote)?;
    Ok(remote)
}

fn parse_remote_object_descriptor(value: &Value) -> ProtocolResult<RuntimeRemoteObjectDescriptor> {
    let record = exact_object(
        value,
        &[
            "type",
            "subtype",
            "className",
            "value",
            "unserializableValue",
            "description",
            "preview",
        ],
        "Runtime object descriptor",
    )?;
    let kind = record
        .get("type")
        .and_then(Value::as_str)
        .and_then(remote_type)
        .ok_or_else(|| "inspector protocol: invalid Client RemoteObject type".to_owned())?;
    let subtype =
        match record.get("subtype") {
            None => None,
            Some(value) => Some(value.as_str().and_then(remote_subtype).ok_or_else(|| {
                "inspector protocol: invalid Client RemoteObject subtype".to_owned()
            })?),
        };
    if let Some(payload) = record.get("value") {
        // serde_json values are lossless JSON data by construction.
        let _ = payload;
    }
    Ok(RuntimeRemoteObjectDescriptor {
        kind,
        subtype,
        class_name: optional_string(record, "className")?,
        value: record.get("value").cloned(),
        unserializable_value: optional_string(record, "unserializableValue")?,
        description: optional_string(record, "description")?,
        preview: match record.get("preview") {
            None => None,
            Some(preview) => Some(parse_object_preview(preview)?),
        },
    })
}

fn parse_object_preview(value: &Value) -> ProtocolResult<RuntimeObjectPreview> {
    let record = exact_object(
        value,
        &["type", "subtype", "description", "overflow", "properties"],
        "object preview",
    )?;
    let kind = record
        .get("type")
        .and_then(Value::as_str)
        .and_then(remote_type);
    let subtype: Option<Option<RuntimeRemoteObjectSubtype>> = match record.get("subtype") {
        None => Some(None),
        Some(value) => match value.as_str().and_then(remote_subtype) {
            Some(parsed) => Some(Some(parsed)),
            None => None,
        },
    };
    let overflow = record.get("overflow").and_then(Value::as_bool);
    let properties = record.get("properties").and_then(Value::as_array);
    let (Some(kind), Some(subtype), Some(overflow), Some(properties)) =
        (kind, subtype, overflow, properties)
    else {
        return Err("inspector protocol: invalid object preview".to_owned());
    };
    Ok(RuntimeObjectPreview {
        kind,
        subtype,
        description: optional_string(record, "description")?,
        overflow,
        properties: properties
            .iter()
            .map(parse_property_preview)
            .collect::<ProtocolResult<Vec<_>>>()?,
    })
}

fn parse_property_preview(value: &Value) -> ProtocolResult<RuntimePropertyPreview> {
    let record = exact_object(
        value,
        &["name", "type", "value", "valuePreview", "subtype"],
        "property preview",
    )?;
    let name = record.get("name").and_then(Value::as_str);
    let kind_text = record.get("type").and_then(Value::as_str);
    let subtype_valid = match record.get("subtype") {
        None => true,
        Some(value) => value
            .as_str()
            .is_some_and(|text| remote_subtype(text).is_some()),
    };
    let (Some(name), Some(kind_text)) = (name, kind_text) else {
        return Err("inspector protocol: invalid property preview".to_owned());
    };
    if !subtype_valid {
        return Err("inspector protocol: invalid property preview".to_owned());
    }
    let kind = if kind_text == "accessor" {
        RuntimePropertyPreviewType::Accessor
    } else {
        match remote_type(kind_text) {
            Some(RuntimeRemoteObjectType::Object) => RuntimePropertyPreviewType::Object,
            Some(RuntimeRemoteObjectType::Function) => RuntimePropertyPreviewType::Function,
            Some(RuntimeRemoteObjectType::Undefined) => RuntimePropertyPreviewType::Undefined,
            Some(RuntimeRemoteObjectType::String) => RuntimePropertyPreviewType::String,
            Some(RuntimeRemoteObjectType::Number) => RuntimePropertyPreviewType::Number,
            Some(RuntimeRemoteObjectType::Boolean) => RuntimePropertyPreviewType::Boolean,
            Some(RuntimeRemoteObjectType::Symbol) => RuntimePropertyPreviewType::Symbol,
            Some(RuntimeRemoteObjectType::Bigint) => RuntimePropertyPreviewType::Bigint,
            None => return Err("inspector protocol: invalid property preview".to_owned()),
        }
    };
    Ok(RuntimePropertyPreview {
        name: name.to_owned(),
        kind,
        value: optional_string(record, "value")?,
        value_preview: match record.get("valuePreview") {
            None => None,
            Some(preview) => Some(Box::new(parse_object_preview(preview)?)),
        },
        subtype: match record.get("subtype") {
            None => None,
            Some(value) => value.as_str().and_then(remote_subtype),
        },
    })
}

fn parse_property_descriptor(value: &Value) -> ProtocolResult<ClientRuntimePropertyDescriptor> {
    let record = exact_object(
        value,
        &[
            "name",
            "value",
            "writable",
            "get",
            "set",
            "configurable",
            "enumerable",
            "wasThrown",
            "isOwn",
            "symbol",
        ],
        "property descriptor",
    )?;
    let name = record.get("name").and_then(Value::as_str);
    let configurable = record.get("configurable").and_then(Value::as_bool);
    let enumerable = record.get("enumerable").and_then(Value::as_bool);
    let (Some(name), Some(configurable), Some(enumerable)) = (name, configurable, enumerable)
    else {
        return Err("inspector protocol: invalid property descriptor".to_owned());
    };
    let data_descriptor = record.get("value").is_some() || record.get("writable").is_some();
    let accessor_descriptor = record.get("get").is_some() || record.get("set").is_some();
    if data_descriptor && accessor_descriptor {
        return Err(
            "inspector protocol: property descriptor mixes data and accessor fields".to_owned(),
        );
    }
    Ok(ClientRuntimePropertyDescriptor {
        name: name.to_owned(),
        value: match record.get("value") {
            None => None,
            Some(value) => Some(parse_client_runtime_remote_object(value)?),
        },
        writable: optional_boolean(record, "writable")?,
        get: match record.get("get") {
            None => None,
            Some(value) => Some(parse_client_runtime_remote_object(value)?),
        },
        set: match record.get("set") {
            None => None,
            Some(value) => Some(parse_client_runtime_remote_object(value)?),
        },
        configurable,
        enumerable,
        was_thrown: optional_boolean(record, "wasThrown")?,
        is_own: optional_boolean(record, "isOwn")?,
        symbol: match record.get("symbol") {
            None => None,
            Some(value) => Some(parse_client_runtime_remote_object(value)?),
        },
    })
}

fn parse_internal_property_descriptor(
    value: &Value,
) -> ProtocolResult<ClientRuntimeInternalPropertyDescriptor> {
    let record = exact_object(value, &["name", "value"], "internal property descriptor")?;
    let Some(name) = record.get("name").and_then(Value::as_str) else {
        return Err("inspector protocol: invalid internal property descriptor".to_owned());
    };
    Ok(ClientRuntimeInternalPropertyDescriptor {
        name: name.to_owned(),
        value: match record.get("value") {
            None => None,
            Some(value) => Some(parse_client_runtime_remote_object(value)?),
        },
    })
}

/// Decode Client exception details used by command results and events.
pub fn parse_client_runtime_exception_details(
    value: &Value,
) -> ProtocolResult<ClientRuntimeExceptionDetails> {
    let record = exact_object(
        value,
        &[
            "text",
            "lineNumber",
            "columnNumber",
            "url",
            "stackTrace",
            "exception",
        ],
        "exception details",
    )?;
    let text = record.get("text").and_then(Value::as_str);
    let line = record.get("lineNumber").and_then(non_negative_safe_integer);
    let column = record
        .get("columnNumber")
        .and_then(non_negative_safe_integer);
    let (Some(text), Some(line_number), Some(column_number)) = (text, line, column) else {
        return Err("inspector protocol: invalid exception details".to_owned());
    };
    Ok(ClientRuntimeExceptionDetails {
        text: text.to_owned(),
        line_number,
        column_number,
        url: optional_string(record, "url")?,
        stack_trace: match record.get("stackTrace") {
            None => None,
            Some(trace) => Some(parse_client_runtime_stack_trace(trace)?),
        },
        exception: match record.get("exception") {
            None => None,
            Some(exception) => Some(parse_client_runtime_remote_object(exception)?),
        },
    })
}

/// Decode a stack trace carried by a Client Runtime or Console frame.
pub fn parse_client_runtime_stack_trace(value: &Value) -> ProtocolResult<RuntimeStackTrace> {
    let record = exact_object(
        value,
        &["description", "callFrames", "parent"],
        "stack trace",
    )?;
    let frames = record
        .get("callFrames")
        .and_then(Value::as_array)
        .ok_or_else(|| "inspector protocol: stack callFrames must be an array".to_owned())?;
    Ok(RuntimeStackTrace {
        description: optional_string(record, "description")?,
        call_frames: frames
            .iter()
            .map(parse_call_frame)
            .collect::<ProtocolResult<Vec<_>>>()?,
        parent: match record.get("parent") {
            None => None,
            Some(parent) => Some(Box::new(parse_client_runtime_stack_trace(parent)?)),
        },
    })
}

fn parse_call_frame(value: &Value) -> ProtocolResult<RuntimeCallFrame> {
    let record = exact_object(
        value,
        &[
            "functionName",
            "scriptKey",
            "url",
            "lineNumber",
            "columnNumber",
        ],
        "stack call frame",
    )?;
    let function_name = record.get("functionName").and_then(Value::as_str);
    let url = record.get("url").and_then(Value::as_str);
    let line = record.get("lineNumber").and_then(non_negative_safe_integer);
    let column = record
        .get("columnNumber")
        .and_then(non_negative_safe_integer);
    let (Some(function_name), Some(url), Some(line_number), Some(column_number)) =
        (function_name, url, line, column)
    else {
        return Err("inspector protocol: invalid stack call frame".to_owned());
    };
    Ok(RuntimeCallFrame {
        function_name: function_name.to_owned(),
        script_key: match record.get("scriptKey") {
            None => None,
            Some(value) => {
                Some(
                    RuntimeScriptKey::new(value.as_str().ok_or_else(|| {
                        "inspector protocol: scriptKey must be a string".to_owned()
                    })?)
                    .map_err(|error| error)?,
                )
            }
        },
        url: url.to_owned(),
        line_number,
        column_number,
    })
}

fn validate_remote_object(value: &ClientRuntimeRemoteObject) -> ProtocolResult<()> {
    if value.semantic_reference.is_some() && value.object.is_none() {
        return Err(
            "inspector protocol: semanticReference requires a retained Client object".to_owned(),
        );
    }
    let descriptor = &value.descriptor;
    if descriptor.subtype.is_some() && descriptor.kind != RuntimeRemoteObjectType::Object {
        return Err("inspector protocol: only object RemoteObjects may have a subtype".to_owned());
    }
    if descriptor.preview.is_some() && descriptor.kind != RuntimeRemoteObjectType::Object {
        return Err("inspector protocol: only object RemoteObjects may have a preview".to_owned());
    }
    let has_value = descriptor.value.is_some();
    let has_unserializable = descriptor.unserializable_value.is_some();
    let has_object = value.object.is_some();
    match descriptor.kind {
        RuntimeRemoteObjectType::Undefined => require_representations(
            "undefined",
            has_value,
            has_unserializable,
            has_object,
            false,
            false,
            false,
        ),
        RuntimeRemoteObjectType::String => require_representations(
            "string",
            descriptor.value.as_ref().is_some_and(Value::is_string),
            has_unserializable,
            has_object,
            true,
            false,
            false,
        ),
        RuntimeRemoteObjectType::Boolean => require_representations(
            "boolean",
            descriptor.value.as_ref().is_some_and(Value::is_boolean),
            has_unserializable,
            has_object,
            true,
            false,
            false,
        ),
        RuntimeRemoteObjectType::Number => {
            let finite = descriptor
                .value
                .as_ref()
                .and_then(Value::as_f64)
                .is_some_and(|number| number.is_finite() && number != -0.0_f64)
                || descriptor
                    .value
                    .as_ref()
                    .and_then(Value::as_f64)
                    .is_some_and(|number| {
                        number.is_finite() && number == 0.0 && number.is_sign_positive()
                    });
            let special = matches!(
                descriptor.unserializable_value.as_deref(),
                Some("NaN" | "Infinity" | "-Infinity" | "-0")
            );
            if has_object || finite == special {
                return Err(
                    "inspector protocol: invalid number RemoteObject representation".to_owned(),
                );
            }
            Ok(())
        }
        RuntimeRemoteObjectType::Bigint => {
            let valid = descriptor
                .unserializable_value
                .as_deref()
                .is_some_and(is_bigint_literal);
            if has_value || has_object || !valid {
                return Err(
                    "inspector protocol: invalid bigint RemoteObject representation".to_owned(),
                );
            }
            Ok(())
        }
        RuntimeRemoteObjectType::Symbol => require_representations(
            "symbol",
            has_value,
            has_unserializable,
            has_object,
            false,
            false,
            true,
        ),
        RuntimeRemoteObjectType::Function => require_representations(
            "function",
            has_value,
            has_unserializable,
            has_object,
            false,
            false,
            true,
        ),
        RuntimeRemoteObjectType::Object => {
            if descriptor.subtype == Some(RuntimeRemoteObjectSubtype::Null) {
                if descriptor.value != Some(Value::Null) || has_object || has_unserializable {
                    return Err(
                        "inspector protocol: invalid null RemoteObject representation".to_owned(),
                    );
                }
                return Ok(());
            }
            if has_unserializable || has_value == has_object {
                return Err(
                    "inspector protocol: object RemoteObject needs exactly one value or backend object"
                        .to_owned(),
                );
            }
            Ok(())
        }
    }
}

fn is_bigint_literal(value: &str) -> bool {
    let digits = value.strip_suffix('n').unwrap_or("");
    if digits.is_empty() {
        return false;
    }
    let unsigned = digits.strip_prefix('-').unwrap_or(digits);
    if unsigned.is_empty() || !unsigned.chars().all(|character| character.is_ascii_digit()) {
        return false;
    }
    unsigned == "0" || !unsigned.starts_with('0')
}

fn require_representations(
    kind: &str,
    has_value: bool,
    has_unserializable: bool,
    has_object: bool,
    expected_value: bool,
    expected_unserializable: bool,
    expected_object: bool,
) -> ProtocolResult<()> {
    if has_value != expected_value
        || has_unserializable != expected_unserializable
        || has_object != expected_object
    {
        return Err(format!(
            "inspector protocol: invalid {kind} RemoteObject representation"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_plain_string_remote_object() {
        let object = parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "string", "value": "hello" }
        }))
        .unwrap();
        assert_eq!(object.descriptor.kind, RuntimeRemoteObjectType::String);
        assert_eq!(object.descriptor.value, Some(json!("hello")));
    }

    #[test]
    fn rejects_semantic_reference_without_object() {
        let error = parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "object" },
            "semanticReference": { "registryId": "r", "handle": "h" }
        }))
        .unwrap_err();
        assert_eq!(
            error,
            "inspector protocol: semanticReference requires a retained Client object"
        );
    }

    #[test]
    fn validates_number_representations() {
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "number", "value": 1.5 }
        }))
        .unwrap();
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "number", "unserializableValue": "NaN" }
        }))
        .unwrap();
        // A finite number cannot also carry an unserializable representation.
        assert!(
            parse_client_runtime_remote_object(&json!({
                "descriptor": { "type": "number", "value": 1, "unserializableValue": "NaN" }
            }))
            .is_err()
        );
    }

    #[test]
    fn validates_bigint_literal_shape() {
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "bigint", "unserializableValue": "-42n" }
        }))
        .unwrap();
        assert!(
            parse_client_runtime_remote_object(&json!({
                "descriptor": { "type": "bigint", "unserializableValue": "042n" }
            }))
            .is_err()
        );
    }

    #[test]
    fn object_requires_exactly_one_representation() {
        // A by-value object (any JSON value, including null) without a handle is valid.
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "object", "value": null },
        }))
        .unwrap();
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "object", "subtype": "null", "value": null }
        }))
        .unwrap();
        parse_client_runtime_remote_object(&json!({
            "descriptor": { "type": "object" },
            "object": { "handle": "h1" }
        }))
        .unwrap();
        // Neither value nor object: invalid.
        assert!(
            parse_client_runtime_remote_object(&json!({
                "descriptor": { "type": "object" }
            }))
            .is_err()
        );
        // Both value and object: invalid.
        assert!(
            parse_client_runtime_remote_object(&json!({
                "descriptor": { "type": "object", "value": {} },
                "object": { "handle": "h1" }
            }))
            .is_err()
        );
    }

    #[test]
    fn parses_exception_details_with_stack() {
        let details = parse_client_runtime_exception_details(&json!({
            "text": "ReferenceError",
            "lineNumber": 1,
            "columnNumber": 2,
            "stackTrace": {
                "callFrames": [{
                    "functionName": "f",
                    "url": "https://example.test/x.js",
                    "lineNumber": 1,
                    "columnNumber": 2
                }]
            }
        }))
        .unwrap();
        assert_eq!(details.text, "ReferenceError");
        assert_eq!(details.stack_trace.unwrap().call_frames.len(), 1);
    }

    #[test]
    fn rejects_negative_line_numbers() {
        assert!(
            parse_client_runtime_exception_details(&json!({
                "text": "x",
                "lineNumber": -1,
                "columnNumber": 0
            }))
            .is_err()
        );
    }

    #[test]
    fn parses_evaluate_result_completion() {
        let result = parse_client_runtime_result(&json!({
            "op": "evaluate",
            "completion": {
                "result": { "descriptor": { "type": "undefined" } }
            }
        }))
        .unwrap();
        assert!(matches!(result, ClientRuntimeResult::Evaluate { .. }));
    }

    #[test]
    fn rejects_mixed_data_and_accessor_descriptor() {
        let error = parse_client_runtime_result(&json!({
            "op": "get-properties",
            "properties": [{
                "name": "x",
                "configurable": true,
                "enumerable": true,
                "value": { "descriptor": { "type": "undefined" } },
                "get": { "descriptor": { "type": "function" }, "object": { "handle": "g" } }
            }]
        }))
        .unwrap_err();
        assert_eq!(
            error,
            "inspector protocol: property descriptor mixes data and accessor fields"
        );
    }

    #[test]
    fn rejects_unknown_fields() {
        assert!(
            parse_client_runtime_remote_object(&json!({
                "descriptor": { "type": "string", "value": "x", "extra": 1 }
            }))
            .unwrap_err()
            .contains("has unknown field")
        );
    }
}
