//! Bundled Office workflows and filesystem resources for document authoring
//! and operations.
//!
//! Rust port of `packages/skill/skill-office/src/index.ts`. Registers the
//! `office` skill whose `office/SKILL.md` the provider reads from `assetRoot`
//! during catalog discovery and loading; each distinct failure is reported
//! once as a warning. A missing or invalid skill file omits the skill from a
//! complete catalog; its failed load returns `None` and invalidates the
//! catalog. Any other read error leaves discovery incomplete so the registry
//! retries it, and rejects a load.
//!
//! Cross-lane facades: the skill registry contract types mirror
//! `dsh-skill-skill` (`u031c`); the integration layer adapts these narrow
//! types onto that registry.

use dsh_prelude::{async_trait, tracing};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Cordis plugin identity.
pub const NAME: &str = "skill-office";

/// Bundled-skill rank; must match `BUNDLED_SKILL_RANK` in `dsh-skill-skill`.
pub const BUNDLED_SKILL_RANK: i64 = 500;

/// Skill names this plugin supplies.
pub const SKILL_NAMES: [&str; 1] = ["office"];

/// Python source for Office scripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PythonEnvironment {
    /// Direct the model to the bundled interpreter and libraries returned by
    /// `load_workspace_dependencies`.
    #[default]
    WorkspaceDependencies,
    /// Direct the model to an existing project or user Python.
    User,
}

impl PythonEnvironment {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "workspace-dependencies" => Some(Self::WorkspaceDependencies),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

pub const PYTHON_ENVIRONMENT_SECTIONS: [(&str, &str); 2] = [
    (
        "workspace-dependencies",
        "Follow an explicit user or applicable AGENTS.md requirement for a Python environment. Otherwise call `load_workspace_dependencies` and run scripts with its Python executable and bundled libraries. Do not install packages or search for a system Python for the default workflow. If the tool is unavailable, use an already configured environment and report a missing dependency only when it prevents the requested operation.",
    ),
    (
        "user",
        "Follow an explicit user or applicable AGENTS.md requirement for a Python environment. Otherwise use the project's or user's existing Python, such as `python3` or `python` on PATH. Before the first script, check that this Python can import the libraries the workflow needs. If Python or a library is missing, tell the user which packages to install; do not install packages into a global environment without the user's agreement.",
    ),
];

fn python_environment_section(environment: PythonEnvironment) -> &'static str {
    let key = match environment {
        PythonEnvironment::WorkspaceDependencies => "workspace-dependencies",
        PythonEnvironment::User => "user",
    };
    PYTHON_ENVIRONMENT_SECTIONS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, section)| *section)
        .expect("both environments have sections")
}

/// Configuration after schema defaults apply.
#[derive(Debug, Clone)]
pub struct OfficeSkillConfig {
    /// Absolute assets directory containing the `office` skill folder.
    pub asset_root: PathBuf,
    /// Python environment named at the end of the `office` skill.
    pub python_environment: PythonEnvironment,
}

impl OfficeSkillConfig {
    /// Validate raw config. `asset_root` must be absolute; a missing
    /// `python_environment` defaults to workspace-dependencies.
    pub fn resolve(
        asset_root: &str,
        python_environment: Option<&str>,
    ) -> Result<Self, OfficeSkillError> {
        let root = PathBuf::from(asset_root);
        if !root.is_absolute() {
            return Err(OfficeSkillError(
                "skill-office: assetRoot must be an absolute directory".to_string(),
            ));
        }
        let environment = match python_environment {
            None => PythonEnvironment::WorkspaceDependencies,
            Some(value) => PythonEnvironment::parse(value).ok_or_else(|| {
                OfficeSkillError(format!(
                    "skill-office: pythonEnvironment must be one of workspace-dependencies, user; got {value}"
                ))
            })?,
        };
        Ok(Self {
            asset_root: root,
            python_environment: environment,
        })
    }
}

/// Loud configuration failure.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{0}")]
pub struct OfficeSkillError(pub String);

/// Parse `description` from a skill file's YAML frontmatter and trim the body.
pub fn parse_skill(raw: &str, path: &Path) -> Result<SkillParts, String> {
    let Some(body) = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))
    else {
        return Err(format!(
            "skill-office: {} has no YAML frontmatter",
            path.display()
        ));
    };
    // Find the closing `---` line.
    let mut end = None;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed == "---" {
            end = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }
    let Some((meta_end, close_end)) = end else {
        return Err(format!(
            "skill-office: {} has no YAML frontmatter",
            path.display()
        ));
    };
    let metadata = &body[..meta_end];
    // Extract the description scalar without a YAML dependency: scan the
    // `description:` key lines for the first simple scalar.
    let mut description = None;
    for line in metadata.lines() {
        if let Some(rest) = line.strip_prefix("description:") {
            let value = rest.trim().trim_matches('"').trim_matches('\'');
            if !value.is_empty() {
                description = Some(value.to_string());
            }
            break;
        }
    }
    let Some(description) = description else {
        return Err(format!(
            "skill-office: {} has no description",
            path.display()
        ));
    };
    Ok(SkillParts {
        description,
        content: body[close_end..].trim().to_string(),
    })
}

/// Parsed frontmatter description and trimmed content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillParts {
    pub description: String,
    pub content: String,
}

/// Outcome of reading one skill file: parsed metadata, or a failure that may
/// clear on a later read.
#[derive(Debug)]
pub enum SkillRead {
    Loaded {
        description: String,
        content: String,
    },
    Failed {
        error: String,
        persistent: bool,
    },
}

/// Missing paths persist until the file appears; other read errors, such as
/// locks, may clear.
pub fn persistent_read_failure(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

/// Invocation policy facets of a skill candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillInvocation {
    pub model_invocable: bool,
    pub user_invocable: bool,
}

/// Narrow catalog-entry contract mirrored from `dsh-skill-skill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeSkillCandidate {
    pub name: String,
    pub description: String,
    pub invocation: SkillInvocation,
    pub provider: String,
    pub source: String,
    pub rank: i64,
    /// Forward-slashed resource directory path.
    pub resource_base: String,
    pub locator: String,
}

/// Loaded skill definition returned by `get`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeSkillDefinition {
    pub name: String,
    pub description: String,
    pub invocation: SkillInvocation,
    pub provider: String,
    pub source: String,
    pub resource_base: String,
    pub content: String,
}

/// Catalog result: `complete` reports whether every skill read either loaded
/// or failed persistently.
#[derive(Debug, Clone)]
pub struct OfficeSkillCatalog {
    pub candidates: Vec<OfficeSkillCandidate>,
    pub complete: bool,
}

/// Narrow logger facade for once-per-failure warnings.
pub trait OfficeSkillLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Narrow registry-invalidation control facade.
pub trait OfficeSkillControl: Send + Sync {
    fn invalidate(&self);
}

/// Bundled Office skill provider reading `SKILL.md` files under `assetRoot`.
pub struct OfficeSkillProvider {
    config: OfficeSkillConfig,
    logger: Arc<dyn OfficeSkillLogger>,
    control: Arc<dyn OfficeSkillControl>,
    reported_failures: Mutex<HashMap<String, String>>,
}

impl OfficeSkillProvider {
    pub fn new(
        config: OfficeSkillConfig,
        logger: Arc<dyn OfficeSkillLogger>,
        control: Arc<dyn OfficeSkillControl>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            logger,
            control,
            reported_failures: Mutex::new(HashMap::new()),
        })
    }

    fn failed(&self, skill_name: &str, error: String, persistent: bool) -> SkillRead {
        let mut reported = self.reported_failures.lock().expect("failures poisoned");
        if reported.get(skill_name) != Some(&error) {
            reported.insert(skill_name.to_string(), error.clone());
            self.logger.warn(&format!(
                "skill-office: skill \"{skill_name}\" is unavailable: {error}"
            ));
        }
        SkillRead::Failed { error, persistent }
    }

    /// Read and parse one skill file.
    pub async fn read_skill(&self, skill_name: &str) -> Result<SkillRead, std::io::Error> {
        let path = self.config.asset_root.join(skill_name).join("SKILL.md");
        let raw = match dsh_prelude::tokio::fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(error) => {
                let persistent = persistent_read_failure(&error);
                return Ok(self.failed(skill_name, error.to_string(), persistent));
            }
        };
        match parse_skill(&raw, &path) {
            Ok(parts) => {
                self.reported_failures
                    .lock()
                    .expect("failures poisoned")
                    .remove(skill_name);
                Ok(SkillRead::Loaded {
                    description: parts.description,
                    content: parts.content,
                })
            }
            Err(error) => Ok(self.failed(skill_name, error, true)),
        }
    }

    /// Discover every configured skill; the catalog is complete only when
    /// each read loaded or failed persistently.
    pub async fn list(&self) -> OfficeSkillCatalog {
        let mut candidates = Vec::new();
        let mut complete = true;
        for skill_name in SKILL_NAMES {
            let read = match self.read_skill(skill_name).await {
                Ok(read) => read,
                Err(error) => {
                    tracing::warn!(%error, "skill-office read aborted");
                    complete = false;
                    continue;
                }
            };
            match read {
                SkillRead::Loaded { description, .. } => {
                    let directory = self.config.asset_root.join(skill_name);
                    candidates.push(OfficeSkillCandidate {
                        name: skill_name.to_string(),
                        description,
                        invocation: SkillInvocation {
                            model_invocable: true,
                            user_invocable: true,
                        },
                        provider: "dsh-office".to_string(),
                        source: "bundled".to_string(),
                        rank: BUNDLED_SKILL_RANK,
                        resource_base: directory.display().to_string().replace('\\', "/"),
                        locator: directory.join("SKILL.md").display().to_string(),
                    });
                }
                SkillRead::Failed { persistent, .. } => {
                    if !persistent {
                        complete = false;
                    }
                }
            }
        }
        OfficeSkillCatalog {
            candidates,
            complete,
        }
    }

    /// Load one candidate's full content with the configured Python
    /// environment appended. Persistent read failures invalidate the catalog
    /// and yield `None`; transient failures reject the load.
    pub async fn get(
        &self,
        candidate: &OfficeSkillCandidate,
    ) -> Result<Option<OfficeSkillDefinition>, String> {
        let read = self
            .read_skill(&candidate.name)
            .await
            .map_err(|error| error.to_string())?;
        match read {
            SkillRead::Failed { error, persistent } => {
                if !persistent {
                    return Err(error);
                }
                self.control.invalidate();
                return Ok(None);
            }
            SkillRead::Loaded {
                description,
                content,
            } => {
                let content = format!(
                    "{content}\n\n## Python environment\n\n{}",
                    python_environment_section(self.config.python_environment)
                );
                Ok(Some(OfficeSkillDefinition {
                    name: candidate.name.clone(),
                    description,
                    invocation: candidate.invocation,
                    provider: candidate.provider.clone(),
                    source: candidate.source.clone(),
                    resource_base: candidate.resource_base.clone(),
                    content,
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct TestLogger(Mutex<Vec<String>>);
    impl OfficeSkillLogger for TestLogger {
        fn warn(&self, message: &str) {
            self.0.lock().expect("poisoned").push(message.to_string());
        }
    }
    struct TestControl(AtomicBool);
    impl OfficeSkillControl for TestControl {
        fn invalidate(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn parses_frontmatter() {
        let raw = "---\nname: office\ndescription: Office workflows\n---\n\n# Office\nBody text.\n";
        let parts = parse_skill(raw, Path::new("/x/office/SKILL.md")).expect("parsed");
        assert_eq!(parts.description, "Office workflows");
        assert_eq!(parts.content, "# Office\nBody text.");
        assert!(parse_skill("no frontmatter", Path::new("/x")).is_err());
    }

    #[test]
    fn config_requires_absolute_root() {
        assert!(OfficeSkillConfig::resolve("relative/path", None).is_err());
        let config = OfficeSkillConfig::resolve("/abs/path", Some("user")).expect("valid");
        assert_eq!(config.python_environment, PythonEnvironment::User);
        assert!(OfficeSkillConfig::resolve("/abs", Some("bogus")).is_err());
    }

    #[tokio::test]
    async fn missing_skill_completes_catalog_and_invalidates_on_get() {
        let logger = Arc::new(TestLogger(Mutex::new(Vec::new())));
        let control = Arc::new(TestControl(AtomicBool::new(false)));
        let provider = OfficeSkillProvider::new(
            OfficeSkillConfig::resolve("/nonexistent-assets-root", None).expect("valid"),
            logger.clone(),
            control.clone(),
        );
        let catalog = provider.list().await;
        assert!(catalog.candidates.is_empty());
        assert!(catalog.complete);
        assert!(!logger.0.lock().expect("poisoned").is_empty());
        let outcome = provider
            .get(&OfficeSkillCandidate {
                name: "office".to_string(),
                description: String::new(),
                invocation: SkillInvocation {
                    model_invocable: true,
                    user_invocable: true,
                },
                provider: "dsh-office".to_string(),
                source: "bundled".to_string(),
                rank: BUNDLED_SKILL_RANK,
                resource_base: String::new(),
                locator: String::new(),
            })
            .await
            .expect("persistent failure resolves");
        assert!(outcome.is_none());
        assert!(control.0.load(Ordering::SeqCst));
    }
}
