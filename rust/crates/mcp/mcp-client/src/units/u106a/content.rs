//! Ordered MCP content projection into model-visible text runs.

use serde_json::Value;

fn object(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn string_field<'a>(block: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    block.get(key).and_then(Value::as_str)
}

/// Stable diagnostic text for an image block that was not admitted to durable
/// model context. Raw MCP blocks remain in the canonical programmatic value.
pub fn image_diagnostic(media_type: Option<&str>, reason: &str) -> String {
    format!(
        "[image unavailable: {}; {}; raw image data remains available to programmatic callers]",
        media_type.unwrap_or("unknown media type"),
        reason
    )
}

/// Project ordered MCP blocks into text runs. Text-like runs are newline
/// coalesced; unadmitted images flush the current run and occupy their exact
/// position as their own diagnostic text block.
pub fn project_content_text(mcp_content: &[Value], tool_name: &str) -> Vec<String> {
    let mut projected = Vec::new();
    let mut text: Vec<String> = Vec::new();
    fn flush_text(projected: &mut Vec<String>, text: &mut Vec<String>) {
        if !text.is_empty() {
            projected.push(text.drain(..).collect::<Vec<_>>().join("\n"));
        }
    }
    for value in mcp_content {
        let Some(block) = object(value) else {
            text.push("[unsupported MCP content block: expected an object]".into());
            continue;
        };
        match string_field(block, "type").unwrap_or("") {
            "text" => {
                if let Some(content) = string_field(block, "text") {
                    text.push(content.to_owned());
                }
            }
            "image" => {
                flush_text(&mut projected, &mut text);
                projected.push(image_diagnostic(
                    string_field(block, "mimeType"),
                    "this result was not admitted to durable model context",
                ));
            }
            "resource_link" => {
                match (string_field(block, "name"), string_field(block, "uri")) {
                    (Some(name), Some(uri)) => {
                        text.push(format!("Resource link: {name} ({uri})"));
                    }
                    _ => text.push(
                        "[resource link unavailable: the MCP block is missing its name or URI]"
                            .into(),
                    ),
                }
            }
            "audio" => text.push(format!(
                "[audio result unsupported: {}; raw audio data remains available to programmatic callers]",
                string_field(block, "mimeType").unwrap_or("unknown media type")
            )),
            "resource" => text.push(
                "[embedded resource unsupported; raw resource data remains available to programmatic callers]"
                    .into(),
            ),
            other => text.push(format!("[unsupported MCP content type: {other}]")),
        }
    }
    flush_text(&mut projected, &mut text);
    if projected.is_empty() {
        vec![format!("({tool_name} returned no model-visible content)")]
    } else {
        projected
    }
}

/// Text returned by the default renderer: all projected text blocks joined by
/// newlines, including image-unavailable diagnostics.
pub fn extract_text(mcp_content: &[Value], tool_name: &str) -> String {
    project_content_text(mcp_content, tool_name).join("\n")
}

/// Canonical RFC 4648 base64 shape: no whitespace, URL-safe aliases, or excess
/// padding. Decoders must additionally verify a strict round trip.
pub fn canonical_base64_shape(data: &str) -> bool {
    if data.len() % 4 != 0 {
        return false;
    }
    let body_len = data.trim_end_matches('=').len();
    let padding = data.len() - body_len;
    if padding > 2 {
        return false;
    }
    data[..body_len]
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
        && data[body_len..].bytes().all(|byte| byte == b'=')
}

pub fn supported_image_media_type(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn projection_coalesces_text_and_splits_at_images() {
        let content = vec![
            json!({"type":"text","text":"one"}),
            json!({"type":"resource_link","name":"n","uri":"u"}),
            json!({"type":"image","mimeType":"image/png","data":""}),
            json!({"type":"text","text":"two"}),
        ];
        let projected = project_content_text(&content, "tool");
        assert_eq!(projected.len(), 3);
        assert_eq!(projected[0], "one\nResource link: n (u)");
        assert!(projected[1].starts_with("[image unavailable: image/png;"));
        assert_eq!(projected[2], "two");
    }

    #[test]
    fn unsupported_and_empty_content_have_exact_fallbacks() {
        assert_eq!(
            extract_text(&[json!("bad")], "tool"),
            "[unsupported MCP content block: expected an object]"
        );
        assert_eq!(
            extract_text(&[], "tool"),
            "(tool returned no model-visible content)"
        );
    }

    #[test]
    fn canonical_base64_rejects_aliases_and_bad_padding() {
        assert!(canonical_base64_shape("AAAA"));
        assert!(canonical_base64_shape("AA=="));
        assert!(canonical_base64_shape("AAA="));
        assert!(!canonical_base64_shape("AAA"));
        assert!(!canonical_base64_shape("AA=A"));
        assert!(!canonical_base64_shape("AA--"));
        assert!(!canonical_base64_shape("AA==\n"));
    }
}
