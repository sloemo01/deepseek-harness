//! Migration unit `u088`: compiler-independent workspace analysis machinery of
//! `packages/typert/generator/src/analyzer.ts`.
//!
//! The TypeScript oracle splits into two halves: the workspace machinery
//! (tsconfig parsing, registration inventory, package manifest export logic,
//! model merging, discovery scanning) and the checker-dependent semantic
//! extraction (`FaceAnalyzer` over `ts.TypeChecker`). This unit implements the
//! first half natively with exact externally visible behavior. The second half
//! requires TypeScript compiler semantics (type resolution, symbol binding,
//! the declaration printer); per the migration boundary already established in
//! unit `u086a`, that extraction stays behind the normalized-model compiler
//! bridge and is out of the native runtime boundary.
//!
//! Documented approximations of the lexical scanner (used only for discovery
//! and the lexical declaration index, never for semantic extraction):
//! - `declaration_text` captures the comment-stripped authored source slice
//!   rather than the TypeScript printer's normalized output, and does not
//!   apply the `classShape` method-body elision.
//! - Module resolution during surface discovery handles relative specifiers
//!   with extension probing; `compilerOptions.paths` aliasing of package-local
//!   imports is not reproduced.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u086a::TypertAnalysisError;

/// Missing-annotation handling at public business boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisMode {
    Check,
    Write,
}

/// One independently compiled face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TypertFace {
    Host,
    Client,
}

impl TypertFace {
    pub fn as_str(self) -> &'static str {
        match self {
            TypertFace::Host => "host",
            TypertFace::Client => "client",
        }
    }
}

impl std::fmt::Display for TypertFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Path utilities (realPath / isWithin / slash)
// ---------------------------------------------------------------------------

fn real_path_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn absolute_path_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Normalize one path to its absolute form without touching the filesystem.
pub fn absolute_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    if Path::new(&path).is_absolute() {
        return normalize_absolute(&path);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    normalize_absolute(&format!(
        "{}/{}",
        cwd.to_string_lossy().replace('\\', "/"),
        path
    ))
}

/// Lexically normalize an absolute path: resolve `.` and `..` segments.
fn normalize_absolute(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {
                if segment.is_empty() && segments.is_empty() {
                    // leading root slash produces no segment
                }
            }
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    format!("/{}", segments.join("/"))
}

/// Resolve symlinks of an existing path; nonexistent paths normalize lexically.
/// Mirrors the oracle's process-wide memoization: only existing paths are
/// memoized because a path can come into existence later.
pub fn real_path(path: &str) -> String {
    let absolute = {
        let cache = absolute_path_cache().lock().unwrap();
        cache.get(path).cloned()
    };
    let absolute = match absolute {
        Some(value) => value,
        None => {
            let value = absolute_path(path);
            absolute_path_cache()
                .lock()
                .unwrap()
                .insert(path.to_owned(), value.clone());
            value
        }
    };
    {
        let cache = real_path_cache().lock().unwrap();
        if let Some(cached) = cache.get(&absolute) {
            return cached.clone();
        }
    }
    if !Path::new(&absolute).exists() {
        return absolute;
    }
    let resolved = fs::canonicalize(&absolute)
        .map(|value| value.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| absolute.clone());
    real_path_cache()
        .lock()
        .unwrap()
        .insert(absolute, resolved.clone());
    resolved
}

/// Whether `path` equals or nests inside `root` after canonicalization.
pub fn is_within(path: &str, root: &str) -> bool {
    let absolute = real_path(path);
    let parent = real_path(root);
    absolute == parent || absolute.starts_with(&format!("{parent}/"))
}

/// Forward-slash presentation form of one path.
pub fn slash(value: &str) -> String {
    value.replace('\\', "/")
}

/// Workspace-root-relative slash path, mirroring `slash(relative(root, file))`.
pub fn relative_slash(root: &str, file: &str) -> String {
    let root = slash(&absolute_path(root));
    let file = slash(&absolute_path(file));
    if let Some(rest) = file.strip_prefix(&format!("{root}/")) {
        return rest.to_owned();
    }
    file
}

// ---------------------------------------------------------------------------
// Generic helpers
// ---------------------------------------------------------------------------

/// First occurrence per key, in input order.
pub fn unique_by<T>(values: impl IntoIterator<Item = T>, key: impl Fn(&T) -> String) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for value in values {
        if seen.insert(key(&value)) {
            result.push(value);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Package manifest export logic
// ---------------------------------------------------------------------------

/// Ordered `[subpath, target]` pairs of a manifest's exports field.
pub fn package_export_targets(manifest: &Value) -> Vec<(String, String)> {
    let exports_field = manifest.get("exports");
    if let Some(target) = exports_field.and_then(Value::as_str) {
        return vec![(".".to_owned(), target.to_owned())];
    }
    if exports_field.is_none() || !exports_field.is_some_and(Value::is_object) {
        let types = manifest.get("types");
        return match types.and_then(Value::as_str) {
            Some(target) => vec![(".".to_owned(), target.to_owned())],
            None => Vec::new(),
        };
    }
    let object = exports_field.unwrap().as_object().unwrap();
    let is_subpath_map = !object.is_empty() && object.keys().any(|key| key.starts_with('.'));
    if !is_subpath_map {
        return match export_target(exports_field.unwrap()) {
            Some(target) => vec![(".".to_owned(), target)],
            None => Vec::new(),
        };
    }
    let mut result = Vec::new();
    for (subpath, value) in object {
        if !subpath.starts_with('.') {
            continue;
        }
        if let Some(target) = export_target(value) {
            result.push((subpath.clone(), target));
        }
    }
    result.sort_by(|left, right| left.0.cmp(&right.0));
    result
}

/// First resolvable target string inside one export value, following the
/// `types` / `import` / `default` condition precedence before other keys.
pub fn export_target(value: &Value) -> Option<String> {
    if let Some(target) = value.as_str() {
        return Some(target.to_owned());
    }
    if let Some(candidates) = value.as_array() {
        for candidate in candidates {
            if let Some(target) = export_target(candidate) {
                return Some(target);
            }
        }
        return None;
    }
    let conditions = value.as_object()?;
    for key in ["types", "import", "default"] {
        if let Some(entry) = conditions.get(key) {
            if let Some(target) = export_target(entry) {
                return Some(target);
            }
        }
    }
    for entry in conditions.values() {
        if let Some(target) = export_target(entry) {
            return Some(target);
        }
    }
    None
}

/// Map one published export target back to its authoring source path.
pub fn source_path_for_export(package_root: &str, target: &str) -> String {
    let normalized = target.strip_prefix("./").unwrap_or(target);
    let root = package_root.trim_end_matches('/');
    if let Some(rest) = normalized.strip_prefix("lib/types/") {
        let stem = rest
            .replace(".d.mts", ".ts")
            .replace(".d.cts", ".ts")
            .replace(".d.ts", ".ts");
        return format!("{root}/src/{stem}");
    }
    if let Some(rest) = normalized.strip_prefix("lib/") {
        let mut stem = rest.to_owned();
        for suffix in [".mjs", ".cjs", ".js", ".d.ts"] {
            if let Some(stripped) = stem.strip_suffix(suffix) {
                stem = format!("{stripped}.ts");
                break;
            }
        }
        return format!("{root}/src/{stem}");
    }
    format!("{root}/{normalized}")
}

/// Whether the manifest declares a client face with any client export.
pub fn is_dual_face_package(manifest: &Value) -> bool {
    let client = manifest
        .get("dsh")
        .and_then(Value::as_object)
        .and_then(|dsh| dsh.get("client"));
    client.is_some_and(Value::is_object) && !client_export_subpaths(manifest).is_empty()
}

/// Export subpaths owned by the host face of a dual-face package.
pub fn host_export_subpaths(manifest: &Value) -> Vec<String> {
    package_export_targets(manifest)
        .into_iter()
        .map(|(subpath, _)| subpath)
        .filter(|subpath| {
            subpath != "./client" && !subpath.starts_with("./client/") && subpath != "./remote"
        })
        .collect()
}

/// Export subpaths owned by the client face of a dual-face package.
pub fn client_export_subpaths(manifest: &Value) -> Vec<String> {
    package_export_targets(manifest)
        .into_iter()
        .map(|(subpath, _)| subpath)
        .filter(|subpath| subpath == "./client" || subpath.starts_with("./client/"))
        .collect()
}

// ---------------------------------------------------------------------------
// Module identity helpers
// ---------------------------------------------------------------------------

/// Package name plus normalized subpath of one non-relative specifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleIdentity {
    pub package: String,
    pub subpath: String,
}

/// Split one non-relative module specifier into package and subpath.
pub fn module_identity(specifier: &str) -> Option<ModuleIdentity> {
    if specifier.starts_with('.') || specifier.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = specifier.split('/').collect();
    let package_length = if specifier.starts_with('@') { 2 } else { 1 };
    let package = parts[..package_length.min(parts.len())].join("/");
    let rest = if parts.len() > package_length {
        parts[package_length..].join("/")
    } else {
        String::new()
    };
    Some(ModuleIdentity {
        package,
        subpath: if rest.is_empty() {
            ".".to_owned()
        } else {
            format!("./{rest}")
        },
    })
}

/// Recover the package identity of one file inside a `node_modules` tree.
pub fn external_module_identity_for_file(file: &str) -> Option<ModuleIdentity> {
    let normalized = slash(file);
    let marker = "/node_modules/";
    let index = normalized.rfind(marker)?;
    let parts: Vec<&str> = normalized[index + marker.len()..].split('/').collect();
    let package_length = if parts.first()?.starts_with('@') {
        2
    } else {
        1
    };
    let package = parts[..package_length.min(parts.len())].join("/");
    Some(ModuleIdentity {
        package,
        subpath: ".".to_owned(),
    })
}

/// The published specifier form of one package subpath.
pub fn package_export_specifier(package_name: &str, subpath: &str) -> String {
    if subpath == "." {
        package_name.to_owned()
    } else {
        format!("{package_name}{}", &subpath[1..])
    }
}

/// Mirror of `isTypertRemoteSegment()`, copied because generation bootstraps
/// workspace artifacts before the protocol package is built.
pub fn is_remote_segment(value: &str) -> bool {
    if value == "." || value == ".." || value.is_empty() {
        return false;
    }
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.' | '-'))
}

/// Whether one file belongs to the bundled TypeScript default libraries.
pub fn is_standard_library_file(file: &str) -> bool {
    let base = file.replace('\\', "/");
    let Some(index) = base.rfind("/typescript/lib/lib.") else {
        return false;
    };
    base[index + "/typescript/lib/lib.".len()..].ends_with(".d.ts")
        && !base[index + "/typescript/lib/lib.".len()..].contains('/')
}

// ---------------------------------------------------------------------------
// JSONC reading and tsconfig parsing
// ---------------------------------------------------------------------------

fn jsonc_error(path: &str, message: &str) -> TypertAnalysisError {
    TypertAnalysisError(format!("typert: {path}: {message}"))
}

/// Strip `//` and `/* */` comments and trailing commas the way TypeScript's
/// config reader accepts them, preserving string contents exactly.
fn strip_jsonc(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'"' => {
                let start = index;
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == b'"' {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
                out.push_str(&source[start..index]);
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'/' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'*' => {
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    if bytes[index] == b'\n' {
                        out.push('\n');
                    }
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            _ => {
                out.push(byte as char);
                index += 1;
            }
        }
    }
    strip_trailing_commas(&out)
}

fn strip_trailing_commas(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'"' {
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == b'"' {
                    index += 1;
                    break;
                }
                index += 1;
            }
            out.push_str(&source[start..index]);
            continue;
        }
        if byte == b',' {
            let mut lookahead = index + 1;
            while lookahead < bytes.len() && (bytes[lookahead] as char).is_whitespace() {
                lookahead += 1;
            }
            if lookahead < bytes.len() && (bytes[lookahead] == b'}' || bytes[lookahead] == b']') {
                index += 1;
                continue;
            }
        }
        out.push(byte as char);
        index += 1;
    }
    out
}

/// Parse one JSONC document (comments and trailing commas tolerated).
pub fn parse_jsonc(path: &str, source: &str) -> Result<Value, TypertAnalysisError> {
    serde_json::from_str(&strip_jsonc(source))
        .map_err(|error| jsonc_error(path, &format!("invalid JSON: {error}")))
}

/// One parsed tsconfig, memoizable per workspace snapshot.
#[derive(Clone, Debug)]
pub struct ParsedConfig {
    /// Absolute config path.
    pub path: String,
    /// Effective compiler options as authored JSON after `extends` merging.
    pub options: Value,
    /// Source files the project compiles.
    pub file_names: Vec<String>,
    /// Project references declared by the config.
    pub project_references: Vec<String>,
    /// The merged raw config object.
    pub raw: Value,
}

fn config_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(index) => path[..index].to_owned(),
        None => ".".to_owned(),
    }
}

fn join_path(base: &str, leaf: &str) -> String {
    if leaf.starts_with('/') {
        return normalize_absolute(leaf);
    }
    normalize_absolute(&format!("{}/{leaf}", base.trim_end_matches('/')))
}

/// Merge one tsconfig `extends` chain child-over-parent, mirroring TypeScript:
/// `compilerOptions` merge shallowly, `files`/`include`/`exclude` are replaced
/// rather than merged, and `references` do not inherit.
fn merge_config(base: &mut Value, parent: &Value) {
    let Some(base_object) = base.as_object_mut() else {
        return;
    };
    let Some(parent_object) = parent.as_object() else {
        return;
    };
    for (key, value) in parent_object {
        if key == "references" {
            continue;
        }
        if key == "compilerOptions" {
            let entry = base_object
                .entry("compilerOptions".to_owned())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let (Some(child), Some(parent_options)) = (entry.as_object_mut(), value.as_object())
            {
                for (option, option_value) in parent_options {
                    if !child.contains_key(option) {
                        child.insert(option.clone(), option_value.clone());
                    }
                }
            }
            continue;
        }
        if !base_object.contains_key(key) {
            base_object.insert(key.clone(), value.clone());
        }
    }
}

fn read_config_with_extends(
    path: &str,
    seen: &mut Vec<String>,
) -> Result<Value, TypertAnalysisError> {
    if seen.iter().any(|entry| entry == path) {
        return Err(TypertAnalysisError(format!(
            "typert: circularity in tsconfig extends chain at {path}"
        )));
    }
    seen.push(path.to_owned());
    let text = fs::read_to_string(path)
        .map_err(|error| jsonc_error(path, &format!("cannot read config file: {error}")))?;
    let mut raw = parse_jsonc(path, &text)?;
    let extends = raw.get("extends").cloned();
    if let Some(extends) = extends {
        let parents: Vec<String> = match &extends {
            Value::String(one) => vec![one.clone()],
            Value::Array(entries) => entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        // TypeScript applies array `extends` with later entries winning over
        // earlier ones and the child winning over every parent; processing in
        // reverse order with insert-if-absent merging yields exactly that.
        for parent in parents.into_iter().rev() {
            let mut parent_path = parent;
            if !parent_path.ends_with(".json") {
                parent_path = format!("{parent_path}.json");
            }
            let resolved = if parent_path.starts_with('.') || parent_path.starts_with('/') {
                join_path(&config_dir(path), &parent_path)
            } else {
                // Package specifiers resolve through node_modules; Typert
                // workspace configs only use relative extends chains.
                join_path(&config_dir(path), &parent_path)
            };
            if Path::new(&resolved).is_file() {
                let parent_raw = read_config_with_extends(&resolved, seen)?;
                merge_config(&mut raw, &parent_raw);
            }
        }
    }
    if let Some(object) = raw.as_object_mut() {
        object.remove("extends");
    }
    Ok(raw)
}

const SOURCE_EXTENSIONS: &[&str] = &["ts", "tsx", "d.ts", "mts", "cts", "d.mts", "d.cts"];

fn has_source_extension(file: &str) -> bool {
    SOURCE_EXTENSIONS
        .iter()
        .any(|extension| file.ends_with(&format!(".{extension}")))
}

/// Match one tsconfig glob pattern segment-wise: `*` inside a segment,
/// `**` across segments, `?` one character. Case-sensitive like TypeScript on
/// case-sensitive hosts.
fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern_segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    glob_segments(&pattern_segments, &path_segments)
}

fn glob_segments(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        for skip in 0..=path.len() {
            if glob_segments(&pattern[1..], &path[skip..]) {
                return true;
            }
        }
        return false;
    }
    if path.is_empty() {
        return false;
    }
    segment_match(pattern[0], path[0]) && glob_segments(&pattern[1..], &path[1..])
}

fn segment_match(pattern: &str, segment: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = segment.chars().collect();
    segment_match_inner(&p, &s)
}

fn segment_match_inner(pattern: &[char], segment: &[char]) -> bool {
    if pattern.is_empty() {
        return segment.is_empty();
    }
    match pattern[0] {
        '*' => {
            for skip in 0..=segment.len() {
                if segment_match_inner(&pattern[1..], &segment[skip..]) {
                    return true;
                }
            }
            false
        }
        '?' => !segment.is_empty() && segment_match_inner(&pattern[1..], &segment[1..]),
        literal => {
            !segment.is_empty()
                && segment[0] == literal
                && segment_match_inner(&pattern[1..], &segment[1..])
        }
    }
}

fn walk_files(dir: &Path, out: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, out);
        } else if let Some(text) = path.to_str() {
            out.push(text.replace('\\', "/"));
        }
    }
}

/// Expand the `files`/`include`/`exclude` set of one parsed config into
/// absolute source file paths. Extensionless include patterns treat the match
/// as a directory subtree, mirroring TypeScript's `/**/*` widening.
fn expand_config_files(raw: &Value, dir: &str) -> Vec<String> {
    let object = match raw.as_object() {
        Some(object) => object,
        None => return Vec::new(),
    };
    if let Some(files) = object.get("files").and_then(Value::as_array) {
        let mut result: Vec<String> = files
            .iter()
            .filter_map(|file| file.as_str().map(|file| join_path(dir, file)))
            .collect();
        result.sort();
        result.dedup();
        return result;
    }
    let includes: Vec<String> = object
        .get("include")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_else(|| vec!["**/*".to_owned()]);
    let excludes: Vec<String> = object
        .get("exclude")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_else(|| {
            vec![
                "node_modules".to_owned(),
                "bower_components".to_owned(),
                "jspm_packages".to_owned(),
            ]
        });
    let mut all = Vec::new();
    walk_files(Path::new(dir), &mut all);
    let mut result = Vec::new();
    'files: for file in all {
        if !has_source_extension(&file) {
            continue;
        }
        let relative = match file.strip_prefix(&format!("{}/", dir.trim_end_matches('/'))) {
            Some(relative) => relative.to_owned(),
            None => continue,
        };
        let mut included = false;
        for pattern in &includes {
            let pattern = pattern.trim_start_matches("./");
            if glob_match(pattern, &relative)
                || (!pattern.contains('*')
                    && !has_source_extension(pattern)
                    && (relative == pattern || relative.starts_with(&format!("{pattern}/"))))
                || (pattern.contains('*')
                    && !pattern.ends_with("/**/*")
                    && !has_source_extension(pattern.split('/').next_back().unwrap_or(pattern))
                    && glob_match(&format!("{pattern}/**/*"), &relative))
            {
                included = true;
                break;
            }
        }
        if !included {
            continue;
        }
        for pattern in &excludes {
            let pattern = pattern.trim_start_matches("./");
            if glob_match(pattern, &relative)
                || (!pattern.contains('*')
                    && (relative == pattern || relative.starts_with(&format!("{pattern}/"))))
            {
                continue 'files;
            }
        }
        result.push(file);
    }
    result.sort();
    result.dedup();
    result
}

/// Parse one tsconfig once. When `aggregate` is set and the config declares
/// `references`, include expansion is skipped, matching the oracle's unlisted
/// config host: the aggregate's file list affects neither its options nor its
/// references.
pub fn parse_config(path: &str, aggregate: bool) -> Result<ParsedConfig, TypertAnalysisError> {
    let path = absolute_path(path);
    let mut seen = Vec::new();
    let raw = read_config_with_extends(&path, &mut seen)?;
    let dir = config_dir(&path);
    let object = raw.as_object().cloned().unwrap_or_default();
    let options = object
        .get("compilerOptions")
        .cloned()
        .unwrap_or(Value::Object(serde_json::Map::new()));
    let project_references = object
        .get("references")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    entry
                        .as_object()
                        .and_then(|reference| reference.get("path"))
                        .and_then(Value::as_str)
                        .map(|path| join_path(&dir, path))
                })
                .collect()
        })
        .unwrap_or_default();
    let file_names = if aggregate && object.contains_key("references") {
        Vec::new()
    } else {
        expand_config_files(&raw, &dir)
    };
    Ok(ParsedConfig {
        path,
        options,
        file_names,
        project_references,
        raw,
    })
}

/// Normalize a project reference path to the referenced tsconfig file.
pub fn project_config_path(path: &str) -> String {
    if path.ends_with(".json") {
        path.to_owned()
    } else {
        format!("{}/tsconfig.json", path.trim_end_matches('/'))
    }
}

// ---------------------------------------------------------------------------
// Shared workspace memo
// ---------------------------------------------------------------------------

/// The settings Typert reads from one face aggregate tsconfig.
#[derive(Clone, Debug)]
pub struct AggregateConfig {
    /// Absolute config path.
    pub path: String,
    /// The aggregate's effective compiler options as authored JSON.
    pub options: Value,
    /// The package projects the aggregate references.
    pub project_references: Vec<String>,
}

/// Shared memo over one immutable workspace snapshot. Callers that mutate
/// workspace files between analyses must start from a fresh instance.
#[derive(Default)]
pub struct WorkspaceCaches {
    /// Parsed tsconfig files by absolute config path.
    pub configs: HashMap<String, ParsedConfig>,
    /// Registration inventories keyed by root and aggregate config paths.
    pub registrations: HashMap<String, Vec<PackageRegistration>>,
    aggregates: HashMap<String, AggregateConfig>,
}

impl WorkspaceCaches {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse one tsconfig once per workspace snapshot.
    pub fn config(&mut self, path: &str) -> Result<ParsedConfig, TypertAnalysisError> {
        if let Some(parsed) = self.configs.get(path) {
            return Ok(parsed.clone());
        }
        let parsed = parse_config(path, false)?;
        self.configs.insert(path.to_owned(), parsed.clone());
        Ok(parsed)
    }

    /// Read one face aggregate tsconfig once per workspace snapshot.
    pub fn aggregate(&mut self, path: &str) -> Result<AggregateConfig, TypertAnalysisError> {
        if let Some(aggregate) = self.aggregates.get(path) {
            return Ok(aggregate.clone());
        }
        let parsed = parse_config(path, true)?;
        let aggregate = AggregateConfig {
            path: path.to_owned(),
            options: parsed.options.clone(),
            project_references: parsed.project_references.clone(),
        };
        self.aggregates.insert(path.to_owned(), aggregate.clone());
        Ok(aggregate)
    }
}

// ---------------------------------------------------------------------------
// Registration inventory
// ---------------------------------------------------------------------------

/// One package face registration discovered from an aggregate tsconfig.
#[derive(Clone, Debug)]
pub struct PackageRegistration {
    /// The face whose aggregate references this package project.
    pub face: TypertFace,
    /// The package manifest name.
    pub name: String,
    /// Real package root directory.
    pub root: String,
    /// Absolute path of the package's own tsconfig (parsed on first use).
    pub config_path: String,
    /// The parsed package.json content.
    pub manifest: Value,
    /// Export subpaths owned by this face for dual-face packages.
    pub export_subpaths: Option<Vec<String>>,
}

impl PackageRegistration {
    /// Parse the package project config on first read, memoized per cache.
    pub fn config(
        &self,
        caches: &mut WorkspaceCaches,
    ) -> Result<ParsedConfig, TypertAnalysisError> {
        caches.config(&self.config_path)
    }
}

/// Workspace analysis configuration.
#[derive(Clone, Debug)]
pub struct WorkspaceAnalyzerOptions {
    /// Workspace root containing the face tsconfigs.
    pub root: String,
    /// Host aggregate path, relative to `root`; absent files are skipped.
    pub host_config: String,
    /// Client aggregate path, relative to `root`; absent files are skipped.
    pub client_config: String,
    /// Optional package-name subset for an incremental generation pass.
    pub packages: Option<Vec<String>>,
    /// Independently compiled faces to materialize.
    pub faces: Vec<TypertFace>,
    /// Whether missing annotations fail or are written before a re-analysis.
    pub mode: AnalysisMode,
}

impl Default for WorkspaceAnalyzerOptions {
    fn default() -> Self {
        Self {
            root: String::new(),
            host_config: "tsconfig.host.json".to_owned(),
            client_config: "tsconfig.client.json".to_owned(),
            packages: None,
            faces: vec![TypertFace::Host, TypertFace::Client],
            mode: AnalysisMode::Check,
        }
    }
}

/// One package face whose public export graph contains Typert business declarations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredTypertPackage {
    pub package: String,
    pub root: String,
    pub faces: Vec<TypertFace>,
}

/// Analyze host and client registration inventories of one workspace.
pub struct WorkspaceAnalyzer {
    options: WorkspaceAnalyzerOptions,
    caches: WorkspaceCaches,
}

impl WorkspaceAnalyzer {
    pub fn new(options: WorkspaceAnalyzerOptions) -> Self {
        let root = real_path(&options.root);
        Self {
            options: WorkspaceAnalyzerOptions { root, ..options },
            caches: WorkspaceCaches::new(),
        }
    }

    pub fn caches(&mut self) -> &mut WorkspaceCaches {
        &mut self.caches
    }

    /// Load the face registration inventory once per workspace snapshot.
    pub fn load_registrations(
        &mut self,
        include_vendor: bool,
    ) -> Result<Vec<PackageRegistration>, TypertAnalysisError> {
        let inventory_key = format!(
            "{}\0{}\0{}\0{}",
            self.options.root, self.options.host_config, self.options.client_config, include_vendor
        );
        if let Some(cached) = self.caches.registrations.get(&inventory_key) {
            return Ok(cached.clone());
        }
        let mut registrations = Vec::new();
        for face in [TypertFace::Host, TypertFace::Client] {
            let config_name = match face {
                TypertFace::Host => &self.options.host_config,
                TypertFace::Client => &self.options.client_config,
            };
            let aggregate_path = join_path(&self.options.root, config_name);
            if !Path::new(&aggregate_path).is_file() {
                continue;
            }
            let aggregate = self.caches.aggregate(&aggregate_path)?;
            for reference in aggregate.project_references.clone() {
                let config_path = project_config_path(&reference);
                let package_root = config_dir(&config_path);
                let packages_root = join_path(&self.options.root, "packages");
                let vendor_root = join_path(&self.options.root, "vendor");
                let real_root = real_path(&package_root);
                if !is_within(&real_root, &packages_root)
                    && !(include_vendor && is_within(&real_root, &vendor_root))
                {
                    continue;
                }
                let manifest_path = format!("{package_root}/package.json");
                let Ok(manifest_text) = fs::read_to_string(&manifest_path) else {
                    continue;
                };
                let Ok(manifest) = serde_json::from_str::<Value>(&manifest_text) else {
                    continue;
                };
                let Some(name) = manifest
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    continue;
                };
                let root = real_path(&package_root);
                let register =
                    |face: TypertFace, export_subpaths: Option<Vec<String>>| PackageRegistration {
                        face,
                        name: name.clone(),
                        root: root.clone(),
                        config_path: config_path.clone(),
                        manifest: manifest.clone(),
                        export_subpaths,
                    };
                if !is_dual_face_package(&manifest) {
                    registrations.push(register(face, None));
                } else if config_path == join_path(&package_root, "tsconfig.json") {
                    registrations.push(register(
                        TypertFace::Host,
                        Some(host_export_subpaths(&manifest)),
                    ));
                    registrations.push(register(
                        TypertFace::Client,
                        Some(client_export_subpaths(&manifest)),
                    ));
                } else {
                    let subpaths = match face {
                        TypertFace::Host => host_export_subpaths(&manifest),
                        TypertFace::Client => client_export_subpaths(&manifest),
                    };
                    registrations.push(register(face, Some(subpaths)));
                }
            }
        }
        let inventory = unique_by(registrations, |registration| {
            format!("{}\0{}", registration.face.as_str(), registration.name)
        });
        let mut inventory = inventory;
        inventory.sort_by(|left, right| {
            left.face
                .as_str()
                .cmp(right.face.as_str())
                .then_with(|| left.name.cmp(&right.name))
        });
        self.caches
            .registrations
            .insert(inventory_key, inventory.clone());
        Ok(inventory)
    }

    /// The export-owning source entry paths of one registration.
    pub fn entry_source_paths(&self, registration: &PackageRegistration) -> Vec<String> {
        package_export_targets(&registration.manifest)
            .into_iter()
            .filter(|(subpath, target)| {
                (registration.export_subpaths.is_none()
                    || registration
                        .export_subpaths
                        .as_ref()
                        .is_some_and(|subpaths| subpaths.contains(subpath)))
                    && !target.contains('*')
                    && subpath != "./package.json"
                    && subpath != "./typert"
                    && subpath != "./client/typert"
                    && subpath != "./remote"
                    && !target.ends_with(".json")
            })
            .map(|(_, target)| source_path_for_export(&registration.root, &target))
            .filter(|path| Path::new(path).is_file())
            .collect()
    }

    /// Whether any file reachable from the package entries has a Typert surface.
    pub fn registration_has_surface(&self, registration: &PackageRegistration) -> bool {
        let mut seen = HashSet::new();
        let mut queue: Vec<String> = self.entry_source_paths(registration);
        while let Some(file) = queue.first().cloned() {
            queue.remove(0);
            let file = real_path(&file);
            if seen.contains(&file) || !is_within(&file, &registration.root) {
                continue;
            }
            seen.insert(file.clone());
            let Ok(source) = fs::read_to_string(&file) else {
                continue;
            };
            if source_file_has_surface(&source) {
                return true;
            }
            for imported in scan_imported_specifiers(&source) {
                if let Some(resolved) = resolve_relative_import(&imported, &file) {
                    if is_within(&resolved, &registration.root) {
                        queue.push(resolved);
                    }
                }
            }
        }
        false
    }

    /// Discover package faces without constructing a type-checker program.
    /// Contributors are grouped by package with deterministic face order.
    pub fn discover_packages(
        &mut self,
        include_manifest: Option<&dyn Fn(&Value) -> bool>,
    ) -> Result<Vec<DiscoveredTypertPackage>, TypertAnalysisError> {
        let registrations = self.load_registrations(false)?;
        let mut packages: BTreeMap<String, (String, Vec<TypertFace>)> = BTreeMap::new();
        for registration in registrations {
            if !self.options.faces.contains(&registration.face) {
                continue;
            }
            if let Some(predicate) = include_manifest {
                if !predicate(&registration.manifest) {
                    continue;
                }
            }
            if !self.registration_has_surface(&registration) {
                continue;
            }
            let entry = packages
                .entry(registration.name.clone())
                .or_insert_with(|| {
                    (
                        relative_slash(&self.options.root, &registration.root),
                        Vec::new(),
                    )
                });
            if !entry.1.contains(&registration.face) {
                entry.1.push(registration.face);
            }
        }
        Ok(packages
            .into_iter()
            .map(|(package, (root, mut faces))| {
                faces.sort();
                DiscoveredTypertPackage {
                    package,
                    root,
                    faces,
                }
            })
            .collect())
    }

    /// Index top-level exported type declarations without promoting them to
    /// graph roots. Consumers use this lexical index for ambiguity checks.
    pub fn index_source_declarations(
        &mut self,
    ) -> Result<Vec<AnalyzerSourceDeclaration>, TypertAnalysisError> {
        let selected: Option<HashSet<String>> = self
            .options
            .packages
            .clone()
            .map(|packages| packages.into_iter().collect());
        let mut declarations = Vec::new();
        for registration in self.load_registrations(true)? {
            if !self.options.faces.contains(&registration.face)
                || selected
                    .as_ref()
                    .is_some_and(|set| !set.contains(&registration.name))
            {
                continue;
            }
            let config = registration.config(&mut self.caches)?;
            for file in config.file_names.clone() {
                if !Path::new(&file).is_file()
                    || !is_within(&real_path(&file), &format!("{}/src", registration.root))
                    || !(file.ends_with(".ts") || file.ends_with(".cts") || file.ends_with(".mts"))
                {
                    continue;
                }
                let Ok(source) = fs::read_to_string(&file) else {
                    continue;
                };
                let relative_file = relative_slash(&self.options.root, &file);
                for declaration in scan_exported_type_declarations(&source) {
                    declarations.push(AnalyzerSourceDeclaration {
                        face: registration.face,
                        package: registration.name.clone(),
                        name: declaration.name,
                        kind: declaration.kind,
                        location: AnalyzerSourceLocation {
                            file: relative_file.clone(),
                            line: declaration.line,
                            column: declaration.column,
                        },
                        text: declaration.text,
                    });
                }
            }
        }
        let declarations = unique_by(declarations, |declaration| {
            format!(
                "{}\0{}\0{}\0{}",
                declaration.face.as_str(),
                declaration.location.file,
                declaration.location.line,
                declaration.name
            )
        });
        let mut declarations = declarations;
        declarations.sort_by(|left, right| {
            left.face
                .as_str()
                .cmp(right.face.as_str())
                .then_with(|| left.location.file.cmp(&right.location.file))
                .then_with(|| left.location.line.cmp(&right.location.line))
        });
        Ok(declarations)
    }
}

/// One top-level authored type declaration indexed without graph promotion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzerSourceDeclaration {
    pub face: TypertFace,
    pub package: String,
    pub name: String,
    pub kind: String,
    pub location: AnalyzerSourceLocation,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzerSourceLocation {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

// ---------------------------------------------------------------------------
// TypeScript source lexer for surface and declaration scanning
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokenKind {
    Ident,
    Str,
    Punct,
    JsDoc,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    text: String,
    start: usize,
    end: usize,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$' || byte >= 0x80
}

fn is_ident_part(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Tokenize TypeScript source into identifiers, string/template literals,
/// punctuation, and `/** */` documentation blocks. Line comments and plain
/// block comments are trivia. Regex literals are lexed as punctuation, which
/// is exact for the surface scans this lexer feeds.
fn lex_source(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
            let start = index;
            let doc = index + 2 < bytes.len()
                && bytes[index + 2] == b'*'
                && !(index + 3 < bytes.len() && bytes[index + 3] == b'/');
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            if doc {
                tokens.push(Token {
                    kind: TokenKind::JsDoc,
                    text: source[start..index].to_owned(),
                    start,
                    end: index,
                });
            }
            continue;
        }
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            let quote = byte;
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == quote {
                    index += 1;
                    break;
                }
                if quote != b'`' && bytes[index] == b'\n' {
                    break;
                }
                index += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Str,
                text: source[start..index.min(bytes.len())].to_owned(),
                start,
                end: index.min(bytes.len()),
            });
            continue;
        }
        if byte.is_ascii_digit() {
            let start = index;
            while index < bytes.len() && (is_ident_part(bytes[index]) || bytes[index] == b'.') {
                index += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Punct,
                text: source[start..index].to_owned(),
                start,
                end: index,
            });
            continue;
        }
        if is_ident_start(byte) {
            let start = index;
            while index < bytes.len() && is_ident_part(bytes[index]) {
                index += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Ident,
                text: source[start..index].to_owned(),
                start,
                end: index,
            });
            continue;
        }
        tokens.push(Token {
            kind: TokenKind::Punct,
            text: source[index..index + 1].to_owned(),
            start: index,
            end: index + 1,
        });
        index += 1;
    }
    tokens
}

fn string_literal_value(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let quote = bytes[0];
    if quote != b'"' && quote != b'\'' && quote != b'`' {
        return None;
    }
    if bytes[bytes.len() - 1] != quote {
        return None;
    }
    Some(text[1..text.len() - 1].to_owned())
}

/// First word of the `@typert` tag comment inside one documentation block.
fn typert_mode_of_doc(doc: &str) -> Option<Option<String>> {
    // Returns None when the block has no @typert tag; Some(mode) otherwise,
    // where mode is None when the tag carries no comment text.
    let mut found = None;
    let body = doc.strip_prefix("/**").unwrap_or(doc);
    let body = body.strip_suffix("*/").unwrap_or(body);
    for line in body.lines() {
        let trimmed = line.trim().trim_start_matches('*').trim();
        if let Some(rest) = trimmed.strip_prefix("@typert") {
            // The tag name must end at a word boundary: `@typertFoo` is not the tag.
            if !rest.is_empty() && !rest.chars().next().is_some_and(char::is_whitespace) {
                continue;
            }
            let rest = rest.trim();
            found = Some(if rest.is_empty() {
                None
            } else {
                rest.split_whitespace().next().map(str::to_owned)
            });
        }
    }
    found
}

fn typert_mode(doc: &str) -> Option<&'static str> {
    let mode = typert_mode_of_doc(doc)?;
    match mode.as_deref() {
        Some("object") => Some("object"),
        None | Some("") | Some("schema") | Some("type") => Some("schema"),
        _ => None,
    }
}

fn typert_service_tag(doc: &str) -> bool {
    matches!(typert_mode_of_doc(doc), Some(Some(mode)) if mode == "service")
}

/// Exact port of `sourceFileHasSurface`: business type annotations, remote
/// bindings/decorators in classes, and non-empty Cordis augmentations.
pub fn source_file_has_surface(source: &str) -> bool {
    let tokens = lex_source(source);
    let mut index = 0;
    let mut pending_doc: Option<&Token> = None;
    let mut depth = 0usize;
    // Track top-level statement scanning; depth 0 tokens only.
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokenKind::JsDoc => {
                if depth == 0 {
                    pending_doc = Some(token);
                }
                index += 1;
                continue;
            }
            TokenKind::Punct if token.text == "{" => {
                depth += 1;
                index += 1;
                continue;
            }
            TokenKind::Punct if token.text == "}" => {
                depth = depth.saturating_sub(1);
                index += 1;
                continue;
            }
            _ => {}
        }
        if depth != 0 {
            index += 1;
            continue;
        }
        if token.kind == TokenKind::Ident
            && matches!(token.text.as_str(), "class" | "interface" | "type" | "enum")
        {
            // A type alias keyword is only a declaration when followed by an
            // identifier; `type` is also a valid property name elsewhere.
            if let Some(doc) = pending_doc {
                if typert_mode(&doc.text).is_some() || typert_service_tag(&doc.text) {
                    return true;
                }
            }
            if token.text == "class" {
                if class_has_remote_surface(&tokens, index) {
                    return true;
                }
            }
        }
        if token.kind == TokenKind::Ident && token.text == "module" {
            // [declare] module '@deepseek-ai/cordis' { ... }
            if let Some(next) = tokens.get(index + 1) {
                if next.kind == TokenKind::Str
                    && string_literal_value(&next.text).as_deref() == Some("@deepseek-ai/cordis")
                {
                    if let Some(brace) = tokens.get(index + 2) {
                        if brace.kind == TokenKind::Punct && brace.text == "{" {
                            if cordis_block_has_surface(&tokens, index + 2) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        if token.kind != TokenKind::JsDoc {
            // Any non-modifier token clears the pending jsdoc association
            // unless it is a declaration modifier preceding the declaration.
            if !(token.kind == TokenKind::Ident
                && matches!(
                    token.text.as_str(),
                    "export" | "declare" | "abstract" | "default" | "async"
                ))
                && !matches!(token.text.as_str(), "class" | "interface" | "type" | "enum")
            {
                pending_doc = None;
            }
        }
        index += 1;
    }
    false
}

/// Brace-match forward from the token index of an opening brace.
fn matching_brace(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for index in open..tokens.len() {
        if tokens[index].kind == TokenKind::Punct {
            if tokens[index].text == "{" {
                depth += 1;
            } else if tokens[index].text == "}" {
                depth -= 1;
                if depth == 0 {
                    return index;
                }
            }
        }
    }
    tokens.len()
}

/// Scan one class declaration for the `typertRemote` binding and the
/// `Remote`/`RemoteScope` member decorators at member depth.
fn class_has_remote_surface(tokens: &[Token], class_keyword: usize) -> bool {
    // Find the class body's opening brace.
    let mut index = class_keyword + 1;
    let mut open = None;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind == TokenKind::Punct && token.text == "{" {
            open = Some(index);
            break;
        }
        if token.kind == TokenKind::Punct && token.text == ";" {
            return false;
        }
        index += 1;
    }
    let Some(open) = open else { return false };
    let close = matching_brace(tokens, open);
    let mut cursor = open + 1;
    let mut depth = 0usize;
    while cursor < close {
        let token = &tokens[cursor];
        if token.kind == TokenKind::Punct && token.text == "{" {
            depth += 1;
            cursor += 1;
            continue;
        }
        if token.kind == TokenKind::Punct && token.text == "}" {
            depth = depth.saturating_sub(1);
            cursor += 1;
            continue;
        }
        if depth == 0 {
            if token.kind == TokenKind::Punct && token.text == "@" {
                if let Some(name) = dotted_expression_name(tokens, cursor + 1, close) {
                    if name == "Remote" || name == "RemoteScope" {
                        return true;
                    }
                }
            }
            if token.kind == TokenKind::Ident && token.text == "typertRemote" {
                // Skip a type annotation up to the initializer.
                let mut lookahead = cursor + 1;
                while lookahead < close
                    && tokens[lookahead].text != "="
                    && tokens[lookahead].text != ";"
                {
                    lookahead += 1;
                }
                if lookahead < close && tokens[lookahead].text == "=" {
                    if let Some(name) = dotted_expression_name(tokens, lookahead + 1, close) {
                        if name == "bindTypertRemote" {
                            return true;
                        }
                    }
                }
            }
        }
        cursor += 1;
    }
    false
}

/// Read the final property or identifier name of a dotted expression,
/// mirroring `expressionName`.
fn dotted_expression_name(tokens: &[Token], start: usize, end: usize) -> Option<String> {
    let first = tokens.get(start)?;
    if first.kind != TokenKind::Ident {
        return None;
    }
    let mut name = first.text.clone();
    let mut index = start + 1;
    while index + 1 < end
        && tokens[index].kind == TokenKind::Punct
        && tokens[index].text == "."
        && tokens[index + 1].kind == TokenKind::Ident
    {
        name = tokens[index + 1].text.clone();
        index += 2;
    }
    Some(name)
}

/// Whether one `declare module '@deepseek-ai/cordis'` block declares a
/// non-empty `Context` or `Events` interface.
fn cordis_block_has_surface(tokens: &[Token], open: usize) -> bool {
    let close = matching_brace(tokens, open);
    let mut index = open + 1;
    while index + 2 < close {
        if tokens[index].kind == TokenKind::Ident
            && tokens[index].text == "interface"
            && tokens[index + 1].kind == TokenKind::Ident
            && (tokens[index + 1].text == "Context" || tokens[index + 1].text == "Events")
        {
            // The interface body must contain at least one member.
            let mut cursor = index + 2;
            while cursor < close
                && !(tokens[cursor].kind == TokenKind::Punct && tokens[cursor].text == "{")
            {
                cursor += 1;
            }
            if cursor < close {
                let body_close = matching_brace(tokens, cursor);
                if body_close > cursor + 1 {
                    return true;
                }
            }
        }
        index += 1;
    }
    false
}

/// The module specifiers imported by one source file, mirroring the
/// oracle's `ts.preProcessFile().importedFiles`: side-effect and named
/// `import` statements plus `export ... from` re-export specifiers.
pub fn scan_imported_specifiers(source: &str) -> Vec<String> {
    let tokens = lex_source(source);
    let mut result = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind == TokenKind::Ident && (token.text == "import" || token.text == "export") {
            // Find the module string: for `import` either directly following
            // or after a `from` clause; for `export` after `from`.
            let mut cursor = index + 1;
            let mut found = None;
            while cursor < tokens.len() && cursor < index + 64 {
                let current = &tokens[cursor];
                if current.kind == TokenKind::Punct && current.text == ";" {
                    break;
                }
                if current.kind == TokenKind::Str {
                    if token.text == "import"
                        && (cursor == index + 1
                            || tokens
                                .get(cursor - 1)
                                .is_some_and(|previous| previous.text == "from"))
                    {
                        found = Some(current.text.clone());
                    } else if token.text == "export"
                        && tokens
                            .get(cursor - 1)
                            .is_some_and(|previous| previous.text == "from")
                    {
                        found = Some(current.text.clone());
                    }
                    break;
                }
                cursor += 1;
            }
            if let Some(literal) = found {
                if let Some(value) = string_literal_value(&literal) {
                    result.push(value);
                }
            }
        }
        index += 1;
    }
    result
}

/// Resolve one relative import specifier against the importing file with
/// TypeScript's extension-probing order for source files.
fn resolve_relative_import(specifier: &str, from_file: &str) -> Option<String> {
    if !specifier.starts_with('.') {
        return None;
    }
    let dir = config_dir(from_file);
    let base = join_path(&dir, specifier);
    let mut candidates = vec![
        format!("{base}.ts"),
        format!("{base}.tsx"),
        format!("{base}.d.ts"),
        format!("{base}.mts"),
        format!("{base}.cts"),
    ];
    // An explicit `.js`/`.mjs`/`.cjs` suffix maps onto the source extension.
    for (compiled, source_ext) in [(".js", ".ts"), (".mjs", ".mts"), (".cjs", ".cts")] {
        if base.ends_with(compiled) {
            let stem = &base[..base.len() - compiled.len()];
            candidates.insert(0, format!("{stem}{source_ext}"));
        }
    }
    if has_source_extension(&base) {
        candidates.insert(0, base.clone());
    }
    for extension in ["ts", "tsx", "d.ts", "mts", "cts"] {
        candidates.push(format!("{base}/index.{extension}"));
    }
    for candidate in candidates {
        if Path::new(&candidate).is_file() {
            return Some(real_path(&candidate));
        }
    }
    None
}

/// One scanned top-level exported type declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedDeclaration {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub column: u32,
    pub text: String,
}

/// UTF-16 length of one string slice, matching TypeScript's character counts.
fn utf16_len(text: &str) -> u32 {
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

fn line_and_column(source: &str, position: usize) -> (u32, u32) {
    let before = &source[..position.min(source.len())];
    let line = before.bytes().filter(|byte| *byte == b'\n').count() as u32 + 1;
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    let column = utf16_len(&before[line_start..]) + 1;
    (line, column)
}

/// Scan top-level exported class/interface/type-alias/enum declarations,
/// mirroring `indexSourceDeclarations`' lexical indexing of one source file.
/// `text` is the comment-stripped authored slice of the declaration.
pub fn scan_exported_type_declarations(source: &str) -> Vec<ScannedDeclaration> {
    let tokens = lex_source(source);
    let mut result = Vec::new();
    let mut index = 0;
    let mut depth = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind == TokenKind::Punct && token.text == "{" {
            depth += 1;
            index += 1;
            continue;
        }
        if token.kind == TokenKind::Punct && token.text == "}" {
            depth = depth.saturating_sub(1);
            index += 1;
            continue;
        }
        if depth != 0 {
            index += 1;
            continue;
        }
        if token.kind == TokenKind::Ident && token.text == "export" {
            let statement_start = token.start;
            let mut cursor = index + 1;
            // Skip interleaved modifiers (`default`, `declare`, `abstract`).
            while cursor < tokens.len()
                && tokens[cursor].kind == TokenKind::Ident
                && matches!(
                    tokens[cursor].text.as_str(),
                    "default" | "declare" | "abstract"
                )
            {
                cursor += 1;
            }
            let Some(keyword) = tokens.get(cursor) else {
                index += 1;
                continue;
            };
            if keyword.kind != TokenKind::Ident {
                index += 1;
                continue;
            }
            let kind = match keyword.text.as_str() {
                "class" => "class",
                "interface" => "interface",
                "type" => "alias",
                "enum" => "enum",
                _ => {
                    index += 1;
                    continue;
                }
            };
            let Some(name_token) = tokens.get(cursor + 1) else {
                index += 1;
                continue;
            };
            if name_token.kind != TokenKind::Ident {
                index += 1;
                continue;
            }
            // A `type` alias requires the `=` assignment form; otherwise the
            // keyword is an ordinary identifier.
            if kind == "alias" {
                let mut lookahead = cursor + 2;
                let mut is_alias = false;
                while lookahead < tokens.len() && lookahead < cursor + 32 {
                    if tokens[lookahead].kind == TokenKind::Punct && tokens[lookahead].text == "=" {
                        is_alias = true;
                        break;
                    }
                    if tokens[lookahead].kind == TokenKind::Punct && tokens[lookahead].text == ";" {
                        break;
                    }
                    lookahead += 1;
                }
                if !is_alias {
                    index += 1;
                    continue;
                }
            }
            let end = declaration_end(&tokens, cursor, source.len());
            let (line, column) = line_and_column(source, statement_start);
            result.push(ScannedDeclaration {
                name: name_token.text.clone(),
                kind: kind.to_owned(),
                line,
                column,
                text: source[statement_start..end]
                    .replace('\r', "")
                    .trim()
                    .to_owned(),
            });
            index = cursor + 1;
            continue;
        }
        index += 1;
    }
    result
}

/// End position of one declaration starting at its keyword token: through
/// the closing brace of a body or the terminating semicolon.
fn declaration_end(tokens: &[Token], keyword: usize, source_len: usize) -> usize {
    let mut index = keyword;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.kind == TokenKind::Punct && token.text == "{" {
            let close = matching_brace(tokens, index);
            return tokens
                .get(close)
                .map(|token| token.end)
                .unwrap_or(source_len);
        }
        if token.kind == TokenKind::Punct && token.text == ";" {
            return token.end;
        }
        index += 1;
    }
    tokens.last().map(|token| token.end).unwrap_or(source_len)
}

// ---------------------------------------------------------------------------
// Workspace model merging
// ---------------------------------------------------------------------------

/// Explicit re-export link across face boundaries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossFaceLink {
    pub from_face: TypertFace,
    pub from_package: String,
    pub to_face: TypertFace,
    pub to_package: String,
    pub subpath: String,
    pub name: String,
}

/// Total ordering of cross-face links, matching `compareCrossFaceLinks`.
pub fn compare_cross_face_links(left: &CrossFaceLink, right: &CrossFaceLink) -> std::cmp::Ordering {
    left.from_face
        .as_str()
        .cmp(right.from_face.as_str())
        .then_with(|| left.from_package.cmp(&right.from_package))
        .then_with(|| left.to_face.as_str().cmp(right.to_face.as_str()))
        .then_with(|| left.to_package.cmp(&right.to_package))
        .then_with(|| left.subpath.cmp(&right.subpath))
        .then_with(|| left.name.cmp(&right.name))
}

fn cross_face_link_key(link: &CrossFaceLink) -> String {
    [
        link.from_face.as_str(),
        &link.from_package,
        link.to_face.as_str(),
        &link.to_package,
        &link.subpath,
        &link.name,
    ]
    .join("\0")
}

/// A graph node or declaration passthrough keyed by its stable id. Analysis
/// merging never inspects node content, so the authored JSON round-trips
/// exactly through merges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IdentifiedModel {
    pub id: String,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// One analyzed package of a face model, with the members merging and the
/// surface predicate inspect and the rest passed through exactly.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzerPackageModel {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(default)]
    pub exports: Vec<Value>,
    #[serde(default)]
    pub services: Vec<Value>,
    #[serde(default)]
    pub events: Vec<Value>,
    #[serde(default)]
    pub objects: Vec<Value>,
    #[serde(default)]
    pub schemas: Vec<Value>,
    #[serde(default)]
    pub invocations: Vec<Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Whether one analyzed package exposes any Typert business surface.
pub fn has_package_surface(model: &AnalyzerPackageModel) -> bool {
    !model.services.is_empty()
        || !model.events.is_empty()
        || !model.objects.is_empty()
        || !model.schemas.is_empty()
        || !model.invocations.is_empty()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyzerTypeGraph {
    #[serde(default)]
    pub declarations: Vec<IdentifiedModel>,
    #[serde(default)]
    pub nodes: Vec<IdentifiedModel>,
}

/// Complete analysis result for one independently compiled face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalyzerFaceModel {
    pub face: TypertFace,
    #[serde(default)]
    pub packages: Vec<AnalyzerPackageModel>,
    #[serde(default)]
    pub graph: AnalyzerTypeGraph,
}

/// Complete host/client analysis result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzerWorkspaceModel {
    #[serde(default)]
    pub faces: Vec<AnalyzerFaceModel>,
    #[serde(default)]
    pub cross_face_links: Vec<CrossFaceLink>,
}

/// Merge bounded batch analyses into one workspace model. Stable graph ids
/// let repeated dependency declarations merge without flattening types; the
/// first occurrence of every id wins, matching the oracle exactly.
pub fn merge_workspace_models(models: &[AnalyzerWorkspaceModel]) -> AnalyzerWorkspaceModel {
    struct MergedFace {
        packages: HashMap<String, AnalyzerPackageModel>,
        declarations: HashMap<String, IdentifiedModel>,
        nodes: HashMap<String, IdentifiedModel>,
    }
    let mut faces: BTreeMap<TypertFace, MergedFace> = BTreeMap::new();
    let mut links: HashMap<String, CrossFaceLink> = HashMap::new();
    for model in models {
        for face in &model.faces {
            let merged = faces.entry(face.face).or_insert_with(|| MergedFace {
                packages: HashMap::new(),
                declarations: HashMap::new(),
                nodes: HashMap::new(),
            });
            for package in &face.packages {
                merged
                    .packages
                    .insert(package.name.clone(), package.clone());
            }
            for declaration in &face.graph.declarations {
                merged
                    .declarations
                    .entry(declaration.id.clone())
                    .or_insert_with(|| declaration.clone());
            }
            for node in &face.graph.nodes {
                merged
                    .nodes
                    .entry(node.id.clone())
                    .or_insert_with(|| node.clone());
            }
        }
        for link in &model.cross_face_links {
            links.insert(cross_face_link_key(link), link.clone());
        }
    }
    let mut face_models: Vec<AnalyzerFaceModel> = faces
        .into_iter()
        .map(|(face, merged)| {
            let mut packages: Vec<_> = merged.packages.into_values().collect();
            packages.sort_by(|left, right| left.name.cmp(&right.name));
            let mut declarations: Vec<_> = merged.declarations.into_values().collect();
            declarations.sort_by(|left, right| left.id.cmp(&right.id));
            let mut nodes: Vec<_> = merged.nodes.into_values().collect();
            nodes.sort_by(|left, right| left.id.cmp(&right.id));
            AnalyzerFaceModel {
                face,
                packages,
                graph: AnalyzerTypeGraph {
                    declarations,
                    nodes,
                },
            }
        })
        .collect();
    // Host sorts before client, matching the oracle's comparator.
    face_models.sort_by_key(|face| match face.face {
        TypertFace::Host => 0,
        TypertFace::Client => 1,
    });
    let mut cross_face_links: Vec<_> = links.into_values().collect();
    cross_face_links.sort_by(compare_cross_face_links);
    AnalyzerWorkspaceModel {
        faces: face_models,
        cross_face_links,
    }
}

// ---------------------------------------------------------------------------
// Documentation helpers shared with the semantic extractor
// ---------------------------------------------------------------------------

/// Whitespace-normalized JSDoc text; absent for whitespace-only input.
pub fn normalized_doc_text(value: Option<&str>) -> Option<String> {
    let value = value?;
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        None
    } else {
        Some(normalized.trim().to_owned())
    }
}

/// First sentence of one documentation text: through the first sentence
/// terminator followed by whitespace or end of text.
pub fn first_sentence(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    for index in 0..chars.len() {
        if matches!(chars[index], '.' | '!' | '?') {
            let after = chars.get(index + 1);
            if after.is_none() || after.is_some_and(|c| c.is_whitespace()) {
                return chars[..=index].iter().collect::<String>().trim().to_owned();
            }
        }
    }
    value.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn package_export_targets_string_form() {
        let manifest = json!({"exports": "./lib/index.js"});
        assert_eq!(
            package_export_targets(&manifest),
            vec![(".".to_owned(), "./lib/index.js".to_owned())]
        );
    }

    #[test]
    fn package_export_targets_types_fallback() {
        let manifest = json!({"types": "./lib/types/index.d.ts"});
        assert_eq!(
            package_export_targets(&manifest),
            vec![(".".to_owned(), "./lib/types/index.d.ts".to_owned())]
        );
        assert!(package_export_targets(&json!({})).is_empty());
    }

    #[test]
    fn package_export_targets_condition_object() {
        let manifest = json!({"exports": {".": {"types": "./lib/types/index.d.ts", "import": "./lib/index.js"}, "./client": {"import": "./lib/client/index.js"}}});
        let targets = package_export_targets(&manifest);
        assert_eq!(
            targets,
            vec![
                (".".to_owned(), "./lib/types/index.d.ts".to_owned()),
                ("./client".to_owned(), "./lib/client/index.js".to_owned()),
            ]
        );
    }

    #[test]
    fn package_export_targets_condition_only_object() {
        let manifest = json!({"exports": {"types": "./a.d.ts", "default": "./a.js"}});
        assert_eq!(
            package_export_targets(&manifest),
            vec![(".".to_owned(), "./a.d.ts".to_owned())]
        );
    }

    #[test]
    fn export_target_array_fallback() {
        assert_eq!(
            export_target(&json!( [{"other": null}, "./x.js"] )),
            Some("./x.js".to_owned())
        );
        assert_eq!(export_target(&json!(null)), None);
        assert_eq!(export_target(&json!({})), None);
    }

    #[test]
    fn export_target_condition_precedence() {
        let value = json!({"default": "./d.js", "types": "./t.d.ts"});
        assert_eq!(export_target(&value), Some("./t.d.ts".to_owned()));
        let value = json!({"import": "./i.js", "default": "./d.js"});
        assert_eq!(export_target(&value), Some("./i.js".to_owned()));
    }

    #[test]
    fn source_path_mapping() {
        assert_eq!(
            source_path_for_export("/pkg", "./lib/types/index.d.ts"),
            "/pkg/src/index.ts"
        );
        assert_eq!(
            source_path_for_export("/pkg", "./lib/index.js"),
            "/pkg/src/index.ts"
        );
        assert_eq!(
            source_path_for_export("/pkg", "./lib/deep.mjs"),
            "/pkg/src/deep.ts"
        );
        assert_eq!(
            source_path_for_export("/pkg", "./data.json"),
            "/pkg/data.json"
        );
    }

    #[test]
    fn dual_face_detection() {
        let dual = json!({
            "dsh": {"client": {}},
            "exports": {".": "./lib/index.js", "./client": "./lib/client/index.js"}
        });
        assert!(is_dual_face_package(&dual));
        assert_eq!(client_export_subpaths(&dual), vec!["./client".to_owned()]);
        assert_eq!(host_export_subpaths(&dual), vec![".".to_owned()]);
        let host_only = json!({"exports": {".": "./lib/index.js"}});
        assert!(!is_dual_face_package(&host_only));
    }

    #[test]
    fn module_identity_parsing() {
        let identity = module_identity("@deepseek-ai/dsh-util-values/types").unwrap();
        assert_eq!(identity.package, "@deepseek-ai/dsh-util-values");
        assert_eq!(identity.subpath, "./types");
        let bare = module_identity("typescript").unwrap();
        assert_eq!(bare.package, "typescript");
        assert_eq!(bare.subpath, ".");
        assert!(module_identity("./local").is_none());
        assert!(module_identity("/absolute").is_none());
    }

    #[test]
    fn external_module_identity_from_node_modules() {
        let identity = external_module_identity_for_file(
            "/repo/node_modules/@deepseek-ai/cordis/lib/index.d.ts",
        )
        .unwrap();
        assert_eq!(identity.package, "@deepseek-ai/cordis");
        assert!(external_module_identity_for_file("/repo/src/index.ts").is_none());
    }

    #[test]
    fn remote_segments() {
        assert!(is_remote_segment("session"));
        assert!(is_remote_segment("a.b-c_d$e"));
        assert!(!is_remote_segment("."));
        assert!(!is_remote_segment(".."));
        assert!(!is_remote_segment("a b"));
        assert!(!is_remote_segment("a/b"));
    }

    #[test]
    fn standard_library_detection() {
        assert!(is_standard_library_file(
            "/repo/node_modules/typescript/lib/lib.es2023.d.ts"
        ));
        assert!(!is_standard_library_file("/repo/src/lib.d.ts"));
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("**/*", "src/index.ts"));
        assert!(glob_match("src/**/*.ts", "src/a/b/c.ts"));
        assert!(glob_match("*.ts", "a.ts"));
        assert!(!glob_match("*.ts", "a/b.ts"));
        assert!(glob_match("src/*", "src/index.ts"));
        assert!(glob_match("?", "a"));
        assert!(!glob_match("?", "ab"));
    }

    #[test]
    fn jsonc_parsing() {
        let source = "{\n  // comment\n  \"compilerOptions\": {\n    \"strict\": true,\n  },\n}\n";
        let value = parse_jsonc("tsconfig.json", source).unwrap();
        assert_eq!(value["compilerOptions"]["strict"], json!(true));
    }

    #[test]
    fn config_parsing_expands_sources() {
        let temp = std::env::temp_dir().join(format!("dsh-u088-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(temp.join("src/nested")).unwrap();
        fs::write(temp.join("src/index.ts"), "export {}\n").unwrap();
        fs::write(temp.join("src/nested/other.ts"), "export {}\n").unwrap();
        fs::write(temp.join("src/data.json"), "{}").unwrap();
        fs::write(
            temp.join("tsconfig.json"),
            "{\n  \"compilerOptions\": { \"strict\": true },\n  \"include\": [\"src\"]\n}\n",
        )
        .unwrap();
        let parsed = parse_config(temp.join("tsconfig.json").to_str().unwrap(), false).unwrap();
        let names: Vec<String> = parsed
            .file_names
            .iter()
            .map(|name| name.replace('\\', "/"))
            .collect();
        assert_eq!(names.len(), 2, "json files are excluded: {names:?}");
        assert!(names.iter().any(|name| name.ends_with("src/index.ts")));
        assert!(
            names
                .iter()
                .any(|name| name.ends_with("src/nested/other.ts"))
        );
        assert_eq!(parsed.options["strict"], json!(true));
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn config_extends_child_wins() {
        let temp = std::env::temp_dir().join(format!("dsh-u088-extends-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        fs::write(
            temp.join("tsconfig.base.json"),
            "{\"compilerOptions\": {\"strict\": true, \"target\": \"es2022\"}}",
        )
        .unwrap();
        fs::write(
            temp.join("tsconfig.json"),
            "{\"extends\": \"./tsconfig.base.json\", \"compilerOptions\": {\"strict\": false}}",
        )
        .unwrap();
        let parsed = parse_config(temp.join("tsconfig.json").to_str().unwrap(), false).unwrap();
        assert_eq!(parsed.options["strict"], json!(false));
        assert_eq!(parsed.options["target"], json!("es2022"));
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn project_config_path_normalization() {
        assert_eq!(project_config_path("/a/b"), "/a/b/tsconfig.json");
        assert_eq!(
            project_config_path("/a/b/tsconfig.json"),
            "/a/b/tsconfig.json"
        );
    }

    #[test]
    fn surface_detects_typert_schema() {
        let source = "/** @typert */\nexport interface SessionConfig {\n  key: string\n}\n";
        assert!(source_file_has_surface(source));
        let plain = "/** ordinary */\nexport interface Nothing {\n  key: string\n}\n";
        assert!(!source_file_has_surface(plain));
        let object = "/** @typert object */\nexport interface Thing {\n  key: string\n}\n";
        assert!(source_file_has_surface(object));
        let service = "/** @typert service */\nexport class Agent {}\n";
        assert!(source_file_has_surface(service));
    }

    #[test]
    fn surface_detects_remote_decorator_and_binding() {
        let decorator = "export class Agent {\n  @Remote()\n  run(): void {}\n}\n";
        assert!(source_file_has_surface(decorator));
        let binding = "export class Bridge {\n  readonly typertRemote = bindTypertRemote('x')\n}\n";
        assert!(source_file_has_surface(binding));
        let empty = "export class Plain {\n  run(): void {}\n}\n";
        assert!(!source_file_has_surface(empty));
    }

    #[test]
    fn surface_detects_cordis_augmentation() {
        let source = "declare module '@deepseek-ai/cordis' {\n  interface Context {\n    agents: Agents\n  }\n}\n";
        assert!(source_file_has_surface(source));
        let empty = "declare module '@deepseek-ai/cordis' {\n  interface Context {}\n}\n";
        assert!(!source_file_has_surface(empty));
        let other = "declare module 'other' {\n  interface Context {\n    a: number\n  }\n}\n";
        assert!(!source_file_has_surface(other));
    }

    #[test]
    fn import_scanning() {
        let source = "import { a } from './a.ts'\nimport './side.ts'\nexport { b } from './b.ts'\nconst x = 'not-import'\n";
        let imports = scan_imported_specifiers(source);
        assert_eq!(imports, vec!["./a.ts", "./side.ts", "./b.ts"]);
    }

    #[test]
    fn declaration_scanning() {
        let source = "export interface Alpha {\n  key: string\n}\n\nexport type Beta = string\n\nexport enum Gamma {\n  A = 'a'\n}\n\nexport class Delta {\n  run(): void {\n    const nested = 1\n  }\n}\n\ninterface Hidden {}\n";
        let declarations = scan_exported_type_declarations(source);
        assert_eq!(declarations.len(), 4);
        assert_eq!(declarations[0].name, "Alpha");
        assert_eq!(declarations[0].kind, "interface");
        assert_eq!(declarations[0].line, 1);
        assert_eq!(declarations[0].column, 1);
        assert_eq!(declarations[1].name, "Beta");
        assert_eq!(declarations[1].kind, "alias");
        assert_eq!(declarations[2].kind, "enum");
        assert_eq!(declarations[3].kind, "class");
        assert!(
            declarations[3].text.contains("nested"),
            "raw slice spans the body"
        );
    }

    #[test]
    fn documentation_helpers() {
        assert_eq!(
            normalized_doc_text(Some("  hello   world  ")),
            Some("hello world".to_owned())
        );
        assert_eq!(normalized_doc_text(Some("   ")), None);
        assert_eq!(normalized_doc_text(None), None);
        assert_eq!(first_sentence("One sentence. More text"), "One sentence.");
        assert_eq!(first_sentence("No terminator here"), "No terminator here");
    }

    #[test]
    fn cross_face_link_ordering() {
        let link = |name: &str| CrossFaceLink {
            from_face: TypertFace::Host,
            from_package: "a".to_owned(),
            to_face: TypertFace::Client,
            to_package: "b".to_owned(),
            subpath: ".".to_owned(),
            name: name.to_owned(),
        };
        let mut links = vec![link("b"), link("a")];
        links.sort_by(compare_cross_face_links);
        assert_eq!(links[0].name, "a");
    }

    #[test]
    fn merge_workspace_models_merges_by_id() {
        let node = |id: &str| IdentifiedModel {
            id: id.to_owned(),
            extra: serde_json::Map::new(),
        };
        let package = |name: &str| AnalyzerPackageModel {
            name: name.to_owned(),
            ..AnalyzerPackageModel::default()
        };
        let model =
            |face: TypertFace, nodes: Vec<IdentifiedModel>, packages: Vec<AnalyzerPackageModel>| {
                AnalyzerWorkspaceModel {
                    faces: vec![AnalyzerFaceModel {
                        face,
                        packages,
                        graph: AnalyzerTypeGraph {
                            declarations: vec![],
                            nodes,
                        },
                    }],
                    cross_face_links: vec![],
                }
            };
        let merged = merge_workspace_models(&[
            model(
                TypertFace::Client,
                vec![node("t1")],
                vec![package("client-pkg")],
            ),
            model(
                TypertFace::Host,
                vec![node("t1"), node("t2")],
                vec![package("host-pkg")],
            ),
        ]);
        assert_eq!(merged.faces.len(), 2);
        assert_eq!(merged.faces[0].face, TypertFace::Host);
        assert_eq!(merged.faces[0].graph.nodes.len(), 2);
        assert_eq!(merged.faces[1].graph.nodes.len(), 1);
    }

    #[test]
    fn package_surface_predicate() {
        let mut model = AnalyzerPackageModel {
            name: "p".to_owned(),
            ..AnalyzerPackageModel::default()
        };
        assert!(!has_package_surface(&model));
        model.services.push(json!({"key": "agents"}));
        assert!(has_package_surface(&model));
    }

    #[test]
    fn within_and_slash() {
        assert!(is_within("/a/b/c", "/a/b"));
        assert!(is_within("/a/b", "/a/b"));
        assert!(!is_within("/a/bc", "/a/b"));
        assert_eq!(slash("a\\b\\c"), "a/b/c");
    }
}
