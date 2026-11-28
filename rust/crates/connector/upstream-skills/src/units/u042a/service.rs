//! Upstream skill registration, download lifecycle, pin publication, and
//! frontmatter behavior.
//!
//! Port of `packages/connector/upstream-skills/src/index.ts`.
//!
//! Cross-lane facade: [`UpstreamProviderRegistrar`] is the narrow slice of
//! the skill registry's provider-registration contract this service needs.
//! A Cordis/skill-registry integration adapter implements it and bridges the
//! lifecycle abort signal plus invalidation hook. The logic below is the full
//! provider behavior once that capability seam is supplied.

use super::{UpstreamSkillsRegistration, UpstreamSkillsState};
use crate::units::u042a::archive::{download_skill_set, validate_archive_path};
use dsh_prelude::uuid::Uuid;
use dsh_prelude::yaml_rust2::{Yaml, YamlLoader};
use dsh_skill_skill::units::u031c::{
    AbortSignal, BUNDLED_SKILL_RANK, SkillCandidate, SkillDefinition, SkillError,
    SkillInvocationPolicy, SkillLookupOptions, SkillProvider, SkillProviderObservation,
    SkillResourceBase, SkillSummary, is_skill_name,
};
use dsh_util_home_paths::units::u075b::{DshHomeCategory, dsh_cache_path, dsh_path_at};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Maximum JavaScript timer delay, matching `MAX_TIMER_DELAY_MS`.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
/// Default archive source in the TypeScript configuration.
pub const DEFAULT_SKILLS_URL: &str = "https://codeload.github.com";
/// Default per-source download limit in milliseconds.
pub const DEFAULT_SKILLS_TIMEOUT_MS: u64 = 120_000;
/// The prefix of the directory name a pin is published under; the first 16
/// digits of its digest follow.
pub const PIN_PREFIX: &str = "skills-";

/// Where every registered plugin's upstream files are downloaded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Archive download prefixes tried in order; each serves
    /// `<owner>/<repository>/tar.gz/<commit>`.
    pub skills_urls: Vec<String>,
    /// How long one prefix may take to deliver the whole archive before the
    /// next one is tried.
    pub skills_timeout_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            skills_urls: vec![DEFAULT_SKILLS_URL.to_string()],
            skills_timeout_ms: DEFAULT_SKILLS_TIMEOUT_MS,
        }
    }
}

/// Optional configuration shape before schema defaults and validation.
#[derive(Debug, Clone, Default)]
pub struct PartialConfig {
    pub skills_urls: Option<Vec<String>>,
    pub skills_timeout_ms: Option<f64>,
}

/// Accept a download prefix that parses as an HTTPS URL without credentials,
/// a query, or a fragment.
pub fn skills_url(value: &str) -> Result<String, String> {
    let rest = value.strip_prefix("https://");
    let shape_valid = rest.is_some_and(|rest| {
        !rest.is_empty()
            && !rest
                .chars()
                .any(|ch| ch.is_whitespace() || ch == '?' || ch == '#' || ch == '@')
    });
    if !shape_valid || url::Url::parse(value).is_err() {
        return Err(format!(
            "skillsUrls: {value} is not an HTTPS URL without credentials, a query, or a fragment"
        ));
    }
    Ok(value.to_string())
}

/// Apply the service configuration schema: defaults, minimum one URL, a
/// positive integer timeout, and the JavaScript timer ceiling.
pub fn resolve_config(partial: PartialConfig) -> Result<Config, String> {
    let defaults = Config::default();
    let skills_urls = partial.skills_urls.unwrap_or(defaults.skills_urls);
    if skills_urls.is_empty() {
        return Err("skillsUrls: must contain at least 1 element".to_string());
    }
    let mut validated = Vec::with_capacity(skills_urls.len());
    for value in skills_urls {
        validated.push(skills_url(&value)?);
    }
    let skills_timeout_ms = match partial.skills_timeout_ms {
        None => defaults.skills_timeout_ms,
        Some(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value >= 1.0
                && value <= MAX_TIMER_DELAY_MS as f64 =>
        {
            value as u64
        }
        Some(_) => {
            return Err(format!(
                "skillsTimeoutMs: must be a positive integer no greater than {MAX_TIMER_DELAY_MS}"
            ));
        }
    };
    Ok(Config {
        skills_urls: validated,
        skills_timeout_ms,
    })
}

/// Narrow logger facade. The second argument is the display text of the
/// failure object the TypeScript logger receives as its second positional
/// argument.
pub trait UpstreamSkillsLogger: Send + Sync {
    fn warn(&self, message: &str, error: &str);
}

/// Quiet logger used when integration supplies none.
pub struct NoopUpstreamSkillsLogger;
impl UpstreamSkillsLogger for NoopUpstreamSkillsLogger {
    fn warn(&self, _message: &str, _error: &str) {}
}

/// Narrow profile facade: the only `ProfileContext` fields this package reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamProfileContext {
    pub name: String,
    pub home: PathBuf,
}

/// Registration-time capability normally borrowed from the skill registry.
/// The signal aborts when the exact provider registration is disposed;
/// `invalidate` invalidates catalogs only while that registration is live.
#[derive(Clone)]
pub struct UpstreamProviderControl {
    pub signal: AbortSignal,
    invalidate: Arc<dyn Fn() + Send + Sync>,
}

impl UpstreamProviderControl {
    pub fn new(signal: AbortSignal, invalidate: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            signal,
            invalidate: Arc::new(invalidate),
        }
    }

    pub fn invalidate(&self) {
        (self.invalidate)();
    }
}

/// Narrow capability seam of the skill registry used by `UpstreamSkills`.
/// Implementations must invoke `create` exactly once, synchronously, and
/// return the withdrawal effect for the exact registration.
pub trait UpstreamProviderRegistrar: Send + Sync {
    fn register_provider(
        &self,
        create: Box<
            dyn FnOnce(&UpstreamProviderControl) -> Result<Arc<UpstreamSkillProvider>, String>
                + Send,
        >,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;
}

/// Host service state. In the Rust migration this type is runtime-neutral;
/// the application composition layer supplies the registry facade, logger,
/// and optional profile context.
pub struct UpstreamSkills {
    config: Config,
    logger: Arc<dyn UpstreamSkillsLogger>,
    profile: Option<UpstreamProfileContext>,
}

impl UpstreamSkills {
    pub fn new(
        config: Config,
        logger: Arc<dyn UpstreamSkillsLogger>,
        profile: Option<UpstreamProfileContext>,
    ) -> Self {
        Self {
            config,
            logger,
            profile,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Register the calling plugin's entry skill and start downloading the
    /// upstream files unless they are in place.
    pub fn register(
        &self,
        registration: UpstreamSkillsRegistration,
        registrar: &dyn UpstreamProviderRegistrar,
    ) -> Result<UpstreamSkillsHandle, String> {
        let provider_cell: Arc<Mutex<Option<Arc<UpstreamSkillProvider>>>> =
            Arc::new(Mutex::new(None));
        let created = provider_cell.clone();
        let config = self.config.clone();
        let logger = self.logger.clone();
        let profile = self.profile.clone();
        let withdraw = registrar.register_provider(Box::new(move |control| {
            let provider =
                UpstreamSkillProvider::new(registration, config, control.clone(), logger, profile)?;
            *created.lock().expect("provider cell poisoned") = Some(provider.clone());
            Ok(provider)
        }))?;
        let provider = provider_cell
            .lock()
            .expect("provider cell poisoned")
            .clone()
            .ok_or_else(|| {
                "skill registry facade did not invoke the provider factory".to_string()
            })?;
        provider.retry();
        provider.prune();
        Ok(UpstreamSkillsHandle {
            provider,
            withdraw: Mutex::new(Some(withdraw)),
        })
    }
}

/// Handle observed by the registering plugin.
pub struct UpstreamSkillsHandle {
    provider: Arc<UpstreamSkillProvider>,
    withdraw: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl UpstreamSkillsHandle {
    /// The directory the entry skill resolves relative paths against.
    pub fn directory(&self) -> &Path {
        self.provider.directory()
    }

    /// `downloading` while a download runs, otherwise `installed` when the
    /// directory exists and `failed` when it does not.
    pub fn state(&self) -> UpstreamSkillsState {
        self.provider.state()
    }

    /// Call a listener each time a download starts and each time it settles.
    pub fn watch(
        &self,
        listener: impl Fn(UpstreamSkillsState) + Send + Sync + 'static,
    ) -> WatchDisposer {
        self.provider.watch(listener)
    }

    /// Start a download when the state is `failed`, unless `skillsDir` is set
    /// or the registration is withdrawn; return at once.
    pub fn retry(&self) {
        self.provider.retry()
    }

    /// Withdraw the registration: abort a running download and remove the
    /// entry skill. Repeated disposal is a no-op.
    pub fn dispose(&self) {
        if let Some(withdraw) = self.withdraw.lock().expect("withdraw poisoned").take() {
            withdraw();
        }
    }

    /// Access the provider when integrating with the skill registry directly.
    pub fn provider(&self) -> Arc<UpstreamSkillProvider> {
        self.provider.clone()
    }
}

/// Disposer returned by [`UpstreamSkillProvider::watch`].
pub struct WatchDisposer {
    listeners: Arc<Mutex<BTreeMap<u64, StateListener>>>,
    id: u64,
}

impl WatchDisposer {
    pub fn dispose(self) {
        self.listeners
            .lock()
            .expect("listeners poisoned")
            .remove(&self.id);
    }
}

type StateListener = Arc<dyn Fn(UpstreamSkillsState) + Send + Sync>;

fn is_directory(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn normalize_absolute(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Lexically resolve a path the way Node's `path.resolve` does, without
/// touching symlinks or requiring the path to exist.
pub fn resolve_node_path(value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    let absolute = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    normalize_absolute(absolute)
}

/// Lists the entry skill while its upstream files are in place, and owns
/// their download.
pub struct UpstreamSkillProvider {
    name: String,
    directory: PathBuf,
    /// The profile's own directory for this plugin, from which `prune`
    /// deletes the other pins. `None` for configured `skillsDir` and without
    /// a profile, where pins share the cache directory and all stay.
    pins: Option<PathBuf>,
    pruned: AtomicBool,
    candidate: SkillCandidate,
    content: String,
    listeners: Arc<Mutex<BTreeMap<u64, StateListener>>>,
    next_listener: AtomicU64,
    running: AtomicBool,
    options: UpstreamSkillsRegistration,
    config: Config,
    control: UpstreamProviderControl,
    logger: Arc<dyn UpstreamSkillsLogger>,
}

impl UpstreamSkillProvider {
    pub fn new(
        options: UpstreamSkillsRegistration,
        config: Config,
        control: UpstreamProviderControl,
        logger: Arc<dyn UpstreamSkillsLogger>,
        profile: Option<UpstreamProfileContext>,
    ) -> Result<Arc<Self>, String> {
        let pin_digits: String = options.set.sha256.chars().take(16).collect();
        let pin = format!("{PIN_PREFIX}{pin_digits}");
        let mut pins = None;
        let directory = if let Some(skills_dir) = &options.skills_dir {
            let directory = resolve_node_path(skills_dir);
            let remedy = format!(
                "set it to a directory holding the files of {} at their repository paths",
                options.set.selection.directory
            );
            if !is_directory(&directory) {
                return Err(format!(
                    "{}: skillsDir {skills_dir} is not a directory; {remedy}",
                    options.name
                ));
            }
            directory
        } else if let Some(profile) = profile {
            // Only this profile's processes read these pins; one that still
            // runs another plugin version loses its pin.
            let home = profile.home.to_string_lossy().into_owned();
            let profile_pins = dsh_path_at(
                DshHomeCategory::Cache,
                Some(&home),
                &[options.name.as_str(), profile.name.as_str()],
            );
            let directory = profile_pins.join(&pin);
            pins = Some(profile_pins);
            directory
        } else {
            dsh_cache_path(&[options.name.as_str(), pin.as_str()])
        };
        let entry = read_entry(&options)?;
        let summary = SkillSummary {
            path: Some(options.entry.clone()),
            name: entry.name,
            description: entry.description,
            when_to_use: None,
            invocation: SkillInvocationPolicy {
                model_invocable: true,
                user_invocable: true,
            },
            source: "bundled".to_string(),
            provider: options.name.clone(),
            resource_base: Some(SkillResourceBase::Directory {
                path: directory.to_string_lossy().into_owned(),
            }),
        };
        let candidate = SkillCandidate {
            summary,
            rank: BUNDLED_SKILL_RANK,
            locator: Arc::new(options.entry.clone()),
            metadata: None,
        };
        Ok(Arc::new(Self {
            name: options.name.clone(),
            directory,
            pins,
            pruned: AtomicBool::new(false),
            candidate,
            content: entry.content,
            listeners: Arc::new(Mutex::new(BTreeMap::new())),
            next_listener: AtomicU64::new(0),
            running: AtomicBool::new(false),
            options,
            config,
            control,
            logger,
        }))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn state(&self) -> UpstreamSkillsState {
        if self.running.load(Ordering::SeqCst) {
            return UpstreamSkillsState::Downloading;
        }
        if self.installed() {
            UpstreamSkillsState::Installed
        } else {
            UpstreamSkillsState::Failed
        }
    }

    pub fn watch(
        &self,
        listener: impl Fn(UpstreamSkillsState) + Send + Sync + 'static,
    ) -> WatchDisposer {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst);
        self.listeners
            .lock()
            .expect("listeners poisoned")
            .insert(id, Arc::new(listener));
        WatchDisposer {
            listeners: self.listeners.clone(),
            id,
        }
    }

    /// Start a download when the state is `failed`, unless `skillsDir` is set
    /// or the registration is withdrawn; return at once.
    pub fn retry(self: &Arc<Self>) {
        let signal = self.control.signal.clone();
        if self.state() != UpstreamSkillsState::Failed
            || self.options.skills_dir.is_some()
            || signal.aborted()
        {
            return;
        }
        self.running.store(true, Ordering::SeqCst);
        self.notify();
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = this.install(&signal).await;
            match outcome {
                Ok(()) => this.control.invalidate(),
                Err(error) => {
                    if !signal.aborted() {
                        // Another process may have published the directory
                        // while this download failed.
                        if this.installed() {
                            this.control.invalidate();
                        } else {
                            this.logger.warn(
                                &format!("{}: the upstream skills are not available", this.name),
                                &error,
                            );
                        }
                    }
                }
            }
            this.running.store(false, Ordering::SeqCst);
            if signal.aborted() {
                return;
            }
            this.notify();
            this.prune();
        });
    }

    /// Start deleting the other pins from the profile's own directory, once
    /// per registration, the first time this pin is in place there.
    pub fn prune(self: &Arc<Self>) {
        let Some(pins) = self.pins.clone() else {
            return;
        };
        if self.pruned.load(Ordering::SeqCst) || !self.installed() {
            return;
        }
        self.pruned.store(true, Ordering::SeqCst);
        let current = self
            .directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let logger = self.logger.clone();
        let provider_name = self.name.clone();
        tokio::spawn(async move {
            let outcome: Result<(), std::io::Error> = async {
                let mut entries = tokio::fs::read_dir(&pins).await?;
                while let Some(entry) = entries.next_entry().await? {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name != current && name.starts_with(PIN_PREFIX) {
                        remove_force(&entry.path()).await?;
                    }
                }
                Ok(())
            }
            .await;
            if let Err(error) = outcome {
                logger.warn(
                    &format!(
                        "{provider_name}: could not delete the upstream skills this pin replaces"
                    ),
                    &error.to_string(),
                );
            }
        });
    }

    fn installed(&self) -> bool {
        is_directory(&self.directory)
    }

    fn notify(&self) {
        let state = self.state();
        let listeners: Vec<StateListener> = self
            .listeners
            .lock()
            .expect("listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener(state);
        }
    }

    /// Download and verify the files, then publish them by renaming a sibling
    /// staging directory.
    async fn install(&self, signal: &AbortSignal) -> Result<(), String> {
        let logger = self.logger.clone();
        let provider_name = self.name.clone();
        let files = download_skill_set(
            &self.options.set,
            &self.config.skills_urls,
            self.config.skills_timeout_ms,
            signal,
            move |message, error| {
                logger.warn(&format!("{provider_name}: {message}"), error);
            },
        )
        .await?;
        let base = self
            .directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = self
            .directory
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"));
        let staging = parent.join(format!(".{base}-{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&staging)
            .await
            .map_err(|error| error.to_string())?;
        let publication: Result<(), String> = async {
            write_files_async(&files, &staging).await?;
            if signal.aborted() {
                return Err("the operation was aborted".to_string());
            }
            // A directory another process published first is kept.
            if let Err(error) = tokio::fs::rename(&staging, &self.directory).await {
                if !self.installed() {
                    return Err(error.to_string());
                }
            }
            Ok(())
        }
        .await;
        let cleanup = remove_force(&staging).await;
        match (publication, cleanup) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) => Err(error),
            (Ok(()), Err(error)) | (Err(_), Err(error)) => Err(error.to_string()),
        }
    }
}

#[async_trait::async_trait]
impl SkillProvider for UpstreamSkillProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn list(
        &self,
        _options: &SkillLookupOptions,
    ) -> Result<SkillProviderObservation, SkillError> {
        Ok(SkillProviderObservation {
            candidates: if self.installed() {
                vec![self.candidate.clone()]
            } else {
                Vec::new()
            },
            complete: true,
        })
    }

    async fn get(
        &self,
        _candidate: &SkillCandidate,
        _options: &SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillError> {
        if !self.installed() {
            return Ok(None);
        }
        Ok(Some(SkillDefinition {
            summary: self.candidate.summary.clone(),
            content: self.content.clone(),
            metadata: None,
        }))
    }
}

async fn write_files_async(
    files: &std::collections::BTreeMap<String, Vec<u8>>,
    into: &Path,
) -> Result<(), String> {
    for (path, content) in files {
        let relative = validate_archive_path(path)?;
        let file = into.join(relative);
        if let Some(parent) = file.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| error.to_string())?;
        }
        tokio::fs::write(file, content)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

async fn remove_force(path: &Path) -> Result<(), std::io::Error> {
    let metadata = match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_dir() {
        tokio::fs::remove_dir_all(path).await
    } else {
        tokio::fs::remove_file(path).await
    }
}

fn frontmatter_match(raw: &str) -> Option<(String, usize)> {
    static FRONTMATTER: OnceLock<Regex> = OnceLock::new();
    let regex = FRONTMATTER.get_or_init(|| {
        Regex::new(r"(?s)\A---\r?\n(.*?)\r?\n---(?:\r?\n|\z)").expect("valid frontmatter regex")
    });
    let captures = regex.captures(raw)?;
    let whole = captures.get(0)?;
    let yaml = captures.get(1)?;
    Some((yaml.as_str().to_string(), whole.end()))
}

fn yaml_string_field(hash: &dsh_prelude::yaml_rust2::yaml::Hash, key: &str) -> Option<String> {
    hash.iter().find_map(|(field, value)| {
        if matches!(field, Yaml::String(name) if name == key) {
            if let Yaml::String(value) = value {
                return Some(value.clone());
            }
        }
        None
    })
}

/// Read the entry's skill name and description from its YAML frontmatter,
/// and its body after the frontmatter.
pub fn read_entry(options: &UpstreamSkillsRegistration) -> Result<EntryMetadata, String> {
    let raw = std::fs::read_to_string(&options.entry).map_err(|error| error.to_string())?;
    let frontmatter = frontmatter_match(&raw);
    let metadata = match &frontmatter {
        None => None,
        Some((yaml, _)) => {
            let documents = YamlLoader::load_from_str(yaml).map_err(|error| error.to_string())?;
            if documents.len() > 1 {
                return Err(
                    "Source contains multiple documents; please use YAML.parseAllDocuments()"
                        .to_string(),
                );
            }
            documents.into_iter().next()
        }
    };
    let (name, description) = match metadata {
        Some(Yaml::Hash(hash)) => (
            yaml_string_field(&hash, "name"),
            yaml_string_field(&hash, "description"),
        ),
        _ => (None, None),
    };
    let invalid = frontmatter.is_none()
        || name.as_deref().is_none_or(|name| !is_skill_name(name))
        || description.as_deref().is_none_or(str::is_empty);
    if invalid {
        return Err(format!(
            "{}: {} needs YAML frontmatter with a skill name and a description",
            options.name, options.entry
        ));
    }
    let (_, match_len) = frontmatter.expect("frontmatter checked above");
    Ok(EntryMetadata {
        name: name.expect("name checked above"),
        description: description.expect("description checked above"),
        content: raw[match_len..].trim().to_string(),
    })
}

/// Parsed portions of an entry `SKILL.md` consumed by the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryMetadata {
    pub name: String,
    pub description: String,
    pub content: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dsh-upstream-skills-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn registration(entry: &Path) -> UpstreamSkillsRegistration {
        UpstreamSkillsRegistration {
            name: "vendor".into(),
            entry: entry.to_string_lossy().into_owned(),
            set: super::super::test_set(),
            skills_dir: None,
        }
    }

    #[test]
    fn config_defaults_and_url_validation_match_the_oracle() {
        assert_eq!(
            resolve_config(PartialConfig::default()).unwrap(),
            Config::default()
        );
        assert_eq!(
            resolve_config(PartialConfig {
                skills_urls: Some(vec!["https://mirror.example/github".into()]),
                skills_timeout_ms: Some(1.0),
            })
            .unwrap(),
            Config {
                skills_urls: vec!["https://mirror.example/github".into()],
                skills_timeout_ms: 1,
            }
        );
        for url in [
            "http://codeload.github.com",
            "https://mirror.example/?a=1",
            "https://mirror.example/#a",
            "https://user@mirror.example",
            "https://mirror.example:bad",
            "https://[",
            "https://:",
        ] {
            assert!(skills_url(url).is_err(), "{url}");
        }
        assert!(
            resolve_config(PartialConfig {
                skills_urls: Some(vec![]),
                skills_timeout_ms: None,
            })
            .is_err()
        );
        assert!(
            resolve_config(PartialConfig {
                skills_urls: None,
                skills_timeout_ms: Some(1500.5),
            })
            .is_err()
        );
    }

    #[test]
    fn entry_frontmatter_reads_name_description_and_trimmed_body() {
        let directory = tempdir();
        let entry = directory.join("SKILL.md");
        std::fs::write(
            &entry,
            "---\nname: vendor\ndescription: Vendor plugin guides.\n---\n\n# Vendor\n\nOpen `skills/alpha/SKILL.md`.\n",
        )
        .unwrap();
        assert_eq!(
            read_entry(&registration(&entry)).unwrap(),
            EntryMetadata {
                name: "vendor".into(),
                description: "Vendor plugin guides.".into(),
                content: "# Vendor\n\nOpen `skills/alpha/SKILL.md`.".into(),
            }
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_entry_frontmatter_uses_the_exact_oracle_error() {
        let directory = tempdir();
        for (file, text) in [
            ("plain.md", "# Vendor\n"),
            ("scalar.md", "---\njust text\n---\n# Vendor\n"),
            ("nameless.md", "---\ndescription: Guides.\n---\n"),
            (
                "invalid-name.md",
                "---\nname: Vendor Guides\ndescription: Guides.\n---\n",
            ),
            (
                "undescribed.md",
                "---\nname: vendor\ndescription: \"\"\n---\n",
            ),
        ] {
            let path = directory.join(file);
            std::fs::write(&path, text).unwrap();
            assert_eq!(
                read_entry(&registration(&path)).unwrap_err(),
                format!(
                    "vendor: {} needs YAML frontmatter with a skill name and a description",
                    path.to_string_lossy()
                )
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn node_resolution_is_lexical_and_absolute() {
        let resolved = resolve_node_path("a/../b/./c");
        assert!(resolved.is_absolute());
        assert!(resolved.ends_with(Path::new("b").join("c")));
    }

    struct TestRegistrar {
        signal: AbortSignal,
        invalidated: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl TestRegistrar {
        fn new() -> Self {
            Self {
                signal: AbortSignal::default(),
                invalidated: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }
        }
    }

    struct RecordingLogger {
        warnings: Mutex<Vec<(String, String)>>,
    }

    impl UpstreamSkillsLogger for RecordingLogger {
        fn warn(&self, message: &str, error: &str) {
            self.warnings
                .lock()
                .unwrap()
                .push((message.to_string(), error.to_string()));
        }
    }

    impl UpstreamProviderRegistrar for TestRegistrar {
        fn register_provider(
            &self,
            create: Box<
                dyn FnOnce(&UpstreamProviderControl) -> Result<Arc<UpstreamSkillProvider>, String>
                    + Send,
            >,
        ) -> Result<Box<dyn FnOnce() + Send>, String> {
            let invalidated = self.invalidated.clone();
            let control = UpstreamProviderControl::new(self.signal.clone(), move || {
                invalidated.fetch_add(1, Ordering::SeqCst);
            });
            create(&control)?;
            let signal = self.signal.clone();
            Ok(Box::new(move || signal.abort()))
        }
    }

    fn write_entry(directory: &Path) -> PathBuf {
        let entry = directory.join("SKILL.md");
        std::fs::write(
            &entry,
            "---\nname: vendor\ndescription: Vendor plugin guides.\n---\n\n# Vendor\n",
        )
        .unwrap();
        entry
    }

    #[test]
    fn missing_skills_dir_uses_the_exact_oracle_error() {
        let directory = tempdir();
        let entry = write_entry(&directory);
        let missing = directory.join("missing");
        let mut registration = registration(&entry);
        registration.skills_dir = Some(missing.to_string_lossy().into_owned());
        let error = match UpstreamSkillProvider::new(
            registration,
            Config::default(),
            UpstreamProviderControl::new(AbortSignal::default(), || {}),
            Arc::new(NoopUpstreamSkillsLogger),
            None,
        ) {
            Ok(_) => panic!("missing skillsDir unexpectedly constructed a provider"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            format!(
                "vendor: skillsDir {} is not a directory; set it to a directory holding the files of skills at their repository paths",
                missing.to_string_lossy()
            )
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn configured_skills_dir_lists_immediately_and_dispose_aborts_registration() {
        let directory = tempdir();
        let entry = write_entry(&directory);
        let mut registration = registration(&entry);
        registration.skills_dir = Some(directory.to_string_lossy().into_owned());
        let registrar = TestRegistrar::new();
        let signal = registrar.signal.clone();
        let service =
            UpstreamSkills::new(Config::default(), Arc::new(NoopUpstreamSkillsLogger), None);
        let handle = service.register(registration, &registrar).unwrap();
        assert_eq!(handle.directory(), directory);
        assert_eq!(handle.state(), UpstreamSkillsState::Installed);
        handle.retry();
        assert_eq!(handle.state(), UpstreamSkillsState::Installed);

        let observation = handle
            .provider()
            .list(&SkillLookupOptions::default())
            .await
            .unwrap();
        assert_eq!(observation.candidates.len(), 1);
        let summary = &observation.candidates[0].summary;
        assert_eq!(summary.name, "vendor");
        assert_eq!(summary.description, "Vendor plugin guides.");
        assert_eq!(summary.provider, "vendor");
        assert_eq!(summary.source, "bundled");
        assert_eq!(
            summary.resource_base,
            Some(SkillResourceBase::Directory {
                path: directory.to_string_lossy().into_owned(),
            })
        );
        let definition = handle
            .provider()
            .get(&observation.candidates[0], &SkillLookupOptions::default())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(definition.content, "# Vendor");

        handle.dispose();
        assert!(signal.aborted());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn profile_pin_pruning_removes_only_other_skill_pins_once() {
        let fixtures = tempdir();
        let entry = write_entry(&fixtures);
        let harness_home = fixtures.join("harness");
        let pins = harness_home.join("cache/vendor/web");
        let current = pins.join("skills-0000000000000000");
        let earlier = pins.join("skills-0123456789abcdef");
        let staging = pins.join(".skills-0000000000000000-of-a-running-download");
        let other_profile = harness_home.join("cache/vendor/desktop/skills-0123456789abcdef");
        for directory in [&current, &earlier, &staging, &other_profile] {
            std::fs::create_dir_all(directory).unwrap();
        }
        let registration = registration(&entry);
        let provider = UpstreamSkillProvider::new(
            registration,
            Config::default(),
            UpstreamProviderControl::new(AbortSignal::default(), || {}),
            Arc::new(NoopUpstreamSkillsLogger),
            Some(UpstreamProfileContext {
                name: "web".into(),
                home: harness_home.clone(),
            }),
        )
        .unwrap();
        assert_eq!(provider.directory(), current);
        provider.prune();
        for _ in 0..100 {
            if !earlier.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!earlier.exists());
        assert!(current.exists());
        assert!(staging.exists());
        assert!(other_profile.exists());
        std::fs::remove_dir_all(fixtures).unwrap();
    }

    fn serve_once_after_gate(
        body: Vec<u8>,
    ) -> (
        String,
        Arc<Mutex<Vec<String>>>,
        std::sync::mpsc::Sender<()>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = requests.clone();
        let (release, gated) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read(&mut chunk).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..count]);
            }
            let path = std::str::from_utf8(&request)
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            requests_thread.lock().unwrap().push(path);
            let _ = gated.recv();
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/x-gzip\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        (base, requests, release, thread)
    }

    #[tokio::test]
    async fn download_publishes_verified_files_and_invalidates_the_catalog() {
        use crate::units::u042a::archive::tests::{repository, selection};
        use crate::units::u042a::archive::{digest_files, read_archive};

        let archive = repository();
        let selection = selection();
        let files = read_archive(archive.as_slice(), &selection, 1_000_000).unwrap();
        let mut set = super::super::test_set();
        set.selection = selection;
        set.bytes = files.values().map(|content| content.len() as u64).sum();
        set.sha256 = digest_files(&files);

        let fixtures = tempdir();
        let entry = write_entry(&fixtures);
        let harness_home = fixtures.join("harness");
        let (base, requests, release, thread) = serve_once_after_gate(archive);
        let registrar = TestRegistrar::new();
        let invalidated = registrar.invalidated.clone();
        let service = UpstreamSkills::new(
            Config {
                skills_urls: vec![base],
                skills_timeout_ms: 5_000,
            },
            Arc::new(NoopUpstreamSkillsLogger),
            Some(UpstreamProfileContext {
                name: "web".into(),
                home: harness_home.clone(),
            }),
        );
        let mut registration = registration(&entry);
        registration.set = set.clone();
        let handle = service.register(registration, &registrar).unwrap();
        assert_eq!(handle.state(), UpstreamSkillsState::Downloading);
        let states = Arc::new(Mutex::new(Vec::new()));
        let watched = states.clone();
        let _disposer = handle.watch(move |state| watched.lock().unwrap().push(state));
        release.send(()).unwrap();
        for _ in 0..500 {
            if handle.state() == UpstreamSkillsState::Installed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(handle.state(), UpstreamSkillsState::Installed);
        assert_eq!(
            states.lock().unwrap().as_slice(),
            &[UpstreamSkillsState::Installed]
        );
        assert_eq!(invalidated.load(Ordering::SeqCst), 1);
        assert_eq!(
            requests.lock().unwrap().as_slice(),
            &[format!(
                "/{}/tar.gz/{}",
                set.selection.repository, set.selection.commit
            )]
        );
        let published = harness_home.join(format!("cache/vendor/web/skills-{}", &set.sha256[..16]));
        assert_eq!(
            std::fs::read_to_string(published.join("LICENSE")).unwrap(),
            "MIT License\n"
        );
        assert_eq!(
            std::fs::read_to_string(published.join("skills/alpha/SKILL.md")).unwrap(),
            "# Alpha\n"
        );
        thread.join().unwrap();
        std::fs::remove_dir_all(fixtures).unwrap();
    }

    #[tokio::test]
    async fn dispose_aborts_a_running_download_without_warning_or_state_notification() {
        let fixtures = tempdir();
        let entry = write_entry(&fixtures);
        let harness_home = fixtures.join("harness");
        let (base, requests, release, thread) = serve_once_after_gate(vec![0_u8]);
        let registrar = TestRegistrar::new();
        let logger = Arc::new(RecordingLogger {
            warnings: Mutex::new(Vec::new()),
        });
        let service = UpstreamSkills::new(
            Config {
                skills_urls: vec![base],
                skills_timeout_ms: 5_000,
            },
            logger.clone(),
            Some(UpstreamProfileContext {
                name: "web".into(),
                home: harness_home,
            }),
        );
        let handle = service.register(registration(&entry), &registrar).unwrap();
        for _ in 0..500 {
            if !requests.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(requests.lock().unwrap().len(), 1);
        let states = Arc::new(Mutex::new(Vec::new()));
        let watched = states.clone();
        let _disposer = handle.watch(move |state| watched.lock().unwrap().push(state));
        handle.dispose();
        for _ in 0..500 {
            if handle.state() == UpstreamSkillsState::Failed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(handle.state(), UpstreamSkillsState::Failed);
        drop(release);
        thread.join().unwrap();
        assert!(states.lock().unwrap().is_empty());
        assert!(logger.warnings.lock().unwrap().is_empty());
        std::fs::remove_dir_all(fixtures).unwrap();
    }
}
