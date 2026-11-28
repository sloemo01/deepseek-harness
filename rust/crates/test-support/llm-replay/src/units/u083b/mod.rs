//! Keyless snapshot-test LLM replay.
//!
//! Rust port of `packages/test-support/llm-replay/src/index.ts` (migration unit
//! `u083b`). The module parses recorded Session fixtures, derives positional
//! model-call scripts, applies explicit override sidecars, and exposes a native
//! replay adapter/engine for the Rust LLM runtime.

mod adapter;
mod fixture;
mod script;

pub use adapter::{
    ReplayAdapter, ReplayEngine, ReplayHandle, apply, install_llm_replay, provider_accepted,
    validate_configured_models,
};
pub use fixture::{
    ParsedSessionFixture, SessionHeaderFacts, parse_session_header, parse_session_log,
    prepare_session_snapshot_fixture_for_comparison,
};
pub use script::{
    derive_replay_script, load_replay_script, load_session_scripts, resolve_scripted_entry,
};

use dsh_llm_llm::units::u085a::{
    LlmModelBadge, ModelModality, RetryPolicyOptions, StreamChunk, ToolUpdate,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Error raised by fixture parsing, override validation, replay binding, and
/// replay streaming. Its display text intentionally matches the TypeScript
/// package's user-visible diagnostics wherever the Rust port implements the
/// same path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayError {
    message: String,
    unsupported_migration: bool,
}

impl ReplayError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported_migration: false,
        }
    }

    pub fn unsupported_migration(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported_migration: true,
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn is_unsupported_migration(&self) -> bool {
        self.unsupported_migration
    }
}

impl Display for ReplayError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ReplayError {}

pub type ReplayResult<T> = Result<T, ReplayError>;

pub(crate) fn err<T>(message: impl Into<String>) -> ReplayResult<T> {
    Err(ReplayError::new(message))
}

/// One recorded model call. `throw` replays prefix chunks before failing;
/// `hang` models cancellation. The serde representation is the exact sidecar
/// JSON shape (`kind` plus the same camelCase fields as TypeScript).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum ReplayEntry {
    #[serde(rename = "chunks")]
    Chunks { chunks: Vec<StreamChunk> },
    #[serde(rename = "throw")]
    Throw {
        chunks: Vec<StreamChunk>,
        message: String,
        code: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        accepted: Option<bool>,
    },
    #[serde(rename = "hang")]
    Hang {
        #[serde(skip_serializing_if = "Option::is_none", rename = "readyFile")]
        ready_file: Option<String>,
    },
}

impl ReplayEntry {
    pub fn chunks(chunks: Vec<StreamChunk>) -> Self {
        Self::Chunks { chunks }
    }
}

/// One model exposed by a replay-only provider catalog.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReplayModelConfig {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_request_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<ToolUpdate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
}

/// One provider route exposed by the replay adapter.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReplayProviderConfig {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ReplayModelConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_policy: Option<RetryPolicyOptions>,
}

/// Resolved replay installation configuration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReplayConfig {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<ReplayProviderConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pace_ms: Option<f64>,
}

/// Recorded calls plus header facts used to order parent and child scripts.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionScript {
    pub recorded_id: String,
    pub created_at: u64,
    pub entries: Vec<ReplayEntry>,
    pub primary: bool,
}

/// One positional patch in an augmentation sidecar.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReplayOverridePatch {
    pub at: usize,
    pub entry: ReplayEntry,
}

/// Override sidecar document: either a whole-script replacement or `{ patches }`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ReplayOverrideDoc {
    Entries(Vec<ReplayEntry>),
    Patches { patches: Vec<ReplayOverridePatch> },
}

/// Plugin configuration: inputs default to their `DSH_SNAPSHOT_*` environment
/// variables in [`apply`].
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<ReplayProviderConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pace_ms: Option<f64>,
}

pub const NAME: &str = "llm-replay";
pub const INJECT: &[&str] = &["llm"];

pub(crate) fn json_string(value: &dsh_prelude::serde_json::Value) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}
