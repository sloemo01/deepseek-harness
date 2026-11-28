//! Network and Git object fetching. Package contents are read as data only;
//! neither npm lifecycle code nor Git checkout hooks/filters ever run.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use base64::Engine as _;
use dsh_prelude::{
    anyhow::{Context as _, Result, anyhow, bail},
    futures::StreamExt as _,
};
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;

use super::{
    files::{FileData, FileEntry, PackageFiles},
    packages::{Manifest, read_manifest},
};

/// Public npm registry whose package identity permits npm download statistics.
pub const PUBLIC_NPM_REGISTRY: &str = "https://registry.npmjs.org/";

/// Network limits for one source.
#[derive(Clone, Copy, Debug)]
pub struct FetchLimits {
    pub timeout_ms: u64,
    /// Largest npm tarball accepted, in bytes, both compressed and unpacked.
    pub max_tarball_bytes: usize,
}

/// Git transport names, such as `https`, `ssh`, or `file`.
pub type GitTransports = [String];

/// The default branch commit and release tags of a remote repository.
#[derive(Clone, Debug)]
pub struct RemoteRefs {
    pub head: String,
    /// Commit of each tag by tag name; annotated tags are peeled.
    pub tags: BTreeMap<String, String>,
}

/// Hash a value into a short cache-path component.
pub fn cache_key(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))[..24].to_owned()
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("dsh-plugin-market-generator")
        .build()?)
}

/// Read the registry document of an npm package.
pub async fn npm_packument(registry: &str, name: &str, limits: FetchLimits) -> Result<Value> {
    let encoded = name.replace('/', "%2f");
    let url = format!("{}{}", registry, encoded);
    let response = client()?
        .get(&url)
        .timeout(Duration::from_millis(limits.timeout_ms))
        .send()
        .await?;
    if !response.status().is_success() {
        bail!(
            "{}: registry answered HTTP {}",
            name,
            response.status().as_u16()
        );
    }
    Ok(response.json().await?)
}

fn matches_integrity(bytes: &[u8], integrity: &str) -> bool {
    let mut usable = Vec::new();
    for token in integrity.trim().split_whitespace() {
        let Some((algorithm, digest)) = token.split_once('-') else {
            continue;
        };
        let actual = match algorithm {
            "sha1" => base64::engine::general_purpose::STANDARD.encode(Sha1::digest(bytes)),
            "sha256" => base64::engine::general_purpose::STANDARD.encode(Sha256::digest(bytes)),
            "sha384" => base64::engine::general_purpose::STANDARD.encode(Sha384::digest(bytes)),
            "sha512" => base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes)),
            _ => continue,
        };
        usable.push(actual == digest);
    }
    !usable.is_empty() && usable.into_iter().any(|matches| matches)
}

fn octal(field: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(field)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    if text.is_empty() {
        return Some(0);
    }
    usize::from_str_radix(text, 8).ok()
}

fn tar_name(header: &[u8], long_name: &mut Option<String>) -> Option<String> {
    if let Some(name) = long_name.take() {
        return Some(name);
    }
    let raw_name = &header[0..100];
    let end = raw_name
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(raw_name.len());
    let mut name = String::from_utf8_lossy(&raw_name[..end]).to_string();
    if header[156..157] != [0] && header[257..262] == *b"ustar" {
        let prefix_raw = &header[345..500];
        let end = prefix_raw
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(prefix_raw.len());
        if end > 0 {
            name = format!("{}/{name}", String::from_utf8_lossy(&prefix_raw[..end]));
        }
    }
    (!name.is_empty()).then_some(name)
}

fn parse_pax_name(data: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(data).ok()?;
    for record in text.split('\n') {
        if let Some((_, value)) = record.split_once(" path=") {
            return Some(value.trim_end_matches('\0').to_owned());
        }
        if let Some(value) = record.strip_prefix("path=") {
            return Some(value.trim_end_matches('\0').to_owned());
        }
    }
    None
}

/// Unpack regular files below the tarball's top directory, excluding
/// `node_modules`, into memory.
pub fn unpack(bytes: &[u8], label: &str, max_bytes: usize) -> Result<PackageFiles> {
    let compressed = bytes;
    let decoded;
    let tar: &[u8] = if compressed.starts_with(b"\x1f\x8b") {
        use std::io::Read as _;
        let mut output = Vec::new();
        flate2::read::GzDecoder::new(compressed)
            .read_to_end(&mut output)
            .map_err(|error| anyhow!("{label}: {error}"))?;
        decoded = output;
        &decoded
    } else {
        compressed
    };
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    let mut offset = 0usize;
    let mut long_name: Option<String> = None;
    while offset + 512 <= tar.len() {
        let header = &tar[offset..offset + 512];
        offset += 512;
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let size =
            octal(&header[124..136]).ok_or_else(|| anyhow!("{label}: malformed tar entry size"))?;
        let padded = size.div_ceil(512) * 512;
        if offset + padded > tar.len() {
            bail!("{label}: unexpected end of tar archive");
        }
        let data = &tar[offset..offset + size];
        let kind = header[156];
        let name = tar_name(header, &mut long_name);
        if kind == b'L' {
            long_name = Some(
                String::from_utf8_lossy(data)
                    .trim_end_matches('\0')
                    .to_owned(),
            );
        } else if kind == b'x' {
            long_name = parse_pax_name(data).or(long_name);
        } else if matches!(kind, 0 | b'0')
            && let Some(full_name) = name
        {
            let relative = full_name.split('/').skip(1).collect::<Vec<_>>().join("/");
            if let Some(path) = PackageFiles::resolve("", &relative)
                && !path.is_empty()
                && !path.split('/').any(|segment| segment == "node_modules")
            {
                total += data.len();
                if total > max_bytes {
                    bail!("unpacked tarball exceeds {max_bytes} bytes");
                }
                files.insert(path, FileEntry::bytes(data.to_vec()));
            }
        }
        offset += padded;
    }
    Ok(PackageFiles::new(files))
}

/// Download, verify, and unpack an npm tarball in memory. Its manifest must
/// name the requested package and exact version.
pub async fn npm_tarball(
    name: &str,
    version: &str,
    dist: Option<&Value>,
    limits: FetchLimits,
) -> Result<(PackageFiles, Manifest)> {
    let label = format!("{name}@{version}");
    let (tarball, integrity) = dist
        .and_then(|dist| {
            Some((
                dist.get("tarball").and_then(Value::as_str)?,
                dist.get("integrity").and_then(Value::as_str)?,
            ))
        })
        .ok_or_else(|| anyhow!("{label}: registry lists no tarball with integrity"))?;
    let response = client()?
        .get(tarball)
        .timeout(Duration::from_millis(limits.timeout_ms))
        .send()
        .await?;
    if !response.status().is_success() {
        bail!(
            "{label}: tarball answered HTTP {}",
            response.status().as_u16()
        );
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if bytes.len() + chunk.len() > limits.max_tarball_bytes {
            bail!(
                "{label}: tarball exceeds {} bytes",
                limits.max_tarball_bytes
            );
        }
        bytes.extend_from_slice(&chunk);
    }
    if !matches_integrity(&bytes, integrity) {
        bail!("{label}: tarball does not match its registry integrity");
    }
    let files = unpack(&bytes, &label, limits.max_tarball_bytes)?;
    let manifest = read_manifest(&files, "").await?;
    let matches = manifest.as_ref().is_some_and(|manifest| {
        manifest.get("name").and_then(Value::as_str) == Some(name)
            && manifest.get("version").and_then(Value::as_str) == Some(version)
    });
    if !matches {
        bail!("{label}: tarball package.json does not name {label}");
    }
    Ok((files, manifest.unwrap_or_default()))
}

fn git_env(command: &mut tokio::process::Command) {
    command.env_clear();
    for (name, value) in std::env::vars() {
        if !name.starts_with("GIT_") || name == "GIT_SSH" || name == "GIT_SSH_COMMAND" {
            command.env(name, value);
        }
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.env("GIT_LFS_SKIP_SMUDGE", "1");
    if std::env::var_os("GIT_SSH").is_none() && std::env::var_os("GIT_SSH_COMMAND").is_none() {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
}

async fn git(
    args: &[&str],
    transports: &[String],
    limits: FetchLimits,
    cwd: Option<&PathBuf>,
    input: Option<&str>,
) -> Result<Vec<u8>> {
    let mut command = tokio::process::Command::new("git");
    for setting in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "submodule.recurse=false",
        "gc.auto=0",
        "maintenance.auto=false",
        "protocol.allow=never",
    ] {
        command.arg("-c").arg(setting);
    }
    for transport in transports {
        command
            .arg("-c")
            .arg(format!("protocol.{transport}.allow=always"));
    }
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    git_env(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("failed to start git")?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.unwrap_or_default().to_owned();
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await;
        });
    }
    let output = tokio::time::timeout(
        Duration::from_millis(limits.timeout_ms),
        child.wait_with_output(),
    )
    .await
    .map_err(|_| anyhow!("git timed out after {}ms", limits.timeout_ms))??;
    if !output.status.success() {
        bail!(
            "git {} failed with status {}: {}",
            args.first().copied().unwrap_or_default(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if output.stdout.len() > 256 * 1024 * 1024 {
        bail!("git output exceeds 256 MiB");
    }
    Ok(output.stdout)
}

/// List the default branch commit and tags of a repository.
pub async fn git_refs(url: &str, transports: &[String], limits: FetchLimits) -> Result<RemoteRefs> {
    let stdout = git(
        &["ls-remote", "--", url, "HEAD", "refs/tags/*"],
        transports,
        limits,
        None,
        None,
    )
    .await?;
    let text = String::from_utf8_lossy(&stdout);
    let line = regex::Regex::new(r"^([0-9a-f]{40})\t(\S+)$").unwrap();
    let tag = regex::Regex::new(r"^refs/tags/(.+?)(\^\{\})?$").unwrap();
    let mut head = None;
    let mut tags = BTreeMap::new();
    for row in text.lines() {
        let Some(captures) = line.captures(row) else {
            continue;
        };
        let commit = captures
            .get(1)
            .map(|value| value.as_str())
            .unwrap_or_default();
        let reference = captures
            .get(2)
            .map(|value| value.as_str())
            .unwrap_or_default();
        if reference == "HEAD" {
            head = Some(commit.to_owned());
        }
        if let Some(tag) = tag.captures(reference).and_then(|captures| captures.get(1)) {
            tags.insert(tag.as_str().to_owned(), commit.to_owned());
        }
    }
    let Some(head) = head else {
        bail!("{url}: no HEAD commit");
    };
    Ok(RemoteRefs { head, tags })
}

/// Private temporary bare repository used to read objects from one remote.
pub struct GitRepository {
    dir: TempDir,
    transports: Vec<String>,
    limits: FetchLimits,
}

impl std::fmt::Debug for GitRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GitRepository")
            .finish_non_exhaustive()
    }
}

impl GitRepository {
    pub async fn init(transports: &[String], limits: FetchLimits) -> Result<Self> {
        let repository = Self {
            dir: tempfile::Builder::new()
                .prefix("plugin-market-git-")
                .tempdir()?,
            transports: transports.to_vec(),
            limits,
        };
        repository.run(&["init", "--quiet", "--bare"], None).await?;
        Ok(repository)
    }

    pub fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    async fn run(&self, args: &[&str], input: Option<&str>) -> Result<Vec<u8>> {
        let cwd = self.dir.path().to_path_buf();
        git(args, &self.transports, self.limits, Some(&cwd), input).await
    }

    pub async fn cat_blob(&self, blob: &str) -> Result<Vec<u8>> {
        self.run(&["cat-file", "blob", blob], None).await
    }

    async fn fetch_targets(&self, url: &str, targets: &[String]) -> Result<()> {
        self.run(
            &[
                "fetch",
                "--quiet",
                "--depth",
                "1",
                "--no-tags",
                "--stdin",
                "--",
                url,
            ],
            Some(&format!("{}\n", targets.join("\n"))),
        )
        .await?;
        Ok(())
    }

    async fn fetch_commits(
        &self,
        url: &str,
        commits: &[String],
        names: &HashMap<String, String>,
        fetched: &tokio::sync::Mutex<HashSet<String>>,
    ) -> Result<()> {
        let wanted = {
            let already = fetched.lock().await;
            let mut seen = HashSet::new();
            commits
                .iter()
                .filter(|commit| seen.insert((*commit).clone()) && !already.contains(*commit))
                .cloned()
                .collect::<Vec<_>>()
        };
        if wanted.is_empty() {
            return Ok(());
        }
        if self.fetch_targets(url, &wanted).await.is_err() {
            let by_name = wanted
                .iter()
                .filter_map(|commit| names.get(commit).cloned())
                .collect::<Vec<_>>();
            self.fetch_targets(url, &by_name).await?;
        }
        fetched.lock().await.extend(wanted);
        Ok(())
    }

    async fn committed(&self, commit: &str) -> Result<u64> {
        let stdout = self.run(&["cat-file", "commit", commit], None).await?;
        let text = String::from_utf8_lossy(&stdout);
        let time = regex::Regex::new(r"(?m)^committer .* (\d+) [+-]\d{4}$")
            .unwrap()
            .captures(&text)
            .and_then(|captures| captures.get(1))
            .and_then(|capture| capture.as_str().parse::<u64>().ok());
        time.ok_or_else(|| anyhow!("{commit}: commit has no committer time"))
    }
}

/// Object accessor active for the lifetime of one temporary bare repository.
#[derive(Clone)]
pub struct GitObjects {
    repository: Arc<GitRepository>,
    url: String,
    names: Arc<HashMap<String, String>>,
    fetched: Arc<tokio::sync::Mutex<HashSet<String>>>,
}

impl GitObjects {
    /// Fetch commits with depth 1, skipping commits already fetched.
    pub async fn fetch(&self, commits: &[String]) -> Result<()> {
        self.repository
            .fetch_commits(&self.url, commits, &self.names, &self.fetched)
            .await
    }

    /// List regular files below `path` at `commit`, fetching the commit first.
    pub async fn tree(&self, commit: &str, path: &str) -> Result<PackageFiles> {
        self.fetch(&[commit.to_owned()]).await?;
        // Build entries against the shared repository rather than a clone.
        let scoped = format!("{path}/");
        let stdout = if path.is_empty() {
            self.repository
                .run(&["ls-tree", "-r", "-l", "-z", "--full-tree", commit], None)
                .await?
        } else {
            self.repository
                .run(
                    &[
                        "ls-tree",
                        "-r",
                        "-l",
                        "-z",
                        "--full-tree",
                        commit,
                        "--",
                        scoped.as_str(),
                    ],
                    None,
                )
                .await?
        };
        let text = String::from_utf8_lossy(&stdout);
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let entry_re =
            regex::Regex::new(r"(?s)^100(?:644|755) blob ([0-9a-f]+) +(\d+)\t(.+)$").unwrap();
        let mut files = BTreeMap::new();
        for line in text.split('\0') {
            let Some(captures) = entry_re.captures(line) else {
                continue;
            };
            let blob = captures
                .get(1)
                .map(|value| value.as_str())
                .unwrap_or_default()
                .to_owned();
            let size = captures
                .get(2)
                .and_then(|value| value.as_str().parse::<usize>().ok())
                .unwrap_or(0);
            let file = captures
                .get(3)
                .map(|value| value.as_str())
                .unwrap_or_default();
            let Some(relative) = file.strip_prefix(&prefix) else {
                continue;
            };
            files.insert(
                relative.to_owned(),
                FileEntry {
                    size,
                    data: FileData::GitBlob {
                        repository: self.repository.clone(),
                        blob,
                    },
                },
            );
        }
        Ok(PackageFiles::new(files))
    }

    /// Committer time of a fetched commit, in Unix seconds.
    pub async fn committed(&self, commit: &str) -> Result<u64> {
        self.repository.committed(commit).await
    }
}

/// Run `read` with a private temporary bare repository, then delete it.
pub async fn with_git_objects<T, F, Fut>(
    url: &str,
    refs: &RemoteRefs,
    transports: &[String],
    limits: FetchLimits,
    read: F,
) -> Result<T>
where
    F: FnOnce(GitObjects) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let repository = Arc::new(GitRepository::init(transports, limits).await?);
    let mut names = HashMap::new();
    for (tag, commit) in &refs.tags {
        names.insert(commit.clone(), format!("refs/tags/{tag}"));
    }
    names.insert(refs.head.clone(), "HEAD".to_owned());
    let objects = GitObjects {
        repository,
        url: url.to_owned(),
        names: Arc::new(names),
        fetched: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
    };
    read(objects).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_is_short_sha256() {
        assert_eq!(cache_key("x"), "2d711642b726b04401627ca9");
    }

    #[test]
    fn integrity_accepts_matching_sha512() {
        let bytes = b"hello";
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
        assert!(matches_integrity(bytes, &format!("sha512-{digest}")));
        assert!(!matches_integrity(b"other", &format!("sha512-{digest}")));
    }
}
