// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/api/session-controller/src/index.ts
impl SessionController {
    pub fn new(ctx: Context, config: Config, internals: SessionControllerInternals) -> Self {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn service_init(&self) -> () {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn promote(&self, observation: SessionObservation) -> () {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn resolve_agent(&self, session_id: SessionId) -> ApiSessionAgentResult {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn list(&self, request: SessionListRequest, signal: AbortSignal) -> SessionListValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn search(&self, request: SessionSearchRequest, signal: AbortSignal) -> SessionSearchValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn create(&self, request: SessionCreateRequest) -> SessionCreateValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn select_model(&self, request: SessionSelectModelRequest) -> SessionSelectModelValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn initialize_default_model(&self) -> () {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn model_catalog(&self) -> ModelCatalog {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn can_open_workspace_path(&self) -> bool {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn workspace_desktop(&self) -> serde_json::Value {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn open_workspace_path(&self, request: SessionOpenWorkspacePathRequest, signal: AbortSignal) -> SessionOpenWorkspacePathValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn workspace_path_applications(&self, request: serde_json::Value, signal: AbortSignal) -> Vec<SessionWorkspacePathApplication> {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn verify_desktop_path(&self, path: String, signal: AbortSignal) -> String {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn rename(&self, request: SessionRenameRequest) -> SessionRenameValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn fork(&self, request: SessionForkRequest) -> SessionForkValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn prompt(&self, request: SessionPromptRequest, signal: AbortSignal) -> SessionPromptValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn attachment(&self, request: SessionAttachmentRequest) -> SessionAttachmentValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn update_queue(&self, request: SessionUpdateQueueRequest) -> SessionUpdateQueueValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn cancel(&self, request: SessionCancelRequest) -> SessionCancelValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn page(&self, request: SessionPageRequest, signal: AbortSignal) -> SessionEventsPage {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn events(&self, request: SessionPageRequest, signal: AbortSignal) -> SessionEventsPage {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn observe_event(&self, request: SessionObserveEventRequest, signal: AbortSignal) -> AsyncIterable<SessionEventFrame> {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn observe_projections(&self, request: SessionProjectionsRequest, signal: AbortSignal) -> AsyncIterable<SessionProjectionFrame> {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn state(&self, request: SessionStateRequest, signal: AbortSignal) -> SessionState {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn observe_state(&self, request: SessionStateRequest, signal: AbortSignal) -> AsyncIterable<SessionState> {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn wait(&self, request: SessionWaitRequest, signal: AbortSignal) -> SessionWaitValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn follow(&self, request: SessionFollowRequest, signal: AbortSignal) -> AsyncIterable<SessionFollowFrame> {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn projections(&self, request: SessionProjectionsRequest, signal: AbortSignal) -> SessionProjectionsValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn control(&self, signal: AbortSignal) -> AsyncIterable<SessionControlFrame> {
        todo!("port exact TypeScript method body from migration IR")
    }
}


// source: packages/api/settings-controller/src/index.ts
pub fn is_aborted(signal: AbortSignal) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/api/settings-controller/src/index.ts
pub fn namespace_view(descriptor: SettingsDescriptor) -> SettingsNamespaceView {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/api/settings-controller/src/index.ts
impl SettingsController {
    pub fn new(ctx: Context, internals: SettingsControllerInternals) -> Self {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn describe(&self) -> SettingsDescribeValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn update(&self, ns: String, patch: std::collections::HashMap<String, JsonValue>, expected_revision: Option<f64>) -> SettingsNamespaceView {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn replace(&self, ns: String, section: std::collections::HashMap<String, JsonValue>, expected_revision: Option<f64>) -> SettingsNamespaceView {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn mutate(&self, ns: String, ops: Vec<SettingsPathOpView>, expected_revision: Option<f64>) -> SettingsNamespaceView {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn open_settings_document(&self, signal: AbortSignal) -> SettingsDocumentOpenValue {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub async fn write(&self, ns: String, mode: String, input: serde_json::Value, expected_revision: Option<f64>) -> SettingsNamespaceView {
        todo!("port exact TypeScript method body from migration IR")
    }
    pub fn provider(&self) -> SettingsForms {
        todo!("port exact TypeScript method body from migration IR")
    }
}


// source: packages/api/settings-controller/src/index.ts
pub fn message_of(error: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/api/settings-controller/src/index.ts
pub fn settings_conflict_of(error: serde_json::Value) -> Option<SettingsConflict> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/api/settings-controller/src/index.ts
pub fn rejected(ns: String, error: serde_json::Value) -> RemoteError {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-agent-preset/src/client/index.ts
pub fn apply(ctx: ClientContext) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-agent-preset/src/index.ts
pub fn apply() -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-plugin-manager/src/client/PluginsSettingsLink.tsx
pub fn plugins_settings_link(arg_0: PluginsSettingsLinkProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-plugin-manager/src/client/index.ts
pub fn apply(ctx: ClientContext) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn render_provider_editor(arg_0: ProviderEditorRenderProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub async fn remove_provider_profile(operations: ModelsOperations, controller: ModelsSettingsStore, target: serde_json::Value) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn needs_setup(row: ProviderRow, any_usable: bool) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn key_configured_of(row: ProviderRow) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn target_of(row: ProviderRow) -> EditorTarget {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn provider_target_label(target: ProviderIdentity) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn provider_copy(template: String, target: ProviderIdentity) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn models_section(props: ModelsSectionProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/ModelsSection.tsx
pub fn loaded(arg_0: serde_json::Value) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/index.ts
pub fn refresh_if_loaded(controller: ModelsSettingsStore) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/src/client/index.ts
pub fn apply(ctx: ClientContext, config: SyncedConfig<ModelsConfig>) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn t(key: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn openai_copy(template: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn deep_seek_copy(template: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn expand_row(position: f64) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn capacity_inputs(label: String) -> Vec<HTMLInputElement> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn wire_namespaces() -> Vec<SettingsNamespaceView> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn remote_ok<T>(value: T) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn refusals_credential_rejected(message: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn refusals_gateway_internal(message: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn refusals_settings_conflict(message: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn refusals_settings_rejected(message: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn remote_fail(message: String, code: RefusalCode) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn scripted_face(overrides: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn ctx_with(face: serde_json::Value) -> PageContext {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn operations_with(face: serde_json::Value) -> ModelsOperations {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn pi_ai_namespace_with(provider: String, profile: serde_json::Value) -> SettingsNamespaceView {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn render_pi_ai_editor(provider: String, namespace: SettingsNamespaceView, facts: Pick<ProviderEditorProps, String>) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn auth_help_text() -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn stub_render_slot() -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub fn card_seat_calls(render_slot: ReturnType<serde_json::Value>) -> Vec<(String, bool, bool, Option<String>)> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub async fn mount_face(scripted: ReturnType<serde_json::Value>) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub async fn mount_section(overrides: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub async fn mount_first_run(overrides: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings-models/tests/components.client.spec.tsx
pub async fn mount_deep_seek_card(overrides: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-settings/src/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}

