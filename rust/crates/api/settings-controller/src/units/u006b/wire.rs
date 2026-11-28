//! Browser/Host wire vocabulary for the Settings and Credentials controllers.
//!
//! These types mirror `packages/api/settings-controller/src/types.ts`,
//! `packages/settings/settings/src/types.ts`, and
//! `packages/credentials/credentials/src/types.ts` field-for-field at the
//! Remote boundary. They are plain JSON data; behavior lives in the
//! controller modules of this unit.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// JSON-compatible value used throughout the settings wire format.
pub type JsonValue = Value;

/// Remote failure shape used by Typert.
///
/// This local facade is deliberately small; the Typert owner crate
/// (`crates/typert/protocol`) is expected to provide the authoritative type
/// during integration. The shape matches the facade other controller units in
/// this workspace use so integration can converge on one definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: JsonValue,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: JsonValue) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    /// `gateway/bad-request`: the payload failed the namespace's own domain
    /// validation. `issues` carries the zod-shaped issue list the TypeScript
    /// oracle attaches.
    pub fn bad_request(message: impl Into<String>, issues: Vec<JsonValue>) -> Self {
        let mut details = serde_json::Map::new();
        details.insert("issues".to_owned(), Value::Array(issues));
        Self::new("gateway/bad-request", message, Value::Object(details))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(
            "gateway/internal",
            message,
            Value::Object(Default::default()),
        )
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(
            "gateway/cancelled",
            message,
            Value::Object(Default::default()),
        )
    }
}

impl fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteFailure {}

/// Rust-native form of TypeScript's `RemoteResult<T>` union.
pub type RemoteResult<T> = Result<T, RemoteFailure>;

/// One schema-declared secret slot inside a redacted namespace value.
///
/// Mirrors `SettingsSecretView` in `dsh-settings/types`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsSecretView {
    /// Path from the section root to the removed field.
    pub path: Vec<String>,
    /// Whether the slot currently holds a value; the value itself never rides.
    pub set: bool,
}

/// When the owner applies changes. The seam currently declares only `live`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingsApplies {
    Live,
}

/// Wire view of one profile plugin entry, always read under `redactSecrets`.
///
/// Mirrors `SettingsNamespaceView` in `dsh-settings/types`. Optional layers
/// are omitted from the serialization when absent, matching the oracle's
/// conditional-spread construction exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsNamespaceView {
    /// Generate a page if no custom page is registered for this instance.
    pub auto_generate: bool,
    /// Namespace key (`llm-deepseek`, `llm-pi-ai`, …).
    pub ns: String,
    /// Serialized schemastery schema envelope.
    pub schema: JsonValue,
    /// Redacted resolved value (schema defaults → composition base → user layer).
    pub value: JsonValue,
    /// Redacted composition base layer, with defaults resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<JsonValue>,
    /// Redacted raw user section, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<JsonValue>,
    /// When the owner applies changes.
    pub applies: SettingsApplies,
    /// Every schema-declared secret slot with its configured state.
    pub secrets: Vec<SettingsSecretView>,
    /// Monotonic revision of the raw entry configuration this view was read at.
    pub revision: i64,
}

/// One path-addressed edit carried by a remote settings write.
///
/// Mirrors `SettingsPathOpView` in `dsh-settings/types`: `set` writes the
/// value at the path, creating intermediate objects; `unset` removes it. The
/// empty path addresses the section root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum SettingsPathOpView {
    Set { path: Vec<String>, value: JsonValue },
    Unset { path: Vec<String> },
}

/// Every profile plugin entry with the deployment facts a configuration page
/// renders around them. Mirrors `SettingsDescribeValue` in `dsh-settings/types`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDescribeValue {
    /// Whether the profile accepts writes; `false` disables every write control.
    pub writable: bool,
    /// Whether the configuration editor owns a local document, without
    /// exposing its Host path.
    pub has_document: bool,
    /// One view per profile plugin entry.
    pub namespaces: Vec<SettingsNamespaceView>,
}

/// Configuration facts and an optional provider-masked preview for one
/// credential reference. The full credential is never part of this view.
///
/// Mirrors `CredentialInfo` in `dsh-credentials/types`. Because the Rust type
/// is closed, the oracle's field-by-field projection is structural here: a
/// provider literally cannot attach extra enumerable fields to this value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CredentialInfo {
    /// Whether resolving the reference would currently return a value.
    pub configured: bool,
    /// Source layer currently supplying the value; absent while unconfigured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Whether the active provider can write this reference.
    pub writable: bool,
    /// Provider-generated masked preview of a stored value; never the full value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<String>,
}

/// One entry of the `credentials.describe` answer map.
pub type CredentialInfoMap = BTreeMap<String, CredentialInfo>;

/// Confirmation that the settings document was handed to the native editor.
///
/// Mirrors `SettingsDocumentOpenValue` in this package's `types.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsDocumentOpenValue {
    pub opened: bool,
}

/// `settings/rejected` details: every seam refusal that is not a stale write.
pub fn settings_rejected_details(ns: &str) -> JsonValue {
    serde_json::json!({ "ns": ns })
}

/// `settings/conflict` details: the stored revision moved after the caller
/// read it.
pub fn settings_conflict_details(ns: &str, expected: i64, actual: i64) -> JsonValue {
    serde_json::json!({ "ns": ns, "expected": expected, "actual": actual })
}

/// `credential/rejected` details. Names only the reference, never the value,
/// so no failure path can carry the value back out.
pub fn credential_rejected_details(reference: &str) -> JsonValue {
    serde_json::json!({ "ref": reference })
}
