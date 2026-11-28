// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/context/agent-instructions/src/config.ts
pub fn workspace_baseline_identity(config: ResolvedConfig, cwd: String, project_root: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/config.ts
pub fn resolve_config(config: Config) -> ResolvedConfig {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/config.ts
pub fn resolve_discovery_config(config: Pick) -> ResolvedDiscoveryConfig {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/config.ts
pub fn resolve_instruction_file_candidates(candidates: Option<Vec<String>>, fallback: Vec<String>) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/digest.ts
pub fn instruction_content_sha1(content: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/digest.ts
pub fn trimmed_instruction_digest(content: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn user_global_roots(config: ResolvedDiscoveryConfig) -> Vec<UserGlobalRoot> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn signal_options(signal: AbortSignal) -> Option<serde_json::Value> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn is_missing_path_error(error: serde_json::Value) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn is_missing_provider_path_error(error: serde_json::Value) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn node_stat_file(path: String, signal: AbortSignal) -> StatFileProbe {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn fs_stat_file(path: String, file_system: FileSystem, signal: AbortSignal) -> StatFileProbe {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn stat_file(path: String, file_system: FileSystem, signal: AbortSignal) -> StatFileProbe {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn exists_as_marker(path: String, file_system: FileSystem, signal: AbortSignal) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn find_project_root(cwd: String, markers: Vec<String>, file_system: FileSystem, signal: AbortSignal) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn ancestor_chain(root: String, cwd: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn descendant_dirs_between(root: String, touched_path: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn relative_display(root: String, path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn all_existing_instruction_files(dir: String, root: String, instruction_file_candidates: Vec<String>, file_system: FileSystem, signal: AbortSignal) -> Vec<DiscoveredInstructionFile> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn discover_instruction_files(options: DiscoverOptions, file_system: FileSystem) -> Vec<DiscoveredInstructionFile> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn discover_baseline_instruction_files(options: DiscoverOptions) -> Vec<InstructionFile> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn node_text_chunks(path: String, signal: AbortSignal) -> AsyncIterable {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn read_bounded(file: serde_json::Value, max_source_bytes: f64, file_system: FileSystem, signal: AbortSignal) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn dedup_instruction_files_by_candidate_group(files: Vec<LoadedInstructionFile>) -> Vec<LoadedInstructionFile> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn load_baseline_instructions(options: LoadOptions, file_system: FileSystem) -> Option<RenderedAgentInstructions> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn load_baseline_instruction_set(options: LoadOptions, file_system: FileSystem) -> Option<RenderedInstructionSet> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub fn scope_instruction_file(scope: String, project_root: String, resolved: ResolvedDiscoveryConfig) -> InstructionFile {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn probe_scope_instruction(scope: String, project_root: String, resolved: ResolvedConfig, file_system: FileSystem, signal: AbortSignal) -> ScopeInstructionProbe {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/files.ts
pub async fn read_scope_instruction(file: ProbedInstructionFile, max_source_bytes: f64, file_system: FileSystem, signal: AbortSignal) -> Option<LoadedInstructionFile> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/index.ts
pub fn visible_baseline_source(agent: Agent, authority_messages: Vec<UserMessage>) -> Option<AgentInstructionSource> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/index.ts
pub fn is_agent_instructions_message(message: UserMessage) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/index.ts
pub fn same_context_payload(left: UserMessage, right: UserMessage) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/index.ts
pub fn file_path_from_execution(exec: ToolExecution) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/index.ts
pub fn apply(ctx: Context, config: Config) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn byte_length(value: String) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn truncate_utf8(value: String, max_bytes: f64) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn escape_instruction_frame_body(body: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn section_text(file: LoadedInstructionFile) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn scope_for_display_path(display_path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn is_user_global_directory(directory: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn instruction_candidate_group(directory: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn escape_project_display_path(relative_path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn candidate_scope_key(directory: String, candidate_name: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn instruction_scope_key(display_path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn decode_scope_key(scope: String) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn additional_section_text(file: LoadedInstructionFile) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn baseline_render_style(files: Vec<LoadedInstructionFile>, replace_previous_baseline: Option<bool>) -> RenderStyle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn changed_section_text(item: ChangeRenderItem) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn render_instruction_changes(items: Vec<ChangeRenderItem>, max_bytes: f64) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn marker_text(max_bytes: f64, omitted: Vec<InstructionFile>, truncated: Vec<TruncatedInstruction>) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn build_instruction_text(files: Vec<LoadedInstructionFile>, max_bytes: f64, omitted: Vec<InstructionFile>, truncated: Vec<TruncatedInstruction>, style: RenderStyle) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn with_truncated_content(file: LoadedInstructionFile, included_bytes: f64) -> LoadedInstructionFile {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn truncate_to_fit(file: LoadedInstructionFile, included_files: Vec<LoadedInstructionFile>, max_bytes: f64, omitted: Vec<InstructionFile>, style: RenderStyle) -> LoadedInstructionFile {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn is_disabled_budget(max_bytes: f64) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn render_instruction_context(files: Vec<LoadedInstructionFile>, max_bytes: f64, style: RenderStyle) -> RenderedInstructionContext {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn is_user_global_instruction(file: InstructionFile) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn render_instruction_chains(files: Vec<LoadedInstructionFile>, max_bytes: f64, style: RenderStyle) -> RenderedInstructionContext {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn render_agent_instruction_set(files: Vec<LoadedInstructionFile>, options: serde_json::Value) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/render.ts
pub fn render_agent_instructions(files: Vec<LoadedInstructionFile>, options: serde_json::Value) -> RenderedAgentInstructions {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn agent_instructions_hook(text: String, changes: Vec<AgentInstructionChange>) -> UserMessage {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn agent_instructions_message(text: String) -> Message {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn is_agent_instructions_source(source: serde_json::Value) -> SourceIsKindAgentInstructionsChangesUnknown {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn is_record(value: serde_json::Value) -> ValueIsRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn workspace_instruction_changes(source: serde_json::Value) -> Vec<AgentInstructionChange> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn same_instruction_change(a: AgentInstructionChange, b: AgentInstructionChange) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn visible_instruction_changes(agent: Agent, authority_messages: Vec<UserMessage>) -> std::collections::HashMap<String, AgentInstructionChange> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn baseline_instruction_state(files: Vec<LoadedInstructionFile>) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn version_states_for(session: Session, cache: InstructionVersionCache) -> std::collections::HashMap<String, InstructionVersionState> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn retained_instruction_version_updates(updates: Vec<InstructionVersionUpdate>, rendered_changes: Vec<AgentInstructionChange>) -> Vec<InstructionVersionUpdate> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn apply_instruction_version_updates(session: Session, updates: Vec<InstructionVersionUpdate>, cache: InstructionVersionCache) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub fn relative_scope(project_root: String, dir: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/context/agent-instructions/src/state.ts
pub async fn reconcile_instruction_context(agent: Agent, resolved: ResolvedConfig, version_cache: InstructionVersionCache, file_system: FileSystem, options: serde_json::Value) -> Option<ReconciledInstructionContext> {
    todo!("port exact TypeScript body from migration IR")
}
