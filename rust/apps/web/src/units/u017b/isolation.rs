//! Product bundle-input isolation behavior behind `apps/web/product-isolation.ts`.
//!
//! The native implementation keeps the same emitted-output graph walk, worker
//! input accounting, stylesheet input accounting, diagnostics, and experimental
//! package ownership checks without embedding Rollup or Vite.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};

use super::katex::WebBuildError;

pub const DEPENDENCY_ANALYSIS_PLUGIN: &str = "dsh-browser-dependency-analysis";
pub const PRODUCT_CHUNK_INPUTS_PLUGIN: &str = "dsh-product-web-chunk-inputs";
pub const PRODUCT_BUNDLE_ISOLATION_PLUGIN: &str = "dsh-product-web-bundle-isolation";
pub const WORKER_BUILD_INPUTS_PLUGIN: &str = "dsh-worker-build-inputs";
pub const ANALYSIS_WRITE_ERROR: &str = "browser dependency analysis requires build.write: false";
pub const CSS_INSTRUMENTATION_ERROR: &str =
    "Web product isolation: Vite CSS input instrumentation is unavailable";

/// Dependency-disclosure builds deliberately leave third-party imports external
/// and must not write output.
pub fn require_non_writing_analysis(write: bool) -> Result<(), WebBuildError> {
    if !write {
        Ok(())
    } else {
        Err(WebBuildError(ANALYSIS_WRITE_ERROR.into()))
    }
}

/// Static identities of the two product isolation build plugins.
pub fn product_web_bundle_isolation_plugin_names() -> [&'static str; 2] {
    [PRODUCT_CHUNK_INPUTS_PLUGIN, PRODUCT_BUNDLE_ISOLATION_PLUGIN]
}

/// The emitted chunk fields used to follow the product's actual output graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebOutputChunk {
    pub file_name: String,
    #[serde(default)]
    pub preliminary_file_name: Option<String>,
    #[serde(default)]
    pub facade_module_id: Option<String>,
    #[serde(default)]
    pub modules: BTreeMap<String, dsh_prelude::serde_json::Value>,
    #[serde(default)]
    pub imports: Vec<String>,
    #[serde(default)]
    pub dynamic_imports: Vec<String>,
    #[serde(default)]
    pub implicitly_loaded_before: Vec<String>,
    #[serde(default)]
    pub referenced_files: Vec<String>,
    #[serde(default)]
    pub vite_metadata: Option<WebViteMetadata>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebViteMetadata {
    #[serde(default)]
    pub imported_css: BTreeSet<String>,
    #[serde(default)]
    pub imported_assets: BTreeSet<String>,
}

/// Original file names provide ownership for emitted, non-CSS assets.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebOutputAsset {
    pub file_name: String,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub original_file_names: Vec<String>,
}

/// Vite output bundle item restricted to the fields needed by this check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WebOutputItem {
    #[serde(rename = "chunk")]
    Chunk(WebOutputChunk),
    #[serde(rename = "asset")]
    Asset(WebOutputAsset),
}

impl WebOutputItem {
    pub fn file_name(&self) -> &str {
        match self {
            Self::Chunk(chunk) => &chunk.file_name,
            Self::Asset(asset) => &asset.file_name,
        }
    }
}

pub type WebOutputBundle = BTreeMap<String, WebOutputItem>;

/// Retained source edges, including CSS modules whose pure output chunks Vite removes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebModuleInfo {
    pub imported_ids: Vec<String>,
    pub dynamically_imported_ids: Vec<String>,
    pub is_external: bool,
    pub is_included: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AssetReference {
    host: String,
    file: String,
    reference_type: AssetReferenceType,
}

/// Vite `renderBuiltUrl` reference type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetReferenceType {
    Asset,
    Public,
}

/// Experimental npm package names whose unprefixed names are retained by policy.
pub const EXPERIMENTAL_PACKAGE_NAME_EXCEPTIONS: &[&str] = &[
    "@deepseek-ai/dsh-cua",
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-cua-macos",
    "@deepseek-ai/dsh-cua-mcp",
    "@deepseek-ai/dsh-cua-windows",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-tool-session-query",
    "@deepseek-ai/dsh-session-title-all-prompts-llm",
    "@deepseek-ai/dsh-tool-terminal",
    "@deepseek-ai/dsh-terminal-panel",
    "@deepseek-ai/dsh-tool-ralph",
    "@deepseek-ai/dsh-skill-badge",
    "@deepseek-ai/dsh-hook-protocol",
    "@deepseek-ai/dsh-hooks-claude-code",
    "@deepseek-ai/dsh-hooks-codex",
    "@deepseek-ai/dsh-webhook",
    "@deepseek-ai/dsh-webhook-github",
    "@deepseek-ai/dsh-forge-gitlab",
    "@deepseek-ai/dsh-deepseek-chat-import",
];

pub const EXPERIMENTAL_PACKAGE_NAME_PREFIX: &str = "@deepseek-ai/dsh-experimental-";

/// Identify an experimental npm package independently of its installed directory.
pub fn is_experimental_package_name(name: &str) -> bool {
    name.starts_with(EXPERIMENTAL_PACKAGE_NAME_PREFIX)
        || EXPERIMENTAL_PACKAGE_NAME_EXCEPTIONS.contains(&name)
}

fn is_reference_delimiter(byte: u8) -> bool {
    byte == b'/'
        || byte == b'@'
        || byte == b'?'
        || byte == b'#'
        || byte == b':'
        || byte.is_ascii_whitespace()
}

/// Find experimental identities in module ids, paths, subpaths, or npm aliases.
pub fn has_experimental_package_reference(reference: &str) -> bool {
    let normalized = reference.replace('\\', "/");
    let bytes = normalized.as_bytes();
    let mut position = 0usize;
    while position < bytes.len() {
        if bytes[position] == b'@'
            && (position == 0
                || bytes[position - 1] == b'/'
                || bytes[position - 1] == b':'
                || bytes[position - 1] == 0)
            && normalized[position..].starts_with("@deepseek-ai/")
        {
            let mut end = position + "@deepseek-ai/".len();
            while end < bytes.len() && !is_reference_delimiter(bytes[end]) {
                end += 1;
            }
            if is_experimental_package_name(&normalized[position..end]) {
                return true;
            }
            position = end;
        } else {
            position += 1;
        }
    }
    false
}

fn is_drive_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

fn is_absolute_cross_platform(path: &str) -> bool {
    path.starts_with('/') || is_drive_absolute(path)
}

fn normalize_path_string(path: &str) -> String {
    let absolute = path.starts_with('/');
    let drive = if is_drive_absolute(path) {
        Some(&path[..2])
    } else {
        None
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if parts.last().is_some_and(|last| *last != "..") {
                parts.pop();
            } else if !absolute && drive.is_none() {
                parts.push(part);
            }
        } else if drive.is_none_or(|drive| part != drive) {
            parts.push(part);
        }
    }
    let joined = parts.join("/");
    if let Some(drive) = drive {
        format!("{drive}/{joined}")
    } else if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

fn resolve_path(base: &Path, child: &str) -> PathBuf {
    let child_path = Path::new(child);
    let joined = if child_path.is_absolute() || is_drive_absolute(child) {
        PathBuf::from(child)
    } else {
        base.join(child)
    };
    PathBuf::from(normalize_path_string(
        &joined.to_string_lossy().replace('\\', "/"),
    ))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&input[index + 1..index + 3], 16) {
                output.push(value);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Recover physical ownership from queries, filesystem URLs, and virtual path wrappers.
pub fn physical_bundle_input(id: &str) -> Option<String> {
    let slash = id.replace('\\', "/");
    let mut clean = slash
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_start_matches('\0')
        .to_owned();
    if clean.starts_with("file://") {
        let without_scheme = clean.trim_start_matches("file://");
        let without_host = without_scheme
            .strip_prefix("localhost")
            .unwrap_or(without_scheme);
        clean = percent_decode(without_host);
    }
    if clean.starts_with("/@fs/") {
        clean = clean["/@fs/".len()..].to_owned();
        if !is_absolute_cross_platform(&clean) {
            clean = format!("/{clean}");
        }
    }
    if !is_absolute_cross_platform(&clean) {
        let mut wrapped = None;
        for (index, _) in clean.match_indices(':') {
            let tail = &clean[index + 1..];
            if tail.starts_with('/') || is_drive_absolute(tail) {
                wrapped = Some(tail);
                break;
            }
        }
        clean = wrapped?.to_owned();
    }
    Some(normalize_path_string(&clean))
}

/// Filesystem/package ownership checker used by the Web product graph walk.
pub struct BundleInputIsolation {
    packages: std::cell::RefCell<HashMap<String, Option<String>>>,
    repository: PathBuf,
    label: String,
}

impl BundleInputIsolation {
    pub fn new(repository: impl Into<PathBuf>, label: impl Into<String>) -> Self {
        Self {
            packages: std::cell::RefCell::new(HashMap::new()),
            repository: repository.into(),
            label: label.into(),
        }
    }

    /// Discard package metadata before a new build or watch rebuild.
    pub fn reset(&mut self) {
        self.packages.get_mut().clear();
    }

    /// Require a recorded input to have non-experimental physical and package ownership.
    pub fn assert_input(&self, id: &str) -> Result<(), WebBuildError> {
        self.check_input(id, false)
    }

    /// Check declared source-map ownership; dependency tarballs may omit upstream sources.
    pub fn assert_source_map_input(&self, id: &str) -> Result<(), WebBuildError> {
        self.check_input(id, true)
    }

    fn error(&self, message: String) -> WebBuildError {
        WebBuildError(format!("{}: {message}", self.label))
    }

    fn check_input(&self, id: &str, allow_missing: bool) -> Result<(), WebBuildError> {
        if has_experimental_package_reference(id) {
            return Err(self.error(format!("experimental input {id}")));
        }
        let Some(file) = physical_bundle_input(id) else {
            return Ok(());
        };
        let experimental_root = self.repository.join("packages/experimental");
        let file_path = Path::new(&file);
        if file_path == experimental_root || file_path.starts_with(&experimental_root) {
            return Err(self.error(format!("experimental input {id}")));
        }
        if !allow_missing && !file_path.exists() {
            return Err(self.error(format!("input {id} is missing")));
        }
        let mut existing = file_path.to_path_buf();
        while !existing.exists() {
            let Some(parent) = existing.parent().map(Path::to_path_buf) else {
                return Err(self.error(format!("input {id} has no existing filesystem root")));
            };
            if parent == existing {
                return Err(self.error(format!("input {id} has no existing filesystem root")));
            }
            existing = parent;
        }
        let canonical_existing = fs::canonicalize(&existing).map_err(|error| {
            self.error(format!(
                "input {id} has no existing filesystem root: {error}"
            ))
        })?;
        let suffix = file_path
            .strip_prefix(&existing)
            .unwrap_or_else(|_| Path::new(""));
        let canonical = resolve_path(&canonical_existing, &suffix.to_string_lossy());
        let canonical_string = canonical.to_string_lossy().replace('\\', "/");
        if canonical_string != file {
            return self.check_input(&canonical_string, allow_missing);
        }
        let parent = canonical.parent().unwrap_or_else(|| Path::new("/"));
        if let Some(name) = self.package_name(parent) {
            if is_experimental_package_name(&name) {
                return Err(self.error(format!("{id} belongs to experimental package {name}")));
            }
        }
        Ok(())
    }

    fn package_name(&self, directory: &Path) -> Option<String> {
        let key = directory.to_string_lossy().replace('\\', "/");
        if let Some(cached) = self.packages.borrow().get(&key) {
            return cached.clone();
        }
        let manifest = directory.join("package.json");
        let mut name = None;
        if manifest.exists() {
            if let Ok(content) = fs::read_to_string(&manifest) {
                if let Ok(value) =
                    dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(&content)
                {
                    if let Some(found) = value.get("name").and_then(|name| name.as_str()) {
                        name = Some(found.to_owned());
                    }
                }
            }
        }
        if name.is_none() {
            if let Some(parent) = directory.parent() {
                if parent != directory {
                    name = self.package_name(parent);
                }
            }
        }
        self.packages.borrow_mut().insert(key, name.clone());
        name
    }
}

/// Output graphs are rebuilt each time; cached transforms retain their file-input observations.
pub struct WebProductBundleIsolation {
    css_inputs: HashMap<String, BTreeSet<String>>,
    chunks: BTreeMap<String, WebOutputChunk>,
    references: Vec<AssetReference>,
    worker_inputs: HashMap<String, BTreeSet<String>>,
    inputs: BundleInputIsolation,
    web_root: PathBuf,
}

impl WebProductBundleIsolation {
    pub fn new(repository: impl Into<PathBuf>, web_root: impl Into<PathBuf>) -> Self {
        let repository = repository.into();
        Self {
            css_inputs: HashMap::new(),
            chunks: BTreeMap::new(),
            references: Vec::new(),
            worker_inputs: HashMap::new(),
            inputs: BundleInputIsolation::new(repository, "Web product isolation"),
            web_root: web_root.into(),
        }
    }

    /// Discard output graphs and package metadata before a build or watch rebuild.
    pub fn reset(&mut self) {
        self.chunks.clear();
        self.references.clear();
        self.worker_inputs.clear();
        self.inputs.reset();
    }

    /// Replace dependency observations whenever Vite transforms a module again.
    pub fn css_transform(&mut self, module: &str) {
        self.css_inputs.insert(module.into(), BTreeSet::new());
    }

    /// Record the files the actual CSS transform asks Rollup to watch.
    pub fn css_dependency(&mut self, module: &str, file: &str) {
        self.css_inputs
            .entry(module.into())
            .or_default()
            .insert(file.into());
    }

    /// Record Vite's asset URL edges without changing their rendered values.
    pub fn asset_reference(&mut self, file: &str, host: &str, reference_type: AssetReferenceType) {
        self.references.push(AssetReference {
            host: host.into(),
            file: file.into(),
            reference_type,
        });
    }

    /// Preserve pure CSS chunk inputs before Vite removes their JavaScript wrappers.
    pub fn capture_chunks(&mut self, bundle: &WebOutputBundle) {
        for item in bundle.values() {
            if let WebOutputItem::Chunk(chunk) = item {
                self.chunks.insert(chunk.file_name.clone(), chunk.clone());
            }
        }
    }

    /// Each Vite worker subbuild has one entry and owns its complete watched input set.
    pub fn worker_bundle(&mut self, bundle: &WebOutputBundle, watched_files: &[String]) {
        let mut inputs: BTreeSet<String> = watched_files.iter().cloned().collect();
        let mut entries = Vec::new();
        for item in bundle.values() {
            if let WebOutputItem::Chunk(chunk) = item {
                for id in chunk.modules.keys() {
                    inputs.insert(id.clone());
                }
                if let Some(facade) = &chunk.facade_module_id {
                    entries.push(physical_bundle_input(facade).unwrap_or_else(|| facade.clone()));
                }
            }
        }
        for file in bundle.keys().chain(entries.iter()) {
            self.worker_inputs
                .entry(file.clone())
                .or_default()
                .extend(inputs.iter().cloned());
        }
    }

    fn isolation_error(message: impl Into<String>) -> WebBuildError {
        WebBuildError(format!("Web product isolation: {}", message.into()))
    }

    /// Reject experimental ownership in everything the emitted index page can load.
    pub fn verify(
        &self,
        bundle: &WebOutputBundle,
        module_info: impl Fn(&str) -> Option<WebModuleInfo>,
    ) -> Result<(), WebBuildError> {
        let Some(WebOutputItem::Asset(html)) = bundle.get("index.html") else {
            return Err(Self::isolation_error(
                "emitted index.html is missing its original HTML input",
            ));
        };
        let expected_html = resolve_path(&self.web_root, "index.html");
        if !html
            .original_file_names
            .iter()
            .any(|file| resolve_path(&self.web_root, file) == expected_html)
        {
            return Err(Self::isolation_error(
                "emitted index.html is missing its original HTML input",
            ));
        }

        let outputs = bundle;
        let mut aliases = HashMap::<String, String>::new();
        let mut css_owners = HashMap::<String, BTreeSet<String>>::new();
        for (file, chunk) in &self.chunks {
            aliases.insert(
                chunk
                    .preliminary_file_name
                    .clone()
                    .unwrap_or_else(|| file.clone()),
                file.clone(),
            );
            if let Some(metadata) = &chunk.vite_metadata {
                for css in &metadata.imported_css {
                    css_owners
                        .entry(css.clone())
                        .or_default()
                        .extend(chunk.modules.keys().cloned());
                }
            }
        }
        for item in outputs.values() {
            if let WebOutputItem::Asset(asset) = item {
                for name in &asset.names {
                    aliases.insert(name.clone(), asset.file_name.clone());
                }
            }
        }
        let output_name = |name: &str| -> String {
            if outputs.contains_key(name) {
                return name.to_owned();
            }
            if let Some(alias) = aliases.get(name) {
                return alias.clone();
            }
            let base = Path::new(name)
                .file_name()
                .and_then(|base| base.to_str())
                .unwrap_or(name);
            aliases
                .get(base)
                .cloned()
                .unwrap_or_else(|| name.to_owned())
        };

        let mut references = HashMap::<String, Vec<AssetReference>>::new();
        for reference in &self.references {
            references
                .entry(output_name(&reference.host))
                .or_default()
                .push(reference.clone());
        }

        let mut visited_outputs = BTreeSet::new();
        let mut visited_modules = BTreeSet::new();
        let mut queue = VecDeque::from(["index.html".to_owned()]);

        fn is_stylesheet(id: &str) -> bool {
            let lower = id.to_ascii_lowercase();
            [
                ".css", ".less", ".sass", ".scss", ".styl", ".stylus", ".pcss", ".postcss", ".sss",
            ]
            .iter()
            .any(|extension| {
                lower.ends_with(extension)
                    || lower
                        .find(extension)
                        .is_some_and(|at| lower.as_bytes().get(at + extension.len()) == Some(&b'?'))
            })
        }

        fn is_worker_module(id: &str) -> bool {
            let Some((_, query)) = id.split_once('?') else {
                return false;
            };
            query
                .split('&')
                .any(|part| part == "worker" || part == "sharedworker")
        }

        let check_worker = |key: &str| -> Result<(), WebBuildError> {
            let Some(inputs) = self.worker_inputs.get(key) else {
                return Err(Self::isolation_error(format!(
                    "worker {key} has no recorded build inputs"
                )));
            };
            for input in inputs {
                self.inputs.assert_input(input)?;
            }
            Ok(())
        };

        fn check_module(
            isolation: &WebProductBundleIsolation,
            id: &str,
            module_info: &dyn Fn(&str) -> Option<WebModuleInfo>,
            visited_modules: &mut BTreeSet<String>,
            check_worker: &dyn Fn(&str) -> Result<(), WebBuildError>,
        ) -> Result<(), WebBuildError> {
            if visited_modules.contains(id) {
                return Ok(());
            }
            visited_modules.insert(id.to_owned());
            isolation.inputs.assert_input(id)?;
            let Some(info) = module_info(id) else {
                return Err(WebProductBundleIsolation::isolation_error(format!(
                    "module {id} has no Rollup module record"
                )));
            };
            if info.is_external {
                return Err(WebProductBundleIsolation::isolation_error(format!(
                    "external module {id} has no bundled input proof"
                )));
            }
            if is_stylesheet(id) && !isolation.css_inputs.contains_key(id) {
                return Err(WebProductBundleIsolation::isolation_error(format!(
                    "stylesheet {id} has no recorded transform inputs"
                )));
            }
            if is_worker_module(id) {
                check_worker(&physical_bundle_input(id).unwrap_or_else(|| id.to_owned()))?;
            }
            for file in isolation.css_inputs.get(id).into_iter().flatten() {
                isolation.inputs.assert_input(file)?;
            }
            for child in info
                .imported_ids
                .iter()
                .chain(info.dynamically_imported_ids.iter())
            {
                let Some(child_info) = module_info(child) else {
                    return Err(WebProductBundleIsolation::isolation_error(format!(
                        "module {child} has no Rollup module record"
                    )));
                };
                if child_info.is_included.unwrap_or(false) || child_info.is_external {
                    check_module(isolation, child, module_info, visited_modules, check_worker)?;
                }
            }
            Ok(())
        }

        while let Some(name) = queue.pop_front() {
            let file = output_name(&name);
            if !visited_outputs.insert(file.clone()) {
                continue;
            }
            let Some(item) = outputs.get(&file) else {
                return Err(Self::isolation_error(format!(
                    "referenced output {file} is missing"
                )));
            };
            if self.worker_inputs.contains_key(&file) {
                check_worker(&file)?;
            } else if let WebOutputItem::Chunk(chunk) = item {
                for id in chunk.modules.keys() {
                    check_module(self, id, &module_info, &mut visited_modules, &check_worker)?;
                }
                queue.extend(chunk.imports.iter().cloned());
                queue.extend(chunk.dynamic_imports.iter().cloned());
                queue.extend(chunk.implicitly_loaded_before.iter().cloned());
                queue.extend(chunk.referenced_files.iter().cloned());
                if let Some(metadata) = &chunk.vite_metadata {
                    queue.extend(metadata.imported_css.iter().cloned());
                    queue.extend(metadata.imported_assets.iter().cloned());
                }
            } else if let Some(owners) = css_owners.get(&file) {
                for id in owners {
                    check_module(self, id, &module_info, &mut visited_modules, &check_worker)?;
                }
            } else if let WebOutputItem::Asset(asset) = item {
                if asset.original_file_names.is_empty() {
                    return Err(Self::isolation_error(format!(
                        "asset {file} has no recorded original files"
                    )));
                }
                for original in &asset.original_file_names {
                    let input = resolve_path(&self.web_root, original);
                    self.inputs.assert_input(&input.to_string_lossy())?;
                }
            }
            if let Some(file_references) = references.get(&file) {
                for reference in file_references {
                    if reference.reference_type == AssetReferenceType::Public {
                        let public_root = resolve_path(&self.web_root, "public");
                        let input = resolve_path(&public_root, &reference.file);
                        self.inputs.assert_input(&input.to_string_lossy())?;
                    } else {
                        queue.push_back(reference.file.clone());
                    }
                }
            }
        }
        if visited_modules.is_empty() {
            return Err(Self::isolation_error(
                "index.html has no recorded reachable modules",
            ));
        }
        Ok(())
    }
}

/// Configuration-hook fact: dependency analysis is active when a plugin with
/// the exact analysis name is present.
pub fn dependency_analysis_active(plugin_names: &[&str]) -> bool {
    plugin_names.contains(&DEPENDENCY_ANALYSIS_PLUGIN)
}

/// Validate the exact CSS instrumentation precondition from `configResolved`.
pub fn require_css_instrumentation(css_transform_count: usize) -> Result<(), WebBuildError> {
    if css_transform_count == 1 {
        Ok(())
    } else {
        Err(WebBuildError(CSS_INSTRUMENTATION_ERROR.into()))
    }
}

/// Static browser dependency-analysis plugin identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserDependencyAnalysisPlugin {
    pub name: &'static str,
    pub apply: &'static str,
}

pub fn browser_dependency_analysis() -> BrowserDependencyAnalysisPlugin {
    BrowserDependencyAnalysisPlugin {
        name: DEPENDENCY_ANALYSIS_PLUGIN,
        apply: "build",
    }
}

impl BrowserDependencyAnalysisPlugin {
    pub fn config_resolved(&self, write: bool) -> Result<(), WebBuildError> {
        require_non_writing_analysis(write)
    }
}

/// Hook-level controller for the two-plugin `productWebBundleIsolation` array.
///
/// Rollup/Vite invocation order is preserved explicitly: `config_resolved`
/// detects analysis and validates CSS instrumentation, `build_start` resets
/// output graph observations, the pre bundle hook captures chunks, worker
/// subbuilds record their complete watched input set, and the post bundle hook
/// verifies only the product graph.
pub struct ProductWebBundleIsolationController {
    inputs: WebProductBundleIsolation,
    dependency_analysis: bool,
}

impl ProductWebBundleIsolationController {
    pub fn new(repository: impl Into<PathBuf>, web_root: impl Into<PathBuf>) -> Self {
        Self {
            inputs: WebProductBundleIsolation::new(repository, web_root),
            dependency_analysis: false,
        }
    }

    pub fn inputs(&self) -> &WebProductBundleIsolation {
        &self.inputs
    }

    pub fn inputs_mut(&mut self) -> &mut WebProductBundleIsolation {
        &mut self.inputs
    }

    pub fn dependency_analysis(&self) -> bool {
        self.dependency_analysis
    }

    /// Mirror the post plugin's `configResolved` hook. Dependency analysis
    /// returns before CSS instrumentation because it intentionally leaves
    /// third-party imports external and bypasses product verification.
    pub fn config_resolved(
        &mut self,
        plugin_names: &[&str],
        build_write: bool,
        vite_css_transform_count: usize,
    ) -> Result<(), WebBuildError> {
        self.dependency_analysis = dependency_analysis_active(plugin_names);
        if self.dependency_analysis {
            require_non_writing_analysis(build_write)?;
            return Ok(());
        }
        require_css_instrumentation(vite_css_transform_count)
    }

    pub fn build_start(&mut self) {
        self.inputs.reset();
    }

    /// Pre `generateBundle` hook of `dsh-product-web-chunk-inputs`.
    pub fn capture_chunks_pre(&mut self, bundle: &WebOutputBundle) {
        if !self.dependency_analysis {
            self.inputs.capture_chunks(bundle);
        }
    }

    /// Post `generateBundle` hook of the worker input plugin.
    pub fn worker_bundle(&mut self, bundle: &WebOutputBundle, watched_files: &[String]) {
        self.inputs.worker_bundle(bundle, watched_files);
    }

    /// `renderBuiltUrl` observer; the rendered URL itself is owned by the caller.
    pub fn asset_reference(&mut self, file: &str, host: &str, reference_type: AssetReferenceType) {
        self.inputs.asset_reference(file, host, reference_type);
    }

    pub fn css_transform(&mut self, module: &str) {
        self.inputs.css_transform(module);
    }

    pub fn css_dependency(&mut self, module: &str, file: &str) {
        self.inputs.css_dependency(module, file);
    }

    /// Post `generateBundle` product verification hook.
    pub fn verify_post(
        &self,
        bundle: &WebOutputBundle,
        module_info: impl Fn(&str) -> Option<WebModuleInfo>,
    ) -> Result<(), WebBuildError> {
        if self.dependency_analysis {
            Ok(())
        } else {
            self.inputs.verify(bundle, module_info)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_reference_detection_matches_delimiters_and_aliases() {
        assert!(has_experimental_package_reference(
            "\0virtual:@deepseek-ai/dsh-experimental-prototype/client?raw"
        ));
        assert!(has_experimental_package_reference(
            "/x/node_modules/@deepseek-ai/dsh-webhook/index.js"
        ));
        assert!(!has_experimental_package_reference(
            "/x/node_modules/@deepseek-ai/dsh-core/index.js"
        ));
    }

    #[test]
    fn physical_inputs_survive_queries_urls_wrappers_and_slashes() {
        assert_eq!(
            physical_bundle_input("/tmp/a.js?raw").as_deref(),
            Some("/tmp/a.js")
        );
        assert_eq!(
            physical_bundle_input("file:///tmp/a%20b.js?import").as_deref(),
            Some("/tmp/a b.js")
        );
        assert_eq!(
            physical_bundle_input("virtual:/tmp/a.js").as_deref(),
            Some("/tmp/a.js")
        );
        assert_eq!(
            physical_bundle_input("/@fs/tmp/a.js").as_deref(),
            Some("/tmp/a.js")
        );
        assert_eq!(physical_bundle_input("virtual:feature"), None);
    }

    #[test]
    fn missing_index_uses_the_exact_diagnostic() {
        let directory = std::env::temp_dir();
        let isolation = WebProductBundleIsolation::new(&directory, &directory);
        assert_eq!(
            isolation
                .verify(&WebOutputBundle::new(), |_| None)
                .unwrap_err()
                .to_string(),
            "Web product isolation: emitted index.html is missing its original HTML input"
        );
    }

    fn write_fixture(root: &Path, path: &str, content: &str) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn module_info_included(id: &str) -> Option<WebModuleInfo> {
        Some(WebModuleInfo {
            imported_ids: Vec::new(),
            dynamically_imported_ids: Vec::new(),
            is_external: false,
            is_included: Some(id.ends_with(".js")),
        })
    }

    fn product_graph(root: &Path, module: &str) -> (WebProductBundleIsolation, WebOutputBundle) {
        let web = root.join("apps/web");
        let mut isolation = WebProductBundleIsolation::new(root, &web);
        let chunk = WebOutputChunk {
            file_name: "assets/index.js".into(),
            modules: BTreeMap::from([(module.to_owned(), dsh_prelude::serde_json::Value::Null)]),
            ..WebOutputChunk::default()
        };
        isolation.capture_chunks(&WebOutputBundle::from([(
            "assets/index.js".into(),
            WebOutputItem::Chunk(chunk.clone()),
        )]));
        isolation.asset_reference("assets/index.js", "index.html", AssetReferenceType::Asset);
        let bundle = WebOutputBundle::from([
            (
                "index.html".into(),
                WebOutputItem::Asset(WebOutputAsset {
                    file_name: "index.html".into(),
                    names: vec!["index.html".into()],
                    original_file_names: vec!["index.html".into()],
                }),
            ),
            ("assets/index.js".into(), WebOutputItem::Chunk(chunk)),
        ]);
        (isolation, bundle)
    }

    #[test]
    fn verifier_accepts_a_recorded_product_input_and_rejects_experimental_input() {
        let root = std::env::temp_dir().join(format!("dsh-isolation-ok-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write_fixture(&root, "package.json", r#"{"name":"fixture"}"#);
        write_fixture(
            &root,
            "apps/web/package.json",
            r#"{"name":"@deepseek-ai/dsh-web-frontend"}"#,
        );
        write_fixture(
            &root,
            "apps/web/index.html",
            r#"<script type="module" src="/src/main.js"></script>"#,
        );
        write_fixture(&root, "apps/web/src/main.js", "globalThis.product=true");
        let module = root
            .join("apps/web/src/main.js")
            .to_string_lossy()
            .replace('\\', "/");
        let (isolation, bundle) = product_graph(&root, &module);
        isolation
            .verify(&bundle, |id| module_info_included(id))
            .unwrap();
        let _ = fs::remove_dir_all(&root);

        let root = std::env::temp_dir().join(format!("dsh-isolation-exp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write_fixture(
            &root,
            "apps/web/index.html",
            r#"<script type="module"></script>"#,
        );
        write_fixture(
            &root,
            "packages/experimental/prototype/package.json",
            r#"{"name":"@deepseek-ai/dsh-experimental-prototype"}"#,
        );
        write_fixture(
            &root,
            "packages/experimental/prototype/index.js",
            "globalThis.x=true",
        );
        let module = root
            .join("packages/experimental/prototype/index.js")
            .to_string_lossy()
            .replace('\\', "/");
        let (isolation, bundle) = product_graph(&root, &module);
        let error = isolation
            .verify(&bundle, |id| module_info_included(id))
            .unwrap_err();
        assert!(error.to_string().contains("experimental input"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }
}
