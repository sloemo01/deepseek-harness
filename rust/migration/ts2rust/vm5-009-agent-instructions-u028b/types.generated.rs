// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/context/agent-instructions/src/config.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    #[serde(rename = "projectRootMarkers")]
    pub project_root_markers: Option<Vec<String>>,
    #[serde(rename = "maxBytes")]
    pub max_bytes: f64,
    #[serde(rename = "maxSourceBytes")]
    pub max_source_bytes: Option<f64>,
    #[serde(rename = "instructionFileCandidates")]
    pub instruction_file_candidates: Option<Vec<String>>,
    #[serde(rename = "localInstructionFileCandidates")]
    pub local_instruction_file_candidates: Option<Vec<String>>,
}


// source: packages/context/agent-instructions/src/config.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ResolvedDiscoveryConfig {
    #[serde(rename = "dshHome")]
    pub dsh_home: String,
    #[serde(rename = "agentsHome")]
    pub agents_home: String,
    #[serde(rename = "projectRootMarkers")]
    pub project_root_markers: Vec<String>,
    #[serde(rename = "instructionFileCandidates")]
    pub instruction_file_candidates: Vec<String>,
    #[serde(rename = "localInstructionFileCandidates")]
    pub local_instruction_file_candidates: Vec<String>,
}


// source: packages/context/agent-instructions/src/config.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ResolvedConfig {
    #[serde(rename = "maxBytes")]
    pub max_bytes: f64,
    #[serde(rename = "maxSourceBytes")]
    pub max_source_bytes: f64,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InstructionFile {
    #[serde(rename = "absolutePath")]
    pub absolute_path: String,
    #[serde(rename = "displayPath")]
    pub display_path: String,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LoadedInstructionFile {
    pub content: String,
    pub version: Option<FsVersion>,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DiscoveredInstructionFile {
    pub target: Option<FsTarget>,
    pub size: Option<f64>,
    pub version: Option<FsVersion>,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ProbedInstructionFile {
    pub target: FsTarget,
    pub version: FsVersion,
    pub size: Option<f64>,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DiscoverOptions {
    pub cwd: String,
    #[serde(rename = "dshHome")]
    pub dsh_home: Option<String>,
    #[serde(rename = "agentsHome")]
    pub agents_home: Option<String>,
    #[serde(rename = "projectRootMarkers")]
    pub project_root_markers: Option<Vec<String>>,
    #[serde(rename = "instructionFileCandidates")]
    pub instruction_file_candidates: Option<Vec<String>>,
    #[serde(rename = "localInstructionFileCandidates")]
    pub local_instruction_file_candidates: Option<Vec<String>>,
    #[serde(rename = "projectRoot")]
    pub project_root: Option<String>,
    pub signal: Option<AbortSignal>,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct UserGlobalRoot {
    pub directory: String,
    pub home: String,
    pub display: String,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LoadOptions {
    #[serde(rename = "maxBytes")]
    pub max_bytes: f64,
    #[serde(rename = "maxSourceBytes")]
    pub max_source_bytes: Option<f64>,
    #[serde(rename = "replacePreviousBaseline")]
    pub replace_previous_baseline: Option<bool>,
}


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RenderedInstructionSet {
    pub rendered: RenderedAgentInstructions,
    pub observed: Vec<LoadedInstructionFile>,
    pub deduped: Vec<LoadedInstructionFile>,
    pub included: Vec<LoadedInstructionFile>,
}


// source: packages/context/agent-instructions/src/files.ts
pub type ScopeInstructionProbe = KindPresentFileProbedInstructionFileKindAbsentKindUnavailable;


// source: packages/context/agent-instructions/src/files.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StatFileInfo {
    pub target: Option<FsTarget>,
    pub size: Option<f64>,
    pub version: Option<FsVersion>,
}


// source: packages/context/agent-instructions/src/files.ts
pub type StatFileProbe = KindPresentInfoStatFileInfoKindAbsentKindUnavailable;


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TruncatedInstruction {
    #[serde(rename = "displayPath")]
    pub display_path: String,
    #[serde(rename = "originalBytes")]
    pub original_bytes: f64,
    #[serde(rename = "includedBytes")]
    pub included_bytes: f64,
}


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RenderedAgentInstructions {
    pub text: String,
    pub omitted: Vec<InstructionFile>,
    pub truncated: Vec<TruncatedInstruction>,
}


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RenderedInstructionContext {
    pub represented: Vec<LoadedInstructionFile>,
    pub sections: Vec<LoadedInstructionFile>,
    pub intro: Option<String>,
}


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AgentInstructionChange {
    pub action: String,
    pub scope: String,
    pub path: String,
    pub digest: Option<String>,
}


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ChangeRenderItem {
    pub change: AgentInstructionChange,
    pub file: LoadedInstructionFile,
}


// source: packages/context/agent-instructions/src/render.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RenderStyle {
    pub intro: String,
}


// source: packages/context/agent-instructions/src/state.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AgentInstructionSource {
    pub kind: String,
    pub form: String,
    pub baseline: Option<True>,
    #[serde(rename = "baselineIdentity")]
    pub baseline_identity: Option<String>,
    pub changes: Vec<AgentInstructionChange>,
}


// source: packages/context/agent-instructions/src/state.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InstructionVersionState {
    pub path: String,
    pub version: FsVersion,
    pub digest: String,
    #[serde(rename = "trimmedDigest")]
    pub trimmed_digest: String,
}


// source: packages/context/agent-instructions/src/state.ts
pub type InstructionVersionCache = WeakMap;


// source: packages/context/agent-instructions/src/state.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InstructionVersionUpdate {
    pub change: AgentInstructionChange,
    pub state: Option<InstructionVersionState>,
}


// source: packages/context/agent-instructions/src/state.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReconciledInstructionContext {
    pub context: UserMessage,
    #[serde(rename = "versionUpdates")]
    pub version_updates: Vec<InstructionVersionUpdate>,
}
