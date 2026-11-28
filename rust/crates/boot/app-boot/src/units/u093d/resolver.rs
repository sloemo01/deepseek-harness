//! In-memory profile package routing and native module resolution.
//!
//! The TypeScript host installed this routing layer by monkey-patching Node's
//! private loaders. Rust cannot and must not patch a JavaScript runtime it does
//! not own, so the externally meaningful operations are explicit here:
//! immutable generation replacement, package-directory lookup, ESM/CommonJS path
//! resolution, moved-link relocation, disposal, and worker handoff. The routing
//! rules themselves follow `profile-resolution/resolver.ts` closely.

use crate::units::u093a::profile::{
    RuntimeResolution, RuntimeResolutionEntry, RuntimeResolutionScope,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use url::Url;

/// Key under which a Harness-owned worker receives its runtime resolution.
pub const WORKER_RESOLUTION_KEY: &str = "@deepseek-ai/dsh-app-boot/profile-resolution";

/// A successor resolution the running process cannot adopt; it waits for a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionRestartRequired {
    message: String,
}

impl ResolutionRestartRequired {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ResolutionRestartRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ResolutionRestartRequired {}

/// Failure to publish a successor generation. Profile-scope changes are plain
/// programmer errors in the TypeScript implementation; retained-mapping changes
/// carry the `ResolutionRestartRequired` diagnostic kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolutionReplaceError {
    ProfileScopeChange(String),
    RestartRequired(ResolutionRestartRequired),
}

impl fmt::Display for ResolutionReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProfileScopeChange(message) => f.write_str(message),
            Self::RestartRequired(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ResolutionReplaceError {}

/// Module format names used by Node resolver results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleFormat {
    Builtin,
    Commonjs,
    Json,
    Module,
    Wasm,
}

/// Result returned by the native ESM resolver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveResult {
    pub format: ModuleFormat,
    pub url: String,
}

/// Structured resolver failure with the stable code and importer details that
/// the JavaScript implementation exposed on Node errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require_stack: Vec<PathBuf>,
}

impl ResolutionError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            path: None,
            request_path: None,
            require_stack: Vec::new(),
        }
    }

    pub(crate) fn with_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path = Some(path.into());
        self
    }

    fn with_require_stack(mut self, stack: Vec<PathBuf>) -> Self {
        self.require_stack = stack;
        self
    }
}

impl fmt::Display for ResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ResolutionError {}

fn path_text(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

fn trailing_separator(mut path: String) -> String {
    path.push(std::path::MAIN_SEPARATOR);
    path
}

fn strip_trailing_separator(mut path: String) -> String {
    while path.len() > 1 && path.ends_with(std::path::MAIN_SEPARATOR) {
        path.pop();
    }
    path
}

fn normalize_absolute(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    let input = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in input.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => {
                normalized.push(Path::new(&std::path::MAIN_SEPARATOR.to_string()))
            }
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

/// Canonicalize an existing path, or normalize a not-yet-materialized path.
pub fn canonical_path(path: impl AsRef<Path>) -> PathBuf {
    fs::canonicalize(path.as_ref()).unwrap_or_else(|_| normalize_absolute(path))
}

fn canonical_text(path: impl AsRef<Path>) -> String {
    path_text(canonical_path(path))
}

fn same_resolution(left: impl AsRef<Path>, right: impl AsRef<Path>) -> bool {
    if left.as_ref() == right.as_ref() || path_text(&left) == path_text(&right) {
        return true;
    }
    canonical_text(left) == canonical_text(right)
}

/// The JavaScript/native real paths of an existing directory; none when removed.
pub fn real_spellings(path: impl AsRef<Path>) -> Vec<PathBuf> {
    fs::canonicalize(path.as_ref())
        .map(|path| vec![path])
        .unwrap_or_default()
}

/// The configured and canonical spellings of a path, each with a trailing separator.
pub fn prefixes(path: impl AsRef<Path>) -> Vec<String> {
    let configured = trailing_separator(path_text(normalize_absolute(path.as_ref())));
    let canonical = trailing_separator(canonical_text(path.as_ref()));
    if configured == canonical {
        vec![configured]
    } else {
        vec![configured, canonical]
    }
}

fn starts_within(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

pub(crate) fn file_url_to_path(url: &str) -> Result<PathBuf, ResolutionError> {
    let parsed = Url::parse(url).map_err(|error| {
        ResolutionError::new("ERR_INVALID_URL", format!("Invalid URL {url}: {error}"))
    })?;
    if parsed.scheme() != "file" {
        return Err(ResolutionError::new(
            "ERR_INVALID_URL_SCHEME",
            format!("The URL must be of scheme file: {url}"),
        ));
    }
    parsed.to_file_path().map_err(|_| {
        ResolutionError::new(
            "ERR_INVALID_FILE_URL_PATH",
            format!("The file URL path must be absolute: {url}"),
        )
    })
}

pub(crate) fn path_to_file_url(path: impl AsRef<Path>) -> String {
    Url::from_file_path(normalize_absolute(&path))
        .map(|url| url.to_string())
        .unwrap_or_else(|_| format!("file://{}", path_text(path)))
}

/// Split a bare request into its package name.
///
/// Relative, absolute, hash-import, URL-like, and Node builtin specifiers are
/// not package requests. Scoped names include exactly two segments.
pub fn bare_package_name(request: &str) -> Option<String> {
    if request.is_empty()
        || request.starts_with('.')
        || request.starts_with('/')
        || request.starts_with('\\')
        || request.starts_with('#')
        || request.contains(':')
        || is_builtin(request)
    {
        return None;
    }
    let bytes = request.as_bytes();
    let first = request.find('/');
    if bytes[0] != b'@' {
        return Some(match first {
            None => request.to_owned(),
            Some(index) => request[..index].to_owned(),
        });
    }
    let first = first?;
    let second = request[first + 1..]
        .find('/')
        .map(|index| first + 1 + index);
    Some(match second {
        None => request.to_owned(),
        Some(index) => request[..index].to_owned(),
    })
}

fn is_builtin(request: &str) -> bool {
    const BUILTINS: &[&str] = &[
        "assert",
        "assert/strict",
        "async_hooks",
        "buffer",
        "child_process",
        "cluster",
        "console",
        "constants",
        "crypto",
        "dgram",
        "diagnostics_channel",
        "dns",
        "dns/promises",
        "domain",
        "events",
        "fs",
        "fs/promises",
        "http",
        "http2",
        "https",
        "inspector",
        "inspector/promises",
        "module",
        "net",
        "os",
        "path",
        "path/posix",
        "path/win32",
        "perf_hooks",
        "process",
        "punycode",
        "querystring",
        "readline",
        "readline/promises",
        "repl",
        "sqlite",
        "stream",
        "stream/consumers",
        "stream/promises",
        "stream/web",
        "string_decoder",
        "sys",
        "test",
        "test/reporters",
        "timers",
        "timers/promises",
        "tls",
        "trace_events",
        "tty",
        "url",
        "util",
        "util/types",
        "v8",
        "vm",
        "wasi",
        "worker_threads",
        "zlib",
    ];
    let bare = request.strip_prefix("node:").unwrap_or(request);
    BUILTINS.contains(&bare)
}

#[derive(Debug, Clone, PartialEq)]
enum ResolutionRoute {
    Interception {
        entry: RuntimeResolutionEntry,
        after: PathBuf,
    },
    NativeAfterInterception {
        parent: PathBuf,
    },
    Native {
        package_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
struct ResolutionRouteState {
    route: ResolutionRoute,
    package_dir: Option<PathBuf>,
    esm: Option<ResolveResult>,
    cjs: Option<PathBuf>,
}

impl ResolutionRouteState {
    fn new(route: ResolutionRoute) -> Self {
        Self {
            route,
            package_dir: None,
            esm: None,
            cjs: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InterceptionLayer {
    Profile {
        active: bool,
        local_prefix: String,
        native_after: PathBuf,
        after: PathBuf,
    },
    Linked,
}

#[derive(Debug, Clone)]
struct ParentRoutes {
    parent: PathBuf,
    layer: InterceptionLayer,
    requests: HashMap<String, ResolutionRouteState>,
}

impl ParentRoutes {
    fn new(parent: PathBuf, layer: InterceptionLayer) -> Self {
        Self {
            parent,
            layer,
            requests: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct CompiledEntry {
    entry: RuntimeResolutionEntry,
    real_dir: PathBuf,
}

#[derive(Debug, Clone)]
struct CompiledResolution {
    entries: BTreeMap<String, CompiledEntry>,
    profiles_dir: PathBuf,
    profile_dir: Option<PathBuf>,
    profile_paths: Vec<String>,
    profile: Vec<String>,
    installation_paths: Vec<String>,
    linked_paths: Vec<String>,
    local_package_names: HashSet<String>,
}

fn compile_resolution(resolution: &RuntimeResolution) -> CompiledResolution {
    let mut installation_paths = Vec::new();
    for entry in resolution
        .entries
        .iter()
        .filter(|entry| entry.scope == RuntimeResolutionScope::Installation)
    {
        for prefix in prefixes(&entry.package_dir) {
            if !installation_paths.contains(&prefix) {
                installation_paths.push(prefix);
            }
        }
    }
    CompiledResolution {
        entries: resolution
            .entries
            .iter()
            .cloned()
            .map(|entry| {
                (
                    entry.name.clone(),
                    CompiledEntry {
                        real_dir: canonical_path(&entry.package_dir),
                        entry,
                    },
                )
            })
            .collect(),
        profiles_dir: resolution.profiles_dir.clone(),
        profile_dir: resolution.profile_dir.clone(),
        profile_paths: prefixes(&resolution.profiles_dir),
        profile: resolution
            .profile_dir
            .as_ref()
            .map(prefixes)
            .unwrap_or_default(),
        installation_paths,
        linked_paths: resolution
            .linked_roots
            .iter()
            .flat_map(|root| prefixes(&root.real_path))
            .collect(),
        local_package_names: resolution.local_package_names.iter().cloned().collect(),
    }
}

fn compute_profile_layer(dir: PathBuf, active: bool) -> InterceptionLayer {
    let profile_parent = dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(PathBuf::new);
    InterceptionLayer::Profile {
        active,
        local_prefix: trailing_separator(path_text(&dir)),
        native_after: profile_parent.join("package.json"),
        after: profile_parent
            .parent()
            .unwrap_or(profile_parent.as_path())
            .join("package.json"),
    }
}

fn profile_child(path: &str, tree_prefix: &str) -> PathBuf {
    let rest = &path[tree_prefix.len()..];
    let end = rest.find(std::path::MAIN_SEPARATOR);
    let child = match end {
        None => rest,
        Some(index) => &rest[..index],
    };
    PathBuf::from(format!("{tree_prefix}{child}"))
}

fn find_interception_layer(
    path: &Path,
    resolution: &CompiledResolution,
) -> Option<InterceptionLayer> {
    let text = path_text(path);
    let tree_root = resolution
        .profile_paths
        .iter()
        .find(|prefix| text.starts_with(prefix.as_str()));
    let active_profile = resolution
        .profile
        .iter()
        .find(|prefix| text.starts_with(prefix.as_str()));
    let dir = if let Some(tree_root) = tree_root {
        Some(profile_child(&text, tree_root))
    } else {
        active_profile.map(|prefix| PathBuf::from(strip_trailing_separator(prefix.clone())))
    };
    if let Some(dir) = dir {
        return Some(compute_profile_layer(dir, active_profile.is_some()));
    }
    if !starts_within(&text, &resolution.linked_paths)
        || starts_within(&text, &resolution.installation_paths)
    {
        return None;
    }
    Some(InterceptionLayer::Linked)
}

fn read_peer_names(directory: &Path) -> HashSet<String> {
    let Ok(contents) = fs::read_to_string(directory.join("package.json")) else {
        return HashSet::new();
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&contents) else {
        return HashSet::new();
    };
    manifest
        .get("peerDependencies")
        .and_then(Value::as_object)
        .map(|peers| peers.keys().cloned().collect())
        .unwrap_or_default()
}

fn join_package_name(root: &Path, name: &str) -> PathBuf {
    name.split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

fn node_module_paths(directory: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut current = Some(normalize_absolute(directory));
    while let Some(dir) = current {
        if dir.file_name().and_then(|name| name.to_str()) != Some("node_modules") {
            result.push(dir.join("node_modules"));
        }
        if dir.parent().is_none() {
            break;
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    result
}

fn package_search_paths(parent_file: &Path) -> Vec<PathBuf> {
    node_module_paths(parent_file.parent().unwrap_or_else(|| Path::new(".")))
}

pub(crate) fn native_package_dir(parent: &Path, name: &str) -> Option<PathBuf> {
    for search_path in package_search_paths(parent) {
        let candidate = join_package_name(&search_path, name);
        if candidate.join("package.json").is_file() {
            return Some(candidate);
        }
    }
    None
}

fn local_package_candidate(
    search_path: &Path,
    name: &str,
    flavor: ModuleFlavor,
) -> Option<PathBuf> {
    let candidate = join_package_name(search_path, name);
    let metadata = fs::metadata(&candidate).ok();
    let found = match flavor {
        ModuleFlavor::Esm => metadata.is_some_and(|metadata| metadata.is_dir()),
        ModuleFlavor::Cjs => {
            metadata.is_some()
                || [".js", ".json", ".node"].iter().any(|extension| {
                    PathBuf::from(format!("{}{extension}", path_text(&candidate))).is_file()
                })
        }
    };
    found.then_some(candidate)
}

fn local_candidate_owns_resolution(
    candidate: &Path,
    resolved: &Path,
    request: &str,
    name: &str,
) -> bool {
    let resolved_text = path_text(resolved);
    if prefixes(candidate)
        .iter()
        .any(|prefix| resolved_text.starts_with(prefix))
        || same_resolution(candidate, resolved)
    {
        return true;
    }
    if [".js", ".json", ".node"].iter().any(|extension| {
        same_resolution(
            PathBuf::from(format!("{}{extension}", path_text(candidate))),
            resolved,
        )
    }) {
        return true;
    }
    if request != name {
        return false;
    }
    let Ok(contents) = fs::read_to_string(candidate.join("package.json")) else {
        return false;
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&contents) else {
        return false;
    };
    let Some(main) = manifest.get("main").and_then(Value::as_str) else {
        return false;
    };
    let main = normalize_absolute(candidate.join(main));
    let Some(main) = resolve_as_file(&main, ModuleFlavor::Cjs).or_else(|| resolve_index(&main))
    else {
        return false;
    };
    same_resolution(main, resolved)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModuleFlavor {
    Esm,
    Cjs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelfReferenceName {
    Name(String),
    NotSelfReference,
    InvalidManifest,
}

fn self_reference_name(parent: &Path) -> SelfReferenceName {
    let mut current = parent
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    loop {
        let manifest_path = current.join("package.json");
        if manifest_path.is_file() {
            let Ok(contents) = fs::read_to_string(&manifest_path) else {
                return SelfReferenceName::InvalidManifest;
            };
            let Ok(manifest) = serde_json::from_str::<Value>(&contents) else {
                return SelfReferenceName::InvalidManifest;
            };
            return match manifest.get("name").and_then(Value::as_str) {
                Some(name) if manifest.get("exports").is_some() => {
                    SelfReferenceName::Name(name.to_owned())
                }
                _ => SelfReferenceName::NotSelfReference,
            };
        }
        if current.file_name().and_then(|name| name.to_str()) == Some("node_modules") {
            return SelfReferenceName::NotSelfReference;
        }
        let Some(next) = current.parent().map(Path::to_path_buf) else {
            return SelfReferenceName::NotSelfReference;
        };
        if next == current {
            return SelfReferenceName::NotSelfReference;
        }
        current = next;
    }
}

fn self_reference_package(parent: &Path, name: &str) -> Option<PathBuf> {
    let mut current = parent.parent()?.to_path_buf();
    loop {
        let manifest_path = current.join("package.json");
        if manifest_path.is_file() {
            let contents = fs::read_to_string(&manifest_path).ok()?;
            let manifest = serde_json::from_str::<Value>(&contents).ok()?;
            return (manifest.get("name").and_then(Value::as_str) == Some(name)
                && manifest.get("exports").is_some())
            .then_some(current);
        }
        if current.file_name().and_then(|name| name.to_str()) == Some("node_modules") {
            return None;
        }
        let next = current.parent()?.to_path_buf();
        if next == current {
            return None;
        }
        current = next;
    }
}

/// Directory spellings used by the moved-link relocation table.
fn spellings(dir: &Path) -> Vec<String> {
    let mut result = BTreeSet::new();
    result.insert(trailing_separator(path_text(dir)));
    for real in real_spellings(dir) {
        result.insert(trailing_separator(path_text(real)));
    }
    result.into_iter().collect()
}

#[derive(Debug, Default)]
struct MovedDirectories {
    targets: BTreeMap<String, String>,
}

impl MovedDirectories {
    fn record(&mut self, from: &Path, to: &Path) {
        let previous = spellings(from);
        let current = trailing_separator(path_text(to));
        let keys: Vec<String> = self.targets.keys().cloned().collect();
        for key in keys {
            if let Some(value) = self.targets.get(&key).cloned()
                && previous.contains(&value)
            {
                self.targets.insert(key, current.clone());
            }
        }
        for key in previous {
            self.targets.insert(key, current.clone());
        }
    }

    fn forget(&mut self, current: &[PathBuf]) {
        let mut active = HashSet::new();
        for dir in current {
            for spelling in spellings(dir) {
                active.insert(spelling);
            }
        }
        let entries: Vec<(String, String)> = self
            .targets
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in entries {
            if active.contains(&key) || key == value {
                self.targets.remove(&key);
            }
        }
    }

    fn relocate(&self, filename: &Path, parent: Option<&Path>) -> PathBuf {
        let filename_text = path_text(filename);
        let mut from = "";
        for dir in self.targets.keys() {
            if filename_text.starts_with(dir) && dir.len() > from.len() {
                from = dir;
            }
        }
        if from.is_empty()
            || parent
                .map(|parent| path_text(parent).starts_with(from))
                .unwrap_or(false)
        {
            return filename.to_path_buf();
        }
        let Some(target) = self.targets.get(from) else {
            return filename.to_path_buf();
        };
        let relocated = PathBuf::from(format!("{}{}", target, &filename_text[from.len()..]));
        if relocated.exists() {
            relocated
        } else {
            filename.to_path_buf()
        }
    }
}

/// One mutable pointer to the immutable runtime resolution.
#[derive(Debug)]
struct ResolutionRouter {
    current: Arc<CompiledResolution>,
    esm_routes: HashMap<String, Option<ParentRoutes>>,
    cjs_routes: HashMap<PathBuf, Option<ParentRoutes>>,
    linked_targets: BTreeMap<String, PathBuf>,
    moved: MovedDirectories,
}

impl ResolutionRouter {
    fn new(resolution: RuntimeResolution) -> Self {
        Self {
            linked_targets: resolution
                .linked_roots
                .iter()
                .map(|root| (root.name.clone(), root.real_path.clone()))
                .collect(),
            current: Arc::new(compile_resolution(&resolution)),
            esm_routes: HashMap::new(),
            cjs_routes: HashMap::new(),
            moved: MovedDirectories::default(),
        }
    }

    fn replace(&mut self, successor: RuntimeResolution) -> Result<(), ResolutionReplaceError> {
        let entries: BTreeMap<String, RuntimeResolutionEntry> = successor
            .entries
            .iter()
            .cloned()
            .map(|entry| (entry.name.clone(), entry))
            .collect();
        if successor.profiles_dir != self.current.profiles_dir
            || successor.profile_dir != self.current.profile_dir
        {
            return Err(ResolutionReplaceError::ProfileScopeChange(
                "profile resolution: a successor cannot change its profile scope".to_owned(),
            ));
        }
        let mut rejected = Vec::new();
        let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (name, current) in &self.current.entries {
            let next = entries.get(name);
            if next.is_none() && current.entry.scope == RuntimeResolutionScope::Profile {
                continue;
            }
            if let Some(next) = next
                && current.entry.scope == RuntimeResolutionScope::Profile
                && next.scope == RuntimeResolutionScope::Profile
            {
                if current.real_dir == canonical_path(&next.package_dir) {
                    continue;
                }
                rejected.push(format!(
                    "profile resolution: replacing {} requires a process restart",
                    serde_json::to_string(name).unwrap_or_default()
                ));
                continue;
            }
            let restart = match next {
                None => true,
                Some(next) => {
                    !same_resolution(&current.entry.package_dir, &next.package_dir)
                        || (current.entry.scope == RuntimeResolutionScope::Installation
                            && !same_resolution(&current.entry.declarer, &next.declarer))
                        || (current.entry.scope == RuntimeResolutionScope::Installation
                            && current.entry.version != next.version)
                        || current.entry.scope != next.scope
                }
            };
            if restart {
                rejected.push(format!(
                    "profile resolution: replacing {} requires a process restart",
                    serde_json::to_string(name).unwrap_or_default()
                ));
            }
        }
        for name in &successor.local_package_names {
            if !self.current.local_package_names.contains(name)
                && self.current.entries.contains_key(name)
            {
                rejected.push(format!(
                    "profile resolution: overriding {} locally requires a process restart",
                    serde_json::to_string(name).unwrap_or_default()
                ));
            }
        }
        let mut targets = self.linked_targets.clone();
        for (name, previous) in self.linked_targets.clone() {
            let root = successor
                .linked_roots
                .iter()
                .find(|candidate| candidate.name == name);
            let entry = entries.get(&name);
            let target = root.map(|root| root.real_path.clone()).or_else(|| {
                entry.and_then(|entry| {
                    (entry.scope == RuntimeResolutionScope::Profile)
                        .then(|| canonical_path(&entry.package_dir))
                })
            });
            let Some(target) = target else { continue };
            if same_resolution(&previous, &target) {
                continue;
            }
            moves.push((previous, target.clone()));
            targets.insert(name, target);
        }
        if !rejected.is_empty() {
            return Err(ResolutionReplaceError::RestartRequired(
                ResolutionRestartRequired::new(rejected.join("; ")),
            ));
        }
        let next = compile_resolution(&successor);
        for root in &successor.linked_roots {
            targets.insert(root.name.clone(), root.real_path.clone());
        }
        self.linked_targets = targets;
        for (from, to) in moves {
            self.moved.record(&from, &to);
        }
        let mut current = Vec::new();
        for entry in next.entries.values() {
            current.push(entry.real_dir.clone());
        }
        for root in &successor.linked_roots {
            current.push(root.real_path.clone());
        }
        self.moved.forget(&current);
        self.current = Arc::new(next);
        self.esm_routes.clear();
        self.cjs_routes.clear();
        Ok(())
    }

    fn relocate(&self, filename: &Path, parent: Option<&Path>) -> PathBuf {
        self.moved.relocate(filename, parent)
    }

    /// Node applies its realpath step before the moved-link relocation step.
    fn relocate_resolved(&self, filename: &Path, parent: Option<&Path>) -> PathBuf {
        self.relocate(&canonical_path(filename), parent)
    }

    fn create_parent_routes(
        parent: PathBuf,
        resolution: &CompiledResolution,
    ) -> Option<ParentRoutes> {
        find_interception_layer(&parent, resolution)
            .map(|layer| ParentRoutes::new(parent.clone(), layer))
    }

    fn parent_routes_url_snapshot(&mut self, parent_url: &str) -> Option<(String, ParentRoutes)> {
        if let Some(existing) = self.esm_routes.get(parent_url) {
            return existing
                .clone()
                .map(|routes| (parent_url.to_owned(), routes));
        }
        let routes = file_url_to_path(parent_url)
            .ok()
            .and_then(|parent| Self::create_parent_routes(parent, &self.current));
        self.esm_routes
            .insert(parent_url.to_owned(), routes.clone());
        routes.map(|routes| (parent_url.to_owned(), routes))
    }

    fn parent_routes_path_snapshot(&mut self, parent: &Path) -> Option<(PathBuf, ParentRoutes)> {
        if let Some(existing) = self.cjs_routes.get(parent) {
            return existing
                .clone()
                .map(|routes| (parent.to_path_buf(), routes));
        }
        let routes = Self::create_parent_routes(parent.to_path_buf(), &self.current);
        self.cjs_routes.insert(parent.to_path_buf(), routes.clone());
        routes.map(|routes| (parent.to_path_buf(), routes))
    }

    fn cache_url_state(&mut self, key: &str, request: &str, state: ResolutionRouteState) {
        if let Some(Some(routes)) = self.esm_routes.get_mut(key) {
            routes.requests.insert(request.to_owned(), state);
        }
    }

    fn cache_path_state(&mut self, key: &Path, request: &str, state: ResolutionRouteState) {
        if let Some(Some(routes)) = self.cjs_routes.get_mut(key) {
            routes.requests.insert(request.to_owned(), state);
        }
    }

    fn update_cached_esm(&mut self, key: &str, request: &str, result: &ResolveResult) {
        if let Some(Some(routes)) = self.esm_routes.get_mut(key)
            && let Some(state) = routes.requests.get_mut(request)
        {
            state.esm = Some(result.clone());
        }
    }

    fn update_cached_cjs(&mut self, key: &Path, request: &str, result: &Path) {
        if let Some(Some(routes)) = self.cjs_routes.get_mut(key)
            && let Some(state) = routes.requests.get_mut(request)
        {
            state.cjs = Some(result.to_path_buf());
        }
    }

    fn route_local_package(
        &mut self,
        request: &str,
        key: &str,
        parent_routes: &ParentRoutes,
    ) -> Option<ResolutionRouteState> {
        let name = bare_package_name(request)?;
        if !matches!(
            parent_routes.layer,
            InterceptionLayer::Profile { active: true, .. }
        ) || !self.current.local_package_names.contains(&name)
        {
            return None;
        }
        let state = ResolutionRouteState::new(ResolutionRoute::Native { package_dir: None });
        self.cache_url_state(key, request, state.clone());
        Some(state)
    }

    fn route_scoped(
        &mut self,
        request: &str,
        key: &str,
        parent_routes: &ParentRoutes,
        flavor: ModuleFlavor,
    ) -> Option<ResolutionRouteState> {
        let memo = matches!(parent_routes.layer, InterceptionLayer::Profile { .. });
        let name = bare_package_name(request)?;
        if matches!(self_reference_name(&parent_routes.parent), SelfReferenceName::Name(ref own) if own == &name)
            || matches!(
                self_reference_name(&parent_routes.parent),
                SelfReferenceName::InvalidManifest
            )
        {
            let state = ResolutionRouteState::new(ResolutionRoute::Native { package_dir: None });
            if memo {
                self.cache_url_state(key, request, state.clone());
            }
            return Some(state);
        }
        if parent_routes.layer == InterceptionLayer::Linked {
            return Some(self.route_linked(request, &name, &parent_routes.parent, flavor));
        }
        let InterceptionLayer::Profile {
            active,
            local_prefix,
            native_after,
            after,
        } = &parent_routes.layer
        else {
            return None;
        };
        let target = self.current.entries.get(&name);
        let mut candidates = Vec::new();
        for search_path in package_search_paths(&parent_routes.parent) {
            if !path_text(&search_path).starts_with(local_prefix) {
                break;
            }
            if let Some(candidate) = local_package_candidate(&search_path, &name, flavor) {
                candidates.push(candidate);
            }
        }
        if let Some(selected) = candidates.first() {
            let mut state = ResolutionRouteState::new(ResolutionRoute::Native {
                package_dir: Some(selected.clone()),
            });
            state.package_dir = Some(selected.clone());
            if memo {
                self.cache_url_state(key, request, state.clone());
            }
            return Some(state);
        }
        let route = if let Some(target) = target
            && (target.entry.scope == RuntimeResolutionScope::Installation || *active)
        {
            ResolutionRoute::Interception {
                entry: target.entry.clone(),
                after: after.clone(),
            }
        } else {
            ResolutionRoute::NativeAfterInterception {
                parent: native_after.clone(),
            }
        };
        let state = ResolutionRouteState::new(route);
        if memo && matches!(state.route, ResolutionRoute::Interception { .. }) {
            self.cache_url_state(key, request, state.clone());
        }
        Some(state)
    }

    fn route_linked(
        &self,
        _request: &str,
        name: &str,
        parent: &Path,
        flavor: ModuleFlavor,
    ) -> ResolutionRouteState {
        let Some(target) = self.current.entries.get(name) else {
            return ResolutionRouteState::new(ResolutionRoute::Native { package_dir: None });
        };
        let ancestors = node_module_paths(parent.parent().unwrap_or_else(|| Path::new(".")));
        let ancestor_set: HashSet<PathBuf> = ancestors.iter().cloned().collect();
        for search_path in &ancestors {
            let directory = search_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(PathBuf::new);
            if ancestor_set.contains(search_path) && read_peer_names(&directory).contains(name) {
                return ResolutionRouteState::new(ResolutionRoute::Interception {
                    entry: target.entry.clone(),
                    after: directory
                        .parent()
                        .unwrap_or(directory.as_path())
                        .join("package.json"),
                });
            }
            if let Some(candidate) = local_package_candidate(search_path, name, flavor) {
                let mut state = ResolutionRouteState::new(ResolutionRoute::Native {
                    package_dir: Some(candidate.clone()),
                });
                state.package_dir = Some(candidate);
                return state;
            }
        }
        ResolutionRouteState::new(ResolutionRoute::Native { package_dir: None })
    }

    fn route_url(&mut self, request: &str, parent_url: &str) -> Option<ResolutionRouteState> {
        let (key, parent_routes) = self.parent_routes_url_snapshot(parent_url)?;
        if let Some(cached) = parent_routes.requests.get(request) {
            return Some(cached.clone());
        }
        if let Some(local) = self.route_local_package(request, &key, &parent_routes) {
            return Some(local);
        }
        self.route_scoped(request, &key, &parent_routes, ModuleFlavor::Esm)
    }

    fn route_path(
        &mut self,
        request: &str,
        parent: &Path,
        cacheable: bool,
        conditions: &BTreeSet<String>,
    ) -> Option<ResolutionRouteState> {
        let (key, parent_routes) = self.parent_routes_path_snapshot(parent)?;
        if cacheable && let Some(cached) = parent_routes.requests.get(request) {
            return Some(cached.clone());
        }
        // Reuse the scoped algorithm, then transfer profile memoization to the
        // CommonJS route table rather than the ESM URL table.
        let name = bare_package_name(request)?;
        if matches!(self_reference_name(&parent_routes.parent), SelfReferenceName::Name(ref own) if own == &name)
            || matches!(
                self_reference_name(&parent_routes.parent),
                SelfReferenceName::InvalidManifest
            )
        {
            return Some(ResolutionRouteState::new(ResolutionRoute::Native {
                package_dir: None,
            }));
        }
        if parent_routes.layer == InterceptionLayer::Linked {
            return Some(self.route_linked(
                request,
                &name,
                &parent_routes.parent,
                ModuleFlavor::Cjs,
            ));
        }
        let InterceptionLayer::Profile {
            active,
            local_prefix,
            native_after,
            after,
        } = &parent_routes.layer
        else {
            return None;
        };
        let mut candidates = Vec::new();
        let mut local_search_paths = Vec::new();
        for search_path in package_search_paths(&parent_routes.parent) {
            if !path_text(&search_path).starts_with(local_prefix) {
                break;
            }
            local_search_paths.push(search_path.clone());
            if let Some(candidate) = local_package_candidate(&search_path, &name, ModuleFlavor::Cjs)
            {
                candidates.push(candidate);
            }
        }
        let mut selected = None;
        let mut selected_resolved = None;
        if !candidates.is_empty() {
            match native_resolve_bare(
                request,
                &parent_routes.parent,
                ModuleFlavor::Cjs,
                conditions,
                Some(local_search_paths),
            ) {
                Ok(resolved) => {
                    selected = candidates.iter().find(|candidate| {
                        local_candidate_owns_resolution(candidate, &resolved, request, &name)
                    });
                    if selected.is_some() {
                        selected_resolved = Some(resolved);
                    }
                }
                // A miss that did not select a package leaves the interception
                // layer available; a failure inside a selected package remains fatal.
                Err(error) if error.code == "MODULE_NOT_FOUND" && error.path.is_none() => {}
                Err(_) => {
                    selected = candidates.first();
                }
            }
        }
        let state = if let Some(selected) = selected {
            let mut state = ResolutionRouteState::new(ResolutionRoute::Native {
                package_dir: Some(selected.clone()),
            });
            state.package_dir = Some(selected.clone());
            state.cjs = selected_resolved;
            state
        } else {
            let route = if let Some(target) = self.current.entries.get(&name)
                && (target.entry.scope == RuntimeResolutionScope::Installation || *active)
            {
                ResolutionRoute::Interception {
                    entry: target.entry.clone(),
                    after: after.clone(),
                }
            } else {
                ResolutionRoute::NativeAfterInterception {
                    parent: native_after.clone(),
                }
            };
            ResolutionRouteState::new(route)
        };
        if cacheable
            && matches!(
                state.route,
                ResolutionRoute::Interception { .. } | ResolutionRoute::Native { .. }
            )
        {
            self.cache_path_state(&key, request, state.clone());
        }
        Some(state)
    }

    fn package_dir(&mut self, specifier: &str, parent_url: &str) -> Option<PathBuf> {
        let name = bare_package_name(specifier)?;
        let state = self.route_url(&name, parent_url);
        if let Some(state) = &state {
            if let ResolutionRoute::Interception { entry, .. } = &state.route {
                return Some(entry.package_dir.clone());
            }
            if let Some(package_dir) = &state.package_dir {
                return Some(package_dir.clone());
            }
        }
        let parent = match state.as_ref().map(|state| &state.route) {
            Some(ResolutionRoute::NativeAfterInterception { parent }) => parent.clone(),
            _ => file_url_to_path(parent_url).ok()?,
        };
        let found = native_package_dir(&parent, &name)?;
        if let Some(mut state) = state {
            state.package_dir = Some(found.clone());
            self.cache_url_state(parent_url, &name, state);
        }
        Some(found)
    }
}

fn read_manifest(package_dir: &Path) -> Result<Option<Value>, ResolutionError> {
    let manifest_path = package_dir.join("package.json");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let contents = fs::read_to_string(&manifest_path).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_PACKAGE_CONFIG",
            format!("Invalid package config {manifest_path:?}: {error}"),
        )
        .with_path(&manifest_path)
    })?;
    let manifest = serde_json::from_str::<Value>(&contents).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_PACKAGE_CONFIG",
            format!("Invalid package config {manifest_path:?}: {error}"),
        )
        .with_path(&manifest_path)
    })?;
    Ok(Some(manifest))
}

fn conditionally_resolve(
    value: &Value,
    conditions: &BTreeSet<String>,
) -> Result<Option<String>, ResolutionError> {
    match value {
        Value::String(target) => Ok(Some(target.clone())),
        Value::Null => Ok(None),
        Value::Array(entries) => {
            let mut last_error = None;
            for entry in entries {
                match conditionally_resolve(entry, conditions) {
                    Ok(Some(target)) => return Ok(Some(target)),
                    Ok(None) => continue,
                    Err(error) => last_error = Some(error),
                }
            }
            match last_error {
                Some(error) => Err(error),
                None => Ok(None),
            }
        }
        Value::Object(map) => {
            for (condition, target) in map {
                if condition != "default" && conditions.contains(condition) {
                    return conditionally_resolve(target, conditions);
                }
            }
            if let Some(target) = map.get("default") {
                return conditionally_resolve(target, conditions);
            }
            Ok(None)
        }
        _ => Err(ResolutionError::new(
            "ERR_INVALID_PACKAGE_TARGET",
            "Invalid package target",
        )),
    }
}

fn pattern_resolve(
    key: &str,
    subpath: &str,
    value: &Value,
    conditions: &BTreeSet<String>,
) -> Result<Option<String>, ResolutionError> {
    let Some(star) = key.find('*') else {
        return Ok(None);
    };
    let prefix = &key[..star];
    let suffix = &key[star + 1..];
    if !subpath.starts_with(prefix) || !subpath.ends_with(suffix) {
        return Ok(None);
    }
    let matched = &subpath[prefix.len()..subpath.len().saturating_sub(suffix.len())];
    let Some(mut target) = conditionally_resolve(value, conditions)? else {
        return Ok(None);
    };
    target = target.replacen('*', matched, 1);
    Ok(Some(target))
}

fn exports_target(
    exports: &Value,
    subpath: &str,
    conditions: &BTreeSet<String>,
    manifest_path: &Path,
) -> Result<String, ResolutionError> {
    let not_exported = || {
        ResolutionError::new(
            "ERR_PACKAGE_PATH_NOT_EXPORTED",
            format!(
                "Package subpath '{subpath}' is not defined by \"exports\" in {}",
                path_text(manifest_path)
            ),
        )
        .with_path(manifest_path)
    };
    let target = if let Value::Object(map) = exports
        && map.keys().any(|key| key.starts_with('.'))
    {
        let value = map.get(subpath);
        let mut resolved = match value {
            Some(value) => conditionally_resolve(value, conditions)?,
            None => None,
        };
        if resolved.is_none() {
            let mut best: Option<(&String, &Value)> = None;
            for (key, value) in map {
                let Some(star) = key.find('*') else { continue };
                let prefix = &key[..star];
                let suffix = &key[star + 1..];
                if subpath.starts_with(prefix)
                    && subpath.ends_with(suffix)
                    && best.is_none_or(|(selected, _)| {
                        let selected_star = selected.find('*').unwrap_or(selected.len());
                        prefix.len() > selected[..selected_star].len()
                    })
                {
                    best = Some((key, value));
                }
            }
            if let Some((key, value)) = best {
                resolved = pattern_resolve(key, subpath, value, conditions)?;
            }
        }
        resolved.ok_or_else(not_exported)?
    } else if subpath == "." {
        conditionally_resolve(exports, conditions)?.ok_or_else(not_exported)?
    } else {
        return Err(not_exported());
    };
    if !target.starts_with("./") || target.split('/').any(|part| part == "..") {
        return Err(ResolutionError::new(
            "ERR_INVALID_PACKAGE_TARGET",
            format!(
                "Invalid \"exports\" target {target:?} defined for '{subpath}' in {}",
                path_text(manifest_path)
            ),
        )
        .with_path(manifest_path));
    }
    Ok(target)
}

fn resolve_as_file(path: &Path, flavor: ModuleFlavor) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    if flavor != ModuleFlavor::Cjs {
        return None;
    }
    for extension in [".js", ".json", ".node"] {
        let candidate = PathBuf::from(format!("{}{extension}", path_text(path)));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_index(path: &Path) -> Option<PathBuf> {
    for name in ["index.js", "index.json", "index.node"] {
        let candidate = path.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_as_directory(
    path: &Path,
    flavor: ModuleFlavor,
    _conditions: &BTreeSet<String>,
) -> Result<Option<PathBuf>, ResolutionError> {
    if !path.is_dir() {
        return Ok(None);
    }
    if let Some(manifest) = read_manifest(path)? {
        if let Some(main) = manifest.get("main").and_then(Value::as_str) {
            let target = path.join(main);
            if let Some(file) = resolve_as_file(&target, flavor) {
                return Ok(Some(file));
            }
            if let Some(file) = resolve_index(&target) {
                return Ok(Some(file));
            }
            return Err(ResolutionError::new(
                "MODULE_NOT_FOUND",
                format!("Cannot find module '{}'", path_text(target)),
            )
            .with_path(path));
        }
    }
    if flavor == ModuleFlavor::Cjs {
        return Ok(resolve_index(path));
    }
    let index = path.join("index.js");
    Ok(index.is_file().then_some(index))
}

fn directory_import(path: &Path, importer: Option<&Path>) -> ResolutionError {
    let mut message = format!(
        "Directory import '{}' is not supported resolving ES modules",
        path_text(path)
    );
    if let Some(importer) = importer {
        message.push_str(&format!(" imported from {}", path_text(importer)));
    }
    ResolutionError::new("ERR_UNSUPPORTED_DIR_IMPORT", message).with_path(path)
}

pub(crate) fn module_not_found(
    request: &str,
    importer: Option<&Path>,
    require_stack: Vec<PathBuf>,
) -> ResolutionError {
    let mut message = format!("Cannot find module '{request}'");
    if let Some(importer) = importer {
        message.push_str(&format!(" imported from {}", path_text(importer)));
    }
    if !require_stack.is_empty() {
        message.push_str("\nRequire stack:");
        for path in &require_stack {
            message.push_str(&format!("\n- {}", path_text(path)));
        }
    }
    ResolutionError::new("MODULE_NOT_FOUND", message).with_require_stack(require_stack)
}

fn resolve_package_dir(
    package_dir: &Path,
    subpath: &str,
    flavor: ModuleFlavor,
    conditions: &BTreeSet<String>,
    importer: Option<&Path>,
    require_stack: Vec<PathBuf>,
    request: &str,
) -> Result<PathBuf, ResolutionError> {
    let manifest_path = package_dir.join("package.json");
    let manifest = read_manifest(package_dir)?;
    if let Some(exports) = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("exports"))
        .filter(|exports| !exports.is_null())
    {
        let target = exports_target(exports, subpath, conditions, &manifest_path)?;
        let file = package_dir.join(target.trim_start_matches("./"));
        if file.is_file() {
            return Ok(file);
        }
        if flavor == ModuleFlavor::Esm && file.is_dir() {
            return Err(directory_import(&file, importer));
        }
        return Err(module_not_found(request, importer, require_stack).with_path(&file));
    }
    if subpath != "." {
        let relative = subpath.trim_start_matches("./");
        let target = package_dir.join(relative);
        if flavor == ModuleFlavor::Esm && target.is_dir() {
            return Err(directory_import(&target, importer));
        }
        if let Some(file) = resolve_as_file(&target, flavor) {
            return Ok(file);
        }
        if let Some(file) = resolve_as_directory(&target, flavor, conditions)? {
            return Ok(file);
        }
        return Err(module_not_found(request, importer, require_stack));
    }
    if let Some(main) = manifest
        .as_ref()
        .and_then(|manifest| manifest.get("main"))
        .and_then(Value::as_str)
    {
        let target = package_dir.join(main);
        if let Some(file) = resolve_as_file(&target, flavor) {
            return Ok(file);
        }
        if let Some(file) = resolve_index(&target) {
            return Ok(file);
        }
        return Err(module_not_found(request, importer, require_stack).with_path(package_dir));
    }
    if let Some(file) = resolve_index(package_dir) {
        return Ok(file);
    }
    let error = module_not_found(request, importer, require_stack);
    if manifest.is_some() {
        Err(error.with_path(package_dir))
    } else {
        Err(error)
    }
}

fn package_subpath(request: &str, name: &str) -> String {
    if request == name {
        ".".to_owned()
    } else {
        format!(".{}", &request[name.len()..])
    }
}

pub(crate) fn native_resolve_bare(
    request: &str,
    parent_file: &Path,
    flavor: ModuleFlavor,
    conditions: &BTreeSet<String>,
    search_paths: Option<Vec<PathBuf>>,
) -> Result<PathBuf, ResolutionError> {
    let Some(name) = bare_package_name(request) else {
        return Err(module_not_found(
            request,
            Some(parent_file),
            vec![parent_file.to_path_buf()],
        ));
    };
    let subpath = package_subpath(request, &name);
    let paths = search_paths.unwrap_or_else(|| package_search_paths(parent_file));
    for search_path in &paths {
        let candidate = join_package_name(search_path, &name);
        if candidate.is_dir() {
            match resolve_package_dir(
                &candidate,
                &subpath,
                flavor,
                conditions,
                Some(parent_file),
                vec![parent_file.to_path_buf()],
                request,
            ) {
                Ok(file) => return Ok(file),
                // A miss that never selected a file continues Node's outer
                // node_modules lookup; package-config, exports, and selected-file
                // failures remain fatal at the first owning copy.
                Err(error) if error.code == "MODULE_NOT_FOUND" && error.path.is_none() => {}
                Err(error) => return Err(error),
            }
        }
        if flavor == ModuleFlavor::Cjs && subpath == "." {
            if candidate.is_file() {
                return Ok(candidate);
            }
            for extension in [".js", ".json", ".node"] {
                let file = PathBuf::from(format!("{}{extension}", path_text(&candidate)));
                if file.is_file() {
                    return Ok(file);
                }
            }
        }
    }
    Err(module_not_found(
        request,
        Some(parent_file),
        vec![parent_file.to_path_buf()],
    ))
}

fn package_type_of(file: &Path) -> Option<String> {
    let mut current = file.parent()?.to_path_buf();
    loop {
        let manifest_path = current.join("package.json");
        if let Ok(contents) = fs::read_to_string(&manifest_path)
            && let Ok(manifest) = serde_json::from_str::<Value>(&contents)
        {
            return manifest
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(Some("commonjs".to_owned()));
        }
        if current.file_name().and_then(|name| name.to_str()) == Some("node_modules") {
            return None;
        }
        let next = current.parent()?.to_path_buf();
        if next == current {
            return None;
        }
        current = next;
    }
}

fn format_for_file(file: &Path) -> ModuleFormat {
    match file.extension().and_then(|extension| extension.to_str()) {
        Some("mjs") => ModuleFormat::Module,
        Some("cjs") | Some("node") => ModuleFormat::Commonjs,
        Some("json") => ModuleFormat::Json,
        Some("wasm") => ModuleFormat::Wasm,
        _ if package_type_of(file).as_deref() == Some("module") => ModuleFormat::Module,
        _ => ModuleFormat::Commonjs,
    }
}

pub(crate) fn result_for_file(file: &Path) -> ResolveResult {
    let file = canonical_path(file);
    ResolveResult {
        format: format_for_file(&file),
        url: path_to_file_url(&file),
    }
}

fn owning_manifest(parent: &Path) -> Option<(PathBuf, Value)> {
    let mut current = parent.parent()?.to_path_buf();
    loop {
        let manifest_path = current.join("package.json");
        if manifest_path.is_file() {
            let contents = fs::read_to_string(&manifest_path).ok()?;
            let manifest = serde_json::from_str::<Value>(&contents).ok()?;
            return Some((manifest_path, manifest));
        }
        if current.file_name().and_then(|name| name.to_str()) == Some("node_modules") {
            return None;
        }
        let next = current.parent()?.to_path_buf();
        if next == current {
            return None;
        }
        current = next;
    }
}

pub(crate) fn imports_target(
    parent: &Path,
    request: &str,
    conditions: &BTreeSet<String>,
) -> Result<Option<(String, PathBuf)>, ResolutionError> {
    let Some((manifest_path, manifest)) = owning_manifest(parent) else {
        return Ok(None);
    };
    let Some(imports) = manifest.get("imports").and_then(Value::as_object) else {
        return Ok(None);
    };
    let mut value = imports.get(request);
    let mut pattern_key: Option<&String> = None;
    if value.is_none() {
        for (key, candidate) in imports {
            if !key.contains('*') {
                continue;
            }
            let star = key.find('*').unwrap_or(key.len());
            let prefix = &key[..star];
            let suffix = &key[star + 1..];
            if request.starts_with(prefix)
                && request.ends_with(suffix)
                && pattern_key.is_none_or(|selected| {
                    prefix.len() > {
                        let star = selected.find('*').unwrap_or(selected.len());
                        selected[..star].len()
                    }
                })
            {
                value = Some(candidate);
                pattern_key = Some(key);
            }
        }
    }
    let Some(value) = value else { return Ok(None) };
    let mut target = conditionally_resolve(value, conditions)?.ok_or_else(|| {
        ResolutionError::new(
            "ERR_PACKAGE_IMPORT_NOT_DEFINED",
            format!(
                "Package import {request:?} is not defined in {}",
                path_text(&manifest_path)
            ),
        )
        .with_path(&manifest_path)
    })?;
    if let Some(key) = pattern_key {
        let star = key.find('*').unwrap_or(key.len());
        let prefix = &key[..star];
        let suffix = &key[star + 1..];
        let matched = &request[prefix.len()..request.len().saturating_sub(suffix.len())];
        target = target.replacen('*', matched, 1);
    }
    Ok(Some((target, manifest_path)))
}

pub(crate) fn resolve_file_url_specifier(
    request: &str,
    parent_url: &str,
) -> Result<Option<PathBuf>, ResolutionError> {
    if request.starts_with("file:") {
        return Ok(Some(file_url_to_path(request)?));
    }
    if request.starts_with('/') || request.starts_with('\\') {
        return Ok(Some(normalize_absolute(request)));
    }
    if !(request.starts_with("./")
        || request.starts_with("../")
        || request == "."
        || request == "..")
    {
        return Ok(None);
    }
    let base = Url::parse(parent_url).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_URL",
            format!("Invalid URL {parent_url}: {error}"),
        )
    })?;
    let joined = base.join(request).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_URL",
            format!("Invalid relative URL {request}: {error}"),
        )
    })?;
    let path = joined.to_file_path().map_err(|_| {
        ResolutionError::new(
            "ERR_INVALID_FILE_URL_PATH",
            format!("The file URL path must be absolute: {joined}"),
        )
    })?;
    Ok(Some(path))
}

fn rewrite_imported_package_error(
    mut error: ResolutionError,
    routed_parent_url: &str,
    parent_url: &str,
) -> ResolutionError {
    if !matches!(
        error.code.as_str(),
        "ERR_MODULE_NOT_FOUND" | "ERR_PACKAGE_PATH_NOT_EXPORTED"
    ) {
        return error;
    }
    let mut message = error.message.replace(routed_parent_url, parent_url);
    if let (Ok(routed_path), Ok(parent_path)) = (
        file_url_to_path(routed_parent_url),
        file_url_to_path(parent_url),
    ) {
        message = message.replace(&path_text(routed_path), &path_text(parent_path));
    }
    error.message = message;
    error
}

fn conditions_are_defaults(conditions: &BTreeSet<String>, flavor: ModuleFlavor) -> bool {
    let expected: BTreeSet<String> = match flavor {
        ModuleFlavor::Esm => ["node".to_owned(), "import".to_owned()]
            .into_iter()
            .collect(),
        ModuleFlavor::Cjs => ["node".to_owned(), "require".to_owned()]
            .into_iter()
            .collect(),
    };
    conditions == &expected
}

impl ResolutionRouter {
    fn resolve_esm(
        &mut self,
        request: &str,
        parent_url: &str,
        conditions: &BTreeSet<String>,
    ) -> Result<ResolveResult, ResolutionError> {
        if is_builtin(request) {
            return Ok(ResolveResult {
                format: ModuleFormat::Builtin,
                url: if request.starts_with("node:") {
                    request.to_owned()
                } else {
                    format!("node:{request}")
                },
            });
        }
        if let Some(file) = resolve_file_url_specifier(request, parent_url)? {
            if file.is_file() {
                let parent = file_url_to_path(parent_url).ok();
                let relocated = self.relocate_resolved(&file, parent.as_deref());
                return Ok(result_for_file(&relocated));
            }
            if file.is_dir() {
                return Err(directory_import(
                    &file,
                    file_url_to_path(parent_url).ok().as_deref(),
                ));
            }
            return Err(ResolutionError::new(
                "ERR_MODULE_NOT_FOUND",
                format!("Cannot find module '{request}' imported from {parent_url}"),
            )
            .with_path(file));
        }
        let parent_path = file_url_to_path(parent_url)?;
        if request.starts_with('#') {
            if let Some((target, manifest_path)) =
                imports_target(&parent_path, request, conditions)?
            {
                if bare_package_name(&target).is_some() {
                    let manifest_url = path_to_file_url(&manifest_path);
                    return self
                        .resolve_esm(&target, &manifest_url, conditions)
                        .map_err(|error| {
                            rewrite_imported_package_error(error, &manifest_url, parent_url)
                        });
                }
                if target.starts_with("./") || target.starts_with("../") {
                    let file = manifest_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&target);
                    if file.is_file() {
                        return Ok(result_for_file(&file));
                    }
                    return Err(ResolutionError::new(
                        "ERR_MODULE_NOT_FOUND",
                        format!("Cannot find module '{target}' imported from {parent_url}"),
                    )
                    .with_path(file));
                }
                return Err(ResolutionError::new(
                    "ERR_UNSUPPORTED_PACKAGE_IMPORT",
                    format!("Invalid package imports target {target:?}"),
                )
                .with_path(manifest_path));
            }
        }
        let Some(name) = bare_package_name(request) else {
            return Err(ResolutionError::new(
                "ERR_MODULE_NOT_FOUND",
                format!("Cannot find module '{request}' imported from {parent_url}"),
            ));
        };
        let subpath = package_subpath(request, &name);
        if let Some(package_dir) = self_reference_package(&parent_path, &name) {
            let file = resolve_package_dir(
                &package_dir,
                &subpath,
                ModuleFlavor::Esm,
                conditions,
                Some(&parent_path),
                Vec::new(),
                request,
            )?;
            let relocated = self.relocate_resolved(&file, Some(&parent_path));
            return Ok(result_for_file(&relocated));
        }
        let state = self.route_url(request, parent_url);
        if let Some(cached) = state.as_ref().and_then(|state| state.esm.clone()) {
            if let Ok(url) = Url::parse(&cached.url)
                && let Ok(file) = url.to_file_path()
            {
                let relocated = self.relocate_resolved(&file, Some(&parent_path));
                if relocated != file {
                    return Ok(result_for_file(&relocated));
                }
            }
            return Ok(cached);
        }
        let file = match state.as_ref().map(|state| &state.route) {
            Some(ResolutionRoute::Interception { entry, .. }) => resolve_package_dir(
                &entry.package_dir,
                &subpath,
                ModuleFlavor::Esm,
                conditions,
                Some(&parent_path),
                Vec::new(),
                request,
            )?,
            Some(ResolutionRoute::NativeAfterInterception { parent }) => {
                native_resolve_bare(request, parent, ModuleFlavor::Esm, conditions, None)?
            }
            _ => native_resolve_bare(request, &parent_path, ModuleFlavor::Esm, conditions, None)?,
        };
        let relocated = self.relocate_resolved(&file, Some(&parent_path));
        let result = result_for_file(&relocated);
        if state.is_some() {
            self.update_cached_esm(parent_url, request, &result);
        }
        Ok(result)
    }

    fn resolve_cjs(
        &mut self,
        request: &str,
        parent: &Path,
        explicit_paths: Option<Vec<PathBuf>>,
        conditions: &BTreeSet<String>,
    ) -> Result<PathBuf, ResolutionError> {
        let cacheable = conditions_are_defaults(conditions, ModuleFlavor::Cjs);
        let bypass_interception = explicit_paths.is_some();
        if explicit_paths.is_some() && bare_package_name(request).is_some() {
            let paths = explicit_paths.map(|roots| {
                roots
                    .into_iter()
                    .flat_map(|root| node_module_paths(&root))
                    .collect()
            });
            return native_resolve_bare(request, parent, ModuleFlavor::Cjs, conditions, paths)
                .map(|file| self.relocate_resolved(&file, Some(parent)));
        }
        if is_builtin(request) {
            return Ok(PathBuf::from(request));
        }
        if request.starts_with("./")
            || request.starts_with("../")
            || request.starts_with('/')
            || request.starts_with('\\')
        {
            let base = if request.starts_with('/') || request.starts_with('\\') {
                normalize_absolute(request)
            } else {
                parent
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(request)
            };
            if let Some(file) = resolve_as_file(&base, ModuleFlavor::Cjs) {
                return Ok(self.relocate_resolved(&file, Some(parent)));
            }
            if let Some(file) = resolve_as_directory(&base, ModuleFlavor::Cjs, conditions)? {
                return Ok(self.relocate_resolved(&file, Some(parent)));
            }
            return Err(module_not_found(request, None, vec![parent.to_path_buf()]).with_path(base));
        }
        if request.starts_with('#') {
            if let Some((target, manifest_path)) = imports_target(parent, request, conditions)? {
                if bare_package_name(&target).is_some() {
                    let anchor = manifest_path.clone();
                    return self
                        .resolve_cjs(&target, &anchor, None, conditions)
                        .map_err(|error| {
                            rewrite_imported_package_error(
                                error,
                                &path_to_file_url(&manifest_path),
                                &path_to_file_url(parent),
                            )
                        });
                }
                if target.starts_with("./") || target.starts_with("../") {
                    let base = manifest_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(target);
                    if let Some(file) = resolve_as_file(&base, ModuleFlavor::Cjs) {
                        return Ok(file);
                    }
                    return Err(
                        module_not_found(request, None, vec![parent.to_path_buf()]).with_path(base)
                    );
                }
            }
        }
        let Some(name) = bare_package_name(request) else {
            return Err(module_not_found(request, None, vec![parent.to_path_buf()]));
        };
        let subpath = package_subpath(request, &name);
        if let Some(package_dir) = self_reference_package(parent, &name) {
            return resolve_package_dir(
                &package_dir,
                &subpath,
                ModuleFlavor::Cjs,
                conditions,
                None,
                vec![parent.to_path_buf()],
                request,
            )
            .map(|file| self.relocate_resolved(&file, Some(parent)));
        }
        let state = if bypass_interception {
            None
        } else {
            self.route_path(request, parent, cacheable, conditions)
        };
        let Some(state) = state else {
            return native_resolve_bare(request, parent, ModuleFlavor::Cjs, conditions, None)
                .map(|file| self.relocate_resolved(&file, Some(parent)));
        };
        if let Some(cached) = &state.cjs {
            return Ok(self.relocate_resolved(cached, Some(parent)));
        }
        let file = match &state.route {
            ResolutionRoute::Native { .. } => {
                native_resolve_bare(request, parent, ModuleFlavor::Cjs, conditions, None)?
            }
            ResolutionRoute::NativeAfterInterception { parent: anchor } => {
                native_resolve_bare(request, anchor, ModuleFlavor::Cjs, conditions, None)?
            }
            ResolutionRoute::Interception { entry, after } => {
                match resolve_package_dir(
                    &entry.package_dir,
                    &subpath,
                    ModuleFlavor::Cjs,
                    conditions,
                    None,
                    vec![parent.to_path_buf()],
                    request,
                ) {
                    Ok(file) => file,
                    Err(error) if error.code == "MODULE_NOT_FOUND" && error.path.is_none() => {
                        native_resolve_bare(request, after, ModuleFlavor::Cjs, conditions, None)?
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        let relocated = self.relocate_resolved(&file, Some(parent));
        if cacheable {
            self.update_cached_cjs(parent, request, &relocated);
        }
        Ok(relocated)
    }
}

/// Resolve an ESM specifier through the ordinary filesystem package lookup,
/// without consulting a runtime interception generation.
pub(crate) fn resolve_native_esm(
    request: &str,
    parent_url: &str,
    conditions: &BTreeSet<String>,
) -> Result<ResolveResult, ResolutionError> {
    if is_builtin(request) {
        return Ok(ResolveResult {
            format: ModuleFormat::Builtin,
            url: if request.starts_with("node:") {
                request.to_owned()
            } else {
                format!("node:{request}")
            },
        });
    }
    if let Some(file) = resolve_file_url_specifier(request, parent_url)? {
        if file.is_file() {
            return Ok(result_for_file(&file));
        }
        if file.is_dir() {
            return Err(directory_import(
                &file,
                file_url_to_path(parent_url).ok().as_deref(),
            ));
        }
        return Err(ResolutionError::new(
            "ERR_MODULE_NOT_FOUND",
            format!("Cannot find module '{request}' imported from {parent_url}"),
        )
        .with_path(file));
    }
    let parent_path = file_url_to_path(parent_url)?;
    if request.starts_with('#')
        && let Some((target, manifest_path)) = imports_target(&parent_path, request, conditions)?
    {
        if bare_package_name(&target).is_some() {
            let manifest_url = path_to_file_url(&manifest_path);
            return resolve_native_esm(&target, &manifest_url, conditions)
                .map_err(|error| rewrite_imported_package_error(error, &manifest_url, parent_url));
        }
        if target.starts_with("./") || target.starts_with("../") {
            let file = manifest_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(&target);
            if file.is_file() {
                return Ok(result_for_file(&file));
            }
            return Err(ResolutionError::new(
                "ERR_MODULE_NOT_FOUND",
                format!("Cannot find module '{target}' imported from {parent_url}"),
            )
            .with_path(file));
        }
    }
    let file = native_resolve_bare(request, &parent_path, ModuleFlavor::Esm, conditions, None)?;
    Ok(result_for_file(&file))
}

#[derive(Debug)]
struct RuntimeInterceptionInner {
    router: RwLock<ResolutionRouter>,
    disposed: Mutex<bool>,
}

/// Active interception in one isolate.
///
/// In Rust this is an explicit resolver object. `dispose` is idempotent and
/// mirrors restoration of the patched JavaScript loader: subsequent host
/// integrations must stop consulting this object, while direct calls remain
/// deterministic for diagnostics just as methods on the old TypeScript handle did.
#[derive(Clone, Debug)]
pub struct RuntimeInterception {
    inner: Arc<RuntimeInterceptionInner>,
}

impl RuntimeInterception {
    /// Locate a bare package without requiring one of its exports.
    pub fn package_dir(&self, specifier: &str, parent_url: &str) -> Option<PathBuf> {
        self.inner
            .router
            .write()
            .expect("resolution router poisoned")
            .package_dir(specifier, parent_url)
    }

    /// Atomically publish a complete successor and fresh caches.
    pub fn replace(&self, successor: RuntimeResolution) -> Result<(), ResolutionReplaceError> {
        self.inner
            .router
            .write()
            .expect("resolution router poisoned")
            .replace(successor)
    }

    /// Mark this interception disposed. Disposal is idempotent and reverse-order
    /// safe, matching restoration of the original resolver methods in Node.
    pub fn dispose(&self) {
        *self.inner.disposed.lock().expect("interception poisoned") = true;
    }

    /// Whether the owning service has disposed this interception.
    pub fn is_disposed(&self) -> bool {
        *self.inner.disposed.lock().expect("interception poisoned")
    }

    /// Resolve an ESM specifier using the published routing generation.
    pub fn resolve_esm(
        &self,
        request: &str,
        parent_url: &str,
    ) -> Result<ResolveResult, ResolutionError> {
        self.resolve_esm_with_conditions(
            request,
            parent_url,
            &["node".to_owned(), "import".to_owned()],
        )
    }

    /// Resolve an ESM specifier with explicit condition names.
    pub fn resolve_esm_with_conditions(
        &self,
        request: &str,
        parent_url: &str,
        conditions: &[String],
    ) -> Result<ResolveResult, ResolutionError> {
        let conditions = conditions.iter().cloned().collect();
        self.inner
            .router
            .write()
            .expect("resolution router poisoned")
            .resolve_esm(request, parent_url, &conditions)
    }

    /// Resolve a CommonJS specifier from an importing filename.
    pub fn resolve_cjs(&self, request: &str, parent: &Path) -> Result<PathBuf, ResolutionError> {
        self.resolve_cjs_with_options(request, parent, None, None)
    }

    /// Resolve a CommonJS specifier with explicit lookup roots or conditions.
    pub fn resolve_cjs_with_options(
        &self,
        request: &str,
        parent: &Path,
        explicit_paths: Option<Vec<PathBuf>>,
        condition_list: Option<Vec<String>>,
    ) -> Result<PathBuf, ResolutionError> {
        let conditions: BTreeSet<String> = condition_list
            .unwrap_or_else(|| {
                ["node".to_owned(), "require".to_owned()]
                    .into_iter()
                    .collect()
            })
            .into_iter()
            .collect();
        self.inner
            .router
            .write()
            .expect("resolution router poisoned")
            .resolve_cjs(request, parent, explicit_paths, &conditions)
    }
}

/// Install one runtime resolution as the interception for native resolution calls.
pub fn install_runtime_interception(resolution: RuntimeResolution) -> RuntimeInterception {
    RuntimeInterception {
        inner: Arc::new(RuntimeInterceptionInner {
            router: RwLock::new(ResolutionRouter::new(resolution)),
            disposed: Mutex::new(false),
        }),
    }
}

fn worker_resolution_slot() -> &'static Mutex<Option<RuntimeResolution>> {
    static SLOT: OnceLock<Mutex<Option<RuntimeResolution>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Disposer restoring the previous worker-resolution environment data.
pub struct WorkerResolutionRegistration {
    restore: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl fmt::Debug for WorkerResolutionRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WorkerResolutionRegistration")
    }
}

impl WorkerResolutionRegistration {
    pub fn dispose(mut self) {
        if let Some(restore) = self.restore.take() {
            restore();
        }
    }
}

impl Drop for WorkerResolutionRegistration {
    fn drop(&mut self) {
        if let Some(restore) = self.restore.take() {
            restore();
        }
    }
}

/// Publish one runtime resolution for Harness-owned workers.
pub fn register_worker_resolution(resolution: RuntimeResolution) -> WorkerResolutionRegistration {
    let previous = {
        let mut slot = worker_resolution_slot()
            .lock()
            .expect("worker resolution poisoned");
        std::mem::replace(&mut *slot, Some(resolution))
    };
    WorkerResolutionRegistration {
        restore: Some(Box::new(move || {
            *worker_resolution_slot()
                .lock()
                .expect("worker resolution poisoned") = previous;
        })),
    }
}

/// Read the currently inherited worker resolution, when one was registered.
pub fn inherited_worker_resolution() -> Option<RuntimeResolution> {
    worker_resolution_slot()
        .lock()
        .expect("worker resolution poisoned")
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u093a::profile::{LinkedRoot, RuntimeResolutionScope};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "dsh-u093d-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn empty_resolution(root: &Path) -> RuntimeResolution {
        RuntimeResolution {
            profiles_dir: root.join("profiles"),
            profile_dir: Some(root.join("profiles/web")),
            local_package_names: Vec::new(),
            entries: Vec::new(),
            linked_roots: Vec::new(),
        }
    }

    #[test]
    fn bare_package_name_matches_package_request_boundaries() {
        assert_eq!(bare_package_name("left-pad"), Some("left-pad".into()));
        assert_eq!(bare_package_name("left-pad/x"), Some("left-pad".into()));
        assert_eq!(
            bare_package_name("@deepseek-ai/dsh-core/x"),
            Some("@deepseek-ai/dsh-core".into())
        );
        assert_eq!(bare_package_name("@scope"), None);
        assert_eq!(bare_package_name("./left-pad"), None);
        assert_eq!(bare_package_name("#imports"), None);
        assert_eq!(bare_package_name("node:fs"), None);
        assert_eq!(bare_package_name("https://example.test/x"), None);
    }

    #[test]
    fn package_dir_prefers_the_installation_entry_at_the_profile_layer() {
        let root = temp_root();
        let profile = root.join("profiles/web");
        let installed = root.join("global/node_modules/@deepseek-ai/dsh-core");
        write(&profile.join("entry.mjs"), "");
        write(
            &installed.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh-core","version":"1.0.0"}"#,
        );
        let mut resolution = empty_resolution(&root);
        resolution.entries.push(RuntimeResolutionEntry {
            name: "@deepseek-ai/dsh-core".into(),
            package_dir: installed.clone(),
            version: Some("1.0.0".into()),
            declarer: root.join("global/node_modules/@deepseek-ai/dsh/package.json"),
            scope: RuntimeResolutionScope::Installation,
        });
        let interception = install_runtime_interception(resolution);
        assert_eq!(
            interception.package_dir(
                "@deepseek-ai/dsh-core/subpath",
                &path_to_file_url(profile.join("entry.mjs")),
            ),
            Some(installed)
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn replacement_rejects_retained_installation_changes_atomically() {
        let root = temp_root();
        let resolution = empty_resolution(&root);
        let mut changed = resolution.clone();
        changed.entries.push(RuntimeResolutionEntry {
            name: "left-pad".into(),
            package_dir: root.join("one"),
            version: None,
            declarer: root.join("declarer/package.json"),
            scope: RuntimeResolutionScope::Installation,
        });
        let interception = install_runtime_interception(changed.clone());
        let mut rejected = changed;
        rejected.entries[0].version = Some("2.0.0".into());
        let error = interception.replace(rejected).unwrap_err();
        assert!(error.to_string().contains("left-pad"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn worker_registration_restores_the_previous_generation() {
        let root = temp_root();
        let first = empty_resolution(&root);
        let mut second = first.clone();
        second.local_package_names.push("local".into());
        let outer = register_worker_resolution(first.clone());
        let inner = register_worker_resolution(second.clone());
        assert_eq!(inherited_worker_resolution(), Some(second));
        inner.dispose();
        assert_eq!(inherited_worker_resolution(), Some(first));
        outer.dispose();
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn conditional_exports_select_import_and_require_targets() {
        let root = temp_root();
        let package = root.join("node_modules/left-pad");
        write(
            &package.join("package.json"),
            r#"{"name":"left-pad","exports":{"import":"./index.mjs","require":"./index.cjs"}}"#,
        );
        write(&package.join("index.mjs"), "export {};\n");
        write(&package.join("index.cjs"), "module.exports = {};\n");
        let importer = root.join("profiles/web/entry.mjs");
        write(&importer, "");
        let mut resolution = empty_resolution(&root);
        resolution.entries.push(RuntimeResolutionEntry {
            name: "left-pad".into(),
            package_dir: package.clone(),
            version: None,
            declarer: package.join("package.json"),
            scope: RuntimeResolutionScope::Installation,
        });
        let interception = install_runtime_interception(resolution);
        let esm = interception
            .resolve_esm("left-pad", &path_to_file_url(&importer))
            .unwrap();
        assert!(esm.url.ends_with("index.mjs"));
        let cjs = interception.resolve_cjs("left-pad", &importer).unwrap();
        assert!(cjs.ends_with("index.cjs"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn cjs_continues_above_the_interception_layer_after_a_legacy_subpath_miss() {
        let root = temp_root();
        let home = root.join("home");
        let profile = home.join("profiles/web");
        let installed = root.join("install/node_modules/@deepseek-ai/dsh-core");
        write(&profile.join("entry.cjs"), "");
        write(
            &installed.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh-core","main":"./index.cjs"}"#,
        );
        write(
            &installed.join("index.cjs"),
            "module.exports = {};
",
        );
        let ancestor = home.join("node_modules/@deepseek-ai/dsh-core/sub.cjs");
        write(
            &ancestor,
            "module.exports = {};
",
        );
        let mut resolution = RuntimeResolution {
            profiles_dir: home.join("profiles"),
            profile_dir: Some(profile.clone()),
            local_package_names: Vec::new(),
            entries: Vec::new(),
            linked_roots: Vec::new(),
        };
        resolution.entries.push(RuntimeResolutionEntry {
            name: "@deepseek-ai/dsh-core".into(),
            package_dir: installed,
            version: None,
            declarer: root.join("install/package.json"),
            scope: RuntimeResolutionScope::Installation,
        });
        let interception = install_runtime_interception(resolution);
        assert_eq!(
            interception
                .resolve_cjs("@deepseek-ai/dsh-core/sub.cjs", &profile.join("entry.cjs"))
                .unwrap(),
            canonical_path(ancestor)
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn linked_roots_are_scoped_unless_inside_the_installation() {
        let root = temp_root();
        let linked = root.join("linked");
        write(&linked.join("plugin.js"), "");
        let resolution = RuntimeResolution {
            linked_roots: vec![LinkedRoot {
                name: "plugin".into(),
                real_path: linked.clone(),
            }],
            ..empty_resolution(&root)
        };
        let interception = install_runtime_interception(resolution);
        assert!(
            interception
                .package_dir("missing", &path_to_file_url(linked.join("plugin.js")))
                .is_none()
        );
        fs::remove_dir_all(root).ok();
    }
}
