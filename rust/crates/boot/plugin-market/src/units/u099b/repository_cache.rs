//! Cached partial clones for Git market indexes and plugin detail documents.
//!
//! Ported from `packages/boot/plugin-market/src/repository-cache.ts`. Each repository is a bare
//! repository fetched with depth 1 and without file contents. Git downloads a file's contents when
//! it is read. No working tree is created, so no checkout filter, hook, LFS download, or symbolic
//! link takes effect. Once a read starts under the lock, failure or cancellation deletes the
//! repository, except when an individual file exceeds its read limit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use sha2::Digest;

use crate::units::u099b::detail::{DetailFailure, FoundFile, readme_name};

/// Limits, location, and transports of the clone cache.
#[derive(Debug, Clone)]
pub struct RepositoryCacheOptions {
    /// Directory holding bare repositories keyed by repository URL and read policy.
    pub dir: PathBuf,
    /// Largest amount one command adds to a repository.
    pub max_repository_bytes: u64,
    /// Largest total size; least recently used repositories are deleted after a fetch until the cache fits.
    pub max_cache_bytes: u64,
    /// Deadline of one Git command and of one anonymous accessibility check.
    pub timeout_ms: u64,
    /// How long a detail repository's default-branch commit and anonymous accessibility are reused.
    pub ttl_ms: u64,
    /// Transports allowed for detail reads. Index reads allow HTTPS and SSH.
    pub transports: Vec<String>,
    /// Interval between size checks of a repository while Git fetches into it.
    pub size_poll_ms: u64,
}

/// Output that names a connection failure or a timeout rather than a refusal by the server.
static NETWORK_FAILURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)Could not resolve host|Failed to connect|Connection (?:refused|reset)|timed out|Network is unreachable|SSL|TLS").unwrap()
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Policy {
    Detail,
    Index,
}

/// A git ref target.
#[derive(Debug, Clone, PartialEq)]
enum GitRef {
    Head,
    Branch(String),
    Commit(String),
}

/// One Git command's outcome.
#[derive(Debug)]
struct GitResult {
    stdout: Vec<u8>,
    failed: bool,
    /// The output exceeded the command's buffer.
    overflowed: bool,
    /// How the command ended, followed by its error output.
    diagnostic: String,
}

/// The failure of a Git command that contacts the remote.
fn remote_failure_of(result: &GitResult, label: &str) -> DetailFailure {
    let reason = if NETWORK_FAILURE.is_match(&result.diagnostic) {
        "network"
    } else {
        "denied"
    };
    DetailFailure::new(reason, format!("{label}: {}", result.diagnostic))
}

/// The SSH form of an http(s) repository URL: `ssh://git@<host>/<path>` on SSH's default port.
pub fn ssh_url_of(url: &str) -> Option<String> {
    static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?:").unwrap());
    if !HTTP.is_match(url) {
        return None;
    }
    let parsed = url::Url::parse(url).ok()?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.query().is_some() {
        return None;
    }
    Some(format!("ssh://git@{}{}", parsed.host_str()?, parsed.path()))
}

/// A value reused until it expires.
struct Expiring<T> {
    value: T,
    expires_at: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Total size of regular files below a directory.
async fn size_of(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries = match dsh_prelude::tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let kind = match entry.file_type().await {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                if let Ok(meta) = entry.metadata().await {
                    total += meta.len();
                }
            }
        }
    }
    total
}

/// Staging directories that an initialization in progress owns.
const STAGING_PREFIX: &str = ".init-";

/// The environment of every Git command: the scrubbed parent environment without Git overrides
/// such as `GIT_DIR`, without prompts or LFS downloads.
fn git_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| {
            !name.starts_with("GIT_") || name == "GIT_SSH" || name == "GIT_SSH_COMMAND"
        })
        .collect();
    // A user's own ssh program keeps precedence; the default only keeps ssh from waiting for a prompt.
    if !std::env::var_os("GIT_SSH").is_some_and(|v| !v.is_empty())
        && !env.iter().any(|(name, _)| name == "GIT_SSH_COMMAND")
    {
        if !env
            .iter()
            .any(|(name, _)| name == "GIT_SSH" || name == "GIT_SSH_COMMAND")
        {
            env.push(("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()));
        }
    }
    for (key, value) in [
        ("LC_ALL", "C"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", ""),
        ("SSH_ASKPASS", ""),
        ("SSH_ASKPASS_REQUIRE", "never"),
        ("GCM_INTERACTIVE", "never"),
        ("GIT_LFS_SKIP_SMUDGE", "1"),
        ("GIT_LITERAL_PATHSPECS", "1"),
    ] {
        env.retain(|(name, _)| name != key);
        env.push((key.into(), value.into()));
    }
    env
}

/// An in-process async mutex per repository directory plus a best-effort lock directory on disk,
/// so operations do not interleave within this process and other cooperating processes wait.
struct RepositoryLocks {
    locks: HashMap<PathBuf, std::sync::Arc<dsh_prelude::tokio::sync::Mutex<()>>>,
}

impl RepositoryLocks {
    fn new() -> Self {
        Self {
            locks: HashMap::new(),
        }
    }

    fn lock_for(&mut self, dir: &Path) -> std::sync::Arc<dsh_prelude::tokio::sync::Mutex<()>> {
        self.locks
            .entry(dir.to_path_buf())
            .or_insert_with(|| std::sync::Arc::new(dsh_prelude::tokio::sync::Mutex::new(())))
            .clone()
    }
}

/// Partial clones of index and detail repositories under one size budget, owned by one service.
pub struct RepositoryCache {
    options: RepositoryCacheOptions,
    locks: std::sync::Mutex<RepositoryLocks>,
    heads: std::sync::Mutex<HashMap<String, Expiring<String>>>,
    git_starts: dsh_prelude::tokio::sync::Mutex<bool>,
    visibility: std::sync::Mutex<HashMap<String, Expiring<bool>>>,
}

struct CachedRepository {
    dir: PathBuf,
    url: String,
    policy: Policy,
}

impl RepositoryCache {
    /// One cache with its options.
    pub fn new(options: RepositoryCacheOptions) -> Self {
        Self {
            options,
            locks: std::sync::Mutex::new(RepositoryLocks::new()),
            heads: std::sync::Mutex::new(HashMap::new()),
            git_starts: dsh_prelude::tokio::sync::Mutex::new(false),
            visibility: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Whether a repository's smart HTTP endpoint answers without credentials.
    ///
    /// The answer is reused for `ttlMs`.
    pub async fn is_public(&self, url: &str) -> Result<bool, DetailFailure> {
        let now = now_ms();
        if let Some(cached) = self.visibility.lock().unwrap().get(url) {
            if cached.expires_at > now {
                return Ok(cached.value);
            }
        }
        let value = self.check_public(url).await?;
        self.visibility.lock().unwrap().insert(
            url.to_string(),
            Expiring {
                value,
                expires_at: now_ms() + self.options.ttl_ms,
            },
        );
        Ok(value)
    }

    async fn check_public(&self, url: &str) -> Result<bool, DetailFailure> {
        let endpoint = format!("{url}/info/refs?service=git-upload-pack");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(self.options.timeout_ms))
            .build()
            .map_err(|error| {
                DetailFailure::new("network", format!("Could not reach {endpoint}: {error}"))
            })?;
        let response = client.get(&endpoint).send().await.map_err(|error| {
            DetailFailure::new("network", format!("Could not reach {endpoint}: {error}"))
        })?;
        let status = response.status().as_u16();
        drop(response);
        let ok = (200..300).contains(&status);
        if !ok && status != 401 && status != 403 && status != 404 && !(300..400).contains(&status) {
            return Err(DetailFailure::new(
                "network",
                format!("{endpoint} answered HTTP {status}"),
            ));
        }
        Ok(ok)
    }

    /// Read one regular file of a repository.
    pub async fn read(
        &self,
        url: &str,
        commit: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, DetailFailure> {
        let target = match commit {
            None => GitRef::Head,
            Some(id) => GitRef::Commit(id.to_string()),
        };
        self.read_file(url, Policy::Detail, target, path, max_bytes)
            .await
    }

    /// Read an index file from a clone isolated from detail reads.
    pub async fn read_index(
        &self,
        url: &str,
        ref_: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, DetailFailure> {
        static COMMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").unwrap());
        let target = match ref_ {
            None => GitRef::Head,
            Some(reference) if COMMIT.is_match(reference) => GitRef::Commit(reference.to_string()),
            Some(reference) => GitRef::Branch(reference.to_string()),
        };
        self.read_file(url, Policy::Index, target, path, max_bytes)
            .await
    }

    async fn read_file(
        &self,
        url: &str,
        policy: Policy,
        target: GitRef,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, DetailFailure> {
        use dsh_prelude::futures::FutureExt;
        self.locked(url, policy, move |cache, repository| {
            async move {
                let resolved = cache.commit(&repository, &target).await?;
                let files = cache.files(&repository, &resolved, Some(path)).await?;
                match files.get(path) {
                    None => Ok(None),
                    Some(blob) => cache
                        .blob(&repository, blob, path, max_bytes)
                        .await
                        .map(Some),
                }
            }
            .boxed()
        })
        .await
    }

    /// Read the README of a repository directory.
    pub async fn readme(
        &self,
        url: &str,
        commit: Option<&str>,
        dir: &str,
        max_bytes: u64,
    ) -> Result<Option<FoundFile>, DetailFailure> {
        let dir = dir.to_string();
        use dsh_prelude::futures::FutureExt;
        self.locked(url, Policy::Detail, move |cache, repository| {
            let dir = dir.clone();
            async move {
                let target = match commit {
                    None => GitRef::Head,
                    Some(id) => GitRef::Commit(id.to_string()),
                };
                let resolved = cache.commit(&repository, &target).await?;
                let prefix = if dir.is_empty() {
                    String::new()
                } else {
                    format!("{dir}/")
                };
                let files = cache
                    .files(
                        &repository,
                        &resolved,
                        if dir.is_empty() { None } else { Some(&prefix) },
                    )
                    .await?;
                let names: Vec<String> = files
                    .keys()
                    .map(|path| path[prefix.len()..].to_string())
                    .collect();
                let Some(name) = readme_name(&names) else {
                    return Ok(None);
                };
                let path = format!("{prefix}{name}");
                let blob = files[&path].clone();
                let bytes = cache.blob(&repository, &blob, &path, max_bytes).await?;
                Ok(Some(FoundFile { path, bytes }))
            }
            .boxed()
        })
        .await
    }

    /// Serialize operations on one repository; delete it when a read holding the lock fails for
    /// any reason but a file over its read's size.
    async fn locked<'a, T, F>(
        &'a self,
        url: &str,
        policy: Policy,
        operation: F,
    ) -> Result<T, DetailFailure>
    where
        F: FnOnce(
            &'a RepositoryCache,
            CachedRepository,
        ) -> dsh_prelude::futures::future::BoxFuture<'a, Result<T, DetailFailure>>,
    {
        let key = if policy == Policy::Detail {
            url.to_string()
        } else {
            format!("index\0{url}")
        };
        let digest = sha2::Sha256::digest(key.as_bytes());
        let dir = self.options.dir.join(&hex::encode(digest)[..24]);
        let lock = self.locks.lock().unwrap().lock_for(&dir);
        let _guard = lock.lock().await;
        let repository = CachedRepository {
            dir: dir.clone(),
            url: url.to_string(),
            policy,
        };
        match operation(self, repository).await {
            Ok(value) => Ok(value),
            Err(error) => {
                // A file over its read limit keeps the clone; every other failure deletes it.
                if !error.file_too_large {
                    let _ = dsh_prelude::tokio::fs::remove_dir_all(&dir).await;
                }
                Err(error)
            }
        }
    }

    /// Resolve and record a commit before reads that could download missing objects.
    async fn commit(
        &self,
        repository: &CachedRepository,
        target: &GitRef,
    ) -> Result<String, DetailFailure> {
        {
            let mut started = self.git_starts.lock().await;
            if !*started {
                // `git version <release>` is one short line.
                self.run(repository, &["--version"], Some(1024))
                    .await
                    .map_err(|error| {
                        DetailFailure::new("git-unavailable", error.message.clone())
                    })?;
                *started = true;
            }
        }
        if !repository.dir.exists() {
            // A repository appears complete or not at all: it is initialized beside its final name, then renamed.
            dsh_prelude::tokio::fs::create_dir_all(&self.options.dir)
                .await
                .map_err(|error| {
                    DetailFailure::new("git-unavailable", format!("git init: {error}"))
                })?;
            let staging = self.options.dir.join(format!(
                "{STAGING_PREFIX}{}",
                dsh_prelude::uuid::Uuid::new_v4().simple()
            ));
            let staging_repository = CachedRepository {
                dir: staging.clone(),
                url: repository.url.clone(),
                policy: repository.policy,
            };
            let init = async {
                self.run(
                    &staging_repository,
                    &["init", "--quiet", "--bare", "--template="],
                    None,
                )
                .await?;
                for (key, value) in [
                    ("remote.origin.url", repository.url.as_str()),
                    ("remote.origin.promisor", "true"),
                    ("remote.origin.partialclonefilter", "blob:none"),
                ] {
                    self.run(&staging_repository, &["config", key, value], None)
                        .await?;
                }
                Ok::<(), DetailFailure>(())
            };
            let outcome = init.await;
            if outcome.is_ok() {
                let _ = dsh_prelude::tokio::fs::rename(&staging, &repository.dir).await;
            }
            let _ = dsh_prelude::tokio::fs::remove_dir_all(&staging).await;
            outcome?;
        }
        // Touch the repository for LRU eviction.
        let now = filetime_now();
        set_mtime(&repository.dir, now).await;
        let detail_head = repository.policy == Policy::Detail && matches!(target, GitRef::Head);
        let cached_head = if detail_head {
            self.heads
                .lock()
                .unwrap()
                .get(&repository.url)
                .filter(|head| head.expires_at > now_ms())
                .map(|head| head.value.clone())
        } else {
            None
        };
        let known = match target {
            GitRef::Commit(id) => Some(id.clone()),
            _ => cached_head,
        };
        if let Some(known) = &known {
            let check = self
                .git(
                    repository,
                    &[
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/dsh/{known}"),
                    ],
                    None,
                )
                .await?;
            if !check.failed {
                return Ok(known.clone());
            }
        }
        let fetch_target = match target {
            GitRef::Branch(name) => format!("refs/heads/{name}"),
            GitRef::Commit(id) => id.clone(),
            GitRef::Head => "HEAD".to_string(),
        };
        self.fetch(repository, &fetch_target).await?;
        let fetched = match target {
            GitRef::Commit(id) => id.clone(),
            _ => {
                let output = self
                    .run(repository, &["rev-parse", "FETCH_HEAD"], None)
                    .await?;
                String::from_utf8_lossy(&output).trim().to_string()
            }
        };
        self.run(
            repository,
            &["update-ref", &format!("refs/dsh/{fetched}"), &fetched],
            None,
        )
        .await?;
        if detail_head {
            self.heads.lock().unwrap().insert(
                repository.url.clone(),
                Expiring {
                    value: fetched.clone(),
                    expires_at: now_ms() + self.options.ttl_ms,
                },
            );
        }
        Ok(fetched)
    }

    /// Fetch one commit without file contents, retrying a refused HTTP(S) detail fetch over SSH.
    async fn fetch(
        &self,
        repository: &CachedRepository,
        target: &str,
    ) -> Result<(), DetailFailure> {
        let args = [
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "--filter=blob:none",
            "--no-tags",
            "--",
            "origin",
            target,
        ];
        let remote_output = self
            .run(
                repository,
                &["config", "remote.origin.url"],
                Some(64 * 1024),
            )
            .await?;
        let remote = String::from_utf8_lossy(&remote_output).trim().to_string();
        let label = format!("{remote}: git fetch");
        match self.watched(repository, &args, &label, None).await {
            Ok(_) => {}
            Err(error) => {
                if repository.policy == Policy::Index {
                    return Err(error);
                }
                let Some(ssh) = ssh_url_of(&remote) else {
                    return Err(error);
                };
                if error.reason != "denied" {
                    return Err(error);
                }
                self.run(repository, &["config", "remote.origin.url", &ssh], None)
                    .await?;
                let ssh_label = format!("{ssh}: git fetch");
                if let Err(ssh_error) = self.watched(repository, &args, &ssh_label, None).await {
                    if ssh_error.reason != "too-large" {
                        return Err(DetailFailure::new(
                            if ssh_error.reason == "network" {
                                "network"
                            } else {
                                "denied"
                            },
                            format!("{}\n{}", error.message, ssh_error.message),
                        ));
                    }
                    return Err(ssh_error);
                }
            }
        }
        self.evict(&repository.dir).await;
        Ok(())
    }

    /// Run a Git command that may download objects, stopping it when the repository grows past its
    /// limit during or by the command; the caller's lock then deletes the repository.
    async fn watched(
        &self,
        repository: &CachedRepository,
        args: &[&str],
        label: &str,
        max_buffer: Option<u64>,
    ) -> Result<GitResult, DetailFailure> {
        let limit = self.options.max_repository_bytes;
        // The limit applies to what one command adds, so a clone that earlier reads filled stays usable.
        let before = size_of(&repository.dir).await;
        let oversized = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let result = self
            .git_watched(
                repository,
                args,
                max_buffer,
                before,
                limit,
                oversized.clone(),
            )
            .await?;
        if oversized.load(std::sync::atomic::Ordering::SeqCst)
            || (!result.failed && size_of(&repository.dir).await.saturating_sub(before) > limit)
        {
            return Err(DetailFailure::new(
                "too-large",
                format!("{}: one fetch adds more than {limit} bytes", repository.url),
            ));
        }
        if result.failed && !result.overflowed {
            return Err(remote_failure_of(&result, label));
        }
        Ok(result)
    }

    /// `git` with a size watch: while the command runs, the repository size is measured every
    /// `sizePollMs`; crossing the limit kills the command.
    async fn git_watched(
        &self,
        repository: &CachedRepository,
        args: &[&str],
        max_buffer: Option<u64>,
        before: u64,
        limit: u64,
        oversized: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<GitResult, DetailFailure> {
        let mut command = match self.git_command(repository, args) {
            Ok(command) => command,
            Err(failure) => return Err(failure),
        };
        let max = max_buffer.unwrap_or(self.options.max_repository_bytes) as usize;
        let mut child = command
            .spawn()
            .map_err(|error| DetailFailure::new("git-unavailable", format!("git: {error}")))?;
        use dsh_prelude::tokio::io::AsyncReadExt;
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let stdout_task = dsh_prelude::tokio::spawn(async move {
            let mut buffer = Vec::new();
            if let Some(mut pipe) = stdout_pipe.take() {
                let mut chunk = [0u8; 65536];
                loop {
                    match pipe.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if buffer.len() < max {
                                let take = (max - buffer.len()).min(n);
                                buffer.extend_from_slice(&chunk[..take]);
                            }
                        }
                    }
                }
            }
            buffer
        });
        let stderr_task = dsh_prelude::tokio::spawn(async move {
            let mut buffer = Vec::new();
            if let Some(mut pipe) = stderr_pipe.take() {
                let _ = pipe.read_to_end(&mut buffer).await;
            }
            buffer
        });
        let timeout = Duration::from_millis(self.options.timeout_ms);
        let deadline = dsh_prelude::tokio::time::Instant::now() + timeout;
        let poll = Duration::from_millis(self.options.size_poll_ms.max(20));
        let mut timed_out = false;
        loop {
            if size_of(&repository.dir).await.saturating_sub(before) > limit {
                oversized.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = child.kill().await;
                break;
            }
            match dsh_prelude::tokio::time::timeout_at(deadline, child.wait()).await {
                Err(_elapsed) => {
                    timed_out = true;
                    let _ = child.kill().await;
                    break;
                }
                Ok(Ok(_status)) => break,
                Ok(Err(_error)) => break,
            }
            let _ = &poll;
        }
        let status = match child.wait().await {
            Ok(status) => Some(status),
            Err(_) => None,
        };
        let stdout = stdout_task.await.unwrap_or_default();
        let stderr = stderr_task.await.unwrap_or_default();
        let overflowed = stdout.len() >= max;
        let stderr_text = String::from_utf8_lossy(&stderr).trim().to_string();
        let success = status.is_some_and(|status| status.success())
            && !timed_out
            && !oversized.load(std::sync::atomic::Ordering::SeqCst);
        let diagnostic = if timed_out {
            format!(
                "git {}: timed out after {}ms
{stderr_text}",
                args[0], self.options.timeout_ms
            )
        } else if success {
            stderr_text
        } else {
            format!(
                "git {} exited with {:?}
{}",
                args[0], status, stderr_text
            )
        };
        Ok(GitResult {
            stdout,
            failed: !success,
            overflowed,
            diagnostic,
        })
    }

    /// Delete least recently used repositories until the cache fits, `kept` last.
    async fn evict(&self, kept: &Path) {
        let mut entries: Vec<(PathBuf, u64, u64)> = Vec::new();
        let mut read_dir = match dsh_prelude::tokio::fs::read_dir(&self.options.dir).await {
            Ok(read_dir) => read_dir,
            Err(_) => return,
        };
        let now = now_ms();
        while let Ok(Some(entry)) = read_dir.next_entry().await {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = match entry.metadata().await {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            let used = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0);
            if name.starts_with(STAGING_PREFIX) {
                if now.saturating_sub(used) > self.options.timeout_ms {
                    let _ = dsh_prelude::tokio::fs::remove_dir_all(&path).await;
                }
                continue;
            }
            if !meta.is_dir() {
                continue;
            }
            entries.push((path.clone(), size_of(&path).await, used));
        }
        let mut total: u64 = entries.iter().map(|(_, size, _)| *size).sum();
        // The repository in use goes last: it is deleted only when it alone exceeds the cache.
        entries.sort_by(|a, b| {
            (a.0 == kept)
                .cmp(&(b.0 == kept))
                .then_with(|| a.2.cmp(&b.2))
        });
        for (path, size, _) in entries {
            if total <= self.options.max_cache_bytes {
                return;
            }
            let lock = self.locks.lock().unwrap().lock_for(&path);
            let path_owned = path.clone();
            dsh_prelude::tokio::spawn(async move {
                let _guard = lock.lock().await;
                let _ = dsh_prelude::tokio::fs::remove_dir_all(&path_owned).await;
            });
            total = total.saturating_sub(size);
        }
    }

    /// The regular files directly below a tree path, or the file at a path, with their blob ids.
    async fn files(
        &self,
        repository: &CachedRepository,
        commit: &str,
        path: Option<&str>,
    ) -> Result<HashMap<String, String>, DetailFailure> {
        let mut args = vec!["ls-tree", "-z", commit];
        if let Some(path) = path {
            args.push("--");
            args.push(path);
        }
        let output = self.run(repository, &args, None).await?;
        let listing = String::from_utf8_lossy(&output).to_string();
        let mut files = HashMap::new();
        static ENTRY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?s)^100(?:644|755) blob ([0-9a-f]+)\t(.+)$").unwrap());
        for line in listing.split('\0') {
            if let Some(captures) = ENTRY.captures(line) {
                files.insert(captures[2].to_string(), captures[1].to_string());
            }
        }
        Ok(files)
    }

    /// Read a blob, fetching its contents under the repository size limit when the clone does not hold them yet.
    async fn blob(
        &self,
        repository: &CachedRepository,
        blob: &str,
        path: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>, DetailFailure> {
        // The buffer stops Git once the contents pass `maxBytes`, so an oversized file never enters memory whole.
        let label = format!("git cat-file {path}");
        let result = self
            .watched(
                repository,
                &["cat-file", "blob", blob],
                &label,
                Some(max_bytes),
            )
            .await?;
        if result.overflowed || result.stdout.len() as u64 > max_bytes {
            return Err(DetailFailure::file_too_large(path, max_bytes));
        }
        // Reading a blob can download it, so the cache total is enforced after every read as after every fetch.
        self.evict(&repository.dir).await;
        Ok(result.stdout)
    }

    /// Run a Git command on local objects and return its output.
    async fn run(
        &self,
        repository: &CachedRepository,
        args: &[&str],
        max_buffer: Option<u64>,
    ) -> Result<Vec<u8>, DetailFailure> {
        let result = self.git(repository, args, max_buffer).await?;
        if result.failed {
            return Err(DetailFailure::new(
                "git-unavailable",
                format!("git {}: {}", args[0], result.diagnostic),
            ));
        }
        Ok(result.stdout)
    }

    /// Run Git with options that keep it from running repository-supplied programs and allow only
    /// the configured transports.
    /// Build the Git command with options that keep it from running repository-supplied programs
    /// and allow only the configured transports.
    fn git_command(
        &self,
        repository: &CachedRepository,
        args: &[&str],
    ) -> Result<dsh_prelude::tokio::process::Command, DetailFailure> {
        let mut command = dsh_prelude::tokio::process::Command::new("git");
        let mut env = git_env();
        // The allowlist also applies after Git rewrites the URL and to lazy object downloads.
        if repository.policy == Policy::Index {
            env.retain(|(name, _)| name != "GIT_ALLOW_PROTOCOL");
            env.push(("GIT_ALLOW_PROTOCOL".into(), "https:ssh".into()));
        }
        let mut safety: Vec<String> = vec![
            "core.askPass=".into(),
            "core.hooksPath=/dev/null".into(),
            "core.fsmonitor=false".into(),
            "submodule.recurse=false".into(),
            "gc.auto=0".into(),
            "maintenance.auto=false".into(),
            "protocol.allow=never".into(),
        ];
        for transport in &self.options.transports {
            safety.push(format!("protocol.{transport}.allow=always"));
        }
        if repository.policy == Policy::Index {
            safety.push("http.followRedirects=false".into());
        }
        for setting in &safety {
            command.arg("-c").arg(setting);
        }
        command.args(args);
        command.current_dir(&repository.dir);
        command.env_clear();
        command.envs(env);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        command.kill_on_drop(true);
        Ok(command)
    }

    /// Run one Git command to completion with its deadline.
    async fn git(
        &self,
        repository: &CachedRepository,
        args: &[&str],
        max_buffer: Option<u64>,
    ) -> Result<GitResult, DetailFailure> {
        let mut command = self.git_command(repository, args)?;
        let max = max_buffer.unwrap_or(self.options.max_repository_bytes) as usize;
        let spawned = command
            .spawn()
            .map_err(|error| DetailFailure::new("git-unavailable", format!("git: {error}")))?;
        let timeout = Duration::from_millis(self.options.timeout_ms);
        let outcome = dsh_prelude::tokio::time::timeout(timeout, spawned.wait_with_output()).await;
        match outcome {
            Err(_elapsed) => Ok(GitResult {
                stdout: Vec::new(),
                failed: true,
                overflowed: false,
                diagnostic: format!(
                    "git {}: timed out after {}ms",
                    args[0], self.options.timeout_ms
                ),
            }),
            Ok(Err(error)) => Err(DetailFailure::new(
                "git-unavailable",
                format!("git: {error}"),
            )),
            Ok(Ok(output)) => {
                let overflowed = output.stdout.len() >= max;
                let stdout = if output.stdout.len() > max {
                    output.stdout[..max].to_vec()
                } else {
                    output.stdout
                };
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let diagnostic = if output.status.success() {
                    stderr
                } else {
                    format!("git {} exited with {}\n{}", args[0], output.status, stderr)
                };
                Ok(GitResult {
                    stdout,
                    failed: !output.status.success(),
                    overflowed,
                    diagnostic,
                })
            }
        }
    }
}

/// Current time as a file mtime setter input.
fn filetime_now() -> std::time::SystemTime {
    std::time::SystemTime::now()
}

/// mtime update of a directory for LRU tracking, mirroring `utimes(dir, new Date(), new Date())`.
async fn set_mtime(dir: &Path, _time: std::time::SystemTime) {
    let now = std::time::SystemTime::now();
    let times = std::fs::FileTimes::new()
        .set_accessed(now)
        .set_modified(now);
    let _ = std::fs::set_times(dir, times);
}
