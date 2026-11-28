//! Persisted projection-checkpoint record schema and log-identity rules.
//!
//! Ported from `packages/session/session-projection-cache/src/spec.ts` and the
//! pure identity helpers in `src/index.ts`.

use super::session_types::{SessionHeader, SessionLogOffset, SessionSeqCursor};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

use super::ProjectionCacheError;

pub const PROJECTION_CACHE_DOMAIN_NAME: &str = "session_projcache";
pub const PROJECTION_CACHE_DOMAIN_VERSION: u32 = 7;
pub const PROJECTION_CACHE_COMPATIBLE_VERSIONS: &[u32] = &[3, 4, 5, 6];
pub const PROJECTION_CACHE_TABLE: &str = "sessions";
pub const PREDECESSOR_TITLE_KEY: &str = "title";

/// Static declaration of the `session_projcache` storage domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionCacheDomainSpec {
    pub name: &'static str,
    pub version: u32,
    pub compatible_versions: &'static [u32],
    pub invalid_records: &'static str,
    pub layout: &'static str,
    pub tables: &'static [&'static str],
}

pub const PROJECTION_CACHE_DOMAIN_SPEC: ProjectionCacheDomainSpec = ProjectionCacheDomainSpec {
    name: PROJECTION_CACHE_DOMAIN_NAME,
    version: PROJECTION_CACHE_DOMAIN_VERSION,
    compatible_versions: PROJECTION_CACHE_COMPATIBLE_VERSIONS,
    invalid_records: "backup-and-skip",
    layout: "per-record",
    tables: &[PROJECTION_CACHE_TABLE],
};

/// Checkpoint rows keyed by projection key, preserving JavaScript object
/// insertion order in the durable JSON document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectionCheckpoint {
    entries: Vec<(String, CheckpointRow)>,
}

impl ProjectionCheckpoint {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: String, row: CheckpointRow) -> Option<CheckpointRow> {
        if let Some((_, existing)) = self.entries.iter_mut().find(|(stored, _)| stored == &key) {
            return Some(std::mem::replace(existing, row));
        }
        self.entries.push((key, row));
        None
    }

    pub fn get(&self, key: &str) -> Option<&CheckpointRow> {
        self.entries
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, row)| row)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn values(&self) -> impl Iterator<Item = &CheckpointRow> {
        self.entries.iter().map(|(_, row)| row)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &CheckpointRow)> {
        self.entries.iter().map(|(key, row)| (key, row))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl FromIterator<(String, CheckpointRow)> for ProjectionCheckpoint {
    fn from_iter<T: IntoIterator<Item = (String, CheckpointRow)>>(entries: T) -> Self {
        let mut checkpoint = Self::new();
        for (key, row) in entries {
            checkpoint.insert(key, row);
        }
        checkpoint
    }
}

impl<'a> IntoIterator for &'a ProjectionCheckpoint {
    type Item = (&'a String, &'a CheckpointRow);
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter().collect::<Vec<_>>().into_iter()
    }
}

impl std::ops::Index<&str> for ProjectionCheckpoint {
    type Output = CheckpointRow;

    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).expect("projection checkpoint key is absent")
    }
}

impl Serialize for ProjectionCheckpoint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        use dsh_prelude::serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (key, row) in &self.entries {
            map.serialize_entry(key, row)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ProjectionCheckpoint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        struct CheckpointVisitor;

        impl<'de> dsh_prelude::serde::de::Visitor<'de> for CheckpointVisitor {
            type Value = ProjectionCheckpoint;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a projection checkpoint object")
            }

            fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
            where
                A: dsh_prelude::serde::de::MapAccess<'de>,
            {
                let mut checkpoint = ProjectionCheckpoint::new();
                while let Some((key, row)) = access.next_entry::<String, CheckpointRow>()? {
                    checkpoint.insert(key, row);
                }
                Ok(checkpoint)
            }
        }

        deserializer.deserialize_map(CheckpointVisitor)
    }
}

/// Client-visible projection values keyed by projection key.
pub type ProjectionValues = Map<String, Value>;

/// One persisted checkpoint row: unit state version, inclusive watermark, and
/// the unit's plain-JSON internal state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CheckpointRow {
    #[serde(deserialize_with = "deserialize_js_u64")]
    pub ver: u64,
    pub seq: SessionSeqCursor,
    pub val: Value,
}

/// The stored-log identity a checkpoint record is bound to. Optional fields
/// model records admitted by compatible predecessor domain versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CheckpointIdentity {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_js_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub format_version: Option<u64>,
    #[serde(deserialize_with = "deserialize_js_u64")]
    pub created_at: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub cwd: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_bool",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_seeded: Option<bool>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_log_offset",
        skip_serializing_if = "Option::is_none"
    )]
    pub inherited_event_count: Option<SessionLogOffset>,
}

/// One session's complete stored checkpoint record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CheckpointRecord {
    pub identity: CheckpointIdentity,
    pub rows: ProjectionCheckpoint,
}

/// One projection read cut, with the same wire representation as the
/// TypeScript projection registry's `ProjectionSnapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionSnapshot {
    pub as_of_seq: SessionSeqCursor,
    pub values: ProjectionValues,
}

/// Identity a Session header alone witnesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleIdentity {
    pub format_version: u64,
    pub created_at: u64,
    pub cwd: Option<String>,
    pub is_seeded: bool,
}

/// Complete identity written by the current cache generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentCheckpointIdentity {
    pub lifecycle: LifecycleIdentity,
    pub inherited_event_count: SessionLogOffset,
}

impl CurrentCheckpointIdentity {
    /// Represent this complete current identity in the persisted record form.
    pub fn as_checkpoint_identity(&self) -> CheckpointIdentity {
        CheckpointIdentity {
            format_version: Some(self.lifecycle.format_version),
            created_at: self.lifecycle.created_at,
            cwd: self.lifecycle.cwd.clone(),
            is_seeded: Some(self.lifecycle.is_seeded),
            inherited_event_count: Some(self.inherited_event_count),
        }
    }
}

/// Project a header onto the identity fields a header alone can witness.
pub fn lifecycle_identity_of(header: &SessionHeader) -> LifecycleIdentity {
    LifecycleIdentity {
        format_version: u64::from(header.version),
        created_at: header.created_at,
        cwd: header.cwd.clone(),
        is_seeded: header.is_seeded,
    }
}

/// Project a header and its exact inherited cut onto the complete fold identity.
pub fn identity_of(
    header: &SessionHeader,
    inherited_event_count: SessionLogOffset,
) -> Result<CurrentCheckpointIdentity, ProjectionCacheError> {
    if !header.is_seeded && inherited_event_count.get() != 0 {
        return Err(ProjectionCacheError::InvalidIdentity(
            "unseeded projection-cache identity inherited event count must be 0".to_owned(),
        ));
    }
    Ok(CurrentCheckpointIdentity {
        lifecycle: lifecycle_identity_of(header),
        inherited_event_count,
    })
}

/// Whether a stored record may seed the caller's fold.
pub fn identity_matches(stored: &CheckpointIdentity, expected: &CurrentCheckpointIdentity) -> bool {
    current_lifecycle_matches(stored, &expected.lifecycle)
        && stored
            .inherited_event_count
            .map(SessionLogOffset::get)
            .unwrap_or(0)
            == expected.inherited_event_count.get()
}

/// Whether a stored record was folded from the caller's lifecycle at the
/// current Session format. An absent format generation never matches.
pub fn current_lifecycle_matches(
    stored: &CheckpointIdentity,
    expected: &LifecycleIdentity,
) -> bool {
    stored.format_version == Some(expected.format_version)
        && lifecycle_identity_matches(stored, expected)
}

/// Match one predecessor cache record to the authoritative listed lifecycle.
pub fn predecessor_identity_matches(
    stored: &CheckpointIdentity,
    expected: &LifecycleIdentity,
) -> bool {
    let predecessor = stored
        .format_version
        .map_or(true, |version| version < expected.format_version);
    predecessor && lifecycle_identity_matches(stored, expected)
}

/// Match the format-independent fields that distinguish one Session lifecycle.
pub fn lifecycle_identity_matches(
    stored: &CheckpointIdentity,
    expected: &LifecycleIdentity,
) -> bool {
    stored.created_at == expected.created_at
        && stored.cwd == expected.cwd
        && stored.is_seeded.unwrap_or(false) == expected.is_seeded
}

fn js_number_as_u64(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return Some(integer);
    }
    let number = value.as_f64()?;
    if number.is_finite() && number >= 0.0 && number.fract() == 0.0 && number <= u64::MAX as f64 {
        Some(number as u64)
    } else {
        None
    }
}

fn deserialize_js_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: dsh_prelude::serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    js_number_as_u64(&value)
        .ok_or_else(|| dsh_prelude::serde::de::Error::custom("expected a non-negative integer"))
}

fn deserialize_optional_js_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: dsh_prelude::serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Err(dsh_prelude::serde::de::Error::custom(
            "expected a non-negative integer or an absent field",
        ));
    }
    Ok(Some(js_number_as_u64(&value).ok_or_else(|| {
        dsh_prelude::serde::de::Error::custom("expected a non-negative integer")
    })?))
}

fn deserialize_optional_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: dsh_prelude::serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    value
        .as_str()
        .map(|text| Some(text.to_owned()))
        .ok_or_else(|| {
            dsh_prelude::serde::de::Error::custom("expected a string or an absent field")
        })
}

fn deserialize_optional_bool<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: dsh_prelude::serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    value.as_bool().map(Some).ok_or_else(|| {
        dsh_prelude::serde::de::Error::custom("expected a boolean or an absent field")
    })
}

fn deserialize_optional_log_offset<'de, D>(
    deserializer: D,
) -> Result<Option<SessionLogOffset>, D::Error>
where
    D: dsh_prelude::serde::Deserializer<'de>,
{
    let Some(value) = deserialize_optional_js_u64(deserializer)? else {
        return Ok(None);
    };
    SessionLogOffset::try_from(value)
        .map(Some)
        .map_err(dsh_prelude::serde::de::Error::custom)
}

/// Whether a decoded JSON value follows the source contract's lossless JSON
/// rules. `serde_json::Value` already excludes non-JSON types, sparse arrays,
/// cycles, class instances, and non-finite numbers; negative zero is the one
/// lossy representation still reachable in Rust.
pub fn is_lossless_json_value(value: &Value) -> bool {
    match value {
        Value::Number(number) => number
            .as_f64()
            .map_or(true, |float| !(float == 0.0 && float.is_sign_negative())),
        Value::Array(items) => items.iter().all(is_lossless_json_value),
        Value::Object(object) => object.values().all(is_lossless_json_value),
        Value::Null | Value::Bool(_) | Value::String(_) => true,
    }
}

/// Validate every state in one checkpoint before it is accepted for durable write.
pub fn validate_checkpoint_rows(rows: &ProjectionCheckpoint) -> Result<(), ProjectionCacheError> {
    if rows.values().all(|row| is_lossless_json_value(&row.val)) {
        Ok(())
    } else {
        Err(ProjectionCacheError::NonJsonCheckpoint)
    }
}

/// Validate one whole stored record after schema-shaped deserialization.
pub fn validate_checkpoint_record(record: &CheckpointRecord) -> Result<(), ProjectionCacheError> {
    validate_checkpoint_rows(&record.rows)
}

/// An empty checkpoint object, preserving the explicit construction point used
/// by the TypeScript service's no-row fallback paths.
pub fn empty_checkpoint() -> ProjectionCheckpoint {
    ProjectionCheckpoint::new()
}

/// Whether a stored domain document version is current or declared compatible.
pub fn accepts_domain_version(version: u32) -> bool {
    version == PROJECTION_CACHE_DOMAIN_VERSION
        || PROJECTION_CACHE_COMPATIBLE_VERSIONS.contains(&version)
}
