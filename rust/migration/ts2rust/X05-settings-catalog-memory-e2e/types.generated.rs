// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/api/session-controller/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    #[serde(rename = "nativeOpen")]
    pub native_open: Option<bool>,
    #[serde(rename = "listWorkSliceMs")]
    pub list_work_slice_ms: Option<f64>,
}


// source: packages/api/session-controller/src/index.ts
pub type ResolvedConfig = serde_json::Value;


// source: packages/api/session-controller/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SessionControllerInternals {
    #[serde(rename = "openPath")]
    pub open_path: Option<serde_json::Value>,
    #[serde(rename = "fileApplications")]
    pub file_applications: Option<serde_json::Value>,
    #[serde(rename = "openFileApplication")]
    pub open_file_application: Option<serde_json::Value>,
    #[serde(rename = "revealPath")]
    pub reveal_path: Option<serde_json::Value>,
    #[serde(rename = "canOpenPath")]
    pub can_open_path: Option<serde_json::Value>,
}


// source: packages/api/session-controller/src/index.ts
#[derive(Clone, Debug, Default)]
pub struct SessionController {
    pub inject: serde_json::Value,
    pub config: Z<Config, ResolvedConfig>,
    pub history_controller: HistoryController,
    pub state_controller: StateController,
    pub web_controller: WebController,
    pub agents: ApiSessionAgentController,
    pub commands: SessionCommandController,
    pub control_state: SessionControlController,
    pub list_state: ApiSessionList,
    pub open_path: serde_json::Value,
    pub file_applications: serde_json::Value,
    pub open_file_application: serde_json::Value,
    pub reveal_path: serde_json::Value,
    pub can_open_path: serde_json::Value,
    pub list_work_slice_ms: f64,
    pub promotions: serde_json::Value,
}


// source: packages/api/settings-controller/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SettingsControllerInternals {
    #[serde(rename = "openTextFile")]
    pub open_text_file: Option<serde_json::Value>,
}


// source: packages/api/settings-controller/src/index.ts
#[derive(Clone, Debug, Default)]
pub struct SettingsController {
    pub open_text_file: serde_json::Value,
}


// source: packages/api/settings-controller/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SettingsConflict {
    pub code: String,
    pub message: String,
    pub expected: f64,
    pub actual: f64,
}


// source: packages/client/ui-plugin-manager/src/client/PluginsSettingsLink.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PluginsSettingsLinkInjected {
    #[serde(rename = "openPlugins")]
    pub open_plugins: serde_json::Value,
}


// source: packages/client/ui-plugin-manager/src/client/PluginsSettingsLink.tsx
pub type PluginsSettingsLinkProps = serde_json::Value;


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ModelsSectionInjected {
    pub controller: ModelsSettingsStore,
    pub hooks: serde_json::Value,
    pub operations: ModelsOperations,
    pub schema: SettingsSchemaOperations,
    pub t: serde_json::Value,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum AddMode {
    #[serde(rename = "catalog")]
    Catalog,
    #[serde(rename = "custom")]
    Custom,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ModelsChildSlots {
    #[serde(rename = "settings.models.provider-card")]
    SettingsModelsProviderCard,
    #[serde(rename = "settings.models.footer")]
    SettingsModelsFooter,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub type ModelsRenderSlot = serde_json::Value;


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub type ModelsSectionProps = serde_json::Value;


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub type ModelsSectionFace = InjectFace<ModelsSectionInjected>;


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ProviderIdentity {
    pub provider: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct EditorTarget {
    #[serde(rename = "settingsNs")]
    pub settings_ns: String,
    #[serde(rename = "settingsPath")]
    pub settings_path: Vec<String>,
    #[serde(rename = "credentialRef")]
    pub credential_ref: Option<String>,
    pub declared: Option<bool>,
    #[serde(rename = "defaultBaseURL")]
    pub default_base_url: Option<String>,
    #[serde(rename = "baseURLEnv")]
    pub base_urlenv: Option<Vec<String>>,
    #[serde(rename = "nativeAuth")]
    pub native_auth: Option<LlmNativeAuth>,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AddableRow {
    pub row: ProviderRow,
    pub namespace: SettingsNamespaceView,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CatalogDraft {
    pub target: EditorTarget,
    pub namespace: SettingsNamespaceView,
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ProviderEditorRenderProps {
    pub target: EditorTarget,
    pub row: ProviderRow,
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum RefusalCode {
    #[serde(rename = "credential/rejected")]
    CredentialRejected,
    #[serde(rename = "gateway/internal")]
    GatewayInternal,
    #[serde(rename = "settings/conflict")]
    SettingsConflict,
    #[serde(rename = "settings/rejected")]
    SettingsRejected,
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub type PageContext = serde_json::Value;


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub type RenderSlotCall = (serde_json::Value, serde_json::Value, serde_json::Value);


// source: packages/client/ui-settings/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    pub enabled: Volatile<bool>,
}

