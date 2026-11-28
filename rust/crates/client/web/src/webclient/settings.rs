//! Browser settings, model, credential/account, and agent-preset panels.
//!
//! This module is the platform-neutral half of the WEB-UI-011 lane. It owns
//! exact Remote endpoint payloads, bounded snapshots, and escaped semantic
//! markup. Renderer adapters (the WASM/Leptos adapter and the static SSR slot
//! renderer) consume these projections; neither adapter rewrites wire names or
//! business rules.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// Canonical unary Remote endpoints. The string values are wire contracts; the
// browser client must not invent REST aliases for them.
pub const SETTINGS_DESCRIBE_ENDPOINT: &str = "settings/describe";
pub const SETTINGS_UPDATE_ENDPOINT: &str = "settings/update";
pub const SETTINGS_REPLACE_ENDPOINT: &str = "settings/replace";
pub const SETTINGS_MUTATE_ENDPOINT: &str = "settings/mutate";
pub const SETTINGS_OPEN_DOCUMENT_ENDPOINT: &str = "settings/openSettingsDocument";
pub const SESSION_SELECT_MODEL_ENDPOINT: &str = "session/selectModel";
pub const SESSION_MODEL_CATALOG_ENDPOINT: &str = "session/modelCatalog";
pub const CREDENTIALS_DESCRIBE_ENDPOINT: &str = "credentials/describe";
pub const CREDENTIALS_SET_ENDPOINT: &str = "credentials/set";
pub const CREDENTIALS_UNSET_ENDPOINT: &str = "credentials/unset";
pub const LLM_LIST_PROVIDERS_ENDPOINT: &str = "llm/listProviders";
pub const LLM_LIST_CONFIGURABLE_PROVIDERS_ENDPOINT: &str = "llm/listConfigurableProviders";
pub const LLM_DISCOVER_MODELS_ENDPOINT: &str = "llm/discoverModels";
pub const AGENT_PRESETS_LIST_ENDPOINT: &str = "agentPresets/list";
pub const AGENT_PRESETS_READ_ENDPOINT: &str = "agentPresets/read";
pub const AGENT_PRESETS_SELECT_ENDPOINT: &str = "agentPresets/select";
pub const ACCOUNT_WATCH_ENDPOINT: &str = "account/watch";
pub const ACCOUNT_GET_PROFILE_ENDPOINT: &str = "account/getProfile";
pub const ACCOUNT_GET_BALANCE_ENDPOINT: &str = "account/getBalance";
pub const ACCOUNT_START_SIGN_IN_ENDPOINT: &str = "account/startSignIn";
pub const ACCOUNT_CANCEL_SIGN_IN_ENDPOINT: &str = "account/cancelSignIn";
pub const ACCOUNT_SIGN_OUT_ENDPOINT: &str = "account/signOut";
pub const ACCOUNT_HAS_RUNNING_TASKS_ENDPOINT: &str = "account/hasRunningAccountTasks";

/// Settings namespace owning the agent-preset default in the Host settings document.
pub const AGENT_PRESET_SETTINGS_NS: &str = "agent-preset-registry";
/// Oracle credential describe fan-out bound.
pub const MAX_DESCRIBE_REFS: usize = 64;
/// Browser retained-state budgets. They are hard caps rather than visual
/// pagination hints: an over-budget answer is rejected and never installed.
pub const MAX_SETTINGS_NAMESPACES: usize = 64;
pub const MAX_SETTINGS_DESCRIBE_BYTES: usize = 1024 * 1024;
pub const MAX_SETTINGS_DOCUMENT_EDIT_BYTES: usize = 256 * 1024;
pub const MAX_MODEL_GROUPS: usize = 64;
pub const MAX_MODELS_PER_GROUP: usize = 256;
pub const MAX_MODEL_CATALOG_BYTES: usize = 512 * 1024;
pub const MAX_AGENT_PRESETS: usize = 256;
pub const MAX_AGENT_PRESET_DOCUMENT_BYTES: usize = 128 * 1024;
pub const MAX_PROVIDER_ROWS: usize = 128;
pub const MAX_PANEL_FAILURE_BYTES: usize = 16 * 1024;
pub const MAX_ACCOUNT_VIEW_BYTES: usize = 16 * 1024;

fn json_size(value: &Value) -> usize {
    serde_json::to_string(value).map_or(usize::MAX, |text| text.len())
}

fn bounded_failure(kind: &str, limit: usize, actual: usize) -> SettingsPanelError {
    SettingsPanelError::new(
        "browser/settings-memory-budget",
        format!("{kind} uses {actual} bytes/items, exceeding the browser budget of {limit}"),
    )
}

/// Structured UI/transport failure. Secret values are never part of this type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPanelError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

impl SettingsPanelError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.len() > MAX_PANEL_FAILURE_BYTES {
            message.truncate(MAX_PANEL_FAILURE_BYTES);
        }
        Self {
            code: code.into(),
            message,
            details: Value::Null,
        }
    }
}

impl fmt::Display for SettingsPanelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SettingsPanelError {}

/// Redacted secret marker in a settings namespace.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsSecretView {
    #[serde(default)]
    pub path: Vec<String>,
    #[serde(default)]
    pub set: bool,
}

/// Redacted settings namespace view exactly as `settings/describe` projects it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsNamespaceView {
    pub ns: String,
    #[serde(default)]
    pub auto_generate: bool,
    #[serde(default)]
    pub schema: Value,
    #[serde(default)]
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<Value>,
    #[serde(default)]
    pub applies: bool,
    #[serde(default)]
    pub secrets: Vec<SettingsSecretView>,
    #[serde(default)]
    pub revision: u64,
}

/// Answer of `settings/describe`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDescribeValue {
    #[serde(default)]
    pub writable: bool,
    #[serde(default)]
    pub has_document: bool,
    #[serde(default)]
    pub namespaces: Vec<SettingsNamespaceView>,
}

/// Path-addressed settings write operation accepted by `settings/mutate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum SettingsPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

/// Credential metadata. This type deliberately has no secret value field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CredentialInfo {
    #[serde(default)]
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub writable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<String>,
}

/// Model identity selected for one Session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// One model row in the Host catalog. Extension metadata stays JSON so newer
/// Host generations do not make the browser reject otherwise valid catalogs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalogModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelProviderGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub models: Vec<ModelCatalogModel>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalogFailure {
    pub id: String,
    pub name: String,
    pub message: String,
}

/// Provider-grouped model catalog answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    #[serde(rename = "default")]
    pub default_selection: ModelSelection,
    #[serde(default)]
    pub routable_providers: Vec<String>,
    #[serde(default)]
    pub groups: Vec<ModelProviderGroup>,
    #[serde(default)]
    pub failures: Vec<ModelCatalogFailure>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionSelectModelValue {
    pub selected: ModelSelection,
}

/// Agent-preset roster row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresetRow {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentPresetRoster {
    #[serde(default)]
    pub presets: Vec<AgentPresetRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresetDocument {
    pub agent_preset: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountLinks {
    pub usage_url: String,
    pub top_up_url: String,
}

/// Safe sign-in attempt projection. It carries no authorization tokens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInAttemptView {
    pub id: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

/// Safe account snapshot. Profile/balance details remain redacted Host values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccountView {
    pub status: String,
    #[serde(default)]
    pub links: AccountLinks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<SignInAttemptView>,
}

/// One ordered account stream update.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccountUpdate {
    #[serde(rename = "type")]
    pub kind: String,
    pub state: AccountView,
}

pub fn validate_account_view(value: &AccountView) -> Result<(), SettingsPanelError> {
    let bytes = serde_json::to_value(value).map_or(usize::MAX, |json| json_size(&json));
    if bytes > MAX_ACCOUNT_VIEW_BYTES {
        return Err(bounded_failure(
            "account view bytes",
            MAX_ACCOUNT_VIEW_BYTES,
            bytes,
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountClientMetadata {
    pub version: String,
    pub locale: String,
    pub timezone_offset_seconds: i64,
}

/// Validate the credential reference grammar enforced by the Host.
pub fn valid_credential_ref(reference: &str) -> bool {
    let mut chars = reference.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Exact `<ROUTE>_API_KEY` convention used by the Models page.
pub fn derive_key_ref(provider: &str) -> String {
    let mut output = String::new();
    let mut separated = false;
    for ch in provider.chars().flat_map(char::to_uppercase) {
        if ch.is_ascii_alphanumeric() {
            output.push(ch);
            separated = false;
        } else if !separated {
            output.push('_');
            separated = true;
        }
    }
    output.push_str("_API_KEY");
    output
}

/// Validate and account a settings describe answer before it enters retained state.
pub fn validate_settings_describe(value: &SettingsDescribeValue) -> Result<(), SettingsPanelError> {
    if value.namespaces.len() > MAX_SETTINGS_NAMESPACES {
        return Err(bounded_failure(
            "settings namespace count",
            MAX_SETTINGS_NAMESPACES,
            value.namespaces.len(),
        ));
    }
    let bytes = json_size(&serde_json::to_value(value).unwrap_or(Value::Null));
    if bytes > MAX_SETTINGS_DESCRIBE_BYTES {
        return Err(bounded_failure(
            "settings describe payload",
            MAX_SETTINGS_DESCRIBE_BYTES,
            bytes,
        ));
    }
    let mut names = BTreeSet::new();
    for namespace in &value.namespaces {
        if namespace.ns.is_empty() {
            return Err(SettingsPanelError::new(
                "gateway/result-invalid",
                "settings/describe returned an empty namespace name",
            ));
        }
        if !names.insert(namespace.ns.clone()) {
            return Err(SettingsPanelError::new(
                "gateway/result-invalid",
                format!(
                    "settings/describe returned duplicate namespace {}",
                    namespace.ns
                ),
            ));
        }
    }
    Ok(())
}

/// Validate and account one model catalog before it enters retained state.
pub fn validate_model_catalog(value: &ModelCatalog) -> Result<(), SettingsPanelError> {
    if value.groups.len() > MAX_MODEL_GROUPS {
        return Err(bounded_failure(
            "model provider group count",
            MAX_MODEL_GROUPS,
            value.groups.len(),
        ));
    }
    for group in &value.groups {
        if group.models.len() > MAX_MODELS_PER_GROUP {
            return Err(bounded_failure(
                "model count in one provider group",
                MAX_MODELS_PER_GROUP,
                group.models.len(),
            ));
        }
    }
    let bytes = json_size(&serde_json::to_value(value).unwrap_or(Value::Null));
    if bytes > MAX_MODEL_CATALOG_BYTES {
        return Err(bounded_failure(
            "model catalog payload",
            MAX_MODEL_CATALOG_BYTES,
            bytes,
        ));
    }
    Ok(())
}

/// Validate and account one preset roster before it enters retained state.
pub fn validate_agent_preset_roster(value: &AgentPresetRoster) -> Result<(), SettingsPanelError> {
    if value.presets.len() > MAX_AGENT_PRESETS {
        return Err(bounded_failure(
            "agent preset count",
            MAX_AGENT_PRESETS,
            value.presets.len(),
        ));
    }
    Ok(())
}

/// Validate the editable JSON document text before a write is attempted.
pub fn validate_document_edit(text: &str) -> Result<Value, SettingsPanelError> {
    if text.len() > MAX_SETTINGS_DOCUMENT_EDIT_BYTES {
        return Err(bounded_failure(
            "settings document edit",
            MAX_SETTINGS_DOCUMENT_EDIT_BYTES,
            text.len(),
        ));
    }
    serde_json::from_str(text).map_err(|error| {
        SettingsPanelError::new(
            "browser/settings-document-invalid-json",
            format!("settings document JSON is invalid: {error}"),
        )
    })
}

/// Reject an over-large preset composition document before retaining it.
pub fn validate_agent_preset_document(
    value: &AgentPresetDocument,
) -> Result<(), SettingsPanelError> {
    if value.content.len() > MAX_AGENT_PRESET_DOCUMENT_BYTES {
        return Err(bounded_failure(
            "agent preset document",
            MAX_AGENT_PRESET_DOCUMENT_BYTES,
            value.content.len(),
        ));
    }
    Ok(())
}

/// Universal Remote unary transport used by the platform-neutral client.
/// Browser WASM binds this to Fetch; tests bind it to an in-memory host.
#[async_trait::async_trait(?Send)]
pub trait BrowserUnaryRemote {
    async fn call(&self, endpoint: &str, args: Value) -> Result<Value, SettingsPanelError>;
}

fn invalid_result(endpoint: &str, error: impl fmt::Display) -> SettingsPanelError {
    SettingsPanelError::new(
        "gateway/result-invalid",
        format!("{endpoint} returned an invalid result: {error}"),
    )
}

/// Canonical Typert unary client for every settings-lane namespace. Argument
/// object keys are generated Remote parameter names, not positional arrays.
pub struct BrowserSettingsRemote<T> {
    transport: T,
}

impl<T> BrowserSettingsRemote<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }
}

impl<T: BrowserUnaryRemote> BrowserSettingsRemote<T> {
    async fn decode<R: for<'de> Deserialize<'de>>(
        &self,
        endpoint: &str,
        args: Value,
    ) -> Result<R, SettingsPanelError> {
        let value = self.transport.call(endpoint, args).await?;
        serde_json::from_value(value).map_err(|error| invalid_result(endpoint, error))
    }

    pub async fn settings_describe(&self) -> Result<SettingsDescribeValue, SettingsPanelError> {
        let value: SettingsDescribeValue =
            self.decode(SETTINGS_DESCRIBE_ENDPOINT, json!({})).await?;
        validate_settings_describe(&value)?;
        Ok(value)
    }

    pub async fn settings_update(
        &self,
        ns: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> Result<SettingsNamespaceView, SettingsPanelError> {
        let mut args = json!({ "ns": ns, "patch": patch });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        self.decode(SETTINGS_UPDATE_ENDPOINT, args).await
    }

    pub async fn settings_replace(
        &self,
        ns: &str,
        section: Value,
        expected_revision: Option<u64>,
    ) -> Result<SettingsNamespaceView, SettingsPanelError> {
        let mut args = json!({ "ns": ns, "section": section });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        self.decode(SETTINGS_REPLACE_ENDPOINT, args).await
    }

    pub async fn settings_mutate(
        &self,
        ns: &str,
        ops: &[SettingsPathOp],
        expected_revision: Option<u64>,
    ) -> Result<SettingsNamespaceView, SettingsPanelError> {
        let mut args = json!({ "ns": ns, "ops": ops });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        self.decode(SETTINGS_MUTATE_ENDPOINT, args).await
    }

    pub async fn open_settings_document(&self) -> Result<Value, SettingsPanelError> {
        self.decode(SETTINGS_OPEN_DOCUMENT_ENDPOINT, json!({}))
            .await
    }

    pub async fn model_catalog(&self) -> Result<ModelCatalog, SettingsPanelError> {
        let value: ModelCatalog = self
            .decode(SESSION_MODEL_CATALOG_ENDPOINT, json!({}))
            .await?;
        validate_model_catalog(&value)?;
        Ok(value)
    }

    pub async fn select_model(
        &self,
        session_id: &str,
        selection: ModelSelection,
    ) -> Result<SessionSelectModelValue, SettingsPanelError> {
        let mut request = serde_json::to_value(selection)
            .map_err(|error| invalid_result(SESSION_SELECT_MODEL_ENDPOINT, error))?;
        request["sessionId"] = json!(session_id);
        self.decode(SESSION_SELECT_MODEL_ENDPOINT, json!({ "request": request }))
            .await
    }

    pub async fn credentials_describe(
        &self,
        refs: &[String],
    ) -> Result<BTreeMap<String, CredentialInfo>, SettingsPanelError> {
        if refs.len() > MAX_DESCRIBE_REFS {
            return Err(bounded_failure(
                "credential reference count",
                MAX_DESCRIBE_REFS,
                refs.len(),
            ));
        }
        if refs
            .iter()
            .any(|reference| !valid_credential_ref(reference))
        {
            return Err(SettingsPanelError::new(
                "gateway/bad-request",
                "credential reference does not match the Host reference grammar",
            ));
        }
        self.decode(CREDENTIALS_DESCRIBE_ENDPOINT, json!({ "refs": refs }))
            .await
    }

    pub async fn credentials_set(
        &self,
        reference: &str,
        value: &str,
    ) -> Result<(), SettingsPanelError> {
        if !valid_credential_ref(reference) || value.is_empty() {
            return Err(SettingsPanelError::new(
                "gateway/bad-request",
                "credentials/set requires a valid reference and a non-empty value",
            ));
        }
        let _: Value = self
            .decode(
                CREDENTIALS_SET_ENDPOINT,
                json!({ "ref": reference, "value": value }),
            )
            .await?;
        Ok(())
    }

    pub async fn credentials_unset(&self, reference: &str) -> Result<(), SettingsPanelError> {
        if !valid_credential_ref(reference) {
            return Err(SettingsPanelError::new(
                "gateway/bad-request",
                "credentials/unset requires a valid reference",
            ));
        }
        let _: Value = self
            .decode(CREDENTIALS_UNSET_ENDPOINT, json!({ "ref": reference }))
            .await?;
        Ok(())
    }

    pub async fn llm_list_providers(&self) -> Result<Value, SettingsPanelError> {
        self.decode(LLM_LIST_PROVIDERS_ENDPOINT, json!({})).await
    }

    pub async fn llm_list_configurable_providers(&self) -> Result<Value, SettingsPanelError> {
        self.decode(LLM_LIST_CONFIGURABLE_PROVIDERS_ENDPOINT, json!({}))
            .await
    }

    pub async fn llm_discover_models(
        &self,
        ns: &str,
        request: Value,
    ) -> Result<Value, SettingsPanelError> {
        self.decode(
            LLM_DISCOVER_MODELS_ENDPOINT,
            json!({ "ns": ns, "request": request }),
        )
        .await
    }

    pub async fn agent_presets_list(&self) -> Result<AgentPresetRoster, SettingsPanelError> {
        let value: AgentPresetRoster = self.decode(AGENT_PRESETS_LIST_ENDPOINT, json!({})).await?;
        validate_agent_preset_roster(&value)?;
        Ok(value)
    }

    pub async fn agent_presets_read(
        &self,
        preset: &str,
    ) -> Result<AgentPresetDocument, SettingsPanelError> {
        let value: AgentPresetDocument = self
            .decode(
                AGENT_PRESETS_READ_ENDPOINT,
                json!({ "agentPreset": preset }),
            )
            .await?;
        validate_agent_preset_document(&value)?;
        Ok(value)
    }

    pub async fn agent_presets_select(
        &self,
        session_id: &str,
        preset: &str,
    ) -> Result<String, SettingsPanelError> {
        self.decode(
            AGENT_PRESETS_SELECT_ENDPOINT,
            json!({ "agent": session_id, "agentPreset": preset }),
        )
        .await
    }

    pub async fn account_get_profile(
        &self,
        client: &AccountClientMetadata,
    ) -> Result<Value, SettingsPanelError> {
        self.decode(ACCOUNT_GET_PROFILE_ENDPOINT, json!({ "client": client }))
            .await
    }

    pub async fn account_get_balance(
        &self,
        client: &AccountClientMetadata,
    ) -> Result<Value, SettingsPanelError> {
        self.decode(ACCOUNT_GET_BALANCE_ENDPOINT, json!({ "client": client }))
            .await
    }

    pub async fn account_start_sign_in(
        &self,
        client: &AccountClientMetadata,
        callback_origin: &str,
    ) -> Result<AccountView, SettingsPanelError> {
        let view: AccountView = self
            .decode(
                ACCOUNT_START_SIGN_IN_ENDPOINT,
                json!({ "client": client, "callbackOrigin": callback_origin, "loginSource": "web" }),
            )
            .await?;
        validate_account_view(&view)?;
        Ok(view)
    }

    pub async fn account_cancel_sign_in(
        &self,
        attempt_id: &str,
    ) -> Result<AccountView, SettingsPanelError> {
        let view: AccountView = self
            .decode(
                ACCOUNT_CANCEL_SIGN_IN_ENDPOINT,
                json!({ "attemptId": attempt_id }),
            )
            .await?;
        validate_account_view(&view)?;
        Ok(view)
    }

    pub async fn account_sign_out(
        &self,
        client: &AccountClientMetadata,
    ) -> Result<AccountView, SettingsPanelError> {
        let view: AccountView = self
            .decode(ACCOUNT_SIGN_OUT_ENDPOINT, json!({ "client": client }))
            .await?;
        validate_account_view(&view)?;
        Ok(view)
    }

    pub async fn account_has_running_tasks(&self) -> Result<bool, SettingsPanelError> {
        self.decode(ACCOUNT_HAS_RUNNING_TASKS_ENDPOINT, json!({}))
            .await
    }
}

/// Settings sections shown as separate composable panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingsSectionId {
    General,
    Models,
    Account,
    AgentPresets,
}

impl SettingsSectionId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Models => "models",
            Self::Account => "account",
            Self::AgentPresets => "agent-presets",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Models => "Models",
            Self::Account => "Account",
            Self::AgentPresets => "Agent presets",
        }
    }
}

/// Snapshot for the composable settings browser panels. Every field is either
/// bounded by validation above or small scalar state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserSettingsSnapshot {
    pub open: bool,
    pub active_section: Option<SettingsSectionId>,
    pub settings: Option<SettingsDescribeValue>,
    pub settings_error: Option<String>,
    pub selected_namespace: Option<String>,
    pub document_draft: String,
    pub document_opening: bool,
    pub catalog: Option<ModelCatalog>,
    pub catalog_error: Option<String>,
    pub selected_model: Option<ModelSelection>,
    pub credentials: BTreeMap<String, CredentialInfo>,
    pub credential_error: Option<String>,
    pub account: Option<AccountView>,
    pub account_profile: Option<Value>,
    pub account_balance: Option<Value>,
    pub account_error: Option<String>,
    pub presets: Option<AgentPresetRoster>,
    pub preset_document: Option<AgentPresetDocument>,
    pub preset_error: Option<String>,
}

impl BrowserSettingsSnapshot {
    pub fn namespace(&self) -> Option<&SettingsNamespaceView> {
        let selected = self.selected_namespace.as_deref()?;
        self.settings
            .as_ref()?
            .namespaces
            .iter()
            .find(|namespace| namespace.ns == selected)
    }

    /// Byte/count accounting used by memory tests and host diagnostics.
    pub fn memory_profile(&self) -> BrowserSettingsMemoryProfile {
        let settings_bytes = self
            .settings
            .as_ref()
            .and_then(|value| serde_json::to_value(value).ok())
            .map_or(0, |value| json_size(&value));
        let catalog_bytes = self
            .catalog
            .as_ref()
            .and_then(|value| serde_json::to_value(value).ok())
            .map_or(0, |value| json_size(&value));
        let preset_bytes = self
            .preset_document
            .as_ref()
            .map_or(0, |document| document.content.len());
        BrowserSettingsMemoryProfile {
            namespaces: self
                .settings
                .as_ref()
                .map_or(0, |value| value.namespaces.len()),
            settings_bytes,
            model_groups: self.catalog.as_ref().map_or(0, |value| value.groups.len()),
            models: self.catalog.as_ref().map_or(0, |value| {
                value.groups.iter().map(|group| group.models.len()).sum()
            }),
            catalog_bytes,
            credentials: self.credentials.len(),
            presets: self.presets.as_ref().map_or(0, |value| value.presets.len()),
            preset_document_bytes: preset_bytes,
            document_draft_bytes: self.document_draft.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrowserSettingsMemoryProfile {
    pub namespaces: usize,
    pub settings_bytes: usize,
    pub model_groups: usize,
    pub models: usize,
    pub catalog_bytes: usize,
    pub credentials: usize,
    pub presets: usize,
    pub preset_document_bytes: usize,
    pub document_draft_bytes: usize,
}

impl BrowserSettingsMemoryProfile {
    pub fn within_budget(&self) -> bool {
        self.namespaces <= MAX_SETTINGS_NAMESPACES
            && self.settings_bytes <= MAX_SETTINGS_DESCRIBE_BYTES
            && self.model_groups <= MAX_MODEL_GROUPS
            && self.catalog_bytes <= MAX_MODEL_CATALOG_BYTES
            && self.credentials <= MAX_DESCRIBE_REFS
            && self.presets <= MAX_AGENT_PRESETS
            && self.preset_document_bytes <= MAX_AGENT_PRESET_DOCUMENT_BYTES
            && self.document_draft_bytes <= MAX_SETTINGS_DOCUMENT_EDIT_BYTES
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn option_tag(value: &str, label: &str, selected: bool) -> String {
    format!(
        "<option value=\"{}\"{}>{}</option>",
        escape_html(value),
        if selected { " selected" } else { "" },
        escape_html(label)
    )
}

fn error_html(class: &str, error: Option<&str>) -> String {
    error.map_or_else(String::new, |error| {
        format!(
            "<p class=\"{class}\" role=\"alert\">{}</p>",
            escape_html(error)
        )
    })
}

/// Render the namespace document editor as an independent panel. JSON text is
/// escaped into the textarea; secrets remain redacted because the source is the
/// Host's redacted namespace view.
pub fn render_settings_document_panel(snapshot: &BrowserSettingsSnapshot) -> String {
    let settings = snapshot.settings.clone().unwrap_or_default();
    let selected = snapshot.selected_namespace.clone().or_else(|| {
        settings
            .namespaces
            .first()
            .map(|namespace| namespace.ns.clone())
    });
    let options = settings
        .namespaces
        .iter()
        .map(|namespace| {
            option_tag(
                &namespace.ns,
                &namespace.ns,
                Some(&namespace.ns) == selected.as_ref(),
            )
        })
        .collect::<String>();
    let namespace = settings
        .namespaces
        .iter()
        .find(|namespace| Some(&namespace.ns) == selected.as_ref());
    let draft = if snapshot.document_draft.is_empty() {
        namespace
            .and_then(|namespace| {
                namespace
                    .user
                    .clone()
                    .or_else(|| Some(namespace.value.clone()))
            })
            .map(|value| serde_json::to_string_pretty(&value).unwrap_or_default())
            .unwrap_or_default()
    } else {
        snapshot.document_draft.clone()
    };
    let secret_count = namespace.map_or(0, |namespace| namespace.secrets.len());
    let revision = namespace.map_or(0, |namespace| namespace.revision);
    let writable = settings.writable;
    format!(
        "<section class=\"dsh-settings-document-panel\" data-panel=\"settings-document\" data-endpoint=\"{SETTINGS_DESCRIBE_ENDPOINT}\"><header><h2>Settings document</h2><p>{writable_text}</p></header><label>Namespace <select name=\"settings-namespace\" data-endpoint=\"{SETTINGS_DESCRIBE_ENDPOINT}\">{options}</select></label><label>User JSON <textarea name=\"settings-document\" rows=\"18\" data-max-bytes=\"{MAX_SETTINGS_DOCUMENT_EDIT_BYTES}\" data-revision=\"{revision}\" data-secrets=\"{secret_count}\">{draft}</textarea></label><div class=\"dsh-settings-actions\"><button type=\"button\" data-action=\"settings-update\" data-endpoint=\"{SETTINGS_UPDATE_ENDPOINT}\"{disabled}>Update</button><button type=\"button\" data-action=\"settings-replace\" data-endpoint=\"{SETTINGS_REPLACE_ENDPOINT}\"{disabled}>Replace</button><button type=\"button\" data-action=\"settings-mutate\" data-endpoint=\"{SETTINGS_MUTATE_ENDPOINT}\"{disabled}>Apply path edit</button><button type=\"button\" data-action=\"settings-open-document\" data-endpoint=\"{SETTINGS_OPEN_DOCUMENT_ENDPOINT}\"{document_disabled}>Open document</button></div>{error}</section>",
        writable_text = if writable {
            "Writes are enabled for this Host."
        } else {
            "This Host is read-only."
        },
        options = options,
        draft = escape_html(&draft),
        disabled = if writable { "" } else { " disabled" },
        document_disabled = if settings.has_document && !snapshot.document_opening {
            ""
        } else {
            " disabled"
        },
        error = error_html("dsh-settings-error", snapshot.settings_error.as_deref()),
    )
}

/// Render model catalog and Session selection controls as an independent panel.
pub fn render_model_catalog_panel(snapshot: &BrowserSettingsSnapshot) -> String {
    let catalog = snapshot.catalog.clone().unwrap_or_default();
    let selected = snapshot
        .selected_model
        .clone()
        .unwrap_or_else(|| catalog.default_selection.clone());
    let groups = catalog
        .groups
        .iter()
        .map(|group| {
            let options = group
                .models
                .iter()
                .map(|model| {
                    let value = format!("{}/{}", group.id, model.id);
                    let label = if let Some(effort) = model
                        .reasoning
                        .as_ref()
                        .and_then(|reasoning| reasoning.get("defaultEffort"))
                        .and_then(Value::as_str)
                    {
                        format!("{} · {}", model.name, effort)
                    } else {
                        model.name.clone()
                    };
                    option_tag(
                        &value,
                        &label,
                        selected.provider == group.id && selected.model == model.id,
                    )
                })
                .collect::<String>();
            format!(
                "<optgroup label=\"{}\" data-provider=\"{}\">{}</optgroup>",
                escape_html(&group.name),
                escape_html(&group.id),
                options
            )
        })
        .collect::<String>();
    let failures = catalog
        .failures
        .iter()
        .map(|failure| {
            format!(
                "<li data-provider=\"{}\">{}: {}</li>",
                escape_html(&failure.id),
                escape_html(&failure.name),
                escape_html(&failure.message)
            )
        })
        .collect::<String>();
    format!(
        "<section class=\"dsh-model-catalog-panel\" data-panel=\"model-catalog\" data-endpoint=\"{SESSION_MODEL_CATALOG_ENDPOINT}\"><header><h2>Model</h2><p>Choose the provider and model for this session.</p></header><label>Session model <select name=\"model-selection\" data-endpoint=\"{SESSION_SELECT_MODEL_ENDPOINT}\" data-provider=\"{selected_provider}\" data-model=\"{selected_model}\"{reasoning}>{groups}</select></label>{failure_list}{error}</section>",
        groups = groups,
        selected_provider = escape_html(&selected.provider),
        selected_model = escape_html(&selected.model),
        reasoning = selected
            .reasoning_effort
            .as_ref()
            .map(|effort| format!(" data-reasoning-effort=\"{}\"", escape_html(effort)))
            .unwrap_or_default(),
        failure_list = if failures.is_empty() {
            String::new()
        } else {
            format!("<ul class=\"dsh-model-failures\">{failures}</ul>")
        },
        error = error_html("dsh-settings-error", snapshot.catalog_error.as_deref()),
    )
}

/// Render credential and account state as an independent panel. Secret input
/// fields are always empty; configured rows expose only Host-redacted masks.
pub fn render_credentials_account_panel(snapshot: &BrowserSettingsSnapshot) -> String {
    let credentials = snapshot
        .credentials
        .iter()
        .map(|(reference, info)| {
            let status = if info.configured { "configured" } else { "missing" };
            let masked = info.masked.as_deref().unwrap_or("");
            format!(
                "<li class=\"dsh-credential-row\" data-reference=\"{}\" data-status=\"{}\"><span class=\"dsh-credential-name\">{}</span><span class=\"dsh-credential-state\">{}</span><span class=\"dsh-credential-mask\">{}</span><input type=\"password\" autocomplete=\"off\" data-credential-ref=\"{}\" data-endpoint=\"{}\" placeholder=\"Enter a new key\"{}/><button type=\"button\" data-action=\"credential-set\" data-endpoint=\"{}\"{}>Save key</button><button type=\"button\" data-action=\"credential-unset\" data-endpoint=\"{}\"{}>Remove</button></li>",
                escape_html(reference),
                status,
                escape_html(reference),
                status,
                escape_html(masked),
                escape_html(reference),
                CREDENTIALS_SET_ENDPOINT,
                if info.writable { "" } else { " disabled" },
                CREDENTIALS_SET_ENDPOINT,
                if info.writable { "" } else { " disabled" },
                CREDENTIALS_UNSET_ENDPOINT,
                if info.writable && info.configured { "" } else { " disabled" },
            )
        })
        .collect::<String>();
    let account = snapshot.account.clone().unwrap_or_default();
    let signed_in = account.status == "credential-stored";
    let attempt = account
        .attempt
        .as_ref()
        .map_or("none", |attempt| attempt.phase.as_str());
    format!(
        "<section class=\"dsh-credentials-account-panel\" data-panel=\"credentials-account\" data-endpoint=\"{CREDENTIALS_DESCRIBE_ENDPOINT}\"><header><h2>Credentials and account</h2><p data-account-status=\"{}\">{}</p></header><div class=\"dsh-account-actions\" data-account-attempt=\"{}\"><button type=\"button\" data-action=\"account-sign-in\" data-endpoint=\"{}\"{}>Sign in</button><button type=\"button\" data-action=\"account-sign-out\" data-endpoint=\"{}\"{}>Sign out</button><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">Account usage</a></div><ul class=\"dsh-credential-list\">{}</ul>{credential_error}{account_error}</section>",
        escape_html(&account.status),
        if signed_in {
            "Signed in with DeepSeek account."
        } else {
            "Signed out."
        },
        escape_html(attempt),
        ACCOUNT_START_SIGN_IN_ENDPOINT,
        if signed_in { " disabled" } else { "" },
        ACCOUNT_SIGN_OUT_ENDPOINT,
        if signed_in { "" } else { " disabled" },
        escape_html(&account.links.usage_url),
        credentials,
        credential_error = error_html("dsh-settings-error", snapshot.credential_error.as_deref()),
        account_error = error_html("dsh-settings-error", snapshot.account_error.as_deref()),
    )
}

/// Render preset picker, default control, and read-only composition viewer as an independent panel.
pub fn render_agent_preset_panel(snapshot: &BrowserSettingsSnapshot) -> String {
    let roster = snapshot.presets.clone().unwrap_or_default();
    let options = roster
        .presets
        .iter()
        .filter(|preset| preset.broken.is_none())
        .map(|preset| {
            let label = preset.name.as_deref().unwrap_or(&preset.id);
            option_tag(&preset.id, label, preset.is_default)
        })
        .collect::<String>();
    let rows = roster
        .presets
        .iter()
        .map(|preset| {
            let title = preset.name.as_deref().unwrap_or(&preset.id);
            let broken = preset.broken.as_deref().unwrap_or("");
            format!(
                "<li data-agent-preset-id=\"{}\" data-default=\"{}\" data-broken=\"{}\"><span>{}</span><p>{}</p><button type=\"button\" data-action=\"preset-read\" data-endpoint=\"{}\">View composition</button><button type=\"button\" data-action=\"preset-default\" data-endpoint=\"{}\" data-settings-ns=\"{}\"{}>Make default</button></li>",
                escape_html(&preset.id),
                preset.is_default,
                escape_html(broken),
                escape_html(title),
                escape_html(preset.description.as_deref().unwrap_or("")),
                AGENT_PRESETS_READ_ENDPOINT,
                SETTINGS_UPDATE_ENDPOINT,
                AGENT_PRESET_SETTINGS_NS,
                if preset.broken.is_none() && !preset.is_default { "" } else { " disabled" },
            )
        })
        .collect::<String>();
    let document = snapshot
        .preset_document
        .as_ref()
        .map(|document| {
            format!(
                "<article class=\"dsh-preset-document\" data-agent-preset=\"{}\"><h3>{}</h3><pre>{}</pre></article>",
                escape_html(&document.agent_preset),
                escape_html(document.name.as_deref().unwrap_or(&document.agent_preset)),
                escape_html(&document.content),
            )
        })
        .unwrap_or_default();
    format!(
        "<section class=\"dsh-agent-preset-panel\" data-panel=\"agent-presets\" data-endpoint=\"{AGENT_PRESETS_LIST_ENDPOINT}\"><header><h2>Agent presets</h2><p>Choose the composition for a session that has not started.</p></header><label>Preset <select name=\"agent-preset\" data-endpoint=\"{AGENT_PRESETS_SELECT_ENDPOINT}\">{options}</select></label><ul class=\"dsh-agent-preset-list\">{rows}</ul>{document}{error}</section>",
        options = options,
        rows = rows,
        document = document,
        error = error_html("dsh-settings-error", snapshot.preset_error.as_deref()),
    )
}

/// Render the complete settings modal from the same independent panels. The
/// panel functions remain public so the shell can mount them separately.
pub fn render_settings_modal(snapshot: &BrowserSettingsSnapshot) -> String {
    let active = snapshot
        .active_section
        .unwrap_or(SettingsSectionId::General);
    let nav = [
        SettingsSectionId::General,
        SettingsSectionId::Models,
        SettingsSectionId::Account,
        SettingsSectionId::AgentPresets,
    ]
    .into_iter()
    .map(|section| {
        format!(
            "<button type=\"button\" role=\"tab\" aria-selected=\"{}\" data-settings-section=\"{}\">{}</button>",
            section == active,
            section.as_str(),
            section.label()
        )
    })
    .collect::<String>();
    let general = render_settings_document_panel(snapshot);
    let models = render_model_catalog_panel(snapshot);
    let account = render_credentials_account_panel(snapshot);
    let presets = render_agent_preset_panel(snapshot);
    let panels = [
        (SettingsSectionId::General, general),
        (SettingsSectionId::Models, models),
        (SettingsSectionId::Account, account),
        (SettingsSectionId::AgentPresets, presets),
    ]
    .into_iter()
    .map(|(section, html)| {
        format!(
            "<div role=\"tabpanel\" data-settings-panel=\"{}\"{}>{}</div>",
            section.as_str(),
            if section == active { "" } else { " hidden" },
            html
        )
    })
    .collect::<String>();
    format!(
        "<div class=\"dsh-settings-modal\" role=\"dialog\" aria-modal=\"true\" aria-label=\"Settings\" data-open=\"{}\"><div class=\"dsh-settings-frame\"><nav class=\"dsh-settings-nav\" role=\"tablist\" aria-label=\"Settings sections\">{}</nav><header class=\"dsh-settings-header\"><h1>Settings</h1><button type=\"button\" data-action=\"settings-close\">Close</button></header><div class=\"dsh-settings-content\">{}</div></div></div>",
        snapshot.open, nav, panels
    )
}

/// Projections accepted by the SSR slot contribution. All fields optional so
/// the composition adapter can mount before the first remote refresh; empty
/// state is explicit loading markup rather than hidden business state.
pub fn snapshot_from_slot_data(
    data: &Value,
) -> Result<BrowserSettingsSnapshot, SettingsPanelError> {
    if data.is_null() {
        return Ok(BrowserSettingsSnapshot {
            open: true,
            active_section: Some(SettingsSectionId::General),
            ..BrowserSettingsSnapshot::default()
        });
    }
    serde_json::from_value(data.clone()).map_err(|error| {
        SettingsPanelError::new("browser/settings-input-invalid", error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn credential_derivation_matches_oracle_convention() {
        assert_eq!(derive_key_ref("minimax-cn"), "MINIMAX_CN_API_KEY");
        assert_eq!(derive_key_ref("openai"), "OPENAI_API_KEY");
        assert!(valid_credential_ref("OPENAI_API_KEY"));
        assert!(!valid_credential_ref("1OPENAI"));
    }

    #[test]
    fn catalog_budget_rejects_unbounded_retention() {
        let mut catalog = ModelCatalog::default();
        catalog.groups.push(ModelProviderGroup {
            id: "p".into(),
            name: "P".into(),
            models: (0..=MAX_MODELS_PER_GROUP)
                .map(|index| ModelCatalogModel {
                    id: index.to_string(),
                    name: index.to_string(),
                    ..ModelCatalogModel::default()
                })
                .collect(),
        });
        assert!(validate_model_catalog(&catalog).is_err());
    }

    #[test]
    fn modal_escapes_dynamic_text_and_exposes_wire_endpoints() {
        let mut snapshot = BrowserSettingsSnapshot {
            open: true,
            active_section: Some(SettingsSectionId::Models),
            ..BrowserSettingsSnapshot::default()
        };
        snapshot.catalog = Some(ModelCatalog {
            default_selection: ModelSelection {
                provider: "p<script>".into(),
                model: "m".into(),
                reasoning_effort: None,
            },
            routable_providers: vec!["p<script>".into()],
            groups: vec![ModelProviderGroup {
                id: "p<script>".into(),
                name: "Provider <bad>".into(),
                models: vec![ModelCatalogModel {
                    id: "m".into(),
                    name: "Model <bad>".into(),
                    ..ModelCatalogModel::default()
                }],
            }],
            failures: Vec::new(),
        });
        let html = render_settings_modal(&snapshot);
        assert!(html.contains("session/modelCatalog"));
        assert!(html.contains("session/selectModel"));
        assert!(html.contains("settings/openSettingsDocument"));
        assert!(html.contains("agentPresets/select"));
        assert!(html.contains("&lt;bad&gt;"));
        assert!(!html.contains("<bad>"));
    }

    struct MockTransport {
        calls: Rc<RefCell<Vec<(String, Value)>>>,
    }

    #[async_trait::async_trait(?Send)]
    impl BrowserUnaryRemote for MockTransport {
        async fn call(&self, endpoint: &str, args: Value) -> Result<Value, SettingsPanelError> {
            self.calls.borrow_mut().push((endpoint.to_owned(), args));
            Ok(json!({"selected":{"provider":"p","model":"m"}}))
        }
    }

    #[test]
    fn select_model_payload_uses_generated_request_object() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let remote = BrowserSettingsRemote::new(MockTransport {
            calls: calls.clone(),
        });
        futures::executor::block_on(async {
            remote
                .select_model(
                    "s",
                    ModelSelection {
                        provider: "p".into(),
                        model: "m".into(),
                        reasoning_effort: Some("high".into()),
                    },
                )
                .await
                .unwrap();
        });
        assert_eq!(calls.borrow()[0].0, SESSION_SELECT_MODEL_ENDPOINT);
        assert_eq!(
            calls.borrow()[0].1,
            json!({"request":{"provider":"p","model":"m","reasoningEffort":"high","sessionId":"s"}})
        );
    }

    #[test]
    fn memory_profile_stays_within_budget_after_installing_bounded_state() {
        let snapshot = BrowserSettingsSnapshot {
            settings: Some(SettingsDescribeValue::default()),
            catalog: Some(ModelCatalog::default()),
            presets: Some(AgentPresetRoster::default()),
            ..BrowserSettingsSnapshot::default()
        };
        assert!(snapshot.memory_profile().within_budget());
    }
}

/// Collect credential references named by redacted settings values. The walker
/// is count-bound by the already validated settings byte cap and never logs or
/// returns secret values.
pub fn credential_refs_in_value(value: &Value, output: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (key, child) in fields {
                if key == "apiKeyEnv"
                    && let Some(reference) = child.as_str()
                    && valid_credential_ref(reference)
                {
                    output.insert(reference.to_owned());
                }
                credential_refs_in_value(child, output);
            }
        }
        Value::Array(values) => {
            for child in values {
                credential_refs_in_value(child, output);
            }
        }
        _ => {}
    }
}

/// References needed by the Models settings page, including the conventional
/// reference of each catalog provider so dormant providers can be configured.
pub fn credential_refs_for_snapshot(snapshot: &BrowserSettingsSnapshot) -> Vec<String> {
    let mut refs = BTreeSet::new();
    if let Some(settings) = &snapshot.settings {
        for namespace in &settings.namespaces {
            credential_refs_in_value(&namespace.value, &mut refs);
            if let Some(user) = &namespace.user {
                credential_refs_in_value(user, &mut refs);
            }
        }
    }
    if let Some(catalog) = &snapshot.catalog {
        for group in &catalog.groups {
            if group.id != "deepseek-account" {
                refs.insert(derive_key_ref(&group.id));
            }
        }
    }
    refs.into_iter().take(MAX_DESCRIBE_REFS).collect()
}

/// Stateful operation owner shared by renderer adapters. The controller never
/// stores transport inflight futures; every completed write refreshes only the
/// bounded projection implicated by that write.
pub struct BrowserSettingsController<T> {
    remote: BrowserSettingsRemote<T>,
    snapshot: std::sync::Arc<std::sync::Mutex<BrowserSettingsSnapshot>>,
}

impl<T> Clone for BrowserSettingsController<T>
where
    T: Clone,
{
    fn clone(&self) -> Self {
        Self {
            remote: BrowserSettingsRemote::new(self.remote.transport.clone()),
            snapshot: self.snapshot.clone(),
        }
    }
}

impl<T: BrowserUnaryRemote> BrowserSettingsController<T> {
    pub fn new(transport: T) -> Self {
        Self {
            remote: BrowserSettingsRemote::new(transport),
            snapshot: std::sync::Arc::new(std::sync::Mutex::new(BrowserSettingsSnapshot {
                open: true,
                active_section: Some(SettingsSectionId::General),
                ..BrowserSettingsSnapshot::default()
            })),
        }
    }

    pub fn snapshot(&self) -> BrowserSettingsSnapshot {
        self.snapshot
            .lock()
            .expect("settings snapshot lock")
            .clone()
    }

    pub fn snapshot_handle(&self) -> std::sync::Arc<std::sync::Mutex<BrowserSettingsSnapshot>> {
        self.snapshot.clone()
    }

    fn publish(&self, update: impl FnOnce(&mut BrowserSettingsSnapshot)) {
        update(&mut self.snapshot.lock().expect("settings snapshot lock"));
    }

    pub async fn load_settings(&self) -> Result<(), SettingsPanelError> {
        match self.remote.settings_describe().await {
            Ok(value) => {
                self.publish(|snapshot| {
                    if snapshot.selected_namespace.is_none() {
                        snapshot.selected_namespace =
                            value.namespaces.first().map(|row| row.ns.clone());
                    }
                    snapshot.settings = Some(value);
                    snapshot.settings_error = None;
                });
                Ok(())
            }
            Err(error) => {
                self.publish(|snapshot| snapshot.settings_error = Some(error.message.clone()));
                Err(error)
            }
        }
    }

    pub async fn load_model_catalog(&self) -> Result<(), SettingsPanelError> {
        match self.remote.model_catalog().await {
            Ok(value) => {
                self.publish(|snapshot| {
                    snapshot
                        .selected_model
                        .get_or_insert_with(|| value.default_selection.clone());
                    snapshot.catalog = Some(value);
                    snapshot.catalog_error = None;
                });
                Ok(())
            }
            Err(error) => {
                self.publish(|snapshot| snapshot.catalog_error = Some(error.message.clone()));
                Err(error)
            }
        }
    }

    pub async fn load_agent_presets(&self) -> Result<(), SettingsPanelError> {
        match self.remote.agent_presets_list().await {
            Ok(value) => {
                self.publish(|snapshot| {
                    snapshot.presets = Some(value);
                    snapshot.preset_error = None;
                });
                Ok(())
            }
            Err(error) => {
                self.publish(|snapshot| snapshot.preset_error = Some(error.message.clone()));
                Err(error)
            }
        }
    }

    pub async fn load_credentials(&self, refs: &[String]) -> Result<(), SettingsPanelError> {
        match self.remote.credentials_describe(refs).await {
            Ok(values) => {
                self.publish(|snapshot| {
                    snapshot.credentials = values;
                    snapshot.credential_error = None;
                });
                Ok(())
            }
            Err(error) => {
                self.publish(|snapshot| snapshot.credential_error = Some(error.message.clone()));
                Err(error)
            }
        }
    }

    /// Replace one namespace user section from the bounded textarea draft.
    pub async fn replace_settings_document(
        &self,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsPanelError> {
        let (ns, draft) = {
            let snapshot = self.snapshot.lock().expect("settings snapshot lock");
            (
                snapshot.selected_namespace.clone().ok_or_else(|| {
                    SettingsPanelError::new(
                        "browser/settings-namespace-missing",
                        "choose a settings namespace before writing",
                    )
                })?,
                snapshot.document_draft.clone(),
            )
        };
        let section = validate_document_edit(&draft)?;
        self.remote
            .settings_replace(&ns, section, expected_revision)
            .await?;
        self.load_settings().await
    }

    /// Merge one parsed JSON object into the selected namespace.
    pub async fn update_settings_document(
        &self,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsPanelError> {
        let (ns, draft) = {
            let snapshot = self.snapshot.lock().expect("settings snapshot lock");
            (
                snapshot.selected_namespace.clone().ok_or_else(|| {
                    SettingsPanelError::new(
                        "browser/settings-namespace-missing",
                        "choose a settings namespace before writing",
                    )
                })?,
                snapshot.document_draft.clone(),
            )
        };
        let patch = validate_document_edit(&draft)?;
        if !patch.is_object() {
            return Err(SettingsPanelError::new(
                "browser/settings-document-invalid-json",
                "settings/update requires a JSON object patch",
            ));
        }
        self.remote
            .settings_update(&ns, patch, expected_revision)
            .await?;
        self.load_settings().await
    }

    pub async fn open_settings_document(&self) -> Result<(), SettingsPanelError> {
        self.publish(|snapshot| snapshot.document_opening = true);
        let result = self.remote.open_settings_document().await.map(|_| ());
        self.publish(|snapshot| snapshot.document_opening = false);
        result
    }

    /// Read safe account details after sign-in state is known. A null profile
    /// means signed out or unavailable and is retained as absent details.
    pub async fn load_account_details(
        &self,
        client: &AccountClientMetadata,
    ) -> Result<(), SettingsPanelError> {
        let profile = self.remote.account_get_profile(client).await?;
        let balance = self.remote.account_get_balance(client).await?;
        self.publish(|snapshot| {
            snapshot.account_profile = (!profile.is_null()).then_some(profile);
            snapshot.account_balance = (!balance.is_null()).then_some(balance);
            snapshot.account_error = None;
        });
        Ok(())
    }

    pub async fn account_sign_in(
        &self,
        client: &AccountClientMetadata,
        callback_origin: &str,
    ) -> Result<(), SettingsPanelError> {
        let view = self
            .remote
            .account_start_sign_in(client, callback_origin)
            .await?;
        self.publish(|snapshot| {
            snapshot.account = Some(view);
            snapshot.account_error = None;
        });
        Ok(())
    }

    pub async fn account_sign_out(
        &self,
        client: &AccountClientMetadata,
    ) -> Result<(), SettingsPanelError> {
        let view = self.remote.account_sign_out(client).await?;
        self.publish(|snapshot| {
            snapshot.account = Some(view);
            snapshot.account_profile = None;
            snapshot.account_balance = None;
            snapshot.account_error = None;
        });
        Ok(())
    }

    pub fn set_document_draft(&self, draft: String) -> Result<(), SettingsPanelError> {
        validate_document_edit(&draft)?;
        self.publish(|snapshot| snapshot.document_draft = draft);
        Ok(())
    }

    pub fn set_open(&self, open: bool) {
        self.publish(|snapshot| snapshot.open = open);
    }

    pub fn record_settings_error(&self, message: String) {
        self.publish(|snapshot| snapshot.settings_error = Some(message));
    }

    pub fn record_catalog_error(&self, message: String) {
        self.publish(|snapshot| snapshot.catalog_error = Some(message));
    }

    pub fn record_credential_error(&self, message: String) {
        self.publish(|snapshot| snapshot.credential_error = Some(message));
    }

    pub fn apply_account_update(&self, update: AccountUpdate) -> Result<(), SettingsPanelError> {
        validate_account_view(&update.state)?;
        self.publish(|snapshot| {
            snapshot.account = Some(update.state);
            snapshot.account_error = None;
        });
        Ok(())
    }

    pub fn record_account_error(&self, message: String) {
        self.publish(|snapshot| snapshot.account_error = Some(message));
    }

    pub fn record_preset_error(&self, message: String) {
        self.publish(|snapshot| snapshot.preset_error = Some(message));
    }

    pub fn select_namespace(&self, namespace: String) {
        self.publish(|snapshot| {
            snapshot.selected_namespace = Some(namespace);
            snapshot.document_draft.clear();
        });
    }

    pub async fn select_model(
        &self,
        session_id: &str,
        selection: ModelSelection,
    ) -> Result<(), SettingsPanelError> {
        let answer = self.remote.select_model(session_id, selection).await?;
        self.publish(|snapshot| snapshot.selected_model = Some(answer.selected));
        Ok(())
    }

    pub async fn save_credential(
        &self,
        reference: &str,
        secret: &str,
        refs: &[String],
    ) -> Result<(), SettingsPanelError> {
        self.remote.credentials_set(reference, secret).await?;
        self.load_credentials(refs).await
    }

    pub async fn remove_credential(
        &self,
        reference: &str,
        refs: &[String],
    ) -> Result<(), SettingsPanelError> {
        self.remote.credentials_unset(reference).await?;
        self.load_credentials(refs).await
    }

    pub async fn select_agent_preset(
        &self,
        session_id: &str,
        preset: &str,
    ) -> Result<String, SettingsPanelError> {
        self.remote.agent_presets_select(session_id, preset).await
    }

    pub async fn make_agent_preset_default(
        &self,
        preset: &str,
        expected_revision: Option<u64>,
    ) -> Result<(), SettingsPanelError> {
        self.remote
            .settings_update(
                AGENT_PRESET_SETTINGS_NS,
                json!({ "selectedDefault": preset }),
                expected_revision,
            )
            .await?;
        self.load_agent_presets().await
    }

    pub async fn read_agent_preset(&self, preset: &str) -> Result<(), SettingsPanelError> {
        let document = self.remote.agent_presets_read(preset).await?;
        self.publish(|snapshot| snapshot.preset_document = Some(document));
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_remote {
    use serde_json::Value;
    use serde_json::json;

    use super::{BrowserUnaryRemote, SettingsPanelError};
    use crate::webclient::transport::fetch::{BrowserFetchUnary, UnaryCall};
    use crate::webclient::transport::wire::{UnaryResult, WireValue};

    fn wire_to_json(value: WireValue) -> Result<Value, SettingsPanelError> {
        Ok(match value {
            WireValue::Null => Value::Null,
            WireValue::Bool(value) => Value::Bool(value),
            WireValue::Number(value) => Value::Number(value),
            WireValue::String(value) => Value::String(value),
            WireValue::Array(values) => Value::Array(
                values
                    .into_iter()
                    .map(wire_to_json)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            WireValue::Object(fields) => Value::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| wire_to_json(value).map(|value| (key, value)))
                    .collect::<Result<serde_json::Map<_, _>, _>>()?,
            ),
            WireValue::Bytes(_) => {
                return Err(SettingsPanelError::new(
                    "gateway/result-invalid",
                    "settings Remote unary answer unexpectedly contained binary data",
                ));
            }
        })
    }

    /// Same-origin Fetch binding of the settings lane's canonical unary client.
    #[derive(Clone, Default)]
    pub struct FetchSettingsTransport {
        fetch: BrowserFetchUnary,
    }

    impl FetchSettingsTransport {
        pub fn new() -> Self {
            Self {
                fetch: BrowserFetchUnary::new(),
            }
        }
    }

    #[async_trait::async_trait(?Send)]
    impl BrowserUnaryRemote for FetchSettingsTransport {
        async fn call(&self, endpoint: &str, args: Value) -> Result<Value, SettingsPanelError> {
            let result = self
                .fetch
                .call("/api", endpoint, json!({ "args": args }), None)
                .await
                .map_err(|error| SettingsPanelError::new("gateway/internal", error.to_string()))?;
            match result {
                UnaryResult::Ok { value } => wire_to_json(value.unwrap_or(WireValue::Null)),
                UnaryResult::Err { error } => Err(SettingsPanelError {
                    code: error.code,
                    message: error.message,
                    details: error.details,
                }),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm_remote::FetchSettingsTransport;
