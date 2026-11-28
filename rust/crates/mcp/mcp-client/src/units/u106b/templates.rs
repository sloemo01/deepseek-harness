//! `${credential:REF}` syntax and substitution for MCP transport strings.
//!
//! This is a scanner-level port of `templates.ts`: it intentionally preserves
//! JavaScript regex iteration semantics, including the fact that validation
//! only inspects `${…}` occurrences that actually reach a closing brace.

use futures::future::BoxFuture;

use super::diagnostic::{McpLocalError, McpLocalErrorCode};

/// A referenced credential has no configured value.
pub fn missing_template_value(message: impl Into<String>) -> McpLocalError {
    McpLocalError::new(message, McpLocalErrorCode::CredentialNotFound)
}

fn valid_ref_first(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn valid_ref_tail(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Return `(reference, byte length of the complete token)` when `text` starts
/// with a complete `${credential:REF}` token.
fn token_at(text: &str) -> Option<(&str, usize)> {
    const PREFIX: &str = "${credential:";
    let tail = text.strip_prefix(PREFIX)?;
    let bytes = tail.as_bytes();
    if bytes
        .first()
        .copied()
        .is_none_or(|byte| !valid_ref_first(byte))
    {
        return None;
    }
    let mut len = 1usize;
    while len < bytes.len() && valid_ref_tail(bytes[len]) {
        len += 1;
    }
    if bytes.get(len) != Some(&b'}') {
        return None;
    }
    Some((&tail[..len], PREFIX.len() + len + 1))
}

/// Scan exactly as JavaScript's global `TOKEN` regex: every position is a
/// candidate, while successful matches do not overlap.
fn scan_tokens(value: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut search = 0usize;
    while search < value.len() {
        let Some(relative) = value[search..].find("${credential:") else {
            break;
        };
        let start = search + relative;
        if let Some((reference, consumed)) = token_at(&value[start..]) {
            out.push((start, start + consumed, reference));
            search = start + consumed;
        } else {
            search = start + 1;
        }
    }
    out
}

/// Credential references one configured string names, read statically, in template order.
pub fn credential_refs_in(value: &str) -> Vec<&str> {
    scan_tokens(value)
        .into_iter()
        .map(|(_, _, reference)| reference)
        .collect()
}

/// Iterate occurrences of JavaScript `/\$\{[^}]*\}/g`. An occurrence without
/// any later closing brace is not a match and does not fail syntax validation.
fn suspect_occurrences(value: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut search = 0usize;
    while search < value.len() {
        let Some(relative_open) = value[search..].find("${") else {
            break;
        };
        let start = search + relative_open;
        let Some(relative_close) = value[start + 2..].find('}') else {
            break;
        };
        let end = start + 2 + relative_close + 1;
        out.push((start, end));
        search = end;
    }
    out
}

fn exact_token(text: &str) -> bool {
    token_at(text).is_some_and(|(_, consumed)| consumed == text.len())
}

/// Reject a string whose `${…}` occurrences are not all well-formed template
/// tokens, naming the offending occurrence and where it sits.
pub fn assert_template_syntax(value: &str, where_: &str) -> Result<(), String> {
    for (start, end) in suspect_occurrences(value) {
        let occurrence = &value[start..end];
        if !exact_token(occurrence) {
            return Err(format!(
                "{where_}: \"{occurrence}\" is not a template token — use ${{credential:REF}}"
            ));
        }
    }
    Ok(())
}

/// Resolve every template token in one string, preserving all literal text.
///
/// The credential callback is intentionally generic rather than service-shaped
/// so both the credentials seam and tests can supply exact resolution behavior.
pub async fn resolve_template_string<F>(
    value: &str,
    where_: &str,
    credential: F,
) -> Result<String, McpLocalError>
where
    F: Fn(String) -> BoxFuture<'static, Option<String>>,
{
    let mut out = String::new();
    let mut cursor = 0usize;
    for (start, end, reference) in scan_tokens(value) {
        let Some(resolved) = credential(reference.to_owned()).await else {
            return Err(missing_template_value(format!(
                "{where_}: credential \"{reference}\" is not configured — store it through the credential seam or remove the ${{credential:{reference}}} template"
            )));
        };
        out.push_str(&value[cursor..start]);
        out.push_str(&resolved);
        cursor = end;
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

    #[test]
    fn validation_matches_the_suspect_regex_including_unclosed_groups() {
        // `/\$\{[^}]*\}/` does not match a trailing unclosed group.
        assert!(assert_template_syntax("ok ${credential:A", "field").is_ok());
        // But when a later close exists, the first opening owns the occurrence.
        assert!(assert_template_syntax("${x${credential:A}", "field").is_err());
    }

    #[tokio::test]
    async fn resolution_preserves_literals_and_reports_missing_names() {
        let resolved = resolve_template_string("a${credential:A}c", "field", |name| {
            let future: BoxFuture<'static, Option<String>> =
                Box::pin(async move { (name == "A").then(|| "b".to_owned()) });
            future
        })
        .await
        .unwrap();
        assert_eq!(resolved, "abc");
        let missing = resolve_template_string("${credential:NOPE}", "field", |_| {
            let future: BoxFuture<'static, Option<String>> = Box::pin(async move { None });
            future
        })
        .await
        .unwrap_err();
        assert_eq!(missing.code, McpLocalErrorCode::CredentialNotFound);
        assert!(missing.message.contains("field: credential \"NOPE\""));
    }
}
