//! Pinned dws release installation into the DSH cache.
//!
//! The implementation preserves the TypeScript publish protocol: verify exact
//! asset length and SHA-256 before reading semantics, fill a sibling staging
//! directory, publish by rename, keep a concurrently published directory, and
//! expose a digest-addressed immutable skill root.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use dsh_prelude::{async_trait, uuid::Uuid};
use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::units::u036a::account::{DingtalkAbortSignal, DingtalkRelease};

/// The name dws's guides and scripts run it by.
pub const PROGRAM: &str = "dws";
/// The packaged skill entry every skill root carries, copied verbatim from the
/// source package because the Rust crate is self-contained.
pub const SKILL_ENTRY: &str = include_str!("SKILL.md");

/// Name the executable file as the release archives carry it.
pub fn executable_file_name(platform: &str) -> String {
    if platform == "win32" {
        format!("{PROGRAM}.exe")
    } else {
        PROGRAM.to_string()
    }
}

/// The current host platform key in Node's `<process.platform>-<process.arch>` form.
pub fn host_platform_key() -> String {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{platform}-{arch}")
}

/// The executable's file name on this host.
pub fn host_executable_file_name() -> String {
    executable_file_name(match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    })
}

fn join_display(directory: &Path, file: &str) -> String {
    directory.join(file).display().to_string()
}

fn not_executable(directory: &Path) -> String {
    format!(
        "dingtalk: {} is not executable; set binDir to a directory containing an executable {}",
        join_display(directory, &host_executable_file_name()),
        host_executable_file_name()
    )
}

fn not_skills_dir(skills_dir: &Path) -> String {
    format!(
        "dingtalk: skillsDir {} is not a directory; set it to the extracted multi directory of dws-skills.zip",
        skills_dir.display()
    )
}

/// One release asset as the release's `checksums.txt` and asset list describe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DwsArchive {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

/// One dws release: executable archives keyed by `<platform>-<arch>`, and the
/// platform-independent skills archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DwsReleaseManifest {
    pub version: String,
    pub archives: BTreeMap<String, DwsArchive>,
    pub skills: DwsArchive,
}

fn archive(name: &str, bytes: u64, sha256: &str) -> DwsArchive {
    DwsArchive {
        name: name.into(),
        bytes,
        sha256: sha256.into(),
    }
}

/// The release this plugin version installs.
pub static DWS_RELEASE: LazyLock<DwsReleaseManifest> = LazyLock::new(|| DwsReleaseManifest {
    version: "1.0.64".into(),
    archives: BTreeMap::from([
        (
            "darwin-arm64".into(),
            archive(
                "dws-darwin-arm64.tar.gz",
                16_333_159,
                "6a33ac7573343ba1cfb26ef126cfa1bdd17e126ddfdff49e450bae336107da23",
            ),
        ),
        (
            "darwin-x64".into(),
            archive(
                "dws-darwin-amd64.tar.gz",
                17_987_992,
                "c3c7cde614012ef217debaeb80b42857b0f49e2227bfd8d88718c7aff8718e26",
            ),
        ),
        (
            "linux-arm64".into(),
            archive(
                "dws-linux-arm64.tar.gz",
                17_654_096,
                "351504a475b60c51a7b4abeb1a79f4e8de8b2ce1f06f97e0a5791a996bfe29a9",
            ),
        ),
        (
            "linux-x64".into(),
            archive(
                "dws-linux-amd64.tar.gz",
                18_807_746,
                "68fd68effdb05c4f7af5771dfc7bf6c10d97d219b3fb992dc99165b198fddb32",
            ),
        ),
        (
            "win32-x64".into(),
            archive(
                "dws-windows-amd64.zip",
                20_453_705,
                "c037bd1a66d50d8427b446ae479e60b8548600f0b5296c0d90d97c8ab898bdd6",
            ),
        ),
    ]),
    skills: archive(
        "dws-skills.zip",
        3_260_967,
        "106999fc60c713aabbcf67fc183553d62feae210bf650a148ed38670468389de",
    ),
});

/// Where dws and its skills come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DwsReleaseOptions {
    pub bin_dir: Option<PathBuf>,
    pub skills_dir: Option<PathBuf>,
    pub release_urls: Vec<String>,
    pub release_timeout_ms: u64,
    pub profile: Option<DingtalkProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DingtalkProfile {
    pub home: PathBuf,
    pub name: String,
}

/// Warning sink facade owned by the host integration.
pub trait DingtalkLogger: Send + Sync {
    fn warn(&self, message: &str, error: Option<&str>);
}

pub struct NoopLogger;
impl DingtalkLogger for NoopLogger {
    fn warn(&self, _message: &str, _error: Option<&str>) {}
}

/// Resolve a path as Node's `path.resolve` does for the paths this plugin
/// handles: make it absolute, then remove `.` and `..` segments lexically
/// without requiring the target to exist.
fn resolve_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            std::path::Component::RootDir => resolved.push(Path::new("/")),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::Normal(part) => resolved.push(part),
        }
    }
    resolved
}

fn resolve_home_configured(configured: Option<&Path>) -> PathBuf {
    if let Some(configured) = configured {
        return resolve_path(&expand_home(configured));
    }
    if let Ok(env) = std::env::var("DSH_HOME") {
        if !env.trim().is_empty() {
            return resolve_path(&expand_home(Path::new(&env)));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    resolve_path(&home.join(".dsh"))
}

fn expand_home(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" || text.starts_with("~/") || text.starts_with("~\\") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let home = PathBuf::from(home);
            return if text == "~" {
                home
            } else {
                home.join(&text[2..])
            };
        }
    }
    path.to_path_buf()
}

fn dingtalk_cache_path_profile(profile: &DingtalkProfile) -> PathBuf {
    resolve_path(&expand_home(&profile.home))
        .join("cache")
        .join("dingtalk")
        .join(&profile.name)
}

/// `$DSH_HOME/cache/dingtalk`, or the explicit Harness-home form a profile owns.
pub fn dingtalk_cache_path(profile: Option<&DingtalkProfile>) -> PathBuf {
    match profile {
        Some(profile) => dingtalk_cache_path_profile(profile),
        None => resolve_home_configured(None).join("cache").join("dingtalk"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DwsReleaseError {
    pub message: String,
    /// Final per-source failure, corresponding to JavaScript `Error.cause`.
    pub cause: Option<String>,
}

impl DwsReleaseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            cause: None,
        }
    }
}
impl fmt::Display for DwsReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for DwsReleaseError {}

type ReleaseResult<T> = Result<T, DwsReleaseError>;

fn error(message: impl Into<String>) -> DwsReleaseError {
    DwsReleaseError::new(message)
}

/// Run one fallible future under the release's single per-source deadline while
/// polling the narrow abort facade. Polling keeps this facade independent of
/// the host's concrete cancellation primitive and reacts within ten milliseconds.
async fn with_abort_timeout<F, T, E>(
    future: F,
    signal: &dyn DingtalkAbortSignal,
    timeout: Duration,
    timeout_message: &str,
) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    let mut future = std::pin::pin!(future);
    let started = std::time::Instant::now();
    loop {
        if signal.aborted() {
            return Err(signal.abort_message());
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            return Err(timeout_message.to_string());
        }
        let remaining = timeout - elapsed;
        let tick = remaining.min(Duration::from_millis(10));
        dsh_prelude::tokio::select! {
            output = &mut future => return output.map_err(|error| error.to_string()),
            _ = dsh_prelude::tokio::time::sleep(tick) => {}
        }
    }
}

fn io_error(action: &str, path: &Path, error: std::io::Error) -> DwsReleaseError {
    DwsReleaseError::new(format!("{action} {}: {error}", path.display()))
}

fn is_executable(path: &Path) -> bool {
    if cfg!(windows) {
        return path.is_file();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
    }
    #[allow(unreachable_code)]
    path.is_file()
}

fn remove_force(path: &Path) -> std::io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn make_executable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
    }
    let _ = path;
    Ok(())
}

fn symlink_guides(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        // Node uses a junction here because it needs no symlink privilege. Rust's
        // directory symlink is the closest standard-library primitive on Windows;
        // the host integration may replace this facade with a junction creation
        // call without changing the publish protocol.
        std::os::windows::fs::symlink_dir(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = target;
        let _ = link;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "directory symlinks are unsupported on this platform",
        ))
    }
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn skill_digest(entry: &[u8], guides: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(entry);
    hasher.update([0]);
    hasher.update(guides.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

struct PruneState {
    owned: Option<PathBuf>,
    directory: PathBuf,
    guides: PathBuf,
    skill_root: PathBuf,
    logger: Arc<dyn DingtalkLogger>,
    pruned: Arc<AtomicBool>,
}

impl PruneState {
    fn installed(&self) -> bool {
        is_executable(&self.directory.join(host_executable_file_name()))
            && self.guides.exists()
            && self.skill_root.join("dingtalk").join("SKILL.md").exists()
    }

    fn prune(&self) {
        let Some(owned) = &self.owned else { return };
        if self.pruned.load(Ordering::SeqCst) || !self.installed() {
            return;
        }
        self.pruned.store(true, Ordering::SeqCst);
        let used = [
            normalize_absolute(&self.directory),
            normalize_absolute(&self.guides),
            normalize_absolute(&self.skill_root),
        ];
        let entries = match fs::read_dir(owned) {
            Ok(entries) => entries,
            Err(failure) => {
                self.logger.warn(
                    "dingtalk: could not delete the dws files this release replaces",
                    Some(&failure.to_string()),
                );
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(failure) => {
                    self.logger.warn(
                        "dingtalk: could not delete the dws files this release replaces",
                        Some(&failure.to_string()),
                    );
                    return;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if (name.starts_with("dws-") || name.starts_with("skill-"))
                && !used.iter().any(|used| used == &normalize_absolute(&path))
            {
                if let Err(failure) = remove_force(&path) {
                    self.logger.warn(
                        "dingtalk: could not delete the dws files this release replaces",
                        Some(&failure.to_string()),
                    );
                    return;
                }
            }
        }
    }
}

/// Locates dws and the `dingtalk` skill, and installs whichever is missing.
pub struct DwsRelease {
    pub directory: PathBuf,
    pub skill_root: PathBuf,
    guides: PathBuf,
    owned: Option<PathBuf>,
    archive: Option<DwsArchive>,
    options: DwsReleaseOptions,
    logger: Arc<dyn DingtalkLogger>,
    release: DwsReleaseManifest,
    pruned: Arc<AtomicBool>,
}

impl DwsRelease {
    pub fn new(options: DwsReleaseOptions, logger: Arc<dyn DingtalkLogger>) -> ReleaseResult<Self> {
        Self::with_manifest(options, logger, DWS_RELEASE.clone())
    }

    pub fn with_manifest(
        options: DwsReleaseOptions,
        logger: Arc<dyn DingtalkLogger>,
        release: DwsReleaseManifest,
    ) -> ReleaseResult<Self> {
        let owned = options.profile.as_ref().map(dingtalk_cache_path_profile);
        let cache = owned.clone().unwrap_or_else(|| dingtalk_cache_path(None));
        let platform = host_platform_key();
        let (directory, selected_archive) = if let Some(bin_dir) = &options.bin_dir {
            let directory = bin_dir.clone();
            if !is_executable(&directory.join(host_executable_file_name())) {
                return Err(error(not_executable(bin_dir)));
            }
            (directory, None)
        } else {
            let Some(selected) = release.archives.get(&platform) else {
                return Err(error(format!(
                    "dingtalk: dws {} has no release archive for {platform}; set binDir",
                    release.version
                )));
            };
            (
                cache.join(format!("dws-{}-{platform}", release.version)),
                Some(selected.clone()),
            )
        };
        let guides = if let Some(skills_dir) = &options.skills_dir {
            let resolved = resolve_path(skills_dir);
            if !resolved.is_dir() {
                return Err(error(not_skills_dir(skills_dir)));
            }
            resolved
        } else {
            cache.join(format!("dws-skills-{}", release.version))
        };
        let digest = skill_digest(SKILL_ENTRY.as_bytes(), &guides);
        let skill_root = cache.join(format!("skill-{digest}"));
        let this = Self {
            directory,
            skill_root,
            guides,
            owned,
            archive: selected_archive,
            options,
            logger,
            release,
            pruned: Arc::new(AtomicBool::new(false)),
        };
        if this.guides.exists() {
            this.assemble()?;
        }
        Ok(this)
    }

    /// Whether `directory` holds an executable dws, upstream skills exist, and
    /// the skill root is published.
    pub fn installed(&self) -> bool {
        self.executable() && self.guides.exists() && self.published()
    }

    fn prune_state(&self) -> PruneState {
        PruneState {
            owned: self.owned.clone(),
            directory: self.directory.clone(),
            guides: self.guides.clone(),
            skill_root: self.skill_root.clone(),
            logger: Arc::clone(&self.logger),
            pruned: Arc::clone(&self.pruned),
        }
    }

    /// Start pruning without waiting for it, matching the TypeScript
    /// fire-and-forget `void release.prune()` call sites.
    pub fn prune_in_background(&self) {
        let prune = self.prune_state();
        std::thread::spawn(move || {
            prune.prune();
        });
    }

    /// Download and publish missing pieces, then publish the skill root.
    pub async fn install(&self, signal: &dyn DingtalkAbortSignal) -> ReleaseResult<()> {
        if let Err(failure) = self.prepare(signal).await {
            if !signal.aborted() {
                self.logger.warn(
                    "dingtalk: could not install dws and its skills",
                    Some(&failure.message),
                );
            }
            return Err(failure);
        }
        // Match `void this.prune()`: pruning starts in the background and its
        // completion never delays or fails the installation operation.
        self.prune_in_background();
        Ok(())
    }

    /// Delete published entries this release does not use from a profile-owned
    /// cache directory, once, after this release is installed.
    pub async fn prune(&self) {
        self.prune_state().prune()
    }

    async fn prepare(&self, signal: &dyn DingtalkAbortSignal) -> ReleaseResult<()> {
        if signal.aborted() {
            return Err(error(signal.abort_message()));
        }
        if !self.executable() {
            let Some(archive) = &self.archive else {
                return Err(error(not_executable(&self.directory)));
            };
            let data = self.download(archive, signal).await?;
            self.publish_archive(
                &self.directory,
                PublishPayload::Executable {
                    archive_name: archive.name.clone(),
                    data,
                },
                signal,
            )?;
            if !self.executable() {
                return Err(error(format!(
                    "dingtalk: {} holds no executable {}",
                    archive.name,
                    host_executable_file_name()
                )));
            }
        }
        if !self.guides.exists() {
            if let Some(skills_dir) = &self.options.skills_dir {
                return Err(error(not_skills_dir(skills_dir)));
            }
            let data = self.download(&self.release.skills, signal).await?;
            self.publish_archive(&self.guides, PublishPayload::Skills { data }, signal)?;
        }
        self.assemble()
    }

    fn executable(&self) -> bool {
        is_executable(&self.directory.join(host_executable_file_name()))
    }

    fn published(&self) -> bool {
        self.skill_root.join("dingtalk").join("SKILL.md").exists()
    }

    fn publish_archive(
        &self,
        directory: &Path,
        payload: PublishPayload,
        signal: &dyn DingtalkAbortSignal,
    ) -> ReleaseResult<()> {
        let parent = directory.parent().unwrap_or_else(|| Path::new("."));
        let basename = directory
            .file_name()
            .map(|x| x.to_string_lossy())
            .unwrap_or_default();
        let staging = parent.join(format!(".{basename}-{}", Uuid::new_v4()));
        let into = staging.join("out");
        fs::create_dir_all(&into).map_err(|e| io_error("create", &into, e))?;
        let payload_is_executable = matches!(&payload, PublishPayload::Executable { .. });
        let result = (|| {
            match payload {
                PublishPayload::Executable { archive_name, data } => {
                    if archive_name.ends_with(".zip") {
                        unpack_executable(&data, &into)?;
                    } else {
                        unpack_tar_gz(&data, &into)?;
                    }
                }
                PublishPayload::Skills { data } => unpack_skills(&data, &into)?,
            }
            if signal.aborted() {
                return Err(error(signal.abort_message()));
            }
            let present = if payload_is_executable {
                self.executable()
            } else {
                self.guides.exists()
            };
            if !present {
                if directory.exists() {
                    remove_force(directory).map_err(|e| io_error("remove", directory, e))?;
                }
                if let Err(failure) = fs::rename(&into, directory) {
                    let present = if payload_is_executable {
                        self.executable()
                    } else {
                        self.guides.exists()
                    };
                    if !present {
                        return Err(io_error("rename", directory, failure));
                    }
                }
            }
            Ok(())
        })();
        let cleanup = remove_force(&staging);
        match (result, cleanup) {
            (Err(failure), _) => Err(failure),
            (Ok(()), Err(failure)) => Err(io_error("remove", &staging, failure)),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    /// Publish the skill root synchronously enough that constructor-time roots
    /// are visible before the first skill catalog.
    fn assemble(&self) -> ReleaseResult<()> {
        if self.published() {
            return Ok(());
        }
        let parent = self.skill_root.parent().unwrap_or_else(|| Path::new("."));
        let basename = self
            .skill_root
            .file_name()
            .map(|x| x.to_string_lossy())
            .unwrap_or_default();
        let staging = parent.join(format!(".{basename}-{}", Uuid::new_v4()));
        let skill = staging.join("dingtalk");
        fs::create_dir_all(&skill).map_err(|e| io_error("create", &skill, e))?;
        let result = (|| {
            fs::write(skill.join("SKILL.md"), SKILL_ENTRY)
                .map_err(|e| io_error("write", &skill.join("SKILL.md"), e))?;
            symlink_guides(&self.guides, &skill.join("guides"))
                .map_err(|e| io_error("symlink", &skill.join("guides"), e))?;
            if self.skill_root.exists() {
                remove_force(&self.skill_root)
                    .map_err(|e| io_error("remove", &self.skill_root, e))?;
            }
            if let Err(failure) = fs::rename(&staging, &self.skill_root) {
                if !self.published() {
                    return Err(io_error("rename", &self.skill_root, failure));
                }
            }
            Ok(())
        })();
        let cleanup = remove_force(&staging);
        match (result, cleanup) {
            (Err(failure), _) => Err(failure),
            (Ok(()), Err(failure)) => Err(io_error("remove", &staging, failure)),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    async fn download(
        &self,
        archive: &DwsArchive,
        signal: &dyn DingtalkAbortSignal,
    ) -> ReleaseResult<Vec<u8>> {
        let mut failure = String::new();
        for base in &self.options.release_urls {
            let url = format!(
                "{}/v{}/{}",
                base.trim_end_matches('/'),
                self.release.version,
                archive.name
            );
            match self.fetch_archive(&url, archive, signal).await {
                Ok(data) => return Ok(data),
                Err(fetched) => {
                    if signal.aborted() {
                        return Err(error(signal.abort_message()));
                    }
                    failure = fetched;
                    let origin = url::Url::parse(&url)
                        .map(|parsed| parsed.origin().ascii_serialization())
                        .unwrap_or_else(|_| url.clone());
                    self.logger.warn(
                        &format!(
                            "dingtalk: downloading {} from {origin} failed",
                            archive.name
                        ),
                        Some(&failure),
                    );
                }
            }
        }
        let mut failure_error = error(format!(
            "dingtalk: could not download {} of dws {} from any release URL",
            archive.name, self.release.version
        ));
        if !failure.is_empty() {
            failure_error.cause = Some(failure);
        }
        Err(failure_error)
    }

    async fn fetch_archive(
        &self,
        url: &str,
        archive: &DwsArchive,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<Vec<u8>, String> {
        if signal.aborted() {
            return Err("operation aborted".into());
        }
        let client = reqwest::Client::new();
        let started = std::time::Instant::now();
        let timeout = Duration::from_millis(self.options.release_timeout_ms);
        let request = client.get(url);
        let response = match with_abort_timeout(
            request.send(),
            signal,
            timeout,
            &format!("{url} did not deliver within the release timeout"),
        )
        .await
        {
            Ok(response) => response,
            Err(error) => return Err(error),
        };
        if signal.aborted() {
            return Err("operation aborted".into());
        }
        let length = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let expected_length = archive.bytes.to_string();
        if !response.status().is_success() || length.as_deref() != Some(expected_length.as_str()) {
            return Err(format!(
                "{url} returned HTTP {} with {} content length",
                response.status().as_u16(),
                length.as_deref().unwrap_or("no")
            ));
        }
        let data = match with_abort_timeout(
            response.bytes(),
            signal,
            timeout.saturating_sub(started.elapsed()),
            &format!("{url} did not deliver within the release timeout"),
        )
        .await
        {
            Ok(data) => data,
            Err(error) => return Err(error),
        };
        if signal.aborted() {
            return Err("operation aborted".into());
        }
        if sha256_hex(&data) != archive.sha256 {
            return Err(format!(
                "{url} does not match the pinned {} of dws {}",
                archive.name, self.release.version
            ));
        }
        Ok(data.to_vec())
    }
}

#[async_trait]
impl DingtalkRelease for DwsRelease {
    fn installed(&self) -> bool {
        DwsRelease::installed(self)
    }

    async fn install(&self, signal: &dyn DingtalkAbortSignal) -> Result<(), String> {
        DwsRelease::install(self, signal)
            .await
            .map_err(|failure| failure.message)
    }
}

fn normalize_absolute(path: &Path) -> PathBuf {
    resolve_path(path)
}

enum PublishPayload {
    Executable { archive_name: String, data: Vec<u8> },
    Skills { data: Vec<u8> },
}

/// Write the executable at the root of a zip release archive, the Windows form.
pub fn unpack_executable(data: &[u8], into: &Path) -> ReleaseResult<()> {
    let archive = ZipMemoryArchive::open(data).map_err(error)?;
    let file = host_executable_file_name();
    if let Some(content) = archive.read(&file).map_err(error)? {
        let target = into.join(&file);
        fs::write(&target, content).map_err(|e| io_error("write", &target, e))?;
        make_executable(&target).map_err(|e| io_error("chmod", &target, e))?;
    }
    Ok(())
}

/// Write the multi-mode skills of `dws-skills.zip` and its root LICENSE and
/// NOTICE into `into`.
pub fn unpack_skills(data: &[u8], into: &Path) -> ReleaseResult<()> {
    let archive = ZipMemoryArchive::open(data).map_err(error)?;
    for entry in archive.entries() {
        let name = &entry.name;
        let multi_file = name.starts_with("multi/")
            && name.len() > "multi/".len()
            // JavaScript regex `.` excludes line terminators.
            && !name.chars().any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'));
        if !multi_file && name != "LICENSE" && name != "NOTICE" {
            continue;
        }
        if name.ends_with('/') {
            continue;
        }
        let stripped = name.strip_prefix("multi/").unwrap_or(name);
        let segments: Vec<&str> = stripped.split('/').collect();
        if segments.iter().any(|segment| {
            segment.is_empty() || *segment == "." || *segment == ".." || segment.contains('\\')
        }) {
            return Err(error(format!(
                "dingtalk: dws-skills.zip holds the unsafe path {name}"
            )));
        }
        let mut file = into.to_path_buf();
        for segment in segments {
            file.push(segment);
        }
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|e| io_error("create", parent, e))?;
        }
        let Some(content) = archive.read(name).map_err(error)? else {
            continue;
        };
        fs::write(&file, content).map_err(|e| io_error("write", &file, e))?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct ZipEntryInfo {
    name: String,
    compressed_size: usize,
    size: usize,
    compression: u16,
    local_header_offset: usize,
}

struct ZipMemoryArchive<'a> {
    bytes: &'a [u8],
    entries: Vec<ZipEntryInfo>,
}

fn u16le(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
fn u32le(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

impl<'a> ZipMemoryArchive<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < 22 {
            return Err("dingtalk: release zip is unreadable".into());
        }
        let search_start = bytes.len().saturating_sub(22 + 65_535);
        let mut eocd = None;
        for offset in (search_start..=bytes.len() - 22).rev() {
            if bytes.get(offset..offset + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]) {
                eocd = Some(offset);
                break;
            }
        }
        let eocd = eocd.ok_or_else(|| "dingtalk: release zip is unreadable".to_string())?;
        let count = u16le(bytes, eocd + 10).ok_or("dingtalk: release zip is unreadable")? as usize;
        let mut cursor =
            u32le(bytes, eocd + 16).ok_or("dingtalk: release zip is unreadable")? as usize;
        let mut entries = vec![];
        for _ in 0..count {
            if bytes.get(cursor..cursor + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
                return Err("dingtalk: release zip is unreadable".into());
            }
            let compression =
                u16le(bytes, cursor + 10).ok_or("dingtalk: release zip is unreadable")?;
            let compressed_size =
                u32le(bytes, cursor + 20).ok_or("dingtalk: release zip is unreadable")? as usize;
            let size =
                u32le(bytes, cursor + 24).ok_or("dingtalk: release zip is unreadable")? as usize;
            let name_len =
                u16le(bytes, cursor + 28).ok_or("dingtalk: release zip is unreadable")? as usize;
            let extra_len =
                u16le(bytes, cursor + 30).ok_or("dingtalk: release zip is unreadable")? as usize;
            let comment_len =
                u16le(bytes, cursor + 32).ok_or("dingtalk: release zip is unreadable")? as usize;
            let local_header_offset =
                u32le(bytes, cursor + 42).ok_or("dingtalk: release zip is unreadable")? as usize;
            let name_start = cursor + 46;
            let name_end = name_start
                .checked_add(name_len)
                .ok_or("dingtalk: release zip is unreadable")?;
            let name = String::from_utf8_lossy(
                bytes
                    .get(name_start..name_end)
                    .ok_or("dingtalk: release zip is unreadable")?,
            )
            .into_owned();
            entries.push(ZipEntryInfo {
                name,
                compressed_size,
                size,
                compression,
                local_header_offset,
            });
            cursor = name_end
                .checked_add(extra_len)
                .and_then(|x| x.checked_add(comment_len))
                .ok_or("dingtalk: release zip is unreadable")?;
        }
        Ok(Self { bytes, entries })
    }

    fn entries(&self) -> &[ZipEntryInfo] {
        &self.entries
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = self.entries.iter().rev().find(|entry| entry.name == name) else {
            return Ok(None);
        };
        let offset = entry.local_header_offset;
        if self.bytes.get(offset..offset + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(format!("dingtalk: release zip entry {name} is damaged"));
        }
        let name_len = u16le(self.bytes, offset + 26).unwrap_or(0) as usize;
        let extra_len = u16le(self.bytes, offset + 28).unwrap_or(0) as usize;
        let data_start = offset
            .checked_add(30)
            .and_then(|x| x.checked_add(name_len))
            .and_then(|x| x.checked_add(extra_len))
            .ok_or_else(|| format!("dingtalk: release zip entry {name} is damaged"))?;
        let data_end = data_start
            .checked_add(entry.compressed_size)
            .ok_or_else(|| format!("dingtalk: release zip entry {name} is damaged"))?;
        let compressed = self
            .bytes
            .get(data_start..data_end)
            .ok_or_else(|| format!("dingtalk: release zip entry {name} is damaged"))?;
        let data = match entry.compression {
            0 => compressed.to_vec(),
            8 => {
                let mut out = vec![];
                DeflateDecoder::new(compressed)
                    .read_to_end(&mut out)
                    .map_err(|e| {
                        format!("dingtalk: release zip entry {name} cannot be inflated: {e}")
                    })?;
                out
            }
            method => {
                return Err(format!(
                    "dingtalk: release zip entry {name} uses unsupported compression method {method}"
                ));
            }
        };
        if data.len() != entry.size {
            return Err(format!(
                "dingtalk: release zip entry {name} does not match its declared size"
            ));
        }
        Ok(Some(data))
    }
}

const TAR_BLOCK: usize = 512;

fn tar_field(header: &[u8], offset: usize, length: usize) -> String {
    let end = header[offset..offset + length]
        .iter()
        .position(|byte| *byte == 0)
        .map_or(offset + length, |at| offset + at);
    String::from_utf8_lossy(&header[offset..end]).into_owned()
}

fn validate_archive_relative_path(name: &str) -> ReleaseResult<()> {
    if name.starts_with('/')
        || name.starts_with('\\')
        || name.split('/').any(|segment| {
            segment.is_empty() || segment == "." || segment == ".." || segment.contains('\\')
        })
    {
        return Err(error(format!(
            "dingtalk: release archive holds the unsafe path {name}"
        )));
    }
    Ok(())
}

/// Extract a gzip-compressed ustar archive into `into`, preserving executable
/// permission bits for regular files. Unsupported entry kinds fail loudly.
pub fn unpack_tar_gz(data: &[u8], into: &Path) -> ReleaseResult<()> {
    let mut archive = vec![];
    GzDecoder::new(data)
        .read_to_end(&mut archive)
        .map_err(|e| {
            error(format!(
                "dingtalk: executable archive cannot be inflated: {e}"
            ))
        })?;
    let mut offset = 0usize;
    while offset + TAR_BLOCK <= archive.len() {
        let header = &archive[offset..offset + TAR_BLOCK];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let short = tar_field(header, 0, 100);
        let prefix = tar_field(header, 345, 155);
        let name = if prefix.is_empty() {
            short
        } else {
            format!("{prefix}/{short}")
        };
        let size_text = tar_field(header, 124, 12);
        let size =
            u64::from_str_radix(size_text.trim().trim_end_matches('\0'), 8).unwrap_or(0) as usize;
        let mode_text = tar_field(header, 100, 8);
        let mode =
            u32::from_str_radix(mode_text.trim().trim_end_matches('\0'), 8).unwrap_or(0) & 0o777;
        let typeflag = header[156];
        let directory = typeflag == b'5' || name.ends_with('/');
        if typeflag != b'0' && typeflag != 0 && typeflag != b'5' {
            return Err(error(format!(
                "dingtalk: executable archive holds unsupported entry type {} for {name}",
                typeflag as char
            )));
        }
        let normalized = name.trim_end_matches('/');
        if !normalized.is_empty() {
            validate_archive_relative_path(normalized)?;
        }
        let target = into.join(normalized);
        let data_start = offset + TAR_BLOCK;
        let data_end = data_start
            .checked_add(size)
            .filter(|end| *end <= archive.len())
            .ok_or_else(|| {
                error(format!(
                    "dingtalk: executable archive entry {name} is truncated"
                ))
            })?;
        if directory {
            fs::create_dir_all(&target).map_err(|e| io_error("create", &target, e))?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| io_error("create", parent, e))?;
            }
            fs::write(&target, &archive[data_start..data_end])
                .map_err(|e| io_error("write", &target, e))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut permissions = fs::metadata(&target)
                    .map_err(|e| io_error("stat", &target, e))?
                    .permissions();
                permissions.set_mode(mode);
                fs::set_permissions(&target, permissions)
                    .map_err(|e| io_error("chmod", &target, e))?;
            }
        }
        offset = data_start + size.div_ceil(TAR_BLOCK) * TAR_BLOCK;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_name_matches_platform() {
        assert_eq!(executable_file_name("win32"), "dws.exe");
        assert_eq!(executable_file_name("darwin"), "dws");
    }

    #[test]
    fn skill_digest_is_sixteen_hex_digits_and_target_sensitive() {
        let one = skill_digest(SKILL_ENTRY.as_bytes(), Path::new("/tmp/one"));
        let two = skill_digest(SKILL_ENTRY.as_bytes(), Path::new("/tmp/two"));
        assert_eq!(one.len(), 16);
        assert!(one.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(one, two);
    }
}

#[cfg(test)]
mod archive_tests;
