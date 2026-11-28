//! Validation and normalization of CDP Runtime parameters routed across realms.

use dsh_prelude::serde_json::{Map, Value};

use super::realm::{
    RuntimeAwaitPromiseRequest, RuntimeCallFunctionRequest, RuntimeEvaluateRequest,
    RuntimeGetPropertiesRequest,
};

/// Numeric or globally unique selector for one execution context.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CdpExecutionContextSelector {
    pub context_id: Option<i64>,
    pub execution_context_id: Option<i64>,
    pub unique_context_id: Option<String>,
}

/// Validated `Runtime.evaluate` parameters and their routing selector.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedEvaluate {
    pub selector: CdpExecutionContextSelector,
    pub request: RuntimeEvaluateRequest,
}

/// Client-independent call argument before object ids are routed.
#[derive(Clone, Debug, PartialEq)]
pub enum CdpCallArgument {
    Value { value: Value },
    Unserializable { value: String },
    Object { object_id: String },
    Undefined,
}

/// Validated `Runtime.callFunctionOn` parameters before object-id routing.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCallFunction {
    pub selector: CdpExecutionContextSelector,
    pub object_id: Option<String>,
    pub arguments: Vec<CdpCallArgument>,
    pub request: RuntimeCallFunctionRequest,
}

type ParseResult<T> = Result<T, String>;

fn exact_keys(object: &Map<String, Value>, keys: &[&str], label: &str) -> ParseResult<()> {
    for key in object.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(format!(
                "inspector protocol: {label} has unknown field {}",
                Value::String(key.clone())
            ));
        }
    }
    Ok(())
}

fn optional_string(object: &Map<String, Value>, key: &str) -> ParseResult<Option<String>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        _ => Err(format!("inspector protocol: {key} must be a string")),
    }
}

fn optional_boolean(object: &Map<String, Value>, key: &str) -> ParseResult<Option<bool>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        _ => Err(format!("inspector protocol: {key} must be a boolean")),
    }
}

fn optional_json_object(
    object: &Map<String, Value>,
    key: &str,
) -> ParseResult<Option<Map<String, Value>>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Object(value)) => Ok(Some(value.clone())),
        _ => Err(format!("Runtime {key} must be a JSON object")),
    }
}

fn finite_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// Parse realm-routed `Runtime.evaluate` parameters.
pub fn parse_evaluate(params: &Map<String, Value>) -> ParseResult<ParsedEvaluate> {
    exact_keys(
        params,
        &[
            "expression",
            "objectGroup",
            "includeCommandLineAPI",
            "silent",
            "contextId",
            "returnByValue",
            "generatePreview",
            "userGesture",
            "awaitPromise",
            "throwOnSideEffect",
            "timeout",
            "disableBreaks",
            "replMode",
            "allowUnsafeEvalBlockedByCSP",
            "uniqueContextId",
            "serializationOptions",
        ],
        "Runtime.evaluate params",
    )?;
    let expression = params
        .get("expression")
        .and_then(Value::as_str)
        .ok_or_else(|| "Runtime.evaluate expression must be a string".to_owned())?
        .to_owned();
    let selector = parse_context_selector(params, ContextNumericKey::ContextId)?;
    let timeout = match params.get("timeout") {
        None => None,
        Some(value) => {
            let number = finite_number(value)
                .filter(|number| *number >= 0.0)
                .ok_or_else(|| {
                    "Runtime.evaluate timeout must be a non-negative finite number".to_owned()
                })?;
            Some(number)
        }
    };
    Ok(ParsedEvaluate {
        selector,
        request: RuntimeEvaluateRequest {
            expression,
            object_group: optional_string(params, "objectGroup")?,
            include_command_line_api: optional_boolean(params, "includeCommandLineAPI")?,
            silent: optional_boolean(params, "silent")?,
            return_by_value: optional_boolean(params, "returnByValue")?,
            generate_preview: optional_boolean(params, "generatePreview")?,
            user_gesture: optional_boolean(params, "userGesture")?,
            await_promise: optional_boolean(params, "awaitPromise")?,
            disable_breaks: optional_boolean(params, "disableBreaks")?,
            repl_mode: optional_boolean(params, "replMode")?,
            allow_unsafe_eval_blocked_by_csp: optional_boolean(
                params,
                "allowUnsafeEvalBlockedByCSP",
            )?,
            throw_on_side_effect: optional_boolean(params, "throwOnSideEffect")?,
            serialization_options: optional_json_object(params, "serializationOptions")?,
            timeout_ms: timeout,
            ..Default::default()
        },
    })
}

/// Parse realm-routed `Runtime.getProperties` parameters.
pub fn parse_get_properties(
    params: &Map<String, Value>,
) -> ParseResult<(String, RuntimeGetPropertiesRequest)> {
    exact_keys(
        params,
        &[
            "objectId",
            "ownProperties",
            "accessorPropertiesOnly",
            "generatePreview",
            "nonIndexedPropertiesOnly",
        ],
        "Runtime.getProperties params",
    )?;
    let object_id = params
        .get("objectId")
        .and_then(Value::as_str)
        .ok_or_else(|| "Runtime.getProperties objectId must be a string".to_owned())?
        .to_owned();
    Ok((
        object_id,
        RuntimeGetPropertiesRequest {
            own_properties: optional_boolean(params, "ownProperties")?,
            accessor_properties_only: optional_boolean(params, "accessorPropertiesOnly")?,
            generate_preview: optional_boolean(params, "generatePreview")?,
            non_indexed_properties_only: optional_boolean(params, "nonIndexedPropertiesOnly")?,
        },
    ))
}

/// Parse Client-routed `Runtime.callFunctionOn` parameters.
pub fn parse_call_function(params: &Map<String, Value>) -> ParseResult<ParsedCallFunction> {
    exact_keys(
        params,
        &[
            "functionDeclaration",
            "objectId",
            "arguments",
            "silent",
            "returnByValue",
            "generatePreview",
            "userGesture",
            "awaitPromise",
            "executionContextId",
            "objectGroup",
            "throwOnSideEffect",
            "uniqueContextId",
            "serializationOptions",
        ],
        "Runtime.callFunctionOn params",
    )?;
    let function_declaration = params
        .get("functionDeclaration")
        .and_then(Value::as_str)
        .ok_or_else(|| "Runtime.callFunctionOn functionDeclaration must be a string".to_owned())?
        .to_owned();
    let selector = parse_context_selector(params, ContextNumericKey::ExecutionContextId)?;
    let object_id = optional_object_id(params.get("objectId"), "Runtime.callFunctionOn objectId")?;
    if object_id.is_none()
        && selector.execution_context_id.is_none()
        && selector.unique_context_id.is_none()
    {
        return Err("Runtime.callFunctionOn requires objectId or an execution context".to_owned());
    }
    if object_id.is_some()
        && (selector.execution_context_id.is_some() || selector.unique_context_id.is_some())
    {
        return Err(
            "Runtime.callFunctionOn objectId and execution context are mutually exclusive"
                .to_owned(),
        );
    }
    let arguments = match params.get("arguments") {
        None => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .map(parse_call_argument)
            .collect::<ParseResult<Vec<_>>>()?,
        _ => return Err("Runtime.callFunctionOn arguments must be an array".to_owned()),
    };
    Ok(ParsedCallFunction {
        selector,
        object_id,
        arguments,
        request: RuntimeCallFunctionRequest {
            function_declaration,
            object_group: optional_string(params, "objectGroup")?,
            silent: optional_boolean(params, "silent")?,
            return_by_value: optional_boolean(params, "returnByValue")?,
            generate_preview: optional_boolean(params, "generatePreview")?,
            user_gesture: optional_boolean(params, "userGesture")?,
            await_promise: optional_boolean(params, "awaitPromise")?,
            throw_on_side_effect: optional_boolean(params, "throwOnSideEffect")?,
            serialization_options: optional_json_object(params, "serializationOptions")?,
            ..Default::default()
        },
    })
}

/// Parse Client-routed `Runtime.awaitPromise` parameters.
pub fn parse_await_promise(
    params: &Map<String, Value>,
) -> ParseResult<(String, RuntimeAwaitPromiseRequest)> {
    exact_keys(
        params,
        &["promiseObjectId", "returnByValue", "generatePreview"],
        "Runtime.awaitPromise params",
    )?;
    let object_id = params
        .get("promiseObjectId")
        .and_then(Value::as_str)
        .ok_or_else(|| "Runtime.awaitPromise promiseObjectId must be a string".to_owned())?
        .to_owned();
    Ok((
        object_id,
        RuntimeAwaitPromiseRequest {
            return_by_value: optional_boolean(params, "returnByValue")?,
            generate_preview: optional_boolean(params, "generatePreview")?,
        },
    ))
}

/// Parse one required object id.
pub fn parse_release_object(params: &Map<String, Value>) -> ParseResult<String> {
    exact_keys(params, &["objectId"], "Runtime.releaseObject params")?;
    params
        .get("objectId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Runtime.releaseObject objectId must be a string".to_owned())
}

/// Parse one required object-group name.
pub fn parse_release_object_group(params: &Map<String, Value>) -> ParseResult<String> {
    exact_keys(
        params,
        &["objectGroup"],
        "Runtime.releaseObjectGroup params",
    )?;
    params
        .get("objectGroup")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Runtime.releaseObjectGroup objectGroup must be a string".to_owned())
}

/// Parse `Runtime.globalLexicalScopeNames` context selection.
pub fn parse_global_lexical_scope_names(
    params: &Map<String, Value>,
) -> ParseResult<CdpExecutionContextSelector> {
    exact_keys(
        params,
        &["executionContextId"],
        "Runtime.globalLexicalScopeNames params",
    )?;
    parse_context_selector(params, ContextNumericKey::ExecutionContextId)
}

fn parse_call_argument(value: &Value) -> ParseResult<CdpCallArgument> {
    let object = value
        .as_object()
        .ok_or_else(|| "Runtime.callFunctionOn argument must be an object".to_owned())?;
    exact_keys(
        object,
        &["value", "unserializableValue", "objectId"],
        "Runtime.callFunctionOn argument",
    )?;
    let present: Vec<&str> = ["value", "unserializableValue", "objectId"]
        .into_iter()
        .filter(|key| object.contains_key(*key))
        .collect();
    if present.len() > 1 {
        return Err(
            "Runtime.callFunctionOn argument has multiple value representations".to_owned(),
        );
    }
    match present.first().copied() {
        None => Ok(CdpCallArgument::Undefined),
        Some("value") => Ok(CdpCallArgument::Value {
            value: object.get("value").cloned().unwrap_or(Value::Null),
        }),
        Some("unserializableValue") => object
            .get("unserializableValue")
            .and_then(Value::as_str)
            .map(|value| CdpCallArgument::Unserializable {
                value: value.to_owned(),
            })
            .ok_or_else(|| {
                "Runtime.callFunctionOn unserializableValue must be a string".to_owned()
            }),
        Some("objectId") => object
            .get("objectId")
            .and_then(Value::as_str)
            .map(|value| CdpCallArgument::Object {
                object_id: value.to_owned(),
            })
            .ok_or_else(|| "Runtime.callFunctionOn argument objectId must be a string".to_owned()),
        _ => unreachable!(),
    }
}

#[derive(Clone, Copy)]
enum ContextNumericKey {
    ContextId,
    ExecutionContextId,
}

fn parse_context_selector(
    params: &Map<String, Value>,
    numeric_key: ContextNumericKey,
) -> ParseResult<CdpExecutionContextSelector> {
    let key = match numeric_key {
        ContextNumericKey::ContextId => "contextId",
        ContextNumericKey::ExecutionContextId => "executionContextId",
    };
    let numeric = match params.get(key) {
        None => None,
        Some(value) => {
            let number = value
                .as_f64()
                .filter(|number| number.fract() == 0.0)
                .ok_or_else(|| format!("Runtime {key} must be an integer"))?;
            if number < -(9_007_199_254_740_991.0) || number > 9_007_199_254_740_991.0 {
                return Err(format!("Runtime {key} must be an integer"));
            }
            Some(number as i64)
        }
    };
    let unique = match params.get("uniqueContextId") {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return Err("Runtime uniqueContextId must be a string".to_owned()),
    };
    if numeric.is_some() && unique.is_some() {
        return Err("Runtime context selectors are mutually exclusive".to_owned());
    }
    Ok(CdpExecutionContextSelector {
        context_id: match numeric_key {
            ContextNumericKey::ContextId => numeric,
            ContextNumericKey::ExecutionContextId => None,
        },
        execution_context_id: match numeric_key {
            ContextNumericKey::ContextId => None,
            ContextNumericKey::ExecutionContextId => numeric,
        },
        unique_context_id: unique,
    })
}

fn optional_object_id(value: Option<&Value>, label: &str) -> ParseResult<Option<String>> {
    match value {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        _ => Err(format!("{label} must be a string")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn evaluate_normalizes_timeout_and_options() {
        let params = json!({
            "expression": "1+1",
            "contextId": -7,
            "timeout": 12.5,
            "returnByValue": true,
            "serializationOptions": {"serialization":"json"}
        })
        .as_object()
        .unwrap()
        .clone();
        let parsed = parse_evaluate(&params).unwrap();
        assert_eq!(parsed.selector.context_id, Some(-7));
        assert_eq!(parsed.request.timeout_ms, Some(12.5));
        assert_eq!(parsed.request.return_by_value, Some(true));
        assert!(parsed.request.serialization_options.is_some());
    }

    #[test]
    fn context_selectors_are_mutually_exclusive() {
        let params = json!({"expression":"x","contextId":1,"uniqueContextId":"u"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            parse_evaluate(&params).unwrap_err(),
            "Runtime context selectors are mutually exclusive"
        );
    }

    #[test]
    fn call_arguments_are_closed_and_exclusive() {
        let params = json!({
            "functionDeclaration":"function(){ }",
            "executionContextId": 1,
            "arguments": [{"value": null}, {"unserializableValue":"NaN"}, {"objectId":"o"}, {}]
        })
        .as_object()
        .unwrap()
        .clone();
        let parsed = parse_call_function(&params).unwrap();
        assert_eq!(parsed.arguments.len(), 4);
        let bad = json!({
            "functionDeclaration":"function(){ }",
            "executionContextId": 1,
            "arguments": [{"value": null, "objectId":"o"}]
        })
        .as_object()
        .unwrap()
        .clone();
        assert!(
            parse_call_function(&bad)
                .unwrap_err()
                .contains("multiple value")
        );
    }
}
