//! Adapters between pi-ai's auth model and the Harness credential plane.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::path::PathBuf;
use std::sync::Arc;

use dsh_cordis::Context;
use dsh_credentials_credentials::units::u007a::{
    CredentialKey, CredentialKeyError, CredentialProvider, CredentialRecord, CredentialStoreError,
    credential_key, credential_ref, is_credential_key_segment, is_credential_ref_name,
};
use dsh_llm_llm::units::u085a::LlmError;
use dsh_prelude::futures::future::BoxFuture;
use dsh_util_launch_environment::units::u078a::{
    DSH_LAUNCH_ENVIRONMENT_KEY, LaunchEnvironmentSnapshot, process_launch_environment_snapshot,
};
use serde_json::Value;

/// The record scope every credential this adapter family stores is written under.
pub const RECORD_SCOPE: &str = "llm-pi-ai";

/// Service wrapper published under Cordis's `credentials` key. The wrapper is
/// necessary because Rust trait objects cannot be recovered directly through
/// the type-erased `Context::get<T>` API.
#[derive(Clone)]
pub struct HarnessCredentialService(pub Arc<dyn CredentialProvider>);

/// The record address for one pi-ai provider id.
pub fn record_key_for(provider_id: &str) -> Result<CredentialKey, CredentialKeyError> {
    credential_key(RECORD_SCOPE, provider_id)
}

/// The JSON image of one grant payload. Rust's `Value` is already confined to
/// JSON-representable data, so recursion is the faithful boundary operation:
/// arrays and plain objects are rebuilt without changing representable members.
pub fn json_image(value: &Value) -> Value {
    match value {
        Value::Array(entries) => Value::Array(entries.iter().map(json_image).collect()),
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, member)| (key.clone(), json_image(member)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// pi-ai's credential union at its actual JSON boundary. API-key credentials
/// are structural; OAuth credentials are owner-verbatim extension JSON.
pub type PiAiCredential = Value;

/// Construct the structural API-key credential shape.
pub fn api_key_credential(
    key: Option<String>,
    env: Option<BTreeMap<String, String>>,
) -> PiAiCredential {
    let mut object = serde_json::Map::new();
    object.insert("type".into(), Value::String("api_key".into()));
    if let Some(key) = key {
        object.insert("key".into(), Value::String(key));
    }
    if let Some(env) = env {
        object.insert(
            "env".into(),
            Value::Object(
                env.into_iter()
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect(),
            ),
        );
    }
    Value::Object(object)
}

/// Translate a stored record into the credential pi-ai expects.
pub fn to_pi_credential(record: Option<&CredentialRecord>) -> Option<PiAiCredential> {
    match record? {
        CredentialRecord::ApiKey { key, env } => Some(api_key_credential(key.clone(), env.clone())),
        CredentialRecord::Grant { payload } => Some(payload.clone()),
    }
}

/// Translate a pi-ai credential into the record to store.
pub fn to_record(credential: &PiAiCredential) -> CredentialRecord {
    if credential.get("type").and_then(Value::as_str) == Some("api_key") {
        let key = credential
            .get("key")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let env = credential.get("env").and_then(Value::as_object).map(|env| {
            env.iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_owned()))
                })
                .collect::<BTreeMap<_, _>>()
        });
        CredentialRecord::ApiKey { key, env }
    } else {
        CredentialRecord::Grant {
            payload: json_image(credential),
        }
    }
}

/// Errors surfaced by the auth adapters. Harness-owned failures keep their
/// exact `LlmError` codes; backing-store failures propagate as storage failures.
#[derive(Debug)]
pub enum PiAiAuthError {
    Llm(LlmError),
    Store(CredentialStoreError),
    Key(CredentialKeyError),
}

impl Display for PiAiAuthError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Llm(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
            Self::Key(error) => error.fmt(f),
        }
    }
}

impl Error for PiAiAuthError {}

impl From<LlmError> for PiAiAuthError {
    fn from(error: LlmError) -> Self {
        Self::Llm(error)
    }
}
impl From<CredentialStoreError> for PiAiAuthError {
    fn from(error: CredentialStoreError) -> Self {
        Self::Store(error)
    }
}
impl From<CredentialKeyError> for PiAiAuthError {
    fn from(error: CredentialKeyError) -> Self {
        Self::Key(error)
    }
}

fn no_store() -> LlmError {
    LlmError::new(
        "llm-pi-ai: this composition mounts no credentials service, so there is nowhere to store the credential a sign-in produces; mount one (dsh-credentials-local) to sign in",
        "NO_CREDENTIAL_STORE",
    )
}

fn unstororable_provider(provider_id: &str) -> LlmError {
    LlmError::new(
        format!(
            "llm-pi-ai: provider id \"{provider_id}\" cannot address a stored credential record (a record id is a lowercase hyphenated identifier); authenticate this route through apiKeyEnv instead of a stored credential"
        ),
        "UNSTORABLE_PROVIDER_ID",
    )
}

pub type PiCredentialMutation<'a> =
    &'a mut (dyn FnMut(Option<PiAiCredential>) -> BoxFuture<'a, Option<PiAiCredential>> + Send);

/// A pi-ai `CredentialStore` over Harness credential records.
#[derive(Clone)]
pub struct PiAiCredentialStore {
    credentials: Option<Arc<dyn CredentialProvider>>,
}

impl PiAiCredentialStore {
    pub fn new(credentials: Option<Arc<dyn CredentialProvider>>) -> Self {
        Self { credentials }
    }

    fn writable_store(&self) -> Result<&Arc<dyn CredentialProvider>, PiAiAuthError> {
        self.credentials.as_ref().ok_or_else(|| no_store().into())
    }

    /// Read the stored credential, possibly expired. Invalid route keys are absent by construction.
    pub async fn read(&self, provider_id: &str) -> Result<Option<PiAiCredential>, PiAiAuthError> {
        let Some(credentials) = &self.credentials else {
            return Ok(None);
        };
        if !is_credential_key_segment(provider_id) {
            return Ok(None);
        }
        let key = record_key_for(provider_id)?;
        Ok(to_pi_credential(
            credentials.read_record(&key).await?.as_ref(),
        ))
    }

    /// List only records owned by this adapter family, in backing-store order.
    pub async fn list(&self) -> Result<Vec<(String, String)>, PiAiAuthError> {
        let Some(credentials) = &self.credentials else {
            return Ok(Vec::new());
        };
        let stored = credentials.list_records().await?;
        Ok(stored
            .into_iter()
            .filter(|entry| entry.key.scope() == RECORD_SCOPE)
            .map(|entry| {
                (
                    entry.key.id().to_owned(),
                    if entry.kind == "api-key" {
                        "api_key".to_owned()
                    } else {
                        "oauth".to_owned()
                    },
                )
            })
            .collect())
    }

    /// Serialized read-decide-replace under the credential provider's lock.
    pub async fn modify(
        &self,
        provider_id: &str,
        mutate: PiCredentialMutation<'_>,
    ) -> Result<Option<PiAiCredential>, PiAiAuthError> {
        if !is_credential_key_segment(provider_id) {
            return Err(unstororable_provider(provider_id).into());
        }
        let credentials = self.writable_store()?;
        let key = record_key_for(provider_id)?;
        let mut bridge =
            |current: Option<CredentialRecord>| -> BoxFuture<'_, Option<CredentialRecord>> {
                let current = to_pi_credential(current.as_ref());
                let next = mutate(current);
                Box::pin(async move { next.await.as_ref().map(to_record) })
            };
        let stored = credentials.modify_record(&key, &mut bridge).await?;
        Ok(to_pi_credential(stored.as_ref()))
    }

    /// Remove a credential. Invalid route keys have nothing to remove.
    pub async fn delete(&self, provider_id: &str) -> Result<(), PiAiAuthError> {
        if !is_credential_key_segment(provider_id) {
            return Ok(());
        }
        let credentials = self.writable_store()?;
        let key = record_key_for(provider_id)?;
        credentials.delete_record(&key).await?;
        Ok(())
    }
}

/// Extract the credential-backed pi-ai store from a Cordis context.
pub fn credential_store_from(ctx: &Context) -> PiAiCredentialStore {
    let credentials = ctx
        .get::<HarnessCredentialService>("credentials")
        .map(|service| service.0.clone());
    PiAiCredentialStore::new(credentials)
}

fn launch_environment_of(ctx: &Context) -> LaunchEnvironmentSnapshot {
    ctx.get::<LaunchEnvironmentSnapshot>(DSH_LAUNCH_ENVIRONMENT_KEY)
        .map(|snapshot| (*snapshot).clone())
        .unwrap_or_else(process_launch_environment_snapshot)
}

/// A pi-ai `AuthContext` over the Harness credential plane and host filesystem.
#[derive(Clone)]
pub struct PiAiAuthContext {
    credentials: Option<Arc<dyn CredentialProvider>>,
    launch_environment: LaunchEnvironmentSnapshot,
}

impl PiAiAuthContext {
    pub fn new(
        credentials: Option<Arc<dyn CredentialProvider>>,
        launch_environment: LaunchEnvironmentSnapshot,
    ) -> Self {
        Self {
            credentials,
            launch_environment,
        }
    }

    /// Resolve environment names from the credential seam first, then launch layers.
    pub async fn env(&self, name: &str) -> Result<Option<String>, PiAiAuthError> {
        if is_credential_ref_name(name) {
            if let Some(credentials) = &self.credentials {
                let reference = credential_ref(name)?;
                if let Some(hit) = credentials.resolve(&reference).await? {
                    return Ok(Some(hit.value));
                }
            }
        }
        Ok(self.launch_environment.get(name).map(|entry| entry.value))
    }

    /// Check host filesystem existence, expanding only a leading `~`.
    pub async fn file_exists(&self, path: &str) -> bool {
        let expanded = if path == "~" || path.starts_with("~/") {
            let Some(home) = home_dir() else {
                return false;
            };
            let sliced = path.get(1..).unwrap_or_default();
            let rest = sliced.strip_prefix('/').unwrap_or(sliced);
            if rest.is_empty() {
                home
            } else {
                home.join(rest)
            }
        } else {
            PathBuf::from(path)
        };
        tokio::fs::try_exists(expanded).await.unwrap_or(false)
    }
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Extract the ambient auth context from a Cordis context.
pub fn auth_context_from(ctx: &Context) -> PiAiAuthContext {
    let credentials = ctx
        .get::<HarnessCredentialService>("credentials")
        .map(|service| service.0.clone());
    PiAiAuthContext::new(credentials, launch_environment_of(ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn credentials_round_trip_shapes() {
        let credential = api_key_credential(
            Some("sk-live".into()),
            Some(BTreeMap::from([("ACCOUNT_ID".into(), "acct-1".into())])),
        );
        let record = to_record(&credential);
        assert_eq!(to_pi_credential(Some(&record)), Some(credential));

        let grant =
            json!({"type":"oauth","access":"at","refresh":"rt","expires":42,"accountId":"acc"});
        let record = to_record(&grant);
        assert_eq!(to_pi_credential(Some(&record)), Some(grant));
    }

    #[test]
    fn record_scope_is_fixed() {
        let key = record_key_for("openai-codex").unwrap();
        assert_eq!(key.as_str(), "llm-pi-ai/openai-codex");
    }
}
