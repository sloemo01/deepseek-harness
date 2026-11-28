//! `${credential:REF}` syntax and substitution for MCP transport strings.

use std::future::Future;
use std::pin::Pin;

use super::diagnostic::{McpLocalError, McpLocalErrorCode};

/// A referenced credential has no configured value (`MCP_CREDENTIAL_NOT_FOUND`).
pub fn missing_template_value(message: impl Into<String>) -> McpLocalError {
    McpLocalError::new(message, McpLocalErrorCode::McpCredentialNotFound)
}

fn is_ref_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ref_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// If `text` starts with a complete credential token, return `(reference, consumed_bytes)`.
fn token_at(text: &str) -> Option<(&str, usize)> {
    let rest = text.strip_prefix("${credential:")?;
    let mut end = 0usize;
    for (index, byte) in rest.bytes().enumerate() {
        let valid = if index == 0 {
            is_ref_start(byte)
        } else {
            is_ref_continue(byte)
        };
        if !valid {
            if byte == b'}' && index > 0 {
                end = index;
            }
            break;
        }
    }
    if end == 0 {
        return None;
    }
    Some((&rest[..end], "${credential:".len() + end + 1))
}

/// The credential references one configured string names, in template order.
pub fn credential_refs_in(value: &str) -> Vec<&str> {
    let mut refs = Vec::new();
    let mut offset = 0usize;
    while let Some(relative) = value[offset..].find("${credential:") {
        let start = offset + relative;
        if let Some((reference, consumed)) = token_at(&value[start..]) {
            refs.push(reference);
            offset = start + consumed;
        } else {
            offset = start + 1;
        }
    }
    refs
}

/// Reject a string whose `${…}` occurrences are not all well-formed template
/// tokens. Anchored equality matters: `${x${credential:A}` contains a valid
/// suffix token but the resolver would leave its `${x` prefix behind literally.
pub fn assert_template_syntax(value: &str, where_: &str) -> Result<(), String> {
    let mut search = 0usize;
    while let Some(relative) = value[search..].find("${") {
        let start = search + relative;
        let end = value[start..]
            .find('}')
            .map(|index| start + index + 1)
            .unwrap_or(value.len());
        let occurrence = &value[start..end];
        if token_at(occurrence).is_none_or(|(_, consumed)| consumed != occurrence.len()) {
            return Err(format!(
                "{where_}: \"{occurrence}\" is not a template token — use ${{credential:REF}}"
            ));
        }
        search = end.max(start + 1);
    }
    Ok(())
}

/// Resolve every template token in one string, preserving all literal text.
pub async fn resolve_template_string<F>(
    value: &str,
    where_: &str,
    credential: F,
) -> Result<String, McpLocalError>
where
    F: for<'a> Fn(
        &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>,
{
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while let Some(relative) = value[search..].find("${credential:") {
        let start = search + relative;
        let Some((reference, consumed)) = token_at(&value[start..]) else {
            search = start + 1;
            continue;
        };
        let Some(resolved) = credential(reference).await else {
            return Err(missing_template_value(format!(
                "{where_}: credential \"{reference}\" is not configured — store it through the credential seam or remove the ${{credential:{reference}}} template"
            )));
        };
        out.push_str(&value[cursor..start]);
        out.push_str(&resolved);
        cursor = start + consumed;
        search = cursor;
    }
    out.push_str(&value[cursor..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_read_in_order_without_matching_bad_suffixes() {
        assert_eq!(
            credential_refs_in("a${credential:ONE}b${credential:_2}${credential:bad-x}"),
            vec!["ONE", "_2"]
        );
    }

    #[test]
    fn nested_valid_suffix_does_not_validate_an_invalid_occurrence() {
        assert!(assert_template_syntax("${x${credential:A}", "field").is_err());
        assert!(assert_template_syntax("${credential:A}", "field").is_ok());
    }

    #[tokio::test]
    async fn resolution_preserves_literals() {
        let resolved = resolve_template_string("a${credential:A}c", "field", |name| {
            Box::pin(async move { (name == "A").then(|| "b".to_owned()) })
        })
        .await
        .unwrap();
        assert_eq!(resolved, "abc");
    }
}
