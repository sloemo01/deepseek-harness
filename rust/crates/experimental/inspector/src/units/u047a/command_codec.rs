//! Exact wire decoder for Client Runtime commands.
//!
//! Port of `shared/bridge/messages/runtime/command-codec.ts`. Commands enter the
//! Client realm only after exact-key validation and rebuild into the closed
//! [`ClientRuntimeCommand`] union owned by u046a.

use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{
    ClientRuntimeCommand, RuntimeAwaitPromiseRequest, RuntimeCallArgument,
    RuntimeCallFunctionRequest, RuntimeEvaluateRequest, RuntimeGetPropertiesRequest,
};
use crate::units::u046a::ids::ClientRemoteObjectHandle;
use crate::units::u046a::validation::{ProtocolResult, exact_keys};

fn require_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    label: &str,
) -> ProtocolResult<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {label} must be a string"))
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

fn optional_non_negative_number(
    object: &Map<String, Value>,
    key: &str,
) -> ProtocolResult<Option<f64>> {
    match object.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite() && *number >= 0.0)
            .map(Some)
            .ok_or_else(|| {
                format!("inspector protocol: {key} must be a non-negative finite number")
            }),
    }
}

fn wire_handle(object: &Map<String, Value>, key: &str) -> ProtocolResult<ClientRemoteObjectHandle> {
    let text = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {key} must be a string"))?;
    ClientRemoteObjectHandle::new(text)
}

/// Parse and rebuild one Runtime command before it enters the Client realm.
pub fn parse_client_runtime_command(value: &Value) -> ProtocolResult<ClientRuntimeCommand> {
    let object = value
        .as_object()
        .filter(|object| object.get("op").is_some_and(Value::is_string))
        .ok_or_else(|| "inspector protocol: Client Runtime command must have an op".to_owned())?;
    let op = object.get("op").and_then(Value::as_str).unwrap_or_default();
    match op {
        "evaluate" => {
            exact_keys(
                object,
                &[
                    "op",
                    "expression",
                    "objectGroup",
                    "includeCommandLineAPI",
                    "silent",
                    "returnByValue",
                    "generatePreview",
                    "userGesture",
                    "awaitPromise",
                    "disableBreaks",
                    "replMode",
                    "allowUnsafeEvalBlockedByCSP",
                    "timeoutMs",
                ],
                "evaluate command",
            )?;
            if object
                .get("expression")
                .is_none_or(|value| !value.is_string())
            {
                return Err("inspector protocol: evaluate expression must be a string".to_owned());
            }
            Ok(ClientRuntimeCommand::Evaluate {
                request: RuntimeEvaluateRequest {
                    expression: require_string(object, "expression", "evaluate expression")?
                        .to_owned(),
                    context: None,
                    object_group: optional_string(object, "objectGroup")?,
                    include_command_line_api: optional_boolean(object, "includeCommandLineAPI")?,
                    silent: optional_boolean(object, "silent")?,
                    return_by_value: optional_boolean(object, "returnByValue")?,
                    generate_preview: optional_boolean(object, "generatePreview")?,
                    user_gesture: optional_boolean(object, "userGesture")?,
                    await_promise: optional_boolean(object, "awaitPromise")?,
                    disable_breaks: optional_boolean(object, "disableBreaks")?,
                    repl_mode: optional_boolean(object, "replMode")?,
                    allow_unsafe_eval_blocked_by_csp: optional_boolean(
                        object,
                        "allowUnsafeEvalBlockedByCSP",
                    )?,
                    throw_on_side_effect: None,
                    serialization_options: None,
                    timeout_ms: optional_non_negative_number(object, "timeoutMs")?,
                },
            })
        }
        "get-properties" => {
            exact_keys(
                object,
                &[
                    "op",
                    "handle",
                    "ownProperties",
                    "accessorPropertiesOnly",
                    "generatePreview",
                    "nonIndexedPropertiesOnly",
                ],
                "get-properties command",
            )?;
            Ok(ClientRuntimeCommand::GetProperties {
                request: RuntimeGetPropertiesRequest {
                    handle: wire_handle(object, "handle")?,
                    own_properties: optional_boolean(object, "ownProperties")?,
                    accessor_properties_only: optional_boolean(object, "accessorPropertiesOnly")?,
                    generate_preview: optional_boolean(object, "generatePreview")?,
                    non_indexed_properties_only: optional_boolean(
                        object,
                        "nonIndexedPropertiesOnly",
                    )?,
                },
            })
        }
        "call-function" => parse_call_function(object),
        "await-promise" => {
            exact_keys(
                object,
                &["op", "promise", "returnByValue", "generatePreview"],
                "await-promise command",
            )?;
            Ok(ClientRuntimeCommand::AwaitPromise {
                request: RuntimeAwaitPromiseRequest {
                    promise: wire_handle(object, "promise")?,
                    return_by_value: optional_boolean(object, "returnByValue")?,
                    generate_preview: optional_boolean(object, "generatePreview")?,
                },
            })
        }
        "release-object" => {
            exact_keys(object, &["op", "handle"], "release-object command")?;
            Ok(ClientRuntimeCommand::ReleaseObject {
                handle: wire_handle(object, "handle")?,
            })
        }
        "release-object-group" => {
            exact_keys(
                object,
                &["op", "objectGroup"],
                "release-object-group command",
            )?;
            if object
                .get("objectGroup")
                .is_none_or(|value| !value.is_string())
            {
                return Err("inspector protocol: objectGroup must be a string".to_owned());
            }
            Ok(ClientRuntimeCommand::ReleaseObjectGroup {
                object_group: require_string(object, "objectGroup", "objectGroup")?.to_owned(),
            })
        }
        "global-lexical-scope-names" => {
            exact_keys(object, &["op"], "global-lexical-scope-names command")?;
            Ok(ClientRuntimeCommand::GlobalLexicalScopeNames)
        }
        other => Err(format!(
            "inspector protocol: unknown Client Runtime command {}",
            Value::String(other.to_owned())
        )),
    }
}

fn parse_call_function(object: &Map<String, Value>) -> ProtocolResult<ClientRuntimeCommand> {
    exact_keys(
        object,
        &[
            "op",
            "functionDeclaration",
            "receiver",
            "arguments",
            "objectGroup",
            "silent",
            "returnByValue",
            "generatePreview",
            "userGesture",
            "awaitPromise",
        ],
        "call-function command",
    )?;
    if object
        .get("functionDeclaration")
        .is_none_or(|value| !value.is_string())
    {
        return Err("inspector protocol: functionDeclaration must be a string".to_owned());
    }
    let arguments = match object.get("arguments") {
        None => None,
        Some(value) => {
            let items = value
                .as_array()
                .ok_or_else(|| "inspector protocol: call arguments must be an array".to_owned())?;
            Some(
                items
                    .iter()
                    .map(parse_call_argument)
                    .collect::<ProtocolResult<Vec<_>>>()?,
            )
        }
    };
    Ok(ClientRuntimeCommand::CallFunction {
        request: RuntimeCallFunctionRequest {
            function_declaration: require_string(
                object,
                "functionDeclaration",
                "functionDeclaration",
            )?
            .to_owned(),
            context: None,
            receiver: match object.get("receiver") {
                None => None,
                Some(_) => Some(wire_handle(object, "receiver")?),
            },
            arguments,
            object_group: optional_string(object, "objectGroup")?,
            silent: optional_boolean(object, "silent")?,
            return_by_value: optional_boolean(object, "returnByValue")?,
            generate_preview: optional_boolean(object, "generatePreview")?,
            user_gesture: optional_boolean(object, "userGesture")?,
            await_promise: optional_boolean(object, "awaitPromise")?,
            throw_on_side_effect: None,
            serialization_options: None,
        },
    })
}

fn parse_call_argument(
    value: &Value,
) -> ProtocolResult<RuntimeCallArgument<ClientRemoteObjectHandle>> {
    let object = value
        .as_object()
        .filter(|object| object.get("kind").is_some_and(Value::is_string))
        .ok_or_else(|| "inspector protocol: invalid Client Runtime call argument".to_owned())?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "value" => {
            exact_keys(object, &["kind", "value"], "value call argument")?;
            let payload = object
                .get("value")
                .ok_or_else(|| "inspector protocol: call argument value must be JSON".to_owned())?;
            // serde_json values are lossless JSON data by construction.
            Ok(RuntimeCallArgument::Value {
                value: payload.clone(),
            })
        }
        "unserializable" => {
            exact_keys(object, &["kind", "value"], "unserializable call argument")?;
            if object.get("value").is_none_or(|value| !value.is_string()) {
                return Err(
                    "inspector protocol: unserializable argument must be a string".to_owned(),
                );
            }
            Ok(RuntimeCallArgument::Unserializable {
                value: require_string(object, "value", "unserializable argument")?.to_owned(),
            })
        }
        "object" => {
            exact_keys(object, &["kind", "handle"], "object call argument")?;
            Ok(RuntimeCallArgument::Object {
                handle: wire_handle(object, "handle")?,
            })
        }
        "undefined" => {
            exact_keys(object, &["kind"], "undefined call argument")?;
            Ok(RuntimeCallArgument::Undefined)
        }
        other => Err(format!(
            "inspector protocol: unknown call argument {}",
            Value::String(other.to_owned())
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_evaluate_with_all_options() {
        let command = parse_client_runtime_command(&json!({
            "op": "evaluate",
            "expression": "1 + 1",
            "objectGroup": "console",
            "returnByValue": true,
            "awaitPromise": true,
            "timeoutMs": 100
        }))
        .unwrap();
        let ClientRuntimeCommand::Evaluate { request } = command else {
            panic!("expected evaluate command");
        };
        assert_eq!(request.expression, "1 + 1");
        assert_eq!(request.object_group.as_deref(), Some("console"));
        assert_eq!(request.return_by_value, Some(true));
        assert_eq!(request.timeout_ms, Some(100.0));
    }

    #[test]
    fn rejects_unknown_evaluate_fields() {
        let error = parse_client_runtime_command(&json!({
            "op": "evaluate",
            "expression": "1",
            "throwOnSideEffect": true
        }))
        .unwrap_err();
        assert!(error.contains("evaluate command has unknown field \"throwOnSideEffect\""));
    }

    #[test]
    fn rejects_non_string_expression() {
        assert_eq!(
            parse_client_runtime_command(&json!({ "op": "evaluate", "expression": 1 }))
                .unwrap_err(),
            "inspector protocol: evaluate expression must be a string"
        );
    }

    #[test]
    fn parses_call_function_arguments() {
        let command = parse_client_runtime_command(&json!({
            "op": "call-function",
            "functionDeclaration": "function f() { return 1 }",
            "arguments": [
                { "kind": "value", "value": 42 },
                { "kind": "unserializable", "value": "NaN" },
                { "kind": "object", "handle": "h1" },
                { "kind": "undefined" }
            ]
        }))
        .unwrap();
        let ClientRuntimeCommand::CallFunction { request } = command else {
            panic!("expected call-function command");
        };
        let arguments = request.arguments.unwrap();
        assert_eq!(arguments.len(), 4);
        assert!(matches!(arguments[3], RuntimeCallArgument::Undefined));
    }

    #[test]
    fn rejects_unknown_argument_kind() {
        let error = parse_client_runtime_command(&json!({
            "op": "call-function",
            "functionDeclaration": "f",
            "arguments": [{ "kind": "bogus" }]
        }))
        .unwrap_err();
        assert_eq!(error, "inspector protocol: unknown call argument \"bogus\"");
    }

    #[test]
    fn rejects_unknown_command_op() {
        assert_eq!(
            parse_client_runtime_command(&json!({ "op": "explode" })).unwrap_err(),
            "inspector protocol: unknown Client Runtime command \"explode\""
        );
        assert_eq!(
            parse_client_runtime_command(&json!({})).unwrap_err(),
            "inspector protocol: Client Runtime command must have an op"
        );
    }

    #[test]
    fn validates_release_and_lexical_commands() {
        let release = parse_client_runtime_command(&json!({
            "op": "release-object",
            "handle": "abc"
        }))
        .unwrap();
        assert!(matches!(
            release,
            ClientRuntimeCommand::ReleaseObject { .. }
        ));
        let lexical = parse_client_runtime_command(&json!({
            "op": "global-lexical-scope-names"
        }))
        .unwrap();
        assert!(matches!(
            lexical,
            ClientRuntimeCommand::GlobalLexicalScopeNames
        ));
    }

    #[test]
    fn roundtrips_through_wire_json() {
        let command = parse_client_runtime_command(&json!({
            "op": "await-promise",
            "promise": "p1",
            "returnByValue": false
        }))
        .unwrap();
        let encoded = dsh_prelude::serde_json::to_value(&command).unwrap();
        let reparsed = parse_client_runtime_command(&encoded).unwrap();
        assert_eq!(command, reparsed);
    }
}
