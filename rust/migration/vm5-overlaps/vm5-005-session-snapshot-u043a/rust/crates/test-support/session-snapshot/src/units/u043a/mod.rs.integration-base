//! Session snapshot identity redaction, manifests, and persisted-file vocabulary.

use std::path::PathBuf;

use dsh_prelude::serde_json::Value as JsonValue;

/// Replace volatile session/workspace/user identifiers recursively with stable fixture labels.
pub fn redact_session_snapshot_ids(value: &mut JsonValue) {
    match value {
        JsonValue::Object(map) => {
            for (key, member) in map.iter_mut() {
                if matches!(
                    key.as_str(),
                    "sessionId" | "workspaceId" | "id" | "runId" | "pid"
                ) && member.is_string()
                {
                    *member = JsonValue::String(format!("<{key}>"));
                } else {
                    redact_session_snapshot_ids(member);
                }
            }
        }
        JsonValue::Array(items) => items.iter_mut().for_each(redact_session_snapshot_ids),
        _ => {}
    }
}

/// Parsed snapshot manifest. Unknown members are preserved in `extra` rather than silently dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotManifest {
    pub title: String,
    pub inputs: Vec<JsonValue>,
    pub workspace: Option<JsonValue>,
    pub replay: Option<JsonValue>,
    pub extra: JsonValue,
}

pub fn parse_snapshot_manifest(text: &str) -> Result<SnapshotManifest, String> {
    let value: JsonValue = dsh_prelude::serde_json::from_str(text)
        .map_err(|error| format!("snapshot manifest must be JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or("snapshot manifest must be an object")?;
    let title = object
        .get("title")
        .and_then(JsonValue::as_str)
        .ok_or("$.title must be a string")?
        .to_string();
    let inputs = object
        .get("inputs")
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(SnapshotManifest {
        title,
        inputs,
        workspace: object.get("workspace").cloned(),
        replay: object.get("replay").cloned(),
        extra: value,
    })
}

pub fn writes_current_session_fixtures(manifest: &SnapshotManifest) -> bool {
    manifest
        .replay
        .as_ref()
        .and_then(|replay| replay.get("writeMode"))
        .and_then(JsonValue::as_str)
        != Some("never")
}

/// Persisted session filename facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedSessionFile {
    pub session_id: String,
    pub version: u32,
    pub extension: String,
}

pub fn persisted_session_filename(session_id: &str, version: u32) -> String {
    format!("{session_id}.v{version}.jsonl")
}

pub fn parse_persisted_session_filename(name: &str) -> Option<PersistedSessionFile> {
    let stem = name.strip_suffix(".jsonl")?;
    let (session_id, version) = stem.rsplit_once(".v")?;
    Some(PersistedSessionFile {
        session_id: session_id.to_string(),
        version: version.parse().ok()?,
        extension: "jsonl".into(),
    })
}

pub fn latest_persisted_session_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut latest: std::collections::HashMap<String, (u32, PathBuf)> =
        std::collections::HashMap::new();
    for path in paths {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            if let Some(file) = parse_persisted_session_filename(name) {
                let replace = latest
                    .get(&file.session_id)
                    .is_none_or(|(version, _)| file.version >= *version);
                if replace {
                    latest.insert(file.session_id, (file.version, path.clone()));
                }
            }
        }
    }
    latest.into_values().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn ids_redact_recursively() {
        let mut v = json!({"sessionId":"abc","x":[{"workspaceId":"w"}]});
        redact_session_snapshot_ids(&mut v);
        assert_eq!(v["sessionId"], "<sessionId>");
        assert_eq!(v["x"][0]["workspaceId"], "<workspaceId>");
    }
    #[test]
    fn filenames_parse_versions() {
        let f = parse_persisted_session_filename("a.v12.jsonl").unwrap();
        assert_eq!(f.version, 12);
        assert_eq!(persisted_session_filename("a", 12), "a.v12.jsonl");
    }
}
