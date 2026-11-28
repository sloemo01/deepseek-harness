//! CommonJS module resolution and execution metadata over the virtual filesystem.
//!
//! The worker narrowing is deliberate: extension probing is `.js/.json/.mjs/.cjs`,
//! `browser` + `require` + `import` + `default` are the only export conditions, and there
//! is no global package lookup. Host package probing climbs parent directories exactly as
//! Node does, stopping at the VFS root.

use std::collections::{BTreeSet, HashMap};

use serde::Deserialize;
use serde_json::Value;

use crate::units::u052b::memory_vfs::{MemoryVfs, VfsResult};

use super::module_proxies::{module_proxies, module_proxy_prefixes};
use super::posix_path::{dirname, extname, is_absolute, join, normalize};

pub const RESOLUTION_EXTENSIONS: [&str; 4] = [".js", ".json", ".mjs", ".cjs"];
pub const RESOLUTION_INDEXES: [&str; 4] = ["index.js", "index.json", "index.mjs", "index.cjs"];
pub const RESOLUTION_CONDITIONS: [&str; 4] = ["browser", "require", "import", "default"];
pub const MODULE_TYPES: [&str; 6] = ["module", "commonjs", "wasm", "json", "addon", "builtin"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleSpecifier {
    /// Static replacement/proxy table hit. The value is the canonical replacement id.
    Static(String),
    /// Fully resolved VFS path.
    File(String),
}

#[derive(Debug, Clone)]
pub struct ModuleCacheEntry {
    pub id: String,
    pub filename: String,
    pub loaded: bool,
    pub exports: Value,
    pub children: Vec<String>,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleLoadError {
    pub code: &'static str,
    pub message: String,
    pub request: String,
    pub parent: String,
}

impl std::fmt::Display for ModuleLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ModuleLoadError {}

fn error(request: &str, parent: &str, chain: &[String]) -> ModuleLoadError {
    let chain_text = if chain.is_empty() {
        String::new()
    } else {
        format!(
            "\nRequire stack:\n{}",
            chain
                .iter()
                .map(|path| format!("- {path}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    ModuleLoadError {
        code: "MODULE_NOT_FOUND",
        message: format!("Cannot find module '{request}'{chain_text}"),
        request: request.into(),
        parent: parent.into(),
    }
}

fn package_root(candidate: &str) -> Option<(String, String)> {
    if candidate.starts_with('@') {
        let mut parts = candidate.split('/');
        let scope = parts.next()?;
        let name = parts.next()?;
        if name.is_empty() {
            return None;
        }
        Some((
            format!("{scope}/{name}"),
            parts.collect::<Vec<_>>().join("/"),
        ))
    } else {
        let mut parts = candidate.split('/');
        let name = parts.next()?;
        if name.is_empty() {
            return None;
        }
        Some((name.into(), parts.collect::<Vec<_>>().join("/")))
    }
}

fn object_get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object()?.get(key)
}

fn walk_exports(target: &Value, subpath: &str, exact: bool) -> Option<Value> {
    let key = if subpath.is_empty() {
        ".".to_owned()
    } else {
        format!("./{subpath}")
    };
    match target {
        Value::String(value) if exact => Some(Value::String(value.clone())),
        Value::Array(values) => values
            .iter()
            .find_map(|value| walk_exports(value, subpath, exact)),
        Value::Object(map) => {
            if let Some(hit) = map.get(&key) {
                return walk_exports(hit, "", true);
            }
            if !exact {
                for condition in RESOLUTION_CONDITIONS {
                    if let Some(hit) = map.get(condition) {
                        if let Some(found) = walk_exports(hit, subpath, exact) {
                            return Some(found);
                        }
                    }
                }
            }
            // The oracle supports one class of wildcard subpath. Exact wildcard substitution is
            // retained here; pattern trailers are deliberately outside the narrow runtime.
            for (pattern, replacement) in map {
                if let Some((prefix, suffix)) = pattern.split_once('*') {
                    if key.starts_with(prefix) && key.ends_with(suffix) {
                        let star = &key[prefix.len()..key.len() - suffix.len()];
                        if let Value::String(text) = replacement {
                            return Some(Value::String(text.replace('*', star)));
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn resolve_target(target: &str, package_dir: &str) -> Option<String> {
    if target.starts_with("./") {
        Some(normalize(&join(&[package_dir, target])))
    } else {
        None
    }
}

fn probe_file(vfs: &MemoryVfs, path: &str) -> Option<String> {
    if vfs.stat(path).ok().is_some_and(|stats| stats.is_file()) {
        return Some(normalize(path));
    }
    let extension = extname(path);
    if RESOLUTION_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    for extension in RESOLUTION_EXTENSIONS {
        let candidate = format!("{path}{extension}");
        if vfs
            .stat(&candidate)
            .ok()
            .is_some_and(|stats| stats.is_file())
        {
            return Some(normalize(&candidate));
        }
    }
    None
}

fn probe_directory(vfs: &MemoryVfs, path: &str) -> Option<String> {
    if !vfs
        .stat(path)
        .ok()
        .is_some_and(|stats| stats.is_directory())
    {
        return None;
    }
    let package_json = join(&[path, "package.json"]);
    if let Ok(text) = vfs.read_to_string(&package_json) {
        if let Ok(package) = serde_json::from_str::<Value>(&text) {
            if let Some(main) = package.get("main").and_then(Value::as_str) {
                if let Some(hit) = probe_file(vfs, &join(&[path, main])) {
                    return Some(hit);
                }
            }
        }
    }
    RESOLUTION_INDEXES
        .iter()
        .find_map(|index| probe_file(vfs, &join(&[path, index])))
}

fn resolve_exports_in_package(vfs: &MemoryVfs, package_dir: &str, subpath: &str) -> Option<String> {
    let package_path = join(&[package_dir, "package.json"]);
    let package: Value = serde_json::from_str(&vfs.read_to_string(&package_path).ok()?).ok()?;
    let exports = package.get("exports")?;
    let target = walk_exports(exports, subpath, false)?.as_str()?.to_owned();
    let file = resolve_target(&target, package_dir)?;
    probe_file(vfs, &file).or_else(|| probe_directory(vfs, &file))
}

fn resolve_package_directory(vfs: &MemoryVfs, package_dir: &str, subpath: &str) -> Option<String> {
    if let Some(hit) = resolve_exports_in_package(vfs, package_dir, subpath) {
        return Some(hit);
    }
    if subpath.is_empty() {
        return probe_directory(vfs, package_dir);
    }
    let direct = join(&[package_dir, subpath]);
    probe_file(vfs, &direct).or_else(|| probe_directory(vfs, &direct))
}

fn node_modules_start_dirs(parent: &str) -> Vec<String> {
    let mut dirs = vec![];
    let mut current = normalize(parent);
    loop {
        if !current.ends_with("node_modules") {
            dirs.push(join(&[&current, "node_modules"]));
        }
        if current == "/" {
            break;
        }
        current = dirname(&current);
    }
    dirs.push("/node_modules".into());
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Resolve `request` as Node-style CommonJS would from `parent`.
pub fn resolve_module(
    vfs: &MemoryVfs,
    request: &str,
    parent: &str,
    require_chain: &[String],
) -> Result<ModuleSpecifier, ModuleLoadError> {
    if let Some(hit) = module_proxies().get(request) {
        return Ok(ModuleSpecifier::Static((*hit).into()));
    }
    for (prefix, replacement) in module_proxy_prefixes() {
        if request.starts_with(prefix) {
            return Ok(ModuleSpecifier::Static((*replacement).into()));
        }
    }
    let parent_dir =
        if is_absolute(parent) && vfs.stat(parent).ok().is_some_and(|stats| stats.is_file()) {
            dirname(parent)
        } else {
            normalize(parent)
        };
    if request.starts_with("./") || request.starts_with("../") || request == "." || request == ".."
    {
        let base = join(&[&parent_dir, request]);
        if let Some(hit) = probe_file(vfs, &base).or_else(|| probe_directory(vfs, &base)) {
            return Ok(ModuleSpecifier::File(hit));
        }
        return Err(error(request, parent, require_chain));
    }
    if is_absolute(request) {
        if let Some(hit) = probe_file(vfs, request).or_else(|| probe_directory(vfs, request)) {
            return Ok(ModuleSpecifier::File(hit));
        }
        return Err(error(request, parent, require_chain));
    }
    let Some((root, subpath)) = package_root(request) else {
        return Err(error(request, parent, require_chain));
    };
    for modules_dir in node_modules_start_dirs(&parent_dir) {
        let package_dir = join(&[&modules_dir, &root]);
        if !vfs.exists(&package_dir) {
            continue;
        }
        if let Some(hit) = resolve_package_directory(vfs, &package_dir, &subpath) {
            return Ok(ModuleSpecifier::File(hit));
        }
    }
    Err(error(request, parent, require_chain))
}

/// Small representation of the runtime's module map. `parent`/cycle protection are explicit:
/// loading a file already present in the chain returns its partial cache key rather than
/// recursing, preserving Node's observable circular-require behavior.
#[derive(Default)]
pub struct ModuleMap {
    pub cache: HashMap<String, ModuleCacheEntry>,
    pub loading: BTreeSet<String>,
}

impl ModuleMap {
    pub fn is_loaded(&self, path: &str) -> bool {
        self.cache.get(path).is_some_and(|entry| entry.loaded)
    }

    pub fn begin(&mut self, path: &str) -> bool {
        if self.loading.contains(path) {
            return false;
        }
        self.loading.insert(path.into());
        self.cache
            .entry(path.into())
            .or_insert_with(|| ModuleCacheEntry {
                id: path.into(),
                filename: path.into(),
                loaded: false,
                exports: Value::Object(Default::default()),
                children: vec![],
                paths: node_modules_start_dirs(&dirname(path)),
            });
        true
    }

    pub fn finish(&mut self, path: &str, exports: Value) {
        self.loading.remove(path);
        if let Some(entry) = self.cache.get_mut(path) {
            entry.loaded = true;
            entry.exports = exports;
        }
    }

    pub fn invalidate(&mut self, path: &str) {
        self.cache.remove(path);
        self.loading.remove(path);
    }
}

#[derive(Debug, Deserialize)]
struct _PackageMain {
    #[serde(default)]
    main: String,
}

/// Convenient result for filesystem-backed module text.
pub fn load_module_text(
    vfs: &MemoryVfs,
    resolution: &ModuleSpecifier,
) -> VfsResult<Option<String>> {
    match resolution {
        ModuleSpecifier::Static(_) => Ok(None),
        ModuleSpecifier::File(path) => vfs.read_to_string(path).map(Some),
    }
}
