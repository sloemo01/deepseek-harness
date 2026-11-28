//! Provider composition and cwd-sensitive local skill discovery.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use dsh_prelude::async_trait;
use dsh_prelude::tokio;

use crate::units::u040b::discovery::{discover_root, find_project_root, parse_skill_file};
use crate::units::u040b::model::{
    AbortSignal, BUNDLED_SKILL_RANK, CUSTOM_RANK, Config, FileSystem, PROJECT_AGENTS_RANK,
    PROJECT_DSH_RANK, ParsedSkill, ResolvedWatchConfig, Result, SkillCandidate,
    SkillFilesystemError, SkillLogger, SkillLookupOptions, SkillProvider, SkillProviderControl,
    SkillProviderObservation, SkillProviderOutput, SkillResourceBase, SkillRoot, SkillSummary,
    TracingSkillLogger, USER_AGENTS_RANK, USER_DSH_RANK, mutation_tool_name,
};
use crate::units::u040b::paths::{resolve_agents_home, resolve_dsh_home, resolve_path};
use crate::units::u040b::watch::SkillWatchManager;

/// Validate a numeric watcher tunable as a positive integer, matching the TypeScript TypeError.
pub fn assert_positive_integer(field: &str, value: f64) -> Result<u64> {
    if value.fract() != 0.0 || !value.is_finite() || value < 1.0 {
        return Err(SkillFilesystemError::invalid_config(field));
    }
    Ok(value as u64)
}

/// Resolve watcher defaults and validate every tunable at plugin/provider load time.
pub fn resolve_watch_config(config: &Config) -> Result<ResolvedWatchConfig> {
    let stability_threshold_ms = assert_positive_integer(
        "watchStabilityThresholdMs",
        config
            .watch_stability_threshold_ms
            .unwrap_or(crate::units::u040b::model::DEFAULT_WATCH_STABILITY_THRESHOLD_MS as f64),
    )?;
    let poll_interval_ms = assert_positive_integer(
        "watchPollIntervalMs",
        config
            .watch_poll_interval_ms
            .unwrap_or(crate::units::u040b::model::DEFAULT_WATCH_POLL_INTERVAL_MS as f64),
    )?;
    let max_projects = assert_positive_integer(
        "watchMaxProjects",
        config
            .watch_max_projects
            .unwrap_or(crate::units::u040b::model::DEFAULT_WATCH_MAX_PROJECTS as f64),
    )?;
    Ok(ResolvedWatchConfig {
        enabled: config.watch.unwrap_or(true),
        use_polling: config.watch_use_polling.unwrap_or(false),
        stability_threshold_ms,
        poll_interval_ms,
        max_projects: max_projects as usize,
        follow_symlinks: config.watch_follow_symlinks.unwrap_or(true),
    })
}

/// Provider that maps local project, custom, user, and bundled skill roots into the skill registry.
pub struct FileSystemSkillProvider {
    pub name: String,
    include_default_roots: bool,
    dsh_home: PathBuf,
    agents_home: PathBuf,
    custom_skill_dirs: Vec<PathBuf>,
    watch_manager: Arc<SkillWatchManager>,
    bundled_skill_dir: Option<PathBuf>,
    file_system: Option<Arc<dyn FileSystem>>,
    logger: Arc<dyn SkillLogger>,
    disposal_started: AtomicBool,
}

impl std::fmt::Debug for FileSystemSkillProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FileSystemSkillProvider")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl FileSystemSkillProvider {
    /// Construct a provider with no host filesystem service and a tracing logger.
    pub fn new(control: SkillProviderControl, config: Config) -> Result<Arc<Self>> {
        Self::with_dependencies(control, config, None, Arc::new(TracingSkillLogger))
    }

    /// Construct a provider against explicit host ports. The filesystem service is optional,
    /// exactly like `ctx.get('fs')` in the TypeScript implementation.
    pub fn with_dependencies(
        control: SkillProviderControl,
        config: Config,
        file_system: Option<Arc<dyn FileSystem>>,
        logger: Arc<dyn SkillLogger>,
    ) -> Result<Arc<Self>> {
        let watch_config = resolve_watch_config(&config)?;
        let include_default_roots = config.include_default_roots.unwrap_or(true);
        let bundled = config.bundled_skill_dir.clone().or_else(|| {
            include_default_roots
                .then(|| std::env::var("DSH_BUNDLED_SKILL_DIR").ok())
                .flatten()
        });
        let invalidate = {
            let control = control.clone();
            Arc::new(move || control.invalidate())
        };
        let provider = Arc::new(Self {
            name: config
                .provider_name
                .clone()
                .unwrap_or_else(|| "filesystem".to_owned()),
            include_default_roots,
            dsh_home: resolve_dsh_home(config.dsh_home.as_deref()),
            agents_home: resolve_agents_home(config.agents_home.as_deref()),
            custom_skill_dirs: config
                .custom_skill_dirs
                .clone()
                .unwrap_or_default()
                .iter()
                .map(resolve_path)
                .collect(),
            watch_manager: SkillWatchManager::new(
                move || invalidate(),
                watch_config,
                logger.clone(),
            ),
            bundled_skill_dir: bundled.map(|path| resolve_path(path)),
            file_system,
            logger,
            disposal_started: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&provider);
        tokio::spawn(async move {
            control.signal.cancelled().await;
            if let Some(provider) = weak.upgrade() {
                provider.dispose().await;
            }
        });
        Ok(provider)
    }

    /// Discover local skill summaries for a cwd-sensitive workspace.
    pub async fn list(&self, options: SkillLookupOptions) -> Result<SkillProviderOutput> {
        let roots = self.roots(options.cwd.as_deref()).await;
        let mut complete = true;
        if let Err(error) = self.watch_manager.observe_roots(&roots).await {
            if self.disposal_started.load(Ordering::SeqCst) {
                return Err(error);
            }
            complete = false;
        }
        let mut candidates = Vec::new();
        for root in roots {
            throw_if_aborted(options.signal.as_ref())?;
            match discover_root(
                &root,
                self.file_system.clone(),
                &self.name,
                self.logger.as_ref(),
            )
            .await
            {
                Ok(discovered) => {
                    throw_if_aborted(options.signal.as_ref())?;
                    candidates.extend(discovered);
                }
                Err(error) => {
                    throw_if_aborted(options.signal.as_ref())?;
                    complete = false;
                    self.logger.warn(&format!(
                        "skill root \"{}\" skipped: {error}. Other roots remain available; check this directory's permissions and symlinks. Discovery retries on the next lookup.",
                        root.path
                    ));
                }
            }
        }
        if complete {
            Ok(SkillProviderOutput::Complete(candidates))
        } else {
            Ok(SkillProviderOutput::Incomplete(SkillProviderObservation {
                candidates,
                complete,
            }))
        }
    }

    /// Load a complete local skill body from the candidate's file locator.
    pub async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<crate::units::u040b::model::SkillDefinition>> {
        let locator = candidate.locator.clone();
        let Some(parsed) = parse_skill_file(
            &locator.path,
            self.file_system.clone(),
            options.signal.clone(),
            candidate.summary.source == "bundled",
            self.logger.as_ref(),
        )
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(definition_from_parsed(
            parsed,
            candidate.summary.source.clone(),
            self.name.clone(),
            locator.directory,
        )))
    }

    /// Invalidate synchronously after a first-party filesystem mutation.
    pub fn observe_host_mutation(&self, path: impl AsRef<std::path::Path>) {
        self.watch_manager.observe_host_mutation(path);
    }

    /// Close every watcher and contain late filesystem callbacks. Repeated calls share the
    /// same externally visible quiescence guarantee because the manager is idempotent.
    pub async fn dispose(&self) {
        self.disposal_started.store(true, Ordering::SeqCst);
        self.watch_manager.dispose().await;
    }

    async fn roots(&self, cwd: Option<&str>) -> Vec<SkillRoot> {
        let mut roots = Vec::new();
        if self.include_default_roots
            && let Some(cwd) = cwd
        {
            let project_root = find_project_root(cwd, self.file_system.clone()).await;
            let project_root_string = project_root.to_string_lossy().into_owned();
            roots.push(SkillRoot {
                path: project_root
                    .join(".dsh")
                    .join("skills")
                    .to_string_lossy()
                    .into_owned(),
                source: "project-dsh".to_owned(),
                rank: PROJECT_DSH_RANK,
                skip_system: None,
                project_root: Some(project_root_string.clone()),
                trusted_host: None,
            });
            roots.push(SkillRoot {
                path: project_root
                    .join(".agents")
                    .join("skills")
                    .to_string_lossy()
                    .into_owned(),
                source: "project-agents".to_owned(),
                rank: PROJECT_AGENTS_RANK,
                skip_system: None,
                project_root: Some(project_root_string),
                trusted_host: None,
            });
        }
        roots.extend(self.custom_skill_dirs.iter().map(|path| SkillRoot {
            path: path.to_string_lossy().into_owned(),
            source: "custom".to_owned(),
            rank: CUSTOM_RANK,
            skip_system: None,
            project_root: None,
            trusted_host: None,
        }));
        if self.include_default_roots {
            roots.push(SkillRoot {
                path: self.dsh_home.join("skills").to_string_lossy().into_owned(),
                source: "user-dsh".to_owned(),
                rank: USER_DSH_RANK,
                skip_system: Some(true),
                project_root: None,
                trusted_host: None,
            });
            roots.push(SkillRoot {
                path: self
                    .agents_home
                    .join("skills")
                    .to_string_lossy()
                    .into_owned(),
                source: "user-agents".to_owned(),
                rank: USER_AGENTS_RANK,
                skip_system: None,
                project_root: None,
                trusted_host: None,
            });
        }
        if let Some(bundled) = &self.bundled_skill_dir {
            roots.push(SkillRoot {
                path: bundled.to_string_lossy().into_owned(),
                source: "bundled".to_owned(),
                rank: BUNDLED_SKILL_RANK,
                skip_system: None,
                project_root: None,
                trusted_host: Some(true),
            });
        }
        roots
    }
}

#[async_trait]
impl SkillProvider for FileSystemSkillProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn list(&self, options: SkillLookupOptions) -> Result<SkillProviderOutput> {
        self.list(options).await
    }

    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: SkillLookupOptions,
    ) -> Result<Option<crate::units::u040b::model::SkillDefinition>> {
        self.get(candidate, options).await
    }
}

fn definition_from_parsed(
    parsed: ParsedSkill,
    source: String,
    provider: String,
    directory: String,
) -> crate::units::u040b::model::SkillDefinition {
    crate::units::u040b::model::SkillDefinition {
        summary: SkillSummary {
            path: Some(parsed.path.to_string_lossy().into_owned()),
            name: parsed.name,
            description: parsed.description,
            when_to_use: parsed.when_to_use,
            invocation: parsed.invocation,
            source,
            provider,
            resource_base: Some(SkillResourceBase::Directory { path: directory }),
        },
        content: parsed.content,
        metadata: parsed.metadata,
    }
}

fn throw_if_aborted(signal: Option<&AbortSignal>) -> Result<()> {
    if let Some(signal) = signal {
        signal.throw_if_aborted()?;
    }
    Ok(())
}

/// Registry port consumed by `apply`. A real skill registry invokes the factory with its
/// scoped control and returns a registration disposer.
pub trait SkillProviderRegistryPort: Send + Sync {
    fn register_provider(
        &self,
        factory: Box<dyn Fn(SkillProviderControl) -> Arc<FileSystemSkillProvider> + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send + Sync>;
}

/// Host event port for `fs/observed`. The second argument is the actor object's `name` when present.
pub trait FilesystemObservationPort: Send + Sync {
    fn on_fs_observed(
        &self,
        listener: Box<dyn Fn(String, Option<String>) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send + Sync>;
}

/// Explicit composition boundary corresponding to the Cordis services used by the TypeScript plugin.
pub trait SkillFilesystemHost: Send + Sync {
    fn skills(&self) -> Arc<dyn SkillProviderRegistryPort>;
    fn fs_observations(&self) -> Arc<dyn FilesystemObservationPort>;
    fn file_system(&self) -> Option<Arc<dyn FileSystem>>;
    fn logger(&self) -> Arc<dyn SkillLogger>;
}

type Disposer = Box<dyn FnOnce() + Send + Sync>;

/// Handle for one applied filesystem provider. Dropping without disposal is intentionally
/// safe because watcher tasks only weakly reference their manager, but callers should use
/// [`FilesystemPluginHandle::dispose`] to match plugin teardown timing exactly.
pub struct FilesystemPluginHandle {
    provider: Arc<OnceLock<Arc<FileSystemSkillProvider>>>,
    disposers: Mutex<Vec<Disposer>>,
}

impl FilesystemPluginHandle {
    /// Remove listeners and registration, then await watcher quiescence.
    pub async fn dispose(self) {
        let disposers = self
            .disposers
            .lock()
            .expect("skill filesystem plugin disposers poisoned")
            .drain(..)
            .collect::<Vec<_>>();
        for dispose in disposers {
            dispose();
        }
        if let Some(provider) = self.provider.get() {
            provider.dispose().await;
        }
    }
}

/// Register the local filesystem provider against explicit Rust host ports. This is the
/// same composition performed by the TypeScript `apply`: provider factory registration,
/// disposal containment, and synchronous invalidation for first-party edit/write observations.
pub fn apply(host: &dyn SkillFilesystemHost, config: Config) -> Result<FilesystemPluginHandle> {
    resolve_watch_config(&config)?;
    let provider_cell = Arc::new(OnceLock::new());
    let file_system = host.file_system();
    let logger = host.logger();
    let factory_cell = provider_cell.clone();
    let registration_disposer = host.skills().register_provider(Box::new(move |control| {
        let provider = FileSystemSkillProvider::with_dependencies(
            control,
            config.clone(),
            file_system.clone(),
            logger.clone(),
        )
        .expect("skill-filesystem provider configuration was validated at apply time");
        if factory_cell.set(provider.clone()).is_err() {
            panic!("skill registries invoke one filesystem provider factory once");
        }
        provider
    }));
    let event_cell = provider_cell.clone();
    let observation_disposer =
        host.fs_observations()
            .on_fs_observed(Box::new(move |display_path, actor_name| {
                if mutation_tool_name(actor_name.as_deref()).is_none() {
                    return;
                }
                if let Some(provider) = event_cell.get() {
                    provider.observe_host_mutation(display_path);
                }
            }));
    Ok(FilesystemPluginHandle {
        provider: provider_cell,
        disposers: Mutex::new(vec![registration_disposer, observation_disposer]),
    })
}
