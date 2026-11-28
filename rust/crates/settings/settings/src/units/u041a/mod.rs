//! Settings service: optimistic revision concurrency, path-addressed mutations
//! (`set`/`unset`), secret redaction on wire reads, and lossless JSON validation.
//!
//! Ported from `packages/settings/settings/src/index.ts`.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Error code for optimistic concurrency conflicts.
pub const SETTINGS_CONFLICT_CODE: &str = "SETTINGS_CONFLICT";

/// Structured settings error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    Conflict { expected: u64, actual: u64 },
    InvalidPath(String),
    InvalidJson(String),
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict { expected, actual } => write!(
                f,
                "{SETTINGS_CONFLICT_CODE}: expected revision {expected}, actual {actual}"
            ),
            Self::InvalidPath(msg) => write!(f, "invalid settings path: {msg}"),
            Self::InvalidJson(msg) => write!(f, "invalid settings json: {msg}"),
        }
    }
}

impl std::error::Error for SettingsError {}

/// Path-addressed settings mutation (`SettingsPathOp`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "op", rename_all = "kebab-case")]
pub enum SettingsPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

/// Snapshot returned to callers (`revision` + JSON document).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SettingsSnapshot {
    pub revision: u64,
    pub values: Value,
}

/// Validate strict lossless JSON (finite numbers, no `-0`).
pub fn validate_settings_json(value: &Value) -> Result<(), SettingsError> {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(SettingsError::InvalidJson("non-finite number".into()));
                }
                if f == 0.0 && f.is_sign_negative() {
                    return Err(SettingsError::InvalidJson("negative zero (-0)".into()));
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                validate_settings_json(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                validate_settings_json(v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn apply_set(root: &mut Value, path: &[String], value: Value) -> Result<(), SettingsError> {
    if path.is_empty() {
        return Err(SettingsError::InvalidPath("path must be nonempty".into()));
    }
    let mut cursor = root;
    for seg in &path[..path.len() - 1] {
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        let map = cursor.as_object_mut().expect("ensured object");
        cursor = map
            .entry(seg.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !cursor.is_object() {
        *cursor = Value::Object(Map::new());
    }
    cursor
        .as_object_mut()
        .expect("ensured object")
        .insert(path[path.len() - 1].clone(), value);
    Ok(())
}

fn apply_unset(root: &mut Value, path: &[String]) -> Result<(), SettingsError> {
    if path.is_empty() {
        return Err(SettingsError::InvalidPath("path must be nonempty".into()));
    }
    let mut cursor = root;
    for seg in &path[..path.len() - 1] {
        let Some(next) = cursor.as_object_mut().and_then(|m| m.get_mut(seg)) else {
            return Ok(());
        };
        cursor = next;
    }
    if let Some(map) = cursor.as_object_mut() {
        map.remove(&path[path.len() - 1]);
    }
    Ok(())
}

fn redact_paths(value: &mut Value, secret_paths: &HashSet<String>, prefix: &str) {
    if let Some(map) = value.as_object_mut() {
        for (k, v) in map.iter_mut() {
            let full = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            if secret_paths.contains(&full) {
                *v = Value::String("***".into());
            } else {
                redact_paths(v, secret_paths, &full);
            }
        }
    }
}

struct SettingsState {
    revision: u64,
    values: Value,
    secret_paths: HashSet<String>,
}

/// Settings service with monotonic revision concurrency and secret-path redaction.
#[derive(Clone)]
pub struct SettingsService {
    state: Arc<RwLock<SettingsState>>,
}

impl Default for SettingsService {
    fn default() -> Self {
        Self::new(Value::Object(Map::new()), HashSet::new())
    }
}

impl SettingsService {
    pub fn new(initial: Value, secret_paths: HashSet<String>) -> Self {
        Self {
            state: Arc::new(RwLock::new(SettingsState {
                revision: 0,
                values: initial,
                secret_paths,
            })),
        }
    }

    pub fn register_secret_path(&self, dotted_path: impl Into<String>) {
        self.state
            .write()
            .expect("settings lock poisoned")
            .secret_paths
            .insert(dotted_path.into());
    }

    /// Read full unredacted settings snapshot (host-local only).
    pub fn snapshot_raw(&self) -> SettingsSnapshot {
        let guard = self.state.read().expect("settings lock poisoned");
        SettingsSnapshot {
            revision: guard.revision,
            values: guard.values.clone(),
        }
    }

    /// Read wire-safe snapshot with `role('secret')` fields redacted.
    pub fn snapshot_redacted(&self) -> SettingsSnapshot {
        let guard = self.state.read().expect("settings lock poisoned");
        let mut cloned = guard.values.clone();
        redact_paths(&mut cloned, &guard.secret_paths, "");
        SettingsSnapshot {
            revision: guard.revision,
            values: cloned,
        }
    }

    /// Apply path operations atomically if `expected_revision` matches current revision.
    pub fn patch(
        &self,
        expected_revision: u64,
        ops: &[SettingsPathOp],
    ) -> Result<SettingsSnapshot, SettingsError> {
        let mut guard = self.state.write().expect("settings lock poisoned");
        if guard.revision != expected_revision {
            return Err(SettingsError::Conflict {
                expected: expected_revision,
                actual: guard.revision,
            });
        }
        let mut next = guard.values.clone();
        for op in ops {
            match op {
                SettingsPathOp::Set { path, value } => {
                    validate_settings_json(value)?;
                    apply_set(&mut next, path, value.clone())?;
                }
                SettingsPathOp::Unset { path } => {
                    apply_unset(&mut next, path)?;
                }
            }
        }
        guard.values = next.clone();
        guard.revision += 1;
        Ok(SettingsSnapshot {
            revision: guard.revision,
            values: next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn optimistic_concurrency_and_secret_redaction() {
        let svc = SettingsService::default();
        svc.register_secret_path("llm.apiKey");

        let s1 = svc
            .patch(
                0,
                &[
                    SettingsPathOp::Set {
                        path: vec!["llm".into(), "apiKey".into()],
                        value: json!("sk-real-secret"),
                    },
                    SettingsPathOp::Set {
                        path: vec!["theme".into()],
                        value: json!("dark"),
                    },
                ],
            )
            .unwrap();
        assert_eq!(s1.revision, 1);

        // Stale revision fails with SETTINGS_CONFLICT.
        assert_eq!(
            svc.patch(0, &[]).unwrap_err(),
            SettingsError::Conflict {
                expected: 0,
                actual: 1
            }
        );

        // Redacted read masks secret, raw read preserves it across sibling updates.
        assert_eq!(svc.snapshot_redacted().values["llm"]["apiKey"], "***");
        svc.patch(
            1,
            &[SettingsPathOp::Set {
                path: vec!["theme".into()],
                value: json!("light"),
            }],
        )
        .unwrap();
        assert_eq!(svc.snapshot_raw().values["llm"]["apiKey"], "sk-real-secret");
    }
}
