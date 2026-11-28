//! The `workingDirectory` Session projection owned by this package.
//!
//! Exact port of the oracle registration:
//!
//! ```text
//! key: 'workingDirectory', stateVersion: 3
//! stateSchema: zod.string().min(1).refine(isAbsolute).nullable()
//! init:  header => header.cwd ?? null
//! apply: (state, event) => event.type === 'workspace-root/change' ? event.data.cwd : state
//! wire:  identity view
//! ```
//!
//! Readers ignore the deprecated `working-directory/change` event: a Session
//! that holds one resumes in its original project, or in the directory of its
//! last `workspace-root/change` — matching the oracle, where that event has no
//! writer and no fold branch.

use std::path::Path;

use dsh_prelude::serde_json::Value;

use super::error::HarnessError;
use super::facades::SessionEventSnapshot;

/// Projection key registered with `sessionProjections`.
pub const WORKING_DIRECTORY_PROJECTION_KEY: &str = "workingDirectory";

/// Durable state version of the projection registration.
pub const WORKING_DIRECTORY_STATE_VERSION: u32 = 3;

/// Node `path.isAbsolute` semantics for the host platform: the oracle validates
/// execution-world paths in the execution world's own path grammar.
pub fn is_absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
}

/// Validate one persisted or wire-projected state against the registered
/// schema: nullable string, minimum length 1, absolute when present.
///
/// Validation lives at the durable/wire boundary only; the in-memory fold
/// trusts typed same-process producers.
pub fn validate_directory_state(value: &Value) -> Result<Option<String>, HarnessError> {
    if value.is_null() {
        return Ok(None);
    }
    let Some(text) = value.as_str() else {
        return Err(HarnessError::plain(
            "working-directory: projection state must be a string or null",
        ));
    };
    if text.is_empty() {
        return Err(HarnessError::plain(
            "working-directory: projection state must not be empty",
        ));
    }
    if !is_absolute(text) {
        return Err(HarnessError::plain(format!(
            "working-directory: projection state must be absolute: {text:?}"
        )));
    }
    Ok(Some(text.to_string()))
}

/// Fold one Session's log into the projection state, exactly as
/// `init`/`apply` do over the durable events in order:
///
/// - the initial state is the immutable header's original project or null;
/// - each `workspace-root/change` replaces the state wholesale;
/// - every other event, including deprecated `working-directory/change`,
///   leaves the state untouched.
///
/// Returns `None` when nothing is recorded, which callers distinguish from
/// every real directory because the schema forbids empty and relative values.
pub fn fold_working_directory(
    header_cwd: Option<&str>,
    events: &[SessionEventSnapshot],
) -> Option<String> {
    let mut state = header_cwd.map(str::to_string);
    for event in events {
        if event.type_ == "workspace-root/change" {
            if let Some(cwd) = event.data.get("cwd").and_then(Value::as_str) {
                state = Some(cwd.to_string());
            }
        }
    }
    state
}
