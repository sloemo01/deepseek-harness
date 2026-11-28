//! Shared data types and error vocabulary for the local filesystem skill provider.

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::tracing;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;
use std::sync::Arc;

pub const NAME: &str = "skill-filesystem";
pub const INJECT: [&str; 1] = ["skills"];
pub const BUNDLED_SKILL_RANK: u32 = 600;
pub const PROJECT_DSH_RANK: u32 = 100;
pub const PROJECT_AGENTS_RANK: u32 = 200;
pub const CUSTOM_RANK: u32 = 300;
pub const USER_DSH_RANK: u32 = 400;
pub const USER_AGENTS_RANK: u32 = 500;
pub const DEFAULT_WATCH_STABILITY_THRESHOLD_MS: u64 = 200;
pub const DEFAULT_WATCH_POLL_INTERVAL_MS: u64 = 100;
pub const DEFAULT_WATCH_MAX_PROJECTS: usize = 128;
pub const SKILL_READ_FAILED: &str = "SKILL_READ_FAILED";

/// Local filesystem skill provider configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_default_roots: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_skill_dirs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_use_polling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_stability_threshold_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_poll_interval_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_max_projects: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_follow_symlinks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundled_skill_dir: Option<String>,
}

/// Structured failure produced by provider configuration, discovery, loading, or watching.
#[derive(Debug)]
pub struct SkillFilesystemError {
    message: String,
    code: Option<String>,
    source: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl SkillFilesystemError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            source: None,
        }
    }

    pub fn coded(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            source: None,
        }
    }

    pub fn with_source(
        message: impl Into<String>,
        code: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            source: Some(Box::new(source)),
        }
    }

    pub fn invalid_config(field: &str) -> Self {
        Self::new(format!(
            "skill-filesystem: {field} must be a positive integer"
        ))
    }

    pub fn aborted() -> Self {
        Self::new("operation aborted")
    }

    pub fn watcher_disposed() -> Self {
        Self::new("skill-filesystem watcher disposed")
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }
}

impl Display for SkillFilesystemError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for SkillFilesystemError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

pub type Result<T> = std::result::Result<T, SkillFilesystemError>;

/// Error type accepted from a host filesystem service. `code` preserves the wire-visible
/// filesystem failure taxonomy used by the TypeScript provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSystemError {
    pub message: String,
    pub code: Option<String>,
}

impl FileSystemError {
    pub fn new(message: impl Into<String>, code: Option<String>) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }

    pub fn coded(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
        }
    }

    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }
}

impl Display for FileSystemError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for FileSystemError {}

/// Target handle returned by a filesystem service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct FsTarget {
    pub target_key: String,
    pub display_path: String,
}

/// File metadata required by discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsInfo {
    pub kind: FsEntryKind,
    pub size: u64,
}

/// Directory entry returned by a filesystem service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsDirEntry {
    pub name: String,
    pub kind: FsEntryKind,
    pub target: FsTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum FsEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// Host filesystem service port. This is the filesystem service role consumed by the
/// TypeScript plugin; implementations may be local, remote, or virtual.
#[async_trait]
pub trait FileSystem: Send + Sync {
    async fn resolve(&self, path: &str) -> std::result::Result<FsTarget, FileSystemError>;
    async fn stat(
        &self,
        target: &FsTarget,
        signal: Option<AbortSignal>,
    ) -> std::result::Result<Option<FsInfo>, FileSystemError>;
    async fn read_text(
        &self,
        target: &FsTarget,
        signal: Option<AbortSignal>,
    ) -> std::result::Result<String, FileSystemError>;
    async fn list_dir(
        &self,
        target: &FsTarget,
    ) -> std::result::Result<Vec<FsDirEntry>, FileSystemError>;
    fn process_path(&self, target: &FsTarget) -> String;
}

/// Logger port used for actionable skipped-file and watcher diagnostics.
pub trait SkillLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Logger backed by tracing when the host does not provide its Cordis logger yet.
pub struct TracingSkillLogger;

impl SkillLogger for TracingSkillLogger {
    fn warn(&self, message: &str) {
        tracing::warn!("{message}");
    }
}

#[derive(Debug)]
struct AbortState {
    sender: watch::Sender<Option<String>>,
}

/// Cloneable cancellation token equivalent to the read side of `AbortSignal`.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    state: Arc<AbortState>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        self.state.sender.borrow().is_some()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.state.sender.subscribe();
        let _ = receiver.wait_for(Option::is_some).await;
    }

    pub fn throw_if_aborted(&self) -> Result<()> {
        if let Some(reason) = self.state.sender.borrow().clone() {
            Err(SkillFilesystemError::new(reason))
        } else {
            Ok(())
        }
    }
}

/// Write side of [`AbortSignal`].
#[derive(Clone, Debug)]
pub struct AbortController {
    state: Arc<AbortState>,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(AbortState {
                sender: watch::channel(None).0,
            }),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: self.state.clone(),
        }
    }

    pub fn abort(&self) {
        self.abort_with_reason("operation aborted");
    }

    pub fn abort_with_reason(&self, reason: impl Into<String>) {
        self.state.sender.send_replace(Some(reason.into()));
    }
}

/// Provider control surface passed by the skill registry.
#[derive(Clone)]
pub struct SkillProviderControl {
    pub signal: AbortSignal,
    invalidate: Arc<dyn Fn() + Send + Sync>,
}

impl SkillProviderControl {
    pub fn new(signal: AbortSignal, invalidate: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            signal,
            invalidate: Arc::new(invalidate),
        }
    }

    pub fn noop() -> Self {
        AbortController::new().signal_control()
    }

    pub fn invalidate(&self) {
        (self.invalidate)()
    }
}

impl AbortSignal {
    pub fn control(&self) -> SkillProviderControl {
        SkillProviderControl::new(self.clone(), || {})
    }
}

impl AbortController {
    pub fn signal_control(&self) -> SkillProviderControl {
        self.signal().control()
    }
}

/// Invocation controls shared by skill discovery consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SkillInvocationPolicy {
    pub model_invocable: bool,
    pub user_invocable: bool,
}

/// Provider-specific base used by loaded skill bodies to resolve relative resources.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SkillResourceBase {
    Directory { path: String },
    Url { url: String },
    Opaque { description: String },
}

/// Invocation-neutral skill metadata returned by catalog reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    pub invocation: SkillInvocationPolicy,
    pub source: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
}

/// Provider catalog entry used by the registry to merge and later load skills.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SkillCandidate {
    #[serde(flatten)]
    pub summary: SkillSummary,
    pub rank: u32,
    pub locator: LocalLocator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<HashMap<String, Value>>,
}

/// Complete parsed skill definition, including the loaded body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SkillDefinition {
    #[serde(flatten)]
    pub summary: SkillSummary,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<HashMap<String, Value>>,
}

/// Caller context for cwd-sensitive and abortable provider work.
#[derive(Clone, Debug, Default)]
pub struct SkillLookupOptions {
    pub cwd: Option<String>,
    pub signal: Option<AbortSignal>,
}

/// Provider candidates plus whether the current discovery is authoritative.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillProviderObservation {
    pub candidates: Vec<SkillCandidate>,
    pub complete: bool,
}

/// Exact provider output shorthand: a bare candidate list means complete discovery.
#[derive(Clone, Debug, PartialEq)]
pub enum SkillProviderOutput {
    Complete(Vec<SkillCandidate>),
    Incomplete(SkillProviderObservation),
}

/// Provider interface implemented by one source of skills.
#[async_trait]
pub trait SkillProvider: Send + Sync {
    /// Unique provider name in the skill registry.
    fn name(&self) -> &str;

    /// List available candidates for the current lookup context.
    async fn list(&self, options: SkillLookupOptions) -> Result<SkillProviderOutput>;

    /// Load the complete definition for a candidate previously returned by this provider.
    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>>;
}

impl SkillProviderOutput {
    pub fn candidates(&self) -> &[SkillCandidate] {
        match self {
            Self::Complete(candidates) => candidates,
            Self::Incomplete(observation) => &observation.candidates,
        }
    }

    pub fn complete(&self) -> bool {
        match self {
            Self::Complete(_) => true,
            Self::Incomplete(observation) => observation.complete,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SkillRoot {
    pub path: String,
    pub source: String,
    pub rank: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_system: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_host: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRootEntry {
    pub name: String,
    pub kind: FsEntryKind,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillText {
    pub path: PathBuf,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedSkill {
    pub path: PathBuf,
    pub content: String,
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub invocation: SkillInvocationPolicy,
    pub metadata: Option<HashMap<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct LocalLocator {
    pub path: String,
    pub directory: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedWatchConfig {
    pub enabled: bool,
    pub use_polling: bool,
    pub stability_threshold_ms: u64,
    pub poll_interval_ms: u64,
    pub max_projects: usize,
    pub follow_symlinks: bool,
}

/// Events in Chokidar's public watcher vocabulary. The polling implementation consumes
/// the same relevance predicate even though it synthesizes scan diffs rather than using
/// a platform event stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum SkillWatchEvent {
    #[serde(rename = "add")]
    Add,
    #[serde(rename = "addDir")]
    AddDir,
    #[serde(rename = "change")]
    Change,
    #[serde(rename = "unlink")]
    Unlink,
    #[serde(rename = "unlinkDir")]
    UnlinkDir,
}

/// Return whether a string is a valid kebab-case skill name.
pub fn is_skill_name(name: &str) -> bool {
    let mut part_len = 0usize;
    for byte in name.bytes() {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            part_len += 1;
        } else if byte == b'-' && part_len > 0 {
            part_len = 0;
        } else {
            return false;
        }
    }
    part_len > 0
}

/// Return the model-mutating tool name when the actor carries one.
pub fn mutation_tool_name(actor_name: Option<&str>) -> Option<&'static str> {
    match actor_name {
        Some("edit") => Some("edit"),
        Some("write") => Some("write"),
        _ => None,
    }
}
