//! Shared data types for workspace instruction loading, matching the oracle's
//! `files.ts`/`render.ts` record shapes.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Provider freshness token, opaque to this crate. Equality decides whether
/// metadata changed between reconciliation passes.
pub type FsVersion = String;

/// An instruction candidate identified by absolute and model-facing paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InstructionFile {
    pub absolute_path: String,
    pub display_path: String,
}

/// An instruction file whose UTF-8 content was read successfully.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct LoadedInstructionFile {
    pub absolute_path: String,
    pub display_path: String,
    pub content: String,
    /// Provider freshness token when the file was loaded through a provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<FsVersion>,
}

impl LoadedInstructionFile {
    pub fn file_ref(&self) -> InstructionFile {
        InstructionFile {
            absolute_path: self.absolute_path.clone(),
            display_path: self.display_path.clone(),
        }
    }
}

/// Provider metadata for a probed scope candidate before its content is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedInstructionFile {
    pub absolute_path: String,
    pub display_path: String,
    pub version: Option<FsVersion>,
    pub size: Option<u64>,
}

/// Byte-accounting record for one truncated instruction file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TruncatedInstruction {
    pub display_path: String,
    pub original_bytes: u64,
    pub included_bytes: u64,
}

/// Model-facing text plus omitted and truncated source records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RenderedAgentInstructions {
    pub text: String,
    pub omitted: Vec<InstructionFile>,
    pub truncated: Vec<TruncatedInstruction>,
}

/// Structured dynamic state persisted outside model-visible prompt prose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentInstructionChange {
    pub action: AgentInstructionAction,
    pub scope: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// Change actions in oracle order: `set` | `replace` | `remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum AgentInstructionAction {
    Set,
    Replace,
    Remove,
}

/// One state transition paired with the content used to render it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRenderItem {
    pub change: AgentInstructionChange,
    pub file: LoadedInstructionFile,
}
