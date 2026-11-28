//! Historical child identity reduced to parent catalog facts.

use super::common::{count, format_error, refusal};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{SessionFormatArtifact, SessionFormatJsonObject};

/// Collect a child's own descriptor evidence.
pub fn historical_child_catalog_source(
    artifact: &SessionFormatArtifact,
) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let header = &artifact.header;
    if header.get("origin") != Some(&json!("subagent")) || !header.contains_key("parentSession") {
        return Err(refusal(
            "catalog migration requires a subagent child with a direct parent",
        ));
    }
    let descriptors: Vec<_> = artifact
        .events
        .iter()
        .filter(|event| {
            event.get("type") == Some(&json!("subagent/descriptor"))
                && event.get("seq").and_then(Value::as_u64).unwrap_or(0)
                    >= artifact.inherited_event_count
        })
        .collect();
    let mut source = SessionFormatJsonObject::new();
    source.insert(
        "childId".into(),
        header.get("id").cloned().unwrap_or(Value::Null),
    );
    source.insert(
        "childCreatedAt".into(),
        header.get("createdAt").cloned().unwrap_or(Value::Null),
    );
    source.insert("descriptorCount".into(), json!(descriptors.len()));
    source.insert(
        "descriptor".into(),
        descriptors
            .first()
            .and_then(|event| event.get("data").cloned())
            .unwrap_or(Value::Null),
    );
    child_catalog_fact(&source)?;
    Ok(source)
}

/// Validate supplemental child evidence supplied across the migration JSON interface.
pub fn child_catalog_source(value: &Value) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let Some(source) = value.as_object() else {
        return Err(refusal(
            "catalog migration requires historical child identity and descriptor evidence",
        ));
    };
    if !source.get("childId").is_some_and(Value::is_string) || !source.contains_key("descriptor") {
        return Err(refusal(
            "catalog migration requires historical child identity and descriptor evidence",
        ));
    }
    count(source.get("childCreatedAt"), "catalog child creation time")?;
    count(source.get("descriptorCount"), "child descriptor count")?;
    Ok(source.clone())
}

pub fn child_catalog_subject(source: &SessionFormatJsonObject) -> String {
    let id = source.get("childId").and_then(Value::as_str).unwrap_or("");
    match source.get("sourcePath").and_then(Value::as_str) {
        Some(path) => format!("Session {id} (raw log: {path})"),
        None => format!("Session {id}"),
    }
}

/// Interpret only discovery fields of known historical descriptors.
pub fn child_catalog_fact(
    source: &SessionFormatJsonObject,
) -> Result<Option<SessionFormatJsonObject>, SessionFormatError> {
    let id = source.get("childId").and_then(Value::as_str).unwrap_or("");
    let descriptor = source.get("descriptor").unwrap_or(&Value::Null);
    let count = source
        .get("descriptorCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let known = descriptor
        .as_object()
        .and_then(|d| d.get("version").and_then(Value::as_u64))
        .is_some_and(|version| matches!(version, 1 | 2 | 3));
    if count != 1 || !known {
        return Ok(None);
    }
    let descriptor = descriptor.as_object().unwrap();
    if !descriptor.get("provider").is_some_and(Value::is_string) {
        return Err(refusal(format!(
            "{} has an invalid subagent descriptor provider",
            child_catalog_subject(source)
        )));
    }
    let version = descriptor.get("version").and_then(Value::as_u64).unwrap();
    if version != 1
        && !matches!(
            descriptor.get("mode").and_then(Value::as_str),
            Some("continuable" | "one-shot")
        )
    {
        return Err(refusal(format!(
            "{} has an invalid subagent descriptor mode",
            child_catalog_subject(source)
        )));
    }
    let mut fact = SessionFormatJsonObject::new();
    fact.insert("version".into(), json!(0));
    fact.insert("childId".into(), json!(id));
    fact.insert(
        "childCreatedAt".into(),
        source.get("childCreatedAt").cloned().unwrap_or(Value::Null),
    );
    fact.insert(
        "mode".into(),
        if version == 1 {
            json!("continuable")
        } else {
            descriptor.get("mode").cloned().unwrap_or(Value::Null)
        },
    );
    if let Some(label) = descriptor.get("label") {
        fact.insert("label".into(), label.clone());
    }
    catalog_fact(&Value::Object(fact), &child_catalog_subject(source)).map(Some)
}

/// Validate historical catalog membership fields without interpreting extensions.
pub fn catalog_fact(
    value: &Value,
    subject: &str,
) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let Some(fact) = value.as_object() else {
        return Err(format_error(format!(
            "{subject} requires a supported versioned catalog fact"
        )));
    };
    let version = fact.get("version").and_then(Value::as_u64);
    let mode = fact.get("mode").and_then(Value::as_str);
    let valid = matches!(version, Some(0 | 1 | 2))
        && fact.get("childId").is_some_and(Value::is_string)
        && matches!(
            mode,
            Some("continuable" | "one-shot" | "external" | "unknown")
        )
        && ((version == Some(2)) == (mode == Some("external")))
        && !(version == Some(0) && mode == Some("unknown"))
        && !(mode == Some("continuable") && !fact.get("label").is_some_and(Value::is_string))
        && !(fact.contains_key("label") && !fact.get("label").is_some_and(Value::is_string));
    if !valid {
        return Err(format_error(format!(
            "{subject} requires a supported versioned catalog fact"
        )));
    }
    count(fact.get("childCreatedAt"), "catalog child creation time")?;
    Ok(fact.clone())
}
