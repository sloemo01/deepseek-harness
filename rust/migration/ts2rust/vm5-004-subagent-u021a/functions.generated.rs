// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/subagent/subagent/src/activation.ts
pub fn activation_agent(activation: Activation) -> Option<Agent> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/activation.ts
pub fn require_local_activation(activation: Activation) -> LocalActivation {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/activation.ts
pub fn observe_local_failure(activation: LocalActivation, wake: Void) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/activation.ts
pub fn capture_local_result(activation: LocalActivation) -> SubagentResult {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/archive-admission.ts
pub fn install_subagent_archive_admission(ctx: Context, resident_ancestors: Option<Vec<AgentAgentReadonlySessionId>>, identity_of: Option<SessionSessionSubagentIdentityProjection>) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/archive-admission.ts
pub fn header_ancestors(ctx: Context, agent: Agent) -> Vec<SessionId> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/archive-admission.ts
pub fn describe(child: Agent, identity: Option<SubagentIdentityProjection>) -> SessionActivityItem {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/assistant-output.ts
pub fn final_assistant_output(events: Vec<SessionEvent>) -> Option<Vec<ContentBlock>> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/catalog.ts
pub fn subagent_catalog_entries(state: SubagentCatalogState) -> Vec<SubagentCatalogEntry> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/catalog.ts
pub fn establish_catalog_child(parent: Session, child: SessionHeader, descriptor: serde_json::Value, name: String) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/catalog.ts
pub fn establish_external_catalog_child(parent: Session, child_id: SessionId, label: String, name: String) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/catalog.ts
pub fn catalog_names(entries: Vec<SubagentCatalogEntry>) -> std::collections::HashSet<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn resolve_child_depth(parent: Agent, max_depth: Option<f64>) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn parent_agent_options_for_delegation(parent: Agent) -> AgentOptions {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn resolve_child_agent_options(parent: Agent, requested: Option<AgentOptions>, child_depth: f64) -> AgentOptions {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn child_session_meta(parent: Agent, child_depth: f64, is_seeded: bool, selected_preset: String) -> NonNullable {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn apply_child_composition(child_ctx: Context, parent: Option<Agent>, composition: ChildComposition) -> VoidPromise {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn apply_child_overrides(child_ctx: Context, composition: ChildComposition) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn capture_delegated_policy_overrides(parent: Agent) -> DelegatedPolicyOverrides {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/child-agent.ts
pub fn append_delegated_policy_overrides(child_session: Session, overrides: DelegatedPolicyOverrides) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/continuation-messages.ts
pub fn agent_message_source(sender: Agent) -> AgentMessageSource {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/continuation-messages.ts
pub fn create_agent_message(sender: Agent, sender_name: String, content: Vec<ContentBlock>) -> ReturnType {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/continuation-messages.ts
pub fn with_result_delivery_guidance(prompt: Vec<ContentBlock>) -> Vec<ContentBlock> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/continuation-messages.ts
pub fn settlement_summary(child_name: String, stop_reason: SubagentResultStopReason, continuable: bool) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/continuation-messages.ts
pub fn create_settlement_message(child_id: SessionId, child_name: String, terminal: SubagentResult, continuable: serde_json::Value, omit_closing_text: serde_json::Value) -> ReturnType {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/control.ts
pub fn validate_control_request(method: KeyofTypeofCONTROLIDSCHEMAS, payload: serde_json::Value) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/control.ts
pub fn reject_prompt(error: serde_json::Value, child_session_id: SessionId, signal: AbortSignal) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/control.ts
pub fn is_cancellation(error: serde_json::Value, signal: AbortSignal) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/depth.ts
pub fn delegation_depth_of(agent: Agent) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/depth.ts
pub fn assert_subagent_max_depth(max_depth: serde_json::Value) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn is_record(value: serde_json::Value) -> ValueIsRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn assert_known_keys(value: std::collections::HashMap<String, serde_json::Value>, keys: ReadonlySet, path: String) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn optional_string(value: std::collections::HashMap<String, serde_json::Value>, key: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn optional_string_array(value: std::collections::HashMap<String, serde_json::Value>, key: String) -> Option<Vec<String>> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn parse_tool_filter(value: serde_json::Value) -> ToolRestriction {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn parse_subagent_descriptor(value: serde_json::Value) -> Option<SubagentDescriptorData> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn snapshot_subagent_descriptor(input: ContinuableSubagentDescriptorInput) -> ContinuableSubagentDescriptorData {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/descriptor.ts
pub fn fold_subagent_descriptor(events: Vec<SessionEvent>) -> Option<SubagentDescriptorData> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/lifecycle.ts
pub fn create_lifecycle_emitter(ctx: Context, carrier: ParentAgentObject) -> LifecycleEmitter {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/lifecycle.ts
pub fn epoch_stop_reason(events: Vec<SessionEvent>) -> SubagentResultStopReason {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/lifecycle.ts
pub fn render_thrown(value: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/list-children.ts
pub async fn list_children(ctx: Context, parent_session_id: SessionId, signal: AbortSignal) -> Vec<SubagentCatalogEntry> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/list-children.ts
pub async fn list_descendants(ctx: Context, root_session_id: SessionId, signal: AbortSignal) -> Vec<SubagentDescendantListEntry> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/list-children.ts
pub async fn resolve_agent_path(ctx: Context, root_session_id: SessionId, name: String, signal: AbortSignal) -> Option<SessionId> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/list-children.ts
pub fn assert_listing_not_cancelled(signal: Option<AbortSignal>) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/manager.ts
pub fn failure_message(error: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/names.ts
pub fn is_agent_name(value: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/names.ts
pub fn join_agent_path(parent_path: Option<String>, name: Option<String>) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/names.ts
pub fn agent_address(path: Option<String>, id: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/names.ts
pub fn parent_agent_path(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn limit_subagent_diagnostic(diagnostic: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn normalize_subagent_diagnostic(result: SubagentResult) -> SubagentResult {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn assert_positive_finite(prefix: String, name: String, value: f64) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn is_enterable_directory(path: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn assert_usable_cwd(prefix: String, label: String, cwd: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn to_error(value: serde_json::Value) -> Error {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub async fn settle_run_result(parts: RunResultSettlement) -> SubagentResult {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/out-of-process.ts
pub fn subprocess_run_handle(parts: SubprocessRunHandleParts) -> SubagentRun {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/projection.ts
pub fn descriptor_identity(event: SessionEvent) -> Option<SubagentIdentityProjection> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/structured.ts
pub fn attach_structured_runtime(child_ctx: Context, schema: ObjectJsonSchema, can_complete: Boolean) -> StructuredAttachment {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/subagent/subagent/src/types.ts
pub fn subagent_run_id(id: String) -> SubagentRunId {
    todo!("port exact TypeScript body from migration IR")
}
