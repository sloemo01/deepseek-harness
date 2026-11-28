//! Migration unit `u007a` for `packages/credentials/credentials`.
//!
//! Implements the credential-reference key grammars, API-key transport rule,
//! wire-safe record/view vocabulary, and the asynchronous provider seam. The
//! store implementation and file locking live in `credentials-local`; event
//! fan-out integrates through the Cordis owner documented in `README.md`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::{async_trait, futures::future::BoxFuture};

pub mod types {
    pub use super::*;
}

/// Nominal reference to one credential: a POSIX-style environment-variable name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CredentialRef(String);

impl CredentialRef {
    pub fn new(value: impl Into<String>) -> Result<Self, CredentialKeyError> {
        let value = value.into();
        if !is_credential_ref_name(&value) {
            return Err(CredentialKeyError::InvalidRef(value));
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CredentialRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Nominal address of one stored credential record: `<scope>/<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CredentialKey(String);

impl CredentialKey {
    pub fn new(scope: &str, id: &str) -> Result<Self, CredentialKeyError> {
        for segment in [scope, id] {
            if !is_credential_key_segment(segment) {
                return Err(CredentialKeyError::InvalidSegment(segment.to_owned()));
            }
        }
        Ok(Self(format!("{scope}/{id}")))
    }

    pub fn parse(value: impl Into<String>) -> Result<Self, CredentialKeyError> {
        let value = value.into();
        let segments = value.split('/').collect::<Vec<_>>();
        if segments.len() != 2
            || !segments
                .iter()
                .all(|segment| is_credential_key_segment(segment))
        {
            return Err(CredentialKeyError::InvalidKey(value));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn scope(&self) -> &str {
        self.0.split('/').next().expect("validated")
    }
    pub fn id(&self) -> &str {
        self.0.split('/').nth(1).expect("validated")
    }
}

impl std::fmt::Display for CredentialKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialKeyError {
    #[error("credential ref \"{0}\" must match ^[A-Za-z_][A-Za-z0-9_]*$")]
    InvalidRef(String),
    #[error("credential key segment \"{0}\" must match ^[a-z][a-z0-9-]*$")]
    InvalidSegment(String),
    #[error("credential key \"{0}\" must be \"<scope>/<id>\"")]
    InvalidKey(String),
}

pub fn is_credential_ref_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

pub fn is_credential_key_segment(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

pub fn credential_ref(value: impl Into<String>) -> Result<CredentialRef, CredentialKeyError> {
    CredentialRef::new(value)
}

pub fn credential_key(scope: &str, id: &str) -> Result<CredentialKey, CredentialKeyError> {
    CredentialKey::new(scope, id)
}

pub fn parse_credential_key(value: impl Into<String>) -> Result<CredentialKey, CredentialKeyError> {
    CredentialKey::parse(value)
}

/// Why a supplied API key cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiKeyRejection {
    #[serde(rename = "empty")]
    Empty,
    #[serde(rename = "illegalCharacters")]
    IllegalCharacters,
}

/// Judge one supplied API key, trimming surrounding whitespace first.
pub fn normalize_api_key(raw: &str) -> Result<String, ApiKeyRejection> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(ApiKeyRejection::Empty);
    }
    // Printable ASCII, space excluded. This is an HTTP-header transport invariant.
    if !value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err(ApiKeyRejection::IllegalCharacters);
    }
    Ok(value.to_owned())
}

/// A credential the harness itself understands: an api key, provider
/// environment values, or both. Either field may be absent deliberately.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "api-key")]
pub struct ApiKeyRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<std::collections::BTreeMap<String, String>>,
}

/// The product of one authorization grant, kept verbatim for its owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "grant")]
pub struct GrantRecord {
    pub payload: Value,
}

/// One durable credential record, tagged by what the seam may do with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CredentialRecord {
    #[serde(rename = "api-key")]
    ApiKey {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, String>>,
    },
    #[serde(rename = "grant")]
    Grant { payload: Value },
}

impl CredentialRecord {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ApiKey { .. } => "api-key",
            Self::Grant { .. } => "grant",
        }
    }
}

/// Configuration facts and an optional provider-masked preview; never the full value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialInfo {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub writable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedCredential {
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRecordInfo {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRecordEntry {
    pub key: CredentialKey,
    pub kind: String,
}

pub type CredentialMutation<'a> =
    &'a mut (dyn FnMut(Option<CredentialRecord>) -> BoxFuture<'a, Option<CredentialRecord>> + Send);

/// Abstract credential service over the two disjoint key spaces.
#[async_trait]
pub trait CredentialProvider: Send + Sync {
    /// Resolve one reference per operation; callers must not cache across operations.
    async fn resolve(
        &self,
        reference: &CredentialRef,
    ) -> Result<Option<ResolvedCredential>, CredentialStoreError>;
    async fn describe(
        &self,
        reference: &CredentialRef,
    ) -> Result<CredentialInfo, CredentialStoreError>;
    async fn set(&self, reference: &CredentialRef, value: &str)
    -> Result<(), CredentialStoreError>;
    async fn unset(&self, reference: &CredentialRef) -> Result<(), CredentialStoreError>;
    async fn read_record(
        &self,
        key: &CredentialKey,
    ) -> Result<Option<CredentialRecord>, CredentialStoreError>;
    async fn describe_record(
        &self,
        key: &CredentialKey,
    ) -> Result<CredentialRecordInfo, CredentialStoreError>;
    async fn list_records(&self) -> Result<Vec<CredentialRecordEntry>, CredentialStoreError>;
    /// Serialized read-decide-replace under the provider's lock.
    async fn modify_record<'a>(
        &'a self,
        key: &'a CredentialKey,
        mutate: CredentialMutation<'a>,
    ) -> Result<Option<CredentialRecord>, CredentialStoreError>;
    async fn delete_record(&self, key: &CredentialKey) -> Result<(), CredentialStoreError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CredentialStoreError {
    pub message: String,
    pub code: &'static str,
}

impl CredentialStoreError {
    pub fn new(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammars_are_disjoint() {
        assert!(is_credential_ref_name("DEEPSEEK_API_KEY"));
        assert!(!is_credential_ref_name("llm-pi-ai/openai"));
        assert!(credential_key("llm-pi-ai", "openai-codex").is_ok());
        assert!(parse_credential_key("llm-pi-ai/openai-codex").is_ok());
        assert!(parse_credential_key("BAD/openai").is_err());
    }

    #[test]
    fn api_keys_trim_and_reject_non_header_bytes() {
        assert_eq!(normalize_api_key("  sk-abc\t"), Ok("sk-abc".into()));
        assert_eq!(normalize_api_key("   "), Err(ApiKeyRejection::Empty));
        assert_eq!(
            normalize_api_key("sk abc"),
            Err(ApiKeyRejection::IllegalCharacters)
        );
        assert_eq!(
            normalize_api_key("sk-é"),
            Err(ApiKeyRejection::IllegalCharacters)
        );
    }
}
