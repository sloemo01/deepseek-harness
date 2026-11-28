//! Immutable Session v4 header and inherited-cut validation.
//!
//! Matches `packages/core/session/src/types.ts` and `validation.ts`.

use crate::events::{EventEnvelope, SESSION_FORMAT_VERSION};
use crate::ids::{MAX_SAFE_INTEGER, SessionId, SessionLogOffset};
use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::Value,
    thiserror,
};
use std::path::Path;

/// Retired header fields that must be refused on read.
pub const RETIRED_HEADER_FIELDS: &[&str] = &["seedLength", "sandboxMode", "approvalPolicy"];

/// Origin tag for sessions created by a delegated subagent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOrigin {
    Subagent,
}

/// Ownership state of events returned from persistence or seed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionSeedEventState {
    Detached,
    Frozen,
}

/// Immutable logical Session v4 header stored outside the event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Validated Session header paired with its exact fork-inherited prefix length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStorageMetadata {
    pub meta: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionHeaderError {
    #[error("session header is not a plain JSON record")]
    NotObject,
    #[error("session header has retired field \"{0}\"")]
    RetiredField(String),
    #[error("session header version must be {expected}, got {actual}")]
    UnsupportedVersion {
        id: Option<String>,
        expected: u32,
        actual: u64,
    },
    #[error("session header id \"{actual}\" does not match session id \"{expected}\"")]
    IdMismatch { expected: String, actual: String },
    #[error("session header createdAt must be a non-negative safe integer")]
    InvalidCreatedAt,
    #[error("session header cwd must be an absolute path, got \"{0}\"")]
    RelativeCwd(String),
    #[error("session header delegationDepth must be a non-negative safe integer")]
    InvalidDelegationDepth,
    #[error("session header failed shape validation: {0}")]
    InvalidShape(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InheritedCutError {
    #[error("seeded session requires an explicit constructor seed")]
    MissingSeed,
    #[error("seeded session requires an inherited event count")]
    MissingInheritedCount,
    #[error("unseeded session inherited event count must be 0")]
    NonZeroForUnseeded,
    #[error("session inherited event count exceeds its event log")]
    ExceedsLogLength,
    #[error(
        "seeded session constructor seed must equal its inherited prefix or mark its inherited cut"
    )]
    UnmarkedSnapshotSeed,
    #[error("session inherited event count must identify the final inherited marker")]
    NotFinalInheritedMarker,
}

/// Cross-platform check matching Node's `path.isAbsolute` for POSIX and Windows paths.
pub fn is_absolute_session_path(path: &str) -> bool {
    if Path::new(path).is_absolute() {
        return true;
    }
    let bytes = path.as_bytes();
    if bytes.starts_with(b"\\\\") || bytes.starts_with(b"//") {
        return true;
    }
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

impl SessionHeader {
    /// Build a minimal current-format (v4) unseeded header.
    pub fn new(id: SessionId, created_at: u64) -> Self {
        Self {
            version: SESSION_FORMAT_VERSION,
            id,
            created_at,
            is_seeded: false,
            cwd: None,
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    /// Validate header invariants, optionally asserting an expected `SessionId`.
    pub fn validate(&self, expected_id: Option<&SessionId>) -> Result<(), SessionHeaderError> {
        if self.version != SESSION_FORMAT_VERSION {
            return Err(SessionHeaderError::UnsupportedVersion {
                id: Some(self.id.as_str().to_owned()),
                expected: SESSION_FORMAT_VERSION,
                actual: u64::from(self.version),
            });
        }
        if let Some(expected) = expected_id
            && &self.id != expected
        {
            return Err(SessionHeaderError::IdMismatch {
                expected: expected.as_str().to_owned(),
                actual: self.id.as_str().to_owned(),
            });
        }
        if self.created_at > MAX_SAFE_INTEGER {
            return Err(SessionHeaderError::InvalidCreatedAt);
        }
        if let Some(cwd) = &self.cwd
            && !is_absolute_session_path(cwd)
        {
            return Err(SessionHeaderError::RelativeCwd(cwd.clone()));
        }
        if let Some(depth) = self.delegation_depth
            && depth > MAX_SAFE_INTEGER
        {
            return Err(SessionHeaderError::InvalidDelegationDepth);
        }
        Ok(())
    }
}

/// Validate a raw JSON header value, refusing foreign format versions and retired
/// fields before structural decoding.
pub fn validate_session_header_value(
    value: &Value,
    expected_id: Option<&SessionId>,
) -> Result<SessionHeader, SessionHeaderError> {
    let Some(map) = value.as_object() else {
        return Err(SessionHeaderError::NotObject);
    };
    if let Some(version) = map.get("version").and_then(Value::as_u64)
        && version != u64::from(SESSION_FORMAT_VERSION)
    {
        return Err(SessionHeaderError::UnsupportedVersion {
            id: map.get("id").and_then(Value::as_str).map(str::to_owned),
            expected: SESSION_FORMAT_VERSION,
            actual: version,
        });
    }
    for &retired in RETIRED_HEADER_FIELDS {
        if map.contains_key(retired) {
            return Err(SessionHeaderError::RetiredField(retired.to_owned()));
        }
    }
    let header: SessionHeader = dsh_prelude::serde_json::from_value(value.clone())
        .map_err(|err| SessionHeaderError::InvalidShape(err.to_string()))?;
    header.validate(expected_id)?;
    Ok(header)
}

/// Whether an event is the tagged fork-inheritance marker `session/end-seed { inherited: true }`.
pub fn is_inherited_seed_marker(event: &EventEnvelope) -> bool {
    event.kind == "session/end-seed"
        && event
            .data
            .as_object()
            .and_then(|map| map.get("inherited"))
            .and_then(Value::as_bool)
            == Some(true)
}

/// Find the inherited event count from the last tagged `session/end-seed` marker, if any.
pub fn find_inherited_event_count(events: &[EventEnvelope]) -> SessionLogOffset {
    events
        .iter()
        .rposition(is_inherited_seed_marker)
        .and_then(|idx| SessionLogOffset::try_from(idx as u64).ok())
        .unwrap_or_default()
}

/// Validate the inherited cut against a validated header and event slice.
pub fn validate_inherited_cut(
    header: &SessionHeader,
    has_seed: bool,
    supplied: Option<SessionLogOffset>,
    events: &[EventEnvelope],
    snapshot_mode: bool,
) -> Result<SessionLogOffset, InheritedCutError> {
    if header.is_seeded && !has_seed {
        return Err(InheritedCutError::MissingSeed);
    }
    if header.is_seeded && supplied.is_none() {
        return Err(InheritedCutError::MissingInheritedCount);
    }
    let cut = supplied.unwrap_or_default();
    if !header.is_seeded && cut.get() != 0 {
        return Err(InheritedCutError::NonZeroForUnseeded);
    }
    let cut_usize = cut.get() as usize;
    if cut_usize > events.len() {
        return Err(InheritedCutError::ExceedsLogLength);
    }
    let marked_seed = events.get(cut_usize).is_some_and(is_inherited_seed_marker);
    if snapshot_mode && header.is_seeded && cut_usize != events.len() && !marked_seed {
        return Err(InheritedCutError::UnmarkedSnapshotSeed);
    }
    if marked_seed
        && events
            .get(cut_usize + 1..)
            .is_some_and(|rest| rest.iter().any(is_inherited_seed_marker))
    {
        return Err(InheritedCutError::NotFinalInheritedMarker);
    }
    Ok(cut)
}

/// Whether a fresh fork child must append its tagged `session/end-seed` marker.
pub fn needs_inherited_seed_marker(
    header: &SessionHeader,
    events: &[EventEnvelope],
    inherited_event_count: SessionLogOffset,
) -> bool {
    header.is_seeded
        && !events
            .get(inherited_event_count.get() as usize)
            .is_some_and(is_inherited_seed_marker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::SessionSeq;
    use dsh_prelude::serde_json::json;

    #[test]
    fn refuses_foreign_version_before_shape_checks_and_rejects_retired_fields() {
        let future = json!({"version": 99, "id": "s1", "futureOnlyField": true});
        assert_eq!(
            validate_session_header_value(&future, None),
            Err(SessionHeaderError::UnsupportedVersion {
                id: Some("s1".into()),
                expected: 4,
                actual: 99,
            })
        );

        let retired = json!({
            "version": 4,
            "id": "s1",
            "createdAt": 100,
            "isSeeded": false,
            "sandboxMode": "off"
        });
        assert_eq!(
            validate_session_header_value(&retired, None),
            Err(SessionHeaderError::RetiredField("sandboxMode".into()))
        );
    }

    #[test]
    fn validates_cwd_and_inherited_cut_rules() {
        let bad_cwd = json!({
            "version": 4,
            "id": "s1",
            "createdAt": 100,
            "isSeeded": false,
            "cwd": "relative/path"
        });
        assert!(matches!(
            validate_session_header_value(&bad_cwd, None),
            Err(SessionHeaderError::RelativeCwd(_))
        ));

        let mut header = SessionHeader::new(SessionId::from("s1"), 100);
        header.is_seeded = true;
        let marker = EventEnvelope {
            kind: "session/end-seed".into(),
            seq: SessionSeq::try_from(1).unwrap(),
            time: 100,
            data: json!({"inherited": true}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        let prefix = EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 100,
            data: json!({"turn": 1}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        let events = vec![prefix, marker];
        assert_eq!(find_inherited_event_count(&events).get(), 1);
        assert_eq!(
            validate_inherited_cut(
                &header,
                true,
                Some(SessionLogOffset::try_from(1).unwrap()),
                &events,
                true
            ),
            Ok(SessionLogOffset::try_from(1).unwrap())
        );
        assert!(!needs_inherited_seed_marker(
            &header,
            &events,
            SessionLogOffset::try_from(1).unwrap()
        ));
    }
}
