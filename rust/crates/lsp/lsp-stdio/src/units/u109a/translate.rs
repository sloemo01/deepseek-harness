use dsh_lsp_lsp::units::u111a::{Hover, Location, LspError, Operation, Range};
use serde_json::{Map, Value};

pub fn method(operation: Operation) -> &'static str {
    match operation {
        Operation::GoToDefinition => "textDocument/definition",
        Operation::FindReferences => "textDocument/references",
        Operation::GoToImplementation => "textDocument/implementation",
        Operation::Hover => "textDocument/hover",
    }
}

pub fn initialize_capabilities(result: &Value) -> Result<&Map<String, Value>, LspError> {
    let result = result
        .as_object()
        .ok_or_else(|| malformed("LSP initialize result was not an object"))?;
    let capabilities = result
        .get("capabilities")
        .and_then(Value::as_object)
        .ok_or_else(|| malformed("LSP initialize result had no capabilities object"))?;
    if let Some(encoding) = capabilities.get("positionEncoding")
        && encoding.as_str() != Some("utf-16")
    {
        return Err(LspError::new(
            "LSP_UNSUPPORTED_ENCODING",
            format!(
                "server negotiated unsupported position encoding \"{}\"; this host requires utf-16",
                encoding
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| encoding.to_string())
            ),
        ));
    }
    Ok(capabilities)
}

pub fn supports_operation(capabilities: &Map<String, Value>, operation: Operation) -> bool {
    let field = match operation {
        Operation::GoToDefinition => "definitionProvider",
        Operation::FindReferences => "referencesProvider",
        Operation::GoToImplementation => "implementationProvider",
        Operation::Hover => "hoverProvider",
    };
    matches!(
        capabilities.get(field),
        Some(Value::Bool(true) | Value::Object(_))
    )
}

pub fn supports_transient_open(capabilities: &Map<String, Value>) -> bool {
    match capabilities.get("textDocumentSync") {
        Some(Value::Number(kind)) => matches!(kind.as_u64(), Some(1 | 2)),
        Some(Value::Object(options)) => options.get("openClose") == Some(&Value::Bool(true)),
        _ => false,
    }
}

pub fn normalize_locations(payload: Option<&Value>) -> Result<Vec<Location>, LspError> {
    match payload {
        Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(location).collect(),
        Some(item) => Ok(vec![location(item)?]),
        None => Err(malformed("LSP navigation result was missing")),
    }
}

fn location(value: &Value) -> Result<Location, LspError> {
    if !value.is_object() {
        return Err(malformed(
            "LSP navigation result contained a non-object entry",
        ));
    }
    for (uri, range) in [("targetUri", "targetSelectionRange"), ("uri", "range")] {
        if let Some(uri) = value.get(uri).and_then(Value::as_str)
            && let Some(range) = value.get(range).and_then(decode_range)
        {
            return Ok(Location {
                uri: uri.into(),
                range,
            });
        }
    }
    Err(malformed(
        "LSP navigation result contained neither a Location nor a LocationLink",
    ))
}

pub fn normalize_hover(payload: Option<&Value>) -> Result<Option<Hover>, LspError> {
    let value = payload.ok_or_else(|| malformed("LSP hover result was missing"))?;
    if value.is_null() {
        return Ok(None);
    }
    if !value.is_object() {
        return Err(malformed("LSP hover result was not an object"));
    }
    let contents = match value.get("contents") {
        None | Some(Value::Null) => return Err(malformed("LSP hover result had no contents")),
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|part| {
                marked_string(part).ok_or_else(|| {
                    malformed("LSP hover contents contained a malformed MarkedString")
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .join("\n\n"),
        Some(value)
            if matches!(
                value.get("kind").and_then(Value::as_str),
                Some("markdown" | "plaintext")
            ) =>
        {
            value
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| malformed("LSP hover MarkupContent value was not a string"))?
                .to_owned()
        }
        Some(value) => marked_string(value).ok_or_else(|| {
            malformed("LSP hover contents were not MarkupContent, MarkedString, or an array")
        })?,
    };
    if contents.is_empty() {
        return Ok(None);
    }
    let range = value
        .get("range")
        .map(|range| {
            decode_range(range)
                .ok_or_else(|| malformed("LSP hover result contained a malformed range"))
        })
        .transpose()?;
    Ok(Some(Hover { contents, range }))
}

fn marked_string(value: &Value) -> Option<String> {
    if let Some(value) = value.as_str() {
        return Some(value.to_owned());
    }
    let lang = value.get("language")?.as_str()?;
    let value = value.get("value")?.as_str()?;
    Some(format!(
        "\u{60}\u{60}\u{60}{lang}\n{value}\n\u{60}\u{60}\u{60}"
    ))
}

fn decode_range(value: &Value) -> Option<Range> {
    serde_json::from_value(value.clone()).ok()
}

fn malformed(message: &str) -> LspError {
    LspError::new("LSP_MALFORMED_RESPONSE", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn capabilities_and_negotiated_encoding() {
        let result = json!({"capabilities":{"definitionProvider":{"workDoneProgress":true},
            "hoverProvider":false, "textDocumentSync":{"openClose":true}}});
        let caps = initialize_capabilities(&result).unwrap();
        assert!(supports_operation(caps, Operation::GoToDefinition));
        assert!(!supports_operation(caps, Operation::Hover));
        assert!(supports_transient_open(caps));
        let utf8 = json!({"capabilities": {"positionEncoding":"utf-8"}});
        assert_eq!(
            initialize_capabilities(&utf8).unwrap_err().code,
            "LSP_UNSUPPORTED_ENCODING"
        );
    }

    #[test]
    fn locations_use_the_selection_range_and_hover_normalizes_marked_strings() {
        let range = json!({"start":{"line":2,"character":4},"end":{"line":2,"character":7}});
        let locations = json!([{"targetUri":"file:///project/a.rs","targetSelectionRange":range}]);
        let mapped = normalize_locations(Some(&locations)).unwrap();
        assert_eq!(mapped[0].uri, "file:///project/a.rs");
        assert_eq!(mapped[0].range.start.character, 4);
        assert!(normalize_locations(Some(&Value::Null)).unwrap().is_empty());
        assert_eq!(
            normalize_locations(Some(&json!([false]))).unwrap_err().code,
            "LSP_MALFORMED_RESPONSE"
        );
        let value = json!({"contents":["hello", {"language":"rust","value":"u32"}], "range":range});
        assert_eq!(
            normalize_hover(Some(&value)).unwrap().unwrap().contents,
            "hello\n\n\u{60}\u{60}\u{60}rust\nu32\n\u{60}\u{60}\u{60}"
        );
        assert!(
            normalize_hover(Some(&json!({"contents":[]})))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            normalize_hover(Some(&json!({"contents":"wrong", "range":null})))
                .unwrap_err()
                .code,
            "LSP_MALFORMED_RESPONSE"
        );
    }
}
