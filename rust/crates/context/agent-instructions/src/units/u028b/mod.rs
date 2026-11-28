//! Workspace instruction loader for AGENTS.md-compatible files.
//!
//! Ported from `packages/context/agent-instructions` (units: `config.ts`,
//! `digest.ts`, `files.ts`, `render.ts`, `state.ts`, `index.ts`). The Cordis
//! plugin lifecycle of `index.ts` composes these primitives; the composition
//! inputs (visible sources, session-keyed caches, touched paths) are explicit
//! values here so the state machine is fully testable in isolation.

pub mod config;
pub mod digest;
pub mod files;
pub mod nodepath;
pub mod paths;
pub mod plugin;
pub mod render;
pub mod state;
#[cfg(test)]
pub(crate) mod testkit;
pub mod types;

pub use config::{
    Config, ResolvedConfig, ResolvedDiscoveryConfig, resolve_config, resolve_discovery_config,
    workspace_baseline_identity,
};
pub use digest::{instruction_content_sha1, trimmed_instruction_digest};
pub use files::{
    DiscoverOptions, HostInstructionIo, InstructionIo, LoadOptions, RenderedInstructionSet,
    ScopeInstructionProbe, StatProbe, ancestor_chain, dedup_instruction_files_by_candidate_group,
    descendant_dirs_between, discover_baseline_instruction_files, find_project_root,
    load_baseline_instruction_set, load_baseline_instructions, probe_scope_instruction,
    read_scope_instruction, relative_display, scope_instruction_file,
};
pub use render::{
    AGENTS_GLOBAL_DIRECTORY, RenderOptions, USER_GLOBAL_DIRECTORIES, USER_GLOBAL_DIRECTORY,
    USER_GLOBAL_FILE, candidate_scope_key, decode_scope_key, escape_project_display_path,
    instruction_candidate_group, instruction_scope_key, is_user_global_directory,
    render_agent_instruction_set, render_agent_instructions, render_instruction_changes,
    scope_for_display_path,
};
pub use state::{
    AgentInstructionSource, BaselineInstructionState, InstructionContextMessage,
    InstructionVersionState, InstructionVersionStates, InstructionVersionUpdate, NAME,
    ReconcileOptions, ReconciledInstructionContext, apply_instruction_version_updates,
    baseline_instruction_state, parse_instruction_changes, reconcile_instruction_context,
    retained_instruction_version_updates, visible_instruction_changes,
};
pub use types::{
    AgentInstructionAction, AgentInstructionChange, ChangeRenderItem, FsVersion, InstructionFile,
    LoadedInstructionFile, ProbedInstructionFile, RenderedAgentInstructions, TruncatedInstruction,
};
