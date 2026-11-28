//! Workflow meta validation.
//!
//! Meta is caller-provided data, never evaluated script text. Validation names
//! every violation in one `META_INVALID` failure and returns a normalized copy.

use super::types::{WorkflowError, WorkflowErrorCode, WorkflowMeta, WorkflowPhase};
use dsh_prelude::serde_json;
use serde_json::Value;

fn validate_meta_shape(meta: &Value) -> (Option<WorkflowMeta>, Vec<String>) {
    let mut violations = Vec::new();
    let Some(record) = meta.as_object() else {
        return (None, vec!["meta must be an object".to_owned()]);
    };

    for key in record.keys() {
        if !matches!(
            key.as_str(),
            "name" | "description" | "whenToUse" | "phases"
        ) {
            violations.push(format!(
                "meta.{key} is not a recognized field (name/description/whenToUse/phases)"
            ));
        }
    }
    if !record
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|name| !name.is_empty())
    {
        violations.push("meta.name must be a non-empty string".to_owned());
    }
    if !record
        .get("description")
        .and_then(Value::as_str)
        .is_some_and(|description| !description.is_empty())
    {
        violations.push("meta.description must be a non-empty string".to_owned());
    }
    if let Some(when_to_use) = record.get("whenToUse") {
        if !when_to_use.is_string() {
            violations.push("meta.whenToUse must be a string".to_owned());
        }
    }

    let mut phases = Vec::new();
    if let Some(raw_phases) = record.get("phases") {
        match raw_phases.as_array() {
            None => violations.push("meta.phases must be an array".to_owned()),
            Some(entries) => {
                for (index, phase) in entries.iter().enumerate() {
                    let Some(entry) = phase.as_object() else {
                        violations.push(format!("meta.phases[{index}] must be an object"));
                        continue;
                    };
                    for key in entry.keys() {
                        if !matches!(key.as_str(), "title" | "detail" | "provider" | "model") {
                            violations.push(format!(
                                "meta.phases[{index}].{key} is not a recognized field"
                            ));
                        }
                    }
                    if !entry
                        .get("title")
                        .and_then(Value::as_str)
                        .is_some_and(|title| !title.is_empty())
                    {
                        violations.push(format!(
                            "meta.phases[{index}].title must be a non-empty string"
                        ));
                    }
                    if let Some(detail) = entry.get("detail") {
                        if !detail.is_string() {
                            violations
                                .push(format!("meta.phases[{index}].detail must be a string"));
                        }
                    }
                    if let Some(provider) = entry.get("provider") {
                        if !provider.is_string() {
                            violations
                                .push(format!("meta.phases[{index}].provider must be a string"));
                        }
                    }
                    if let Some(model) = entry.get("model") {
                        if !model.is_string() {
                            violations.push(format!("meta.phases[{index}].model must be a string"));
                        }
                    }
                    if violations.is_empty() {
                        phases.push(WorkflowPhase {
                            title: entry["title"].as_str().expect("validated title").to_owned(),
                            detail: entry
                                .get("detail")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            provider: entry
                                .get("provider")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            model: entry
                                .get("model")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                        });
                    }
                }
            }
        }
    }

    if !violations.is_empty() {
        return (None, violations);
    }
    (
        Some(WorkflowMeta {
            name: record["name"].as_str().expect("validated name").to_owned(),
            description: record["description"]
                .as_str()
                .expect("validated description")
                .to_owned(),
            when_to_use: record
                .get("whenToUse")
                .and_then(Value::as_str)
                .map(str::to_owned),
            phases: record.get("phases").map(|_| phases),
        }),
        violations,
    )
}

/// Validate meta against the workflow contract.
///
/// The error is `META_INVALID` and joins every violation with `"; "` exactly
/// as the TypeScript engine does.
pub fn validate_meta(value: &Value) -> Result<WorkflowMeta, WorkflowError> {
    let (meta, violations) = validate_meta_shape(value);
    meta.ok_or_else(|| {
        WorkflowError::new(
            format!("invalid meta: {}", violations.join("; ")),
            WorkflowErrorCode::MetaInvalid,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::serde_json::{self, json};
    use super::validate_meta;
    use crate::units::u038c::types::WorkflowErrorCode;

    #[test]
    fn accepts_and_normalizes_meta() {
        let input = json!({
            "name": "migrate",
            "description": "migrate call sites",
            "whenToUse": "large mechanical sweeps",
            "phases": [
                {"title": "Discover", "provider": "openai"},
                {"title": "Transform", "detail": "one agent per file", "model": "deepseek-v4-pro"}
            ]
        });
        let meta = validate_meta(&input).expect("valid meta");
        assert_eq!(meta.name, "migrate");
        assert_eq!(meta.phases.expect("phases").len(), 2);
    }

    #[test]
    fn names_every_violation() {
        let error = validate_meta(&json!({
            "description": 7,
            "extra": true,
            "phases": [{"title": "Scan"}, "bad"]
        }))
        .expect_err("invalid meta rejects");
        assert_eq!(error.code, WorkflowErrorCode::MetaInvalid);
        for fragment in [
            "meta.extra is not a recognized field",
            "meta.name must be a non-empty string",
            "meta.description must be a non-empty string",
            "meta.phases[1] must be an object",
        ] {
            assert!(
                error.message.contains(fragment),
                "{} missing {fragment}",
                error.message
            );
        }
    }

    #[test]
    fn rejects_non_objects() {
        for value in [serde_json::Value::Null, json!([]), json!("x")] {
            let error = validate_meta(&value).expect_err("non-object rejects");
            assert!(error.message.contains("meta must be an object"));
        }
    }
}
