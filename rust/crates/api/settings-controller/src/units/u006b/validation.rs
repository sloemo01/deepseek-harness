//! Payload validation mirroring the oracle's zod schemas.
//!
//! The TypeScript controller parses each request with zod and attaches
//! `parsed.error.issues` to the `gateway/bad-request` details. Rust's typed
//! method signatures already exclude wrong-type inputs, so the validators here
//! cover exactly the domain constraints the types cannot express: the
//! reference grammar, the batch fan-out bound, the non-empty write value, and
//! the non-empty namespace key. Issue objects follow zod v4's shape
//! (`code`/`path`/`message` plus the check's own fields) so a wire consumer
//! reading them sees the same vocabulary.

use serde_json::{Value, json};

/// Fan-out bound on one remote `describe` batch.
pub const MAX_DESCRIBE_REFS: usize = 64;

/// The credential reference grammar: a POSIX-style environment-variable name.
pub const CREDENTIAL_REF_PATTERN: &str = "^[A-Za-z_][A-Za-z0-9_]*$";

/// Whether one name satisfies the credential reference grammar.
pub fn is_valid_credential_ref(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn invalid_format_issue(path: Vec<Value>) -> Value {
    json!({
        "code": "invalid_format",
        "format": "regex",
        "pattern": CREDENTIAL_REF_PATTERN,
        "path": path,
        "message": format!("Invalid string: must match pattern /{CREDENTIAL_REF_PATTERN}/"),
    })
}

fn too_big_array_issue(maximum: usize, path: Vec<Value>) -> Value {
    json!({
        "code": "too_big",
        "maximum": maximum,
        "origin": "array",
        "inclusive": true,
        "path": path,
        "message": format!("Too big: expected array to have <={maximum} items"),
    })
}

fn too_small_string_issue(minimum: usize, path: Vec<Value>) -> Value {
    json!({
        "code": "too_small",
        "minimum": minimum,
        "origin": "string",
        "inclusive": true,
        "path": path,
        "message": format!("Too small: expected string to have >={minimum} characters"),
    })
}

/// Validate the `credentials.describe` request: the batch bound and every
/// reference's grammar, collecting issues the way zod collects them.
pub fn validate_describe_refs(refs: &[String]) -> Result<(), Vec<Value>> {
    let mut issues = Vec::new();
    if refs.len() > MAX_DESCRIBE_REFS {
        issues.push(too_big_array_issue(MAX_DESCRIBE_REFS, vec![json!("refs")]));
    }
    for (index, reference) in refs.iter().enumerate() {
        if !is_valid_credential_ref(reference) {
            issues.push(invalid_format_issue(vec![json!("refs"), json!(index)]));
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

/// Validate one credential reference standing alone (`set`/`unset`).
pub fn validate_write_ref(reference: &str) -> Result<(), Vec<Value>> {
    if is_valid_credential_ref(reference) {
        Ok(())
    } else {
        Err(vec![invalid_format_issue(vec![json!("ref")])])
    }
}

/// Validate the `credentials.set` request: reference grammar plus non-empty value.
pub fn validate_set_request(reference: &str, value: &str) -> Result<(), Vec<Value>> {
    let mut issues = Vec::new();
    if !is_valid_credential_ref(reference) {
        issues.push(invalid_format_issue(vec![json!("ref")]));
    }
    if value.is_empty() {
        issues.push(too_small_string_issue(1, vec![json!("value")]));
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

/// Validate the namespace key every settings write addresses: non-empty.
pub fn validate_settings_namespace(ns: &str) -> Result<(), Vec<Value>> {
    if ns.is_empty() {
        Err(vec![too_small_string_issue(1, vec![json!("ns")])])
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_grammar_accepts_posix_names() {
        assert!(is_valid_credential_ref("DEEPSEEK_API_KEY"));
        assert!(is_valid_credential_ref("_PRIVATE"));
        assert!(is_valid_credential_ref("A"));
        assert!(!is_valid_credential_ref("not a var"));
        assert!(!is_valid_credential_ref("9STARTS_WITH_DIGIT"));
        assert!(!is_valid_credential_ref(""));
        assert!(!is_valid_credential_ref("WITH-DASH"));
    }

    #[test]
    fn batch_bound_is_inclusive() {
        let accepted: Vec<String> = (0..64).map(|i| format!("REF_{i}")).collect();
        assert!(validate_describe_refs(&accepted).is_ok());
        let mut over = accepted.clone();
        over.push("REF_64".to_owned());
        let issues = validate_describe_refs(&over).unwrap_err();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["code"], "too_big");
    }

    #[test]
    fn invalid_reference_reports_its_index() {
        let refs = vec!["OK_REF".to_owned(), "not a var".to_owned()];
        let issues = validate_describe_refs(&refs).unwrap_err();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["path"], json!(["refs", 1]));
    }

    #[test]
    fn empty_value_is_too_small() {
        let issues = validate_set_request("DEEPSEEK_API_KEY", "").unwrap_err();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["code"], "too_small");
        assert_eq!(issues[0]["path"], json!(["value"]));
    }
}
