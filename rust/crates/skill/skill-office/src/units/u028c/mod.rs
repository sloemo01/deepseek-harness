//! Bundled Office skill provider ported from `packages/skill/skill-office`.
//!
//! The TypeScript package plugs this provider into `dsh-skill`'s registry.
//! That cross-lane registry is still owned elsewhere in the Rust migration, so
//! this unit implements the complete provider behavior behind narrow,
//! integration-ready facades.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::join_all;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::{self, sync::watch};
use dsh_prelude::yaml_rust2::{Yaml, YamlLoader};

/// Names of the skills bundled by this provider.
pub const SKILL_NAMES: [&str; 1] = ["office"];
/// Provider name reported on candidates and definitions.
pub const PROVIDER_NAME: &str = "dsh-office";
/// Cordis plugin identity.
pub const PLUGIN_NAME: &str = "skill-office";
/// Exact lower-case plugin export name used by the TypeScript module.
#[allow(non_upper_case_globals)]
pub const name: &str = PLUGIN_NAME;
/// Registry injection required by the TypeScript plugin.
pub const INJECT: [&str; 1] = ["skills"];
/// Exact lower-case injection export used by the TypeScript module.
#[allow(non_upper_case_globals)]
pub const inject: [&str; 1] = INJECT;
/// Standard precedence rank for bundled skills (`BUNDLED_SKILL_RANK`).
pub const BUNDLED_SKILL_RANK: u32 = 600;

const WORKSPACE_DEPENDENCIES_SECTION: &str = "Follow an explicit user or applicable AGENTS.md requirement for a Python environment. Otherwise call `load_workspace_dependencies` and run scripts with its Python executable and bundled libraries. Do not install packages or search for a system Python for the default workflow. If the tool is unavailable, use an already configured environment and report a missing dependency only when it prevents the requested operation.";
const USER_SECTION: &str = "Follow an explicit user or applicable AGENTS.md requirement for a Python environment. Otherwise use the project's or user's existing Python, such as `python3` or `python` on PATH. Before the first script, check that this Python can import the libraries the workflow needs. If Python or a library is missing, tell the user which packages to install; do not install packages into a global environment without the user's agreement.";

/// Python source for Office scripts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum PythonEnvironment {
    /// Use the interpreter and libraries returned by `load_workspace_dependencies`.
    #[default]
    #[serde(rename = "workspace-dependencies")]
    WorkspaceDependencies,
    /// Use the project's or user's existing Python.
    #[serde(rename = "user")]
    User,
}

impl PythonEnvironment {
    /// The exact model-visible section appended for this environment.
    pub fn section(self) -> &'static str {
        match self {
            Self::WorkspaceDependencies => WORKSPACE_DEPENDENCIES_SECTION,
            Self::User => USER_SECTION,
        }
    }
}

/// Office skill resources and Python environment, before defaults apply.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    /// Absolute assets directory containing the `office` skill folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_root: Option<String>,
    /// Python environment named at the end of the `office` skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python_environment: Option<PythonEnvironment>,
}

impl Config {
    /// Apply the schema default and validate self-contained constraints.
    pub fn resolve(&self) -> Result<ResolvedConfig, SkillOfficeError> {
        if let Some(asset_root) = &self.asset_root
            && asset_root.is_empty()
        {
            return Err(SkillOfficeError::InvalidConfig(
                "assetRoot must be a non-empty string".to_string(),
            ));
        }
        Ok(ResolvedConfig {
            asset_root: self.asset_root.clone(),
            python_environment: self.python_environment.unwrap_or_default(),
        })
    }
}

/// Configuration after schema defaults apply.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ResolvedConfig {
    /// Absolute assets directory containing the `office` skill folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_root: Option<String>,
    /// Python environment named at the end of the `office` skill.
    pub python_environment: PythonEnvironment,
}

impl Default for ResolvedConfig {
    fn default() -> Self {
        Self {
            asset_root: None,
            python_environment: PythonEnvironment::WorkspaceDependencies,
        }
    }
}

/// Every error produced by this provider.
///
/// `Display` intentionally follows JavaScript's `String(error)` shape because
/// that exact string is warning-visible in the TypeScript implementation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SkillOfficeError {
    /// `assetRoot` was not an absolute directory.
    InvalidAssetRoot,
    /// Configuration failed validation.
    InvalidConfig(String),
    /// `SKILL.md` did not start with a complete YAML frontmatter block.
    MissingFrontmatter { path: String },
    /// Frontmatter did not contain a nonempty string `description`.
    MissingDescription { path: String },
    /// YAML frontmatter could not be parsed.
    Yaml { message: String },
    /// Reading `SKILL.md` failed.
    Io {
        /// Node-style error code when one is known.
        code: Option<String>,
        /// Operating-system message without Rust's `(os error N)` suffix.
        message: String,
        /// Path being read.
        path: String,
    },
    /// The caller's abort signal stopped the read.
    Aborted,
}

impl SkillOfficeError {
    /// JavaScript-style error constructor name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Yaml { .. } => "YAMLParseError",
            Self::Aborted => "AbortError",
            _ => "Error",
        }
    }

    /// Message without the JavaScript constructor prefix.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidAssetRoot => {
                "skill-office: assetRoot must be an absolute directory".to_string()
            }
            Self::InvalidConfig(message) => message.clone(),
            Self::MissingFrontmatter { path } => {
                format!("skill-office: {path} has no YAML frontmatter")
            }
            Self::MissingDescription { path } => {
                format!("skill-office: {path} has no description")
            }
            Self::Yaml { message } => message.clone(),
            Self::Io {
                code,
                message,
                path,
            } => match code {
                Some(code) => format!("{code}: {message}, open '{path}'"),
                None => message.clone(),
            },
            Self::Aborted => "The operation was aborted".to_string(),
        }
    }
}

impl fmt::Display for SkillOfficeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name(), self.message())
    }
}

impl std::error::Error for SkillOfficeError {}

/// Missing paths persist until the file appears; other read errors may clear.
pub fn persistent_read_failure(error: &SkillOfficeError) -> bool {
    matches!(
        error,
        SkillOfficeError::Io { code: Some(code), .. } if code == "ENOENT" || code == "ENOTDIR"
    )
}

/// Parsed frontmatter metadata and markdown body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedSkill {
    /// Nonempty frontmatter description.
    pub description: String,
    /// Trimmed markdown content following the frontmatter block.
    pub content: String,
}

fn split_frontmatter(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    let content_start = if bytes.starts_with(b"---\r\n") {
        5
    } else if bytes.starts_with(b"---\n") {
        4
    } else {
        return None;
    };

    let mut line_start = content_start;
    loop {
        let newline = bytes[line_start..].iter().position(|byte| *byte == b'\n');
        let (line_end, next_start, has_newline) = match newline {
            Some(offset) => {
                let end = line_start + offset;
                (end, end + 1, true)
            }
            None => (bytes.len(), bytes.len(), false),
        };
        let mut content_end = line_end;
        if has_newline && content_end > line_start && bytes[content_end - 1] == b'\r' {
            content_end -= 1;
        }

        if bytes.get(line_start..content_end) == Some(b"---") {
            let preceding_newline_len =
                if line_start >= 2 && bytes.get(line_start - 2..line_start) == Some(b"\r\n") {
                    2
                } else if line_start >= 1 && bytes[line_start - 1] == b'\n' {
                    1
                } else {
                    0
                };
            if preceding_newline_len == 0 {
                return None;
            }
            let metadata_end = line_start - preceding_newline_len;
            if metadata_end < content_start {
                return None;
            }
            return Some((&raw[content_start..metadata_end], &raw[next_start..]));
        }

        if !has_newline {
            return None;
        }
        line_start = next_start;
    }
}

/// Parse the exact frontmatter/body contract of one `SKILL.md` file.
pub fn parse_skill(raw: &str, path: &str) -> Result<ParsedSkill, SkillOfficeError> {
    let Some((frontmatter, body)) = split_frontmatter(raw) else {
        return Err(SkillOfficeError::MissingFrontmatter {
            path: path.to_string(),
        });
    };
    let documents =
        YamlLoader::load_from_str(frontmatter).map_err(|error| SkillOfficeError::Yaml {
            message: error.to_string(),
        })?;
    let description = documents.first().and_then(|document| {
        let Yaml::Hash(entries) = document else {
            return None;
        };
        entries.iter().find_map(|(key, value)| {
            (key.as_str() == Some("description"))
                .then(|| value.as_str())
                .flatten()
        })
    });
    let Some(description) = description.filter(|description| !description.is_empty()) else {
        return Err(SkillOfficeError::MissingDescription {
            path: path.to_string(),
        });
    };
    Ok(ParsedSkill {
        description: description.to_string(),
        content: trim_javascript_whitespace(body).to_string(),
    })
}

fn trim_javascript_whitespace(value: &str) -> &str {
    fn is_js_whitespace(character: char) -> bool {
        // ECMAScript WhiteSpace and LineTerminator sets. Unlike Rust's
        // Unicode White_Space test, this includes U+FEFF (ZWNBSP).
        matches!(
            character,
            '\u{0009}'
                | '\u{000a}'
                | '\u{000b}'
                | '\u{000c}'
                | '\u{000d}'
                | '\u{0020}'
                | '\u{00a0}'
                | '\u{1680}'
                | '\u{2000}'
                ..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
                    | '\u{feff}'
        )
    }
    value.trim_matches(is_js_whitespace)
}

/// Abort signal equivalent to the `AbortSignal` accepted by provider lookups.
#[derive(Clone, Debug)]
pub struct SkillAbortSignal {
    sender: Arc<watch::Sender<bool>>,
}

impl Default for SkillAbortSignal {
    fn default() -> Self {
        Self {
            sender: Arc::new(watch::channel(false).0),
        }
    }
}

impl SkillAbortSignal {
    /// Create a signal that is already aborted.
    pub fn aborted() -> Self {
        let signal = Self::default();
        signal.abort();
        signal
    }

    /// Transition the signal to aborted. Repeated aborts are harmless.
    pub fn abort(&self) {
        self.sender.send_replace(true);
    }

    /// Whether the signal is currently aborted.
    pub fn is_aborted(&self) -> bool {
        *self.sender.borrow()
    }

    async fn cancelled(&self) {
        let mut receiver = self.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        let _ = receiver.wait_for(|aborted| *aborted).await;
    }
}

/// Caller context used by provider discovery and loading.
#[derive(Clone, Debug, Default)]
pub struct SkillLookupOptions {
    /// Abort discovery or loading work for the current caller.
    pub signal: Option<SkillAbortSignal>,
}

/// Invocation metadata of a skill.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillInvocation {
    /// Whether the model may invoke the skill.
    pub model_invocable: bool,
    /// Whether the user may invoke the skill.
    pub user_invocable: bool,
}

/// Provider-specific base used by loaded skill bodies to resolve resources.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind")]
pub enum SkillResourceBase {
    /// A directory on the host filesystem.
    #[serde(rename = "directory")]
    Directory {
        /// Slash-normalized directory path.
        path: String,
    },
}

/// Provider catalog entry used by the registry to merge and later load skills.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillCandidate {
    /// Absolute instruction file path when supplied by the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Kebab-case identifier used to address the skill.
    pub name: String,
    /// Short routing description shown by discovery consumers.
    pub description: String,
    /// Optional extra routing guidance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    /// Resolved model and user invocation controls.
    pub invocation: SkillInvocation,
    /// Discovery source that produced this skill.
    pub source: String,
    /// Provider that owns this skill body.
    pub provider: String,
    /// Provider-specific base for relative resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
    /// Lower ranks win duplicate skill names.
    pub rank: u32,
    /// Opaque provider-owned handle passed back to `get`.
    pub locator: String,
}

/// Complete parsed skill definition, including the body loaded by `get`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillDefinition {
    /// Absolute instruction file path when supplied by the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Kebab-case identifier used to address the skill.
    pub name: String,
    /// Short routing description shown by discovery consumers.
    pub description: String,
    /// Optional extra routing guidance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    /// Resolved model and user invocation controls.
    pub invocation: SkillInvocation,
    /// Discovery source that produced this skill.
    pub source: String,
    /// Provider that owns this skill body.
    pub provider: String,
    /// Provider-specific base for relative resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
    /// Markdown instruction body after provider-specific metadata removal.
    pub content: String,
}

/// Result of one catalog discovery pass.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SkillCatalog {
    /// Loadable candidates. Failed skills are omitted.
    pub candidates: Vec<SkillCandidate>,
    /// Whether every skill either loaded or failed persistently.
    pub complete: bool,
}

enum SkillRead {
    Loaded {
        description: String,
        content: String,
    },
    Failed {
        error: SkillOfficeError,
        persistent: bool,
    },
}

/// Warning sink used by the host logger integration.
pub type WarningSink = Arc<dyn Fn(&str) + Send + Sync>;
/// Catalog-invalidation callback supplied by the skill registry integration.
pub type InvalidateSink = Arc<dyn Fn() + Send + Sync>;

fn default_asset_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/units/u028c/assets")
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    let mut rooted = false;
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                rooted = true;
                normalized.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() && !rooted {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn join_normalized(base: &Path, first: &str, second: Option<&str>) -> PathBuf {
    let joined = match second {
        Some(second) => base.join(first).join(second),
        None => base.join(first),
    };
    normalize_path(&joined)
}

fn slashified(path: &Path) -> String {
    path.to_string_lossy().replace(MAIN_SEPARATOR, "/")
}

fn io_error(path: &Path, error: io::Error) -> SkillOfficeError {
    let raw = error.raw_os_error();
    let code = match error.kind() {
        io::ErrorKind::NotFound => Some("ENOENT"),
        io::ErrorKind::PermissionDenied => Some("EACCES"),
        io::ErrorKind::NotADirectory => Some("ENOTDIR"),
        io::ErrorKind::IsADirectory => Some("EISDIR"),
        _ => match raw {
            Some(1) => Some("EPERM"),
            Some(2) => Some("ENOENT"),
            Some(13) => Some("EACCES"),
            Some(20) => Some("ENOTDIR"),
            Some(21) => Some("EISDIR"),
            Some(24) => Some("EMFILE"),
            Some(28) => Some("ENOSPC"),
            Some(30) => Some("EROFS"),
            Some(40) => Some("ELOOP"),
            _ => None,
        },
    };
    let message = match code {
        Some("EPERM") => "operation not permitted".to_string(),
        Some("ENOENT") => "no such file or directory".to_string(),
        Some("EACCES") => "permission denied".to_string(),
        Some("ENOTDIR") => "not a directory".to_string(),
        Some("EISDIR") => "is a directory".to_string(),
        Some("EMFILE") => "too many open files".to_string(),
        Some("ENOSPC") => "no space left on device".to_string(),
        Some("EROFS") => "read-only file system".to_string(),
        Some("ELOOP") => "too many levels of symbolic links".to_string(),
        _ => {
            let text = error.to_string();
            match raw.and_then(|raw| text.strip_suffix(&format!(" (os error {raw})"))) {
                Some(stripped) => stripped.to_string(),
                None => text,
            }
        }
    };
    SkillOfficeError::Io {
        code: code.map(str::to_string),
        message,
        path: path.to_string_lossy().into_owned(),
    }
}

async fn read_file_text(
    path: &Path,
    signal: Option<&SkillAbortSignal>,
) -> Result<String, SkillOfficeError> {
    if signal.is_some_and(SkillAbortSignal::is_aborted) {
        return Err(SkillOfficeError::Aborted);
    }
    let read = tokio::fs::read(path);
    tokio::pin!(read);
    let bytes = match signal {
        Some(signal) => {
            let cancelled = signal.cancelled();
            tokio::pin!(cancelled);
            tokio::select! {
                result = &mut read => result.map_err(|error| io_error(path, error))?,
                () = &mut cancelled => return Err(SkillOfficeError::Aborted),
            }
        }
        None => read.await.map_err(|error| io_error(path, error))?,
    };
    // Node's UTF-8 decoding replaces malformed sequences instead of failing
    // the read, so lossy conversion is the matching filesystem behavior.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Bundled Office skill provider.
pub struct OfficeSkillProvider {
    asset_root: PathBuf,
    python_environment: PythonEnvironment,
    reported_failures: Mutex<HashMap<String, String>>,
    warning_sink: Option<WarningSink>,
    invalidate_sink: Option<InvalidateSink>,
}

impl fmt::Debug for OfficeSkillProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OfficeSkillProvider")
            .field("asset_root", &self.asset_root)
            .field("python_environment", &self.python_environment)
            .finish_non_exhaustive()
    }
}

impl OfficeSkillProvider {
    /// Create the provider, using the crate's bundled assets when `assetRoot` is omitted.
    pub fn new(config: ResolvedConfig) -> Result<Self, SkillOfficeError> {
        Self::with_sinks(config, None, None)
    }

    /// Create the provider with host logger and registry invalidation hooks.
    pub fn with_sinks(
        config: ResolvedConfig,
        warning_sink: Option<WarningSink>,
        invalidate_sink: Option<InvalidateSink>,
    ) -> Result<Self, SkillOfficeError> {
        let asset_root = config
            .asset_root
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(default_asset_root);
        if !asset_root.is_absolute() {
            return Err(SkillOfficeError::InvalidAssetRoot);
        }
        Ok(Self {
            asset_root,
            python_environment: config.python_environment,
            reported_failures: Mutex::new(HashMap::new()),
            warning_sink,
            invalidate_sink,
        })
    }

    /// The validated absolute asset root.
    pub fn asset_root(&self) -> &Path {
        &self.asset_root
    }

    fn warn(&self, message: &str) {
        if let Some(sink) = &self.warning_sink {
            sink(message);
        } else {
            dsh_prelude::tracing::warn!("{message}");
        }
    }

    fn failed(&self, skill_name: &str, error: SkillOfficeError, persistent: bool) -> SkillRead {
        let failure = error.to_string();
        let mut reported = self
            .reported_failures
            .lock()
            .expect("reported failures poisoned");
        if reported.get(skill_name) != Some(&failure) {
            reported.insert(skill_name.to_string(), failure.clone());
            drop(reported);
            self.warn(&format!(
                "skill-office: skill \"{skill_name}\" is unavailable: {failure}"
            ));
        }
        SkillRead::Failed { error, persistent }
    }

    async fn read_skill(
        &self,
        skill_name: &str,
        signal: Option<&SkillAbortSignal>,
    ) -> Result<SkillRead, SkillOfficeError> {
        let path = join_normalized(&self.asset_root, skill_name, Some("SKILL.md"));
        let raw = match read_file_text(&path, signal).await {
            Ok(raw) => raw,
            Err(SkillOfficeError::Aborted) => return Err(SkillOfficeError::Aborted),
            Err(error) => {
                let persistent = persistent_read_failure(&error);
                return Ok(self.failed(skill_name, error, persistent));
            }
        };
        match parse_skill(&raw, &path.to_string_lossy()) {
            Ok(skill) => {
                self.reported_failures
                    .lock()
                    .expect("reported failures poisoned")
                    .remove(skill_name);
                Ok(SkillRead::Loaded {
                    description: skill.description,
                    content: skill.content,
                })
            }
            Err(error) => Ok(self.failed(skill_name, error, true)),
        }
    }

    fn candidate(&self, skill_name: &str, description: String) -> SkillCandidate {
        let directory = join_normalized(&self.asset_root, skill_name, None);
        let locator = join_normalized(&directory, "SKILL.md", None);
        SkillCandidate {
            path: None,
            name: skill_name.to_string(),
            description,
            when_to_use: None,
            invocation: SkillInvocation {
                model_invocable: true,
                user_invocable: true,
            },
            provider: PROVIDER_NAME.to_string(),
            source: "bundled".to_string(),
            resource_base: Some(SkillResourceBase::Directory {
                path: slashified(&directory),
            }),
            rank: BUNDLED_SKILL_RANK,
            locator: locator.to_string_lossy().into_owned(),
        }
    }

    /// Read every bundled skill and return the catalog result.
    pub async fn list(
        &self,
        options: SkillLookupOptions,
    ) -> Result<SkillCatalog, SkillOfficeError> {
        let reads = join_all(SKILL_NAMES.iter().map(|skill_name| {
            let signal = options.signal.clone();
            async move {
                let read = self.read_skill(skill_name, signal.as_ref()).await?;
                Ok::<_, SkillOfficeError>((*skill_name, read))
            }
        }))
        .await;
        let mut reads_out = Vec::with_capacity(reads.len());
        for read in reads {
            reads_out.push(read?);
        }

        let mut candidates = Vec::new();
        for (skill_name, read) in &reads_out {
            if let SkillRead::Loaded { description, .. } = read {
                candidates.push(self.candidate(skill_name, description.clone()));
            }
        }
        let complete = reads_out.iter().all(|(_, read)| match read {
            SkillRead::Loaded { .. } => true,
            SkillRead::Failed { persistent, .. } => *persistent,
        });
        Ok(SkillCatalog {
            candidates,
            complete,
        })
    }

    /// Load one candidate's full definition.
    pub async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillOfficeError> {
        let read = self
            .read_skill(&candidate.name, options.signal.as_ref())
            .await?;
        let SkillRead::Loaded { content, .. } = read else {
            let SkillRead::Failed {
                error, persistent, ..
            } = read
            else {
                unreachable!()
            };
            if !persistent {
                return Err(error);
            }
            if let Some(invalidate) = &self.invalidate_sink {
                invalidate();
            }
            return Ok(None);
        };
        let content = format!(
            "{content}\n\n## Python environment\n\n{}",
            self.python_environment.section()
        );
        Ok(Some(SkillDefinition {
            path: candidate.path.clone(),
            name: candidate.name.clone(),
            description: candidate.description.clone(),
            when_to_use: candidate.when_to_use.clone(),
            invocation: candidate.invocation,
            source: candidate.source.clone(),
            provider: candidate.provider.clone(),
            resource_base: candidate.resource_base.clone(),
            content,
        }))
    }
}

/// Narrow facade of the `dsh-skill` provider seam this package implements.
#[async_trait]
pub trait SkillProvider: Send + Sync {
    /// Provider name.
    fn provider_name(&self) -> &'static str;
    /// List the provider's candidates without loading bodies.
    async fn list(&self, options: SkillLookupOptions) -> Result<SkillCatalog, SkillOfficeError>;
    /// Load one candidate's full definition.
    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillOfficeError>;
}

#[async_trait]
impl SkillProvider for OfficeSkillProvider {
    fn provider_name(&self) -> &'static str {
        PROVIDER_NAME
    }

    async fn list(&self, options: SkillLookupOptions) -> Result<SkillCatalog, SkillOfficeError> {
        OfficeSkillProvider::list(self, options).await
    }

    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillOfficeError> {
        OfficeSkillProvider::get(self, candidate, options).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Runtime::new()
            .expect("tokio runtime")
            .block_on(future)
    }

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dsh-office-{label}-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(root.join("office")).unwrap();
        root
    }

    fn copy_packaged_skill(root: &Path) {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/units/u028c/assets/office/SKILL.md"),
            root.join("office/SKILL.md"),
        )
        .unwrap();
    }

    fn provider_for(root: &Path) -> OfficeSkillProvider {
        OfficeSkillProvider::new(ResolvedConfig {
            asset_root: Some(root.to_string_lossy().into_owned()),
            python_environment: PythonEnvironment::WorkspaceDependencies,
        })
        .unwrap()
    }

    #[test]
    fn parses_quoted_and_folded_frontmatter() {
        let quoted = parse_skill(
            "---\r\ndescription: \"Quoted: description\"\r\n---\r\n# Body\r\n",
            "/tmp/SKILL.md",
        )
        .unwrap();
        assert_eq!(quoted.description, "Quoted: description");
        assert_eq!(quoted.content, "# Body");

        let folded = parse_skill(
            "---\ndescription: >-\n  Folded\n  description\n---\n# Body\n",
            "/tmp/SKILL.md",
        )
        .unwrap();
        assert_eq!(folded.description, "Folded description");
    }

    #[test]
    fn rejects_missing_frontmatter_and_description() {
        assert!(matches!(
            parse_skill("# Missing\ndescription: body\n", "/tmp/SKILL.md"),
            Err(SkillOfficeError::MissingFrontmatter { .. })
        ));
        for header in [
            "",
            "null",
            "scalar",
            "name: office",
            "description: 3",
            "description: \"\"",
        ] {
            let raw = format!("---\n{header}\n---\n# Instructions\n");
            assert!(
                matches!(
                    parse_skill(&raw, "/tmp/SKILL.md"),
                    Err(SkillOfficeError::MissingDescription { .. })
                ),
                "header {header:?}"
            );
        }
        assert!(matches!(
            parse_skill(
                "---\ndescription: [unclosed\n---\n# Instructions\n",
                "/tmp/SKILL.md"
            ),
            Err(SkillOfficeError::Yaml { .. })
        ));
    }

    #[test]
    fn rejects_a_relative_asset_root() {
        let error = OfficeSkillProvider::new(ResolvedConfig {
            asset_root: Some("assets".to_string()),
            python_environment: PythonEnvironment::User,
        })
        .unwrap_err();
        assert_eq!(error, SkillOfficeError::InvalidAssetRoot);
        assert_eq!(
            error.message(),
            "skill-office: assetRoot must be an absolute directory"
        );
    }

    #[test]
    fn lists_and_loads_the_packaged_skill() {
        let provider = OfficeSkillProvider::new(ResolvedConfig::default()).unwrap();
        let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
        assert!(catalog.complete);
        assert_eq!(catalog.candidates.len(), 1);
        let candidate = &catalog.candidates[0];
        assert_eq!(candidate.name, "office");
        assert_eq!(candidate.provider, "dsh-office");
        assert_eq!(candidate.source, "bundled");
        assert_eq!(candidate.rank, BUNDLED_SKILL_RANK);
        assert!(candidate.invocation.model_invocable);
        assert!(candidate.invocation.user_invocable);

        let loaded = block_on(provider.get(candidate, SkillLookupOptions::default()))
            .unwrap()
            .unwrap();
        assert!(loaded.content.contains("# Office tasks"));
        assert!(loaded.content.ends_with(&format!(
            "\n\n## Python environment\n\n{WORKSPACE_DEPENDENCIES_SECTION}"
        )));
    }

    #[test]
    fn appends_the_user_python_environment_section() {
        let root = temp_root("python-env");
        copy_packaged_skill(&root);
        let provider = OfficeSkillProvider::new(ResolvedConfig {
            asset_root: Some(root.to_string_lossy().into_owned()),
            python_environment: PythonEnvironment::User,
        })
        .unwrap();
        let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
        let loaded = block_on(provider.get(&catalog.candidates[0], SkillLookupOptions::default()))
            .unwrap()
            .unwrap();
        assert!(
            loaded
                .content
                .ends_with(&format!("\n\n## Python environment\n\n{USER_SECTION}"))
        );
        assert!(!loaded.content.contains(WORKSPACE_DEPENDENCIES_SECTION));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_skill_is_a_complete_empty_catalog_and_warns_once() {
        let root = temp_root("missing");
        let warnings = Arc::new(Mutex::new(Vec::<String>::new()));
        let warning_sink = {
            let warnings = warnings.clone();
            Arc::new(move |message: &str| {
                warnings.lock().unwrap().push(message.to_string());
            }) as WarningSink
        };
        let provider = OfficeSkillProvider::with_sinks(
            ResolvedConfig {
                asset_root: Some(root.to_string_lossy().into_owned()),
                python_environment: PythonEnvironment::WorkspaceDependencies,
            },
            Some(warning_sink),
            None,
        )
        .unwrap();
        for _ in 0..2 {
            let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
            assert!(catalog.complete);
            assert!(catalog.candidates.is_empty());
        }
        let warnings = warnings.lock().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with(
            "skill-office: skill \"office\" is unavailable: Error: ENOENT: no such file or directory, open '"
        ));
        assert!(warnings[0].ends_with("SKILL.md'"));
        drop(warnings);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn directory_read_failure_is_incomplete_and_recovers() {
        let root = temp_root("retry");
        fs::create_dir(root.join("office/SKILL.md")).unwrap();
        let provider = provider_for(&root);
        let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
        assert!(!catalog.complete);
        assert!(catalog.candidates.is_empty());

        fs::remove_dir(root.join("office/SKILL.md")).unwrap();
        copy_packaged_skill(&root);
        let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
        assert!(catalog.complete);
        assert_eq!(catalog.candidates.len(), 1);

        fs::remove_file(root.join("office/SKILL.md")).unwrap();
        fs::create_dir(root.join("office/SKILL.md")).unwrap();
        let error = block_on(provider.get(&catalog.candidates[0], SkillLookupOptions::default()))
            .unwrap_err();
        assert!(matches!(
            &error,
            SkillOfficeError::Io { code: Some(code), .. } if code == "EISDIR"
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn persistent_get_failure_returns_none_and_invalidates() {
        let root = temp_root("invalidate");
        copy_packaged_skill(&root);
        let invalidations = Arc::new(AtomicUsize::new(0));
        let invalidate_sink = {
            let invalidations = invalidations.clone();
            Arc::new(move || {
                invalidations.fetch_add(1, Ordering::SeqCst);
            }) as InvalidateSink
        };
        let provider = OfficeSkillProvider::with_sinks(
            ResolvedConfig {
                asset_root: Some(root.to_string_lossy().into_owned()),
                python_environment: PythonEnvironment::WorkspaceDependencies,
            },
            None,
            Some(invalidate_sink),
        )
        .unwrap();
        let catalog = block_on(provider.list(SkillLookupOptions::default())).unwrap();
        fs::remove_file(root.join("office/SKILL.md")).unwrap();
        let loaded =
            block_on(provider.get(&catalog.candidates[0], SkillLookupOptions::default())).unwrap();
        assert_eq!(loaded, None);
        assert_eq!(invalidations.load(Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn aborted_lookup_rejects_without_warning() {
        let root = temp_root("abort");
        copy_packaged_skill(&root);
        let warnings = Arc::new(AtomicUsize::new(0));
        let warning_sink = {
            let warnings = warnings.clone();
            Arc::new(move |_: &str| {
                warnings.fetch_add(1, Ordering::SeqCst);
            }) as WarningSink
        };
        let provider = OfficeSkillProvider::with_sinks(
            ResolvedConfig {
                asset_root: Some(root.to_string_lossy().into_owned()),
                python_environment: PythonEnvironment::WorkspaceDependencies,
            },
            Some(warning_sink),
            None,
        )
        .unwrap();
        let error = block_on(provider.list(SkillLookupOptions {
            signal: Some(SkillAbortSignal::aborted()),
        }))
        .unwrap_err();
        assert_eq!(error, SkillOfficeError::Aborted);
        assert_eq!(error.name(), "AbortError");
        assert_eq!(warnings.load(Ordering::SeqCst), 0);
        let _ = fs::remove_dir_all(root);
    }
}
