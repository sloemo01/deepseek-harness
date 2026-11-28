//! Turn a source list into a validated format-1 index while reusing immutable
//! per-release and per-commit cache records.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use dsh_prelude::{
    anyhow::Result,
    futures::{StreamExt as _, stream},
};
use semver::Version;
use serde_json::{Map, Value};

use super::{
    fetchers::{
        FetchLimits, GitObjects, cache_key, git_refs, npm_packument, npm_tarball, with_git_objects,
    },
    files::{PackageFiles, read_json_file, write_if_changed},
    market::validate_plugins,
    metadata::{IconFile, generated_icon, read_display_metadata},
    metrics::{metric_declarations, metric_reader},
    packages::{Manifest, dsh_range, find_bundle_packages, is_bundle, is_private, read_manifest},
    sources::Source,
};

const VALIDATION_URL: &str = "https://index.invalid/index.json";
const CACHE_VERSION: u64 = 8;

type Warn = Arc<dyn Fn(String) + Send + Sync>;

/// Everything one run needs besides the network.
#[derive(Clone)]
pub struct GenerateOptions {
    pub sources: Vec<Source>,
    pub cache_dir: PathBuf,
    /// npm registry base URL ending in `/`.
    pub registry: String,
    /// Whether versions name `registry`; false for the public registry.
    pub record_registry: bool,
    pub github_token: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub inline_icon_bytes: usize,
    pub limits: FetchLimits,
    pub concurrency: usize,
    pub warn: Warn,
    /// Git transports allowed besides none; `['https', 'ssh']` when absent.
    pub git_transports: Option<Vec<String>>,
}

/// A finished run: the index document, the icon files it refers to, and the
/// sources that could not be read.
pub struct GenerateResult {
    pub index: Value,
    /// Icon files by index-relative path; contents live under the cache.
    pub icons: BTreeMap<String, PathBuf>,
    pub failures: Vec<String>,
}

#[derive(Clone, Debug)]
struct Release {
    name: String,
    version: Value,
    display: Option<Map<String, Value>>,
}

impl Release {
    fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("name".into(), Value::String(self.name.clone()));
        object.insert("version".into(), self.version.clone());
        if let Some(display) = &self.display {
            object.insert("display".into(), Value::Object(display.clone()));
        }
        Value::Object(object)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        Some(Self {
            name: object.get("name")?.as_str()?.to_owned(),
            version: object.get("version")?.clone(),
            display: object.get("display").and_then(Value::as_object).cloned(),
        })
    }
}

fn object() -> Map<String, Value> {
    Map::new()
}

fn invalid(plugins: &Value) -> Option<String> {
    validate_plugins(plugins)
        .err()
        .map(|error| error.to_string())
}

fn semver_key(version: &str) -> Version {
    Version::parse(version).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// Combine releases of one package into an entry whose display fields come
/// from the highest-precedence version.
fn entry_of(name: &str, releases: &[Release]) -> Value {
    let mut sorted = releases.to_vec();
    sorted.sort_by(|left, right| {
        let left_version = left
            .version
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let right_version = right
            .version
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default();
        semver_key(right_version).cmp(&semver_key(left_version))
    });
    let display = sorted
        .first()
        .and_then(|release| release.display.clone())
        .unwrap_or_default();
    let mut entry = object();
    entry.insert("name".into(), Value::String(name.to_owned()));
    for key in [
        "title",
        "description",
        "icon",
        "author",
        "homepage",
        "repository",
        "metadata",
    ] {
        if let Some(value) = display.get(key) {
            entry.insert(key.into(), value.clone());
        }
    }
    entry.insert(
        "versions".into(),
        Value::Array(
            sorted
                .iter()
                .map(|release| release.version.clone())
                .collect(),
        ),
    );
    Value::Object(entry)
}

/// The result cache. A record is used only when the index format accepts its
/// plugins and their generated icon files exist.
#[derive(Clone)]
struct Cache {
    dir: PathBuf,
}

enum CachedRelease {
    Missing,
    Absent,
    Present(Release),
}

impl Cache {
    fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The record file of an immutable identity.
    fn file(&self, identity: Vec<Value>) -> PathBuf {
        let mut values = vec![Value::from(CACHE_VERSION)];
        values.extend(identity);
        let serialized =
            serde_json::to_string(&Value::Array(values)).unwrap_or_else(|_| "[]".into());
        self.dir
            .join("results")
            .join(format!("{}.json", cache_key(&serialized)))
    }

    fn usable(&self, plugins: &Value) -> bool {
        if invalid(plugins).is_some() {
            return false;
        }
        plugins.as_array().is_some_and(|plugins| {
            plugins.iter().all(|plugin| {
                let Some(icon) = plugin.get("icon").and_then(Value::as_str) else {
                    return true;
                };
                icon.starts_with("data:")
                    || icon.strip_prefix("icons/").is_some_and(|name| {
                        generated_icon(name) && self.dir.join("icons").join(name).is_file()
                    })
            })
        })
    }

    fn plugins(&self, file: &PathBuf) -> Option<Vec<Value>> {
        let plugins = read_json_file(file)?.get("plugins")?.clone();
        self.usable(&plugins)
            .then(|| plugins.as_array().cloned().unwrap_or_default())
    }

    fn display(&self, file: &PathBuf) -> Option<Map<String, Value>> {
        let display = read_json_file(file)?.get("display")?.as_object()?.clone();
        let mut minimal = display.clone();
        minimal.insert("name".into(), "placeholder".into());
        minimal.insert(
            "versions".into(),
            serde_json::json!([{"version":"0.0.0","publishTimestamp":0,"source":{"type":"npm"}}]),
        );
        self.usable(&Value::Array(vec![Value::Object(minimal)]))
            .then_some(display)
    }

    fn release(&self, file: &PathBuf) -> CachedRelease {
        let Some(record) = read_json_file(file) else {
            return CachedRelease::Missing;
        };
        let Some(release) = record.get("release") else {
            return CachedRelease::Missing;
        };
        if release.is_null() {
            return CachedRelease::Absent;
        }
        let Some(release) = Release::from_json(release) else {
            return CachedRelease::Missing;
        };
        let entry = entry_of(&release.name, std::slice::from_ref(&release));
        if self.usable(&Value::Array(vec![entry])) {
            CachedRelease::Present(release)
        } else {
            CachedRelease::Missing
        }
    }

    fn write(&self, file: &PathBuf, value: Value, icons: &[IconFile]) -> Result<()> {
        for icon in icons {
            write_if_changed(self.dir.join(&icon.path), &icon.bytes)?;
        }
        write_if_changed(file, format!("{}\n", serde_json::to_string(&value)?))?;
        Ok(())
    }
}

fn release_of(
    name: &str,
    manifest: &Manifest,
    version: &str,
    publish_timestamp: u64,
    source: Map<String, Value>,
    warn: impl Fn(String),
) -> Option<Release> {
    let range = dsh_range(manifest);
    let mut version_object = object();
    version_object.insert("version".into(), Value::String(version.to_owned()));
    version_object.insert("publishTimestamp".into(), Value::from(publish_timestamp));
    version_object.insert("source".into(), Value::Object(source));
    if let Ok(Some(range)) = range.as_ref() {
        let mut engines = object();
        engines.insert("dsh".into(), Value::String(range.clone()));
        version_object.insert("engines".into(), Value::Object(engines));
    }
    let release = Release {
        name: name.to_owned(),
        version: Value::Object(version_object),
        display: None,
    };
    let entry = entry_of(name, std::slice::from_ref(&release));
    let problem = match range {
        Err(error) => Some(error.to_string()),
        Ok(_) => invalid(&Value::Array(vec![entry]))
            .map(|message| message.replacen("$.plugins[0]", "entry", 1)),
    };
    if let Some(problem) = problem {
        warn(format!("{name}@{version} skipped: {problem}"));
        return None;
    }
    Some(release)
}

async fn read_display(
    files: &PackageFiles,
    manifest: &Manifest,
    label: &str,
    options: &GenerateOptions,
    icons: &mut Vec<IconFile>,
) -> Result<Map<String, Value>> {
    let warn = options.warn.clone();
    let label = label.to_owned();
    let result =
        read_display_metadata(files, manifest, options.inline_icon_bytes, move |message| {
            warn(format!("{label}: {message}"));
        })
        .await?;
    if let Some(icon) = result.icon_file {
        icons.push(icon);
    }
    Ok(result.display)
}

fn npm_source(record_registry: bool, registry: &str) -> Map<String, Value> {
    let mut source = object();
    source.insert("type".into(), "npm".into());
    if record_registry {
        source.insert("registry".into(), registry.into());
    }
    source
}

fn parse_publish_time(value: Option<&Value>) -> Option<u64> {
    let text = value?.as_str()?;
    let parsed = dsh_prelude::chrono::DateTime::parse_from_rfc3339(text).ok()?;
    u64::try_from(parsed.timestamp()).ok()
}

/// Read every suitable npm bundle version, and the highest version's display
/// fields through a cache keyed by the listed versions.
async fn read_npm(
    source_name: &str,
    source_line: &str,
    options: &GenerateOptions,
    cache: &Cache,
) -> Result<Vec<Value>> {
    let packument = npm_packument(&options.registry, source_name, options.limits).await?;
    let npm_source = npm_source(options.record_registry, &options.registry);
    let mut releases = Vec::new();
    if let Some(versions) = packument.get("versions").and_then(Value::as_object) {
        for (version, manifest) in versions {
            let deprecated = manifest
                .get("deprecated")
                .and_then(Value::as_str)
                .is_some_and(|deprecated| !deprecated.is_empty());
            let published = packument
                .get("time")
                .and_then(Value::as_object)
                .and_then(|time| time.get(version));
            if deprecated
                || is_private(Some(manifest))
                || !is_bundle(Some(manifest))
                || !published.is_some_and(Value::is_string)
            {
                continue;
            }
            let timestamp = parse_publish_time(published).unwrap_or(u64::MAX);
            if let Some(release) = release_of(
                source_name,
                manifest,
                version,
                timestamp,
                npm_source.clone(),
                |message| {
                    (options.warn)(format!("{source_line}: {message}"));
                },
            ) {
                releases.push(release);
            }
        }
    }
    let entry = entry_of(source_name, &releases);
    let highest = entry
        .get("versions")
        .and_then(Value::as_array)
        .and_then(|versions| versions.first())
        .and_then(|version| version.get("version"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(highest) = highest else {
        (options.warn)(format!(
            "{source_line}: no published version that is neither deprecated nor private declares dsh.bundle"
        ));
        return Ok(Vec::new());
    };
    let mut cache_versions = releases
        .iter()
        .filter_map(|release| {
            release
                .version
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect::<Vec<_>>();
    cache_versions.sort();
    let file = cache.file(vec![
        "npm".into(),
        options.registry.clone().into(),
        Value::from(options.inline_icon_bytes),
        source_name.into(),
        Value::Array(cache_versions.into_iter().map(Value::String).collect()),
    ]);
    if let Some(cached) = cache.plugins(&file) {
        return Ok(cached);
    }
    let dist = packument
        .get("versions")
        .and_then(Value::as_object)
        .and_then(|versions| versions.get(&highest))
        .and_then(|manifest| manifest.get("dist"));
    let (files, manifest) = npm_tarball(source_name, &highest, dist, options.limits).await?;
    let mut icons = Vec::new();
    let display = read_display(
        &files,
        &manifest,
        &format!("{source_name}@{highest}"),
        options,
        &mut icons,
    )
    .await?;
    let releases = releases
        .into_iter()
        .map(|mut release| {
            if release.version.get("version").and_then(Value::as_str) == Some(highest.as_str()) {
                release.display = Some(display.clone());
            }
            release
        })
        .collect::<Vec<_>>();
    let plugins = vec![entry_of(source_name, &releases)];
    cache.write(&file, serde_json::json!({"plugins":plugins}), &icons)?;
    Ok(plugins)
}

#[derive(Clone)]
struct ReleaseTag {
    tag: String,
    commit: String,
    version: String,
    name: Option<String>,
}

fn release_tag(tag: &str, commit: &str) -> Option<ReleaseTag> {
    let re = regex::Regex::new(r"^(?:(.+)@|v)?([^@]+)$").unwrap();
    let captures = re.captures(tag)?;
    let version = captures.get(2)?.as_str();
    if Version::parse(version).is_err() {
        return None;
    }
    Some(ReleaseTag {
        tag: tag.to_owned(),
        commit: commit.to_owned(),
        version: version.to_owned(),
        name: captures.get(1).map(|name| name.as_str().to_owned()),
    })
}

async fn read_git_release(
    objects: &GitObjects,
    cache: &Cache,
    release_file: &PathBuf,
    source_url: &str,
    commit: &str,
    path: &str,
    warn: &(dyn Fn(String) + Sync),
) -> Result<Option<Release>> {
    let outcome: Result<Option<Release>> = async {
        let files = objects.tree(commit, path).await?;
        let manifest = read_manifest(&files, "").await?;
        let mut git_source = object();
        git_source.insert("type".into(), "git".into());
        git_source.insert("url".into(), source_url.into());
        git_source.insert("commit".into(), commit.into());
        if !path.is_empty() {
            git_source.insert("path".into(), path.into());
        }
        if is_bundle(manifest.as_ref()) && !is_private(manifest.as_ref()) {
            if let Some(manifest) = manifest.as_ref() {
                let name = manifest.get("name").and_then(Value::as_str);
                let version = manifest.get("version").and_then(Value::as_str);
                if let (Some(name), Some(version)) = (name, version) {
                    let timestamp = objects.committed(commit).await?;
                    return Ok(release_of(
                        name,
                        manifest,
                        version,
                        timestamp,
                        git_source,
                        |message| warn(message),
                    ));
                }
            }
        }
        Ok(None)
    }
    .await;
    let release = match outcome {
        Ok(release) => release,
        Err(error) => {
            warn(format!("{commit}:{path} skipped: {error}"));
            None
        }
    };
    let value = release.as_ref().map_or(Value::Null, Release::to_json);
    cache.write(release_file, serde_json::json!({"release":value}), &[])?;
    Ok(release)
}

async fn read_git_display(
    objects: &GitObjects,
    cache: &Cache,
    display_file: &PathBuf,
    commit: &str,
    path: &str,
    label: &str,
    options: &GenerateOptions,
) -> Result<Map<String, Value>> {
    if let Some(known) = cache.display(display_file) {
        return Ok(known);
    }
    let files = objects.tree(commit, path).await?;
    let manifest = read_manifest(&files, "").await?.unwrap_or_default();
    let mut icons = Vec::new();
    let display = read_display(&files, &manifest, label, options, &mut icons).await?;
    cache.write(display_file, serde_json::json!({"display":display}), &icons)?;
    Ok(display)
}

/// Names of bundle packages on the default branch that are not private.
async fn head_packages(
    files: &PackageFiles,
    warn: impl Fn(String) + Sync,
) -> Result<Vec<(String, String)>> {
    let paths = find_bundle_packages(files, &warn).await?;
    if paths.is_empty() {
        warn("no package declares dsh.bundle".into());
    }
    let path_count = paths.len();
    let mut packages = Vec::new();
    let mut privates = 0usize;
    for path in paths {
        let manifest = read_manifest(&files.within(&path), "").await?;
        if is_private(manifest.as_ref()) {
            privates += 1;
        } else if let Some(name) = manifest
            .as_ref()
            .and_then(|manifest| manifest.get("name"))
            .and_then(Value::as_str)
        {
            packages.push((path, name.to_owned()));
        } else {
            let manifest_path = if path.is_empty() {
                "package.json".into()
            } else {
                format!("{path}/package.json")
            };
            warn(format!("{manifest_path} has no name"));
        }
    }
    if privates > 0 && privates == path_count {
        warn("every package that declares dsh.bundle is private".into());
    }
    Ok(packages)
}

/// Read bundle packages and their release versions from Git refs.
async fn read_git(
    source_url: &str,
    source_line: &str,
    options: &GenerateOptions,
    cache: &Cache,
) -> Result<Vec<Value>> {
    let default_transports = vec!["https".to_owned(), "ssh".to_owned()];
    let transports = options
        .git_transports
        .as_ref()
        .unwrap_or(&default_transports);
    let refs = git_refs(source_url, transports, options.limits).await?;
    let tags = refs
        .tags
        .iter()
        .filter_map(|(tag, commit)| release_tag(tag, commit))
        .collect::<Vec<_>>();
    let file = cache.file(vec![
        "git".into(),
        Value::from(options.inline_icon_bytes),
        source_url.into(),
        refs.head.clone().into(),
        Value::Array(
            tags.iter()
                .map(|tag| serde_json::json!([tag.tag, tag.commit]))
                .collect(),
        ),
    ]);
    if let Some(cached) = cache.plugins(&file) {
        return Ok(cached);
    }
    let warn = |message: String| (options.warn)(format!("{source_line}: {message}"));
    let unit_file = |kind: &str, commit: &str, path: &str| {
        cache.file(vec![
            kind.into(),
            Value::from(options.inline_icon_bytes),
            source_url.into(),
            commit.into(),
            path.into(),
        ])
    };
    let refs_in_objects = refs.clone();
    let plugins = with_git_objects(
        source_url,
        &refs,
        transports,
        options.limits,
        async move |objects| {
            let tree = objects.tree(&refs_in_objects.head, "").await?;
            let packages = head_packages(&tree, &warn).await?;
            let mut units = Vec::new();
            for tag in &tags {
                for (path, name) in &packages {
                    if tag.name.is_none() || tag.name.as_deref() == Some(name) {
                        units.push((
                            path.clone(),
                            name.clone(),
                            tag.commit.clone(),
                            Some(tag.version.clone()),
                            if tag.name.is_none() { 1 } else { 0 },
                        ));
                    }
                }
            }
            for (path, name) in &packages {
                units.push((
                    path.clone(),
                    name.clone(),
                    refs_in_objects.head.clone(),
                    None,
                    2,
                ));
            }
            let unit_files = units
                .iter()
                .map(|(path, _, commit, _, _)| unit_file("release", commit, path))
                .collect::<Vec<_>>();
            let mut cached = HashMap::new();
            for file in &unit_files {
                cached.insert(file.clone(), cache.release(file));
            }
            let mut missing_commits = Vec::new();
            for ((_, _, commit, _, _), file) in units.iter().zip(&unit_files) {
                if matches!(cached.get(file), Some(CachedRelease::Missing))
                    && !missing_commits.contains(commit)
                {
                    missing_commits.push(commit.clone());
                }
            }
            objects.fetch(&missing_commits).await?;
            let mut releases_by_file = HashMap::<PathBuf, Option<Release>>::new();
            let mut candidates = Vec::new();
            for ((path, package_name, commit, tag_version, rank), release_file) in
                units.iter().zip(&unit_files)
            {
                let known = if releases_by_file.contains_key(release_file) {
                    releases_by_file.get(release_file).cloned().unwrap_or(None)
                } else {
                    match cached.get(release_file) {
                        Some(CachedRelease::Absent) => None,
                        Some(CachedRelease::Present(release)) => Some(release.clone()),
                        _ => None,
                    }
                };
                let release = if releases_by_file.contains_key(release_file)
                    || !matches!(
                        cached.get(release_file),
                        Some(CachedRelease::Missing) | None
                    ) {
                    known
                } else {
                    read_git_release(
                        &objects,
                        cache,
                        release_file,
                        source_url,
                        commit,
                        path,
                        &warn,
                    )
                    .await?
                };
                releases_by_file.insert(release_file.clone(), release.clone());
                if let Some(release) = release {
                    let release_version = release
                        .version
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if release.name == *package_name
                        && tag_version.as_deref().unwrap_or(release_version) == release_version
                    {
                        candidates.push((release, *rank, path.clone()));
                    }
                }
            }
            candidates.sort_by(|left, right| {
                left.1.cmp(&right.1).then_with(|| {
                    let left_time = left
                        .0
                        .version
                        .get("publishTimestamp")
                        .and_then(Value::as_u64)
                        .unwrap_or_default();
                    let right_time = right
                        .0
                        .version
                        .get("publishTimestamp")
                        .and_then(Value::as_u64)
                        .unwrap_or_default();
                    left_time.cmp(&right_time)
                })
            });
            let mut chosen: Vec<(String, Vec<(String, Release, String)>)> = packages
                .iter()
                .map(|(_, name)| (name.clone(), Vec::new()))
                .collect();
            for (release, _rank, path) in candidates {
                if let Some((_, versions)) =
                    chosen.iter_mut().find(|(name, _)| *name == release.name)
                {
                    let version = release
                        .version
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if !versions.iter().any(|(known, _, _)| *known == version) {
                        versions.push((version, release, path));
                    }
                }
            }
            let mut entries = Vec::new();
            for (name, versions) in chosen {
                let releases = versions
                    .iter()
                    .map(|(_, release, _)| release.clone())
                    .collect::<Vec<_>>();
                let entry = entry_of(&name, &releases);
                let highest = entry
                    .get("versions")
                    .and_then(Value::as_array)
                    .and_then(|versions| versions.first())
                    .cloned();
                let Some(highest) = highest else { continue };
                let highest_version = highest
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let commit = highest
                    .get("source")
                    .and_then(|source| source.get("commit"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let Some((_, _, package_path)) = versions
                    .iter()
                    .find(|(version, _, _)| version == highest_version)
                else {
                    continue;
                };
                let display_file = unit_file("display", &commit, package_path);
                let display = read_git_display(
                    &objects,
                    cache,
                    &display_file,
                    &commit,
                    package_path,
                    &format!("{name}@{highest_version}"),
                    options,
                )
                .await?;
                let listed = versions
                    .iter()
                    .map(|(_, release, _)| {
                        let mut release = release.clone();
                        if release.version == highest {
                            release.display = Some(display.clone());
                        }
                        release
                    })
                    .collect::<Vec<_>>();
                entries.push(entry_of(&name, &listed));
            }
            Ok(entries)
        },
    )
    .await?;
    cache.write(&file, serde_json::json!({"plugins":plugins}), &[])?;
    Ok(plugins)
}

/// Run `work` over items with at most `limit` in flight, keeping input order.
pub async fn map_limited<T, R, F, Fut>(items: Vec<T>, limit: usize, work: F) -> Vec<R>
where
    F: Fn(T, usize) -> Fut,
    Fut: std::future::Future<Output = R>,
{
    stream::iter(items.into_iter().enumerate())
        .map(|(index, item)| work(item, index))
        .buffered(limit.max(1))
        .collect()
        .await
}

/// Generate an index. A source that cannot be read keeps its last successful
/// result and is still reported in `failures`.
pub async fn generate(options: GenerateOptions) -> Result<GenerateResult> {
    let cache = Cache::new(options.cache_dir.clone());
    let options = Arc::new(options);
    let source_count = options.sources.len();
    let source_results = stream::iter(options.sources.clone().into_iter().enumerate())
        .map(|(position, source)| {
            let options = options.clone();
            let cache = cache.clone();
            async move {
                let identity = serde_json::json!([
                    CACHE_VERSION,
                    options.registry,
                    options.inline_icon_bytes,
                    source.line()
                ]);
                let last_file = options.cache_dir.join("last").join(format!(
                    "{}.json",
                    cache_key(&serde_json::to_string(&identity).unwrap_or_default())
                ));
                let outcome = match &source {
                    Source::Npm { line, name } => read_npm(name, line, &options, &cache).await,
                    Source::Git { line, url } => read_git(url, line, &options, &cache).await,
                };
                let outcome = match outcome {
                    Ok(plugins) => {
                        match cache.write(&last_file, serde_json::json!({"plugins":plugins}), &[]) {
                            Ok(()) => Ok(plugins),
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                };
                match outcome {
                    Ok(plugins) => (position, plugins, None),
                    Err(error) => {
                        let message = format!("{}: {error}", source.line());
                        let last = cache.plugins(&last_file);
                        if last.is_none() {
                            (options.warn)(message.clone());
                        } else {
                            (options.warn)(format!(
                                "{message}; keeping the last successful result"
                            ));
                        }
                        (position, last.unwrap_or_default(), Some(message))
                    }
                }
            }
        })
        .buffered(options.concurrency.max(1))
        .collect::<Vec<_>>()
        .await;

    let mut failures = vec![None; source_count];
    let mut names = HashSet::new();
    let mut plugins = Vec::new();
    let mut icons = BTreeMap::new();
    for (position, source_plugins, failure) in source_results {
        failures[position] = failure;
        for entry in source_plugins {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if names.contains(&name) {
                (options.warn)(format!(
                    "{name}: listed by more than one source; keeping the first"
                ));
                continue;
            }
            names.insert(name);
            if let Some(icon) = entry.get("icon").and_then(Value::as_str)
                && icon.starts_with("icons/")
            {
                icons.insert(icon.to_owned(), options.cache_dir.join(icon));
            }
            plugins.push(entry);
        }
    }

    let reader = metric_reader(
        options.limits,
        options.registry.clone(),
        options.warn.clone(),
        options.github_token.clone(),
    );
    let measured = stream::iter(plugins.into_iter())
        .map(|entry| {
            let reader = reader.clone();
            async move { reader.read(entry).await }
        })
        .buffered(options.concurrency.max(1))
        .collect::<Vec<_>>()
        .await;

    let declarations = metric_declarations();
    let mut used_declarations = object();
    if let Some(declared) = declarations.as_object() {
        for (id, declaration) in declared {
            if measured.iter().any(|entry| {
                entry
                    .get("metadata")
                    .and_then(|metadata| metadata.get("sortKeys"))
                    .and_then(Value::as_object)
                    .is_some_and(|sort_keys| sort_keys.contains_key(id))
            }) {
                used_declarations.insert(id.clone(), declaration.clone());
            }
        }
    }

    let mut index = object();
    index.insert("format".into(), Value::from(1));
    index.insert("title".into(), localized_or_string(&options.title));
    if let Some(description) = &options.description {
        index.insert("description".into(), localized_or_string(description));
    }
    if !used_declarations.is_empty() {
        let mut metadata = object();
        metadata.insert("sortKeys".into(), Value::Object(used_declarations));
        index.insert("metadata".into(), Value::Object(metadata));
    }
    index.insert("plugins".into(), Value::Array(measured));
    let index = Value::Object(index);
    super::market::validate_market_index(&index, VALIDATION_URL)?;
    Ok(GenerateResult {
        index,
        icons,
        failures: failures.into_iter().flatten().collect(),
    })
}

fn localized_or_string(text: &str) -> Value {
    Value::String(text.to_owned())
}
