//! CommonJS module resolution and loading over the worker VFS.
//!
//! Resolution follows the oracle exactly: a fixed export-condition lattice,
//! package `exports` subpath and wildcard matching, extension/directory probing,
//! static worker modules, one absolute-path cache, and CommonJS partial-export
//! cycle behavior. JavaScript evaluation itself is host-owned because native
//! Rust must not pretend to be a JavaScript engine; [`ModuleEvaluator`] is the
//! narrow execution seam the runtime bridge implements.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;

use crate::units::u052a::posix_path::{
    dirname, file_url_to_path, is_absolute, join, path_to_file_url, resolve as resolve_path,
};
use crate::units::u052b::memory_vfs::MemoryVfs;

/// Condition keys honoured in `exports`, in order; `node` is deliberately absent.
pub const DEFAULT_CONDITIONS: [&str; 4] = ["browser", "require", "import", "default"];
/// Extensions probed when a specifier has no usable one.
pub const EXTENSIONS: [&str; 4] = [".js", ".json", ".mjs", ".cjs"];

/// Static module factories are invoked only when a specifier is loaded, never
/// when it is merely resolved.
pub type StaticModuleFactory = Arc<dyn Fn() -> Value + Send + Sync + 'static>;

/// Where a specifier resolved to.
#[derive(Clone)]
pub enum Resolution {
    Static {
        specifier: String,
        factory: StaticModuleFactory,
    },
    File {
        path: String,
    },
}

impl std::fmt::Debug for Resolution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Static { specifier, .. } => f
                .debug_struct("Static")
                .field("specifier", specifier)
                .finish_non_exhaustive(),
            Self::File { path } => f.debug_struct("File").field("path", path).finish(),
        }
    }
}

/// Node-loader-compatible resolution returned through the internal seam.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorkerInternalResolution {
    pub format: WorkerModuleFormat,
    /// File URL for VFS modules; the original bare specifier for builtins.
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerModuleFormat {
    Builtin,
    Commonjs,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleLoadError {
    pub code: Option<&'static str>,
    pub message: String,
}

impl std::fmt::Display for ModuleLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ModuleLoadError {}

/// Oracle record predicate: objects only, never arrays or null. Kept public for
/// manifest-facing adapters even though Rust's typed parser normally replaces it.
pub fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Ordered JSON subset needed for package manifests. Object order is semantic
/// in Node's exports-condition algorithm, so this parser cannot delegate to an
/// unordered map representation.
#[derive(Debug, Clone, PartialEq)]
pub enum OrderedJson {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

struct JsonParser<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text: text.as_bytes(),
            at: 0,
        }
    }

    fn whitespace(&mut self) {
        while matches!(self.text.get(self.at), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.whitespace();
        if self.text.get(self.at) != Some(&byte) {
            return Err(format!("expected '{}' at byte {}", byte as char, self.at));
        }
        self.at += 1;
        Ok(())
    }

    fn value(&mut self) -> Result<OrderedJson, String> {
        self.whitespace();
        match self.text.get(self.at).copied() {
            Some(b'n') => self.literal("null", OrderedJson::Null),
            Some(b't') => self.literal("true", OrderedJson::Bool(true)),
            Some(b'f') => self.literal("false", OrderedJson::Bool(false)),
            Some(b'"') => self.string().map(OrderedJson::String),
            Some(b'[') => {
                self.at += 1;
                let mut values = vec![];
                self.whitespace();
                if self.text.get(self.at) == Some(&b']') {
                    self.at += 1;
                    return Ok(OrderedJson::Array(values));
                }
                loop {
                    values.push(self.value()?);
                    self.whitespace();
                    match self.text.get(self.at).copied() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(OrderedJson::Array(values));
                        }
                        _ => return Err(format!("expected ',' or ']' at byte {}", self.at)),
                    }
                }
            }
            Some(b'{') => {
                self.at += 1;
                let mut values = vec![];
                self.whitespace();
                if self.text.get(self.at) == Some(&b'}') {
                    self.at += 1;
                    return Ok(OrderedJson::Object(values));
                }
                loop {
                    self.whitespace();
                    let key = self.string()?;
                    self.expect(b':')?;
                    values.push((key, self.value()?));
                    self.whitespace();
                    match self.text.get(self.at).copied() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(OrderedJson::Object(values));
                        }
                        _ => return Err(format!("expected ',' or '}}' at byte {}", self.at)),
                    }
                }
            }
            Some(b'-' | b'0'..=b'9') => self.number().map(OrderedJson::Number),
            _ => Err(format!("unexpected JSON input at byte {}", self.at)),
        }
    }

    fn literal(&mut self, text: &str, value: OrderedJson) -> Result<OrderedJson, String> {
        if self.text.get(self.at..self.at + text.len()) == Some(text.as_bytes()) {
            self.at += text.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at byte {}", self.at))
        }
    }

    fn number(&mut self) -> Result<f64, String> {
        let start = self.at;
        if self.text.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        while matches!(
            self.text.get(self.at),
            Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
        ) {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at])
            .ok()
            .and_then(|text| text.parse::<f64>().ok())
            .ok_or_else(|| format!("invalid number at byte {start}"))
    }

    fn string(&mut self) -> Result<String, String> {
        self.whitespace();
        if self.text.get(self.at) != Some(&b'"') {
            return Err(format!("expected string at byte {}", self.at));
        }
        self.at += 1;
        let mut out = String::new();
        while let Some(byte) = self.text.get(self.at).copied() {
            self.at += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escaped = self.text.get(self.at).copied().ok_or("truncated escape")?;
                    self.at += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let end = self.at + 4;
                            let hex = self
                                .text
                                .get(self.at..end)
                                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                                .ok_or("truncated unicode escape")?;
                            let scalar = u32::from_str_radix(hex, 16)
                                .map_err(|_| "invalid unicode escape".to_owned())?;
                            out.push(char::from_u32(scalar).unwrap_or('\u{fffd}'));
                            self.at = end;
                        }
                        _ => return Err("invalid string escape".into()),
                    }
                }
                _ => {
                    // Input is UTF-8. Copying one byte at a time is valid here
                    // only for ASCII; collect the complete UTF-8 sequence for
                    // non-ASCII input.
                    if byte.is_ascii() {
                        out.push(byte as char);
                    } else {
                        let width = if byte >= 0xf0 {
                            4
                        } else if byte >= 0xe0 {
                            3
                        } else {
                            2
                        };
                        let start = self.at - 1;
                        let end = start + width;
                        let text = std::str::from_utf8(
                            self.text.get(start..end).ok_or("truncated UTF-8")?,
                        )
                        .map_err(|error| error.to_string())?;
                        out.push_str(text);
                        self.at = end;
                    }
                }
            }
        }
        Err("unterminated string".into())
    }

    fn finish(mut self) -> Result<OrderedJson, String> {
        let value = self.value()?;
        self.whitespace();
        if self.at != self.text.len() {
            return Err(format!("trailing JSON input at byte {}", self.at));
        }
        Ok(value)
    }
}

pub fn parse_ordered_json(text: &str) -> Result<OrderedJson, String> {
    JsonParser::new(text).finish()
}

/// Package manifest fields read by resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageManifest {
    pub name: Option<String>,
    pub main: Option<String>,
    pub exports: Option<ExportsField>,
}

/// Recursive `exports` value preserving object insertion order.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportsField {
    Null,
    String(String),
    Array(Vec<ExportsField>),
    Object(Vec<(String, ExportsField)>),
    Other,
}

fn exports_of(value: &OrderedJson) -> ExportsField {
    match value {
        OrderedJson::Null => ExportsField::Null,
        OrderedJson::String(value) => ExportsField::String(value.clone()),
        OrderedJson::Array(values) => ExportsField::Array(values.iter().map(exports_of).collect()),
        OrderedJson::Object(values) => ExportsField::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), exports_of(value)))
                .collect(),
        ),
        _ => ExportsField::Other,
    }
}

fn object_get<'a>(value: &'a OrderedJson, key: &str) -> Option<&'a OrderedJson> {
    let OrderedJson::Object(entries) = value else {
        return None;
    };
    entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn parse_manifest(value: &OrderedJson) -> Result<PackageManifest, String> {
    if !matches!(value, OrderedJson::Object(_)) {
        return Err("package.json does not hold an object".into());
    }
    Ok(PackageManifest {
        name: object_get(value, "name").and_then(|value| match value {
            OrderedJson::String(text) => Some(text.clone()),
            _ => None,
        }),
        main: object_get(value, "main").and_then(|value| match value {
            OrderedJson::String(text) => Some(text.clone()),
            _ => None,
        }),
        exports: object_get(value, "exports").map(exports_of),
    })
}

/// Evaluation inputs for one already-lowered CommonJS body.
#[derive(Debug, Clone)]
pub struct ModuleInvocation {
    pub path: String,
    pub filename: String,
    pub dirname: String,
    pub import_meta_url: String,
    pub initial_exports: Value,
}

/// JavaScript execution seam. The evaluator receives the source exactly as the
/// image holds it and a require function bound to the module directory. It must
/// return the final `module.exports` value; cached partial exports are already
/// installed before invocation, preserving cycle behavior for the evaluator.
pub trait ModuleEvaluator {
    fn evaluate(
        &self,
        source: &str,
        invocation: &ModuleInvocation,
        require: &mut dyn FnMut(&str) -> Result<Value, ModuleLoadError>,
    ) -> Result<Value, ModuleLoadError>;
}

#[derive(Clone)]
struct NoopEvaluator;

impl ModuleEvaluator for NoopEvaluator {
    fn evaluate(
        &self,
        _source: &str,
        invocation: &ModuleInvocation,
        _require: &mut dyn FnMut(&str) -> Result<Value, ModuleLoadError>,
    ) -> Result<Value, ModuleLoadError> {
        Err(ModuleLoadError {
            code: None,
            message: format!(
                "webworker modules: {} requires a JavaScript module evaluator; the native runtime bridge is not installed",
                invocation.path
            ),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptToken {
    Identifier,
    Punct(char),
    String,
    Other,
}

/// Tokenize enough JavaScript to implement the loader's compile-time guard
/// without evaluating anything. Strings, template text, and comments never
/// produce tokens; template interpolation is intentionally opaque because the
/// real JavaScript engine lane remains responsible for full parsing.
fn script_tokens(source: &str) -> Vec<(ScriptToken, String)> {
    let bytes = source.as_bytes();
    let mut tokens = vec![];
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if byte == b'/' && bytes.get(at + 1) == Some(&b'/') {
            at += 2;
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(at + 1) == Some(&b'*') {
            at += 2;
            while at + 1 < bytes.len() && !(bytes[at] == b'*' && bytes[at + 1] == b'/') {
                at += 1;
            }
            at = (at + 2).min(bytes.len());
            continue;
        }
        if matches!(byte, b'"' | b'\'' | b'`') {
            let quote = byte;
            at += 1;
            while at < bytes.len() {
                if bytes[at] == b'\\' {
                    at += 2;
                    continue;
                }
                let done = bytes[at] == quote;
                at += 1;
                if done {
                    break;
                }
            }
            tokens.push((ScriptToken::String, String::new()));
            continue;
        }
        if byte == b'_' || byte == b'$' || byte.is_ascii_alphabetic() {
            let start = at;
            at += 1;
            while at < bytes.len() {
                let byte = bytes[at];
                if byte == b'_' || byte == b'$' || byte.is_ascii_alphanumeric() {
                    at += 1;
                } else {
                    break;
                }
            }
            tokens.push((ScriptToken::Identifier, source[start..at].to_owned()));
            continue;
        }
        if byte.is_ascii_digit() {
            at += 1;
            while at < bytes.len()
                && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'.' | b'_'))
            {
                at += 1;
            }
            tokens.push((ScriptToken::Other, String::new()));
            continue;
        }
        tokens.push((ScriptToken::Punct(byte as char), String::new()));
        at += 1;
    }
    tokens
}

fn significant_before(
    tokens: &[(ScriptToken, String)],
    index: usize,
) -> Option<&(ScriptToken, String)> {
    tokens[..index]
        .iter()
        .rev()
        .find(|(kind, _)| *kind != ScriptToken::String)
}

/// Validate the image-lowering invariant the oracle's `compile` exposes. This
/// is deliberately a guard, not a JavaScript parser: it catches unlowered
/// module syntax and direct top-level `await`, while nested valid async
/// functions pass through to the engine-facing evaluator.
pub fn validate_lowered_source(source: &str, path: &str) -> Result<(), ModuleLoadError> {
    let tokens = script_tokens(source);
    let mut brace_depth = 0usize;
    for (index, (kind, text)) in tokens.iter().enumerate() {
        match kind {
            ScriptToken::Punct('{') => brace_depth += 1,
            ScriptToken::Punct('}') => brace_depth = brace_depth.saturating_sub(1),
            ScriptToken::Identifier if text == "await" && brace_depth == 0 => {
                return Err(ModuleLoadError {
                    code: None,
                    message: format!(
                        "webworker modules: {path} uses top-level await, which cannot run as CommonJS in the worker: await is only valid in async functions and the top level bodies of modules"
                    ),
                });
            }
            ScriptToken::Identifier if text == "export" => {
                let next = tokens.get(index + 1);
                let is_property = matches!(next, Some((ScriptToken::Punct(':'), _)));
                let statement_position =
                    significant_before(&tokens, index).is_none_or(|(kind, text)| {
                        matches!(
                            kind,
                            ScriptToken::Punct(';')
                                | ScriptToken::Punct('{')
                                | ScriptToken::Punct('}')
                        ) || (matches!(kind, ScriptToken::Identifier) && text == "else")
                    });
                if statement_position && !is_property {
                    return Err(ModuleLoadError {
                        code: None,
                        message: format!(
                            "webworker modules: {path} still carries module syntax, so the image was not lowered by the packer (Unexpected token 'export'); rebuild the image"
                        ),
                    });
                }
            }
            ScriptToken::Identifier if text == "import" => {
                let next = tokens.get(index + 1);
                let dynamic_import = matches!(next, Some((ScriptToken::Punct('('), _)));
                let statement_position =
                    significant_before(&tokens, index).is_none_or(|(kind, _)| {
                        matches!(
                            kind,
                            ScriptToken::Punct(';')
                                | ScriptToken::Punct('{')
                                | ScriptToken::Punct('}')
                        )
                    });
                let import_meta = matches!(next, Some((ScriptToken::Punct('.'), _)));
                if import_meta || (statement_position && !dynamic_import) {
                    return Err(ModuleLoadError {
                        code: None,
                        message: format!(
                            "webworker modules: {path} still carries module syntax, so the image was not lowered by the packer (Cannot use import statement outside a module); rebuild the image"
                        ),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

struct ModuleRecord {
    exports: Value,
}

struct WorkerModuleLoaderInner {
    vfs: Rc<RefCell<MemoryVfs>>,
    root: String,
    static_modules: BTreeMap<String, StaticModuleFactory>,
    static_prefixes: Vec<(String, StaticModuleFactory)>,
    conditions: Vec<String>,
    modules: RefCell<HashMap<String, Rc<RefCell<ModuleRecord>>>>,
    manifests: RefCell<HashMap<String, PackageManifest>>,
    stack: RefCell<Vec<String>>,
    evaluator: Rc<dyn ModuleEvaluator>,
}

/// Loader for one VFS mount; construct once per worker.
#[derive(Clone)]
pub struct WorkerModuleLoader {
    inner: Rc<WorkerModuleLoaderInner>,
}

impl WorkerModuleLoader {
    pub fn new(
        vfs: Rc<RefCell<MemoryVfs>>,
        root: Option<&str>,
        static_modules: BTreeMap<String, StaticModuleFactory>,
        static_module_prefixes: BTreeMap<String, StaticModuleFactory>,
        conditions: Option<Vec<String>>,
        evaluator: Option<Rc<dyn ModuleEvaluator>>,
    ) -> Self {
        let mut static_prefixes: Vec<_> = static_module_prefixes.into_iter().collect();
        static_prefixes.sort_by(|(left, _), (right, _)| right.len().cmp(&left.len()));
        Self {
            inner: Rc::new(WorkerModuleLoaderInner {
                vfs,
                root: root.unwrap_or("/dsh").into(),
                static_modules,
                static_prefixes,
                conditions: {
                    let values = conditions.unwrap_or_else(|| {
                        DEFAULT_CONDITIONS
                            .iter()
                            .map(|value| (*value).into())
                            .collect()
                    });
                    let mut unique: Vec<String> = vec![];
                    for value in values {
                        if !unique.contains(&value) {
                            unique.push(value);
                        }
                    }
                    unique
                },
                modules: RefCell::new(HashMap::new()),
                manifests: RefCell::new(HashMap::new()),
                stack: RefCell::new(vec![]),
                evaluator: evaluator.unwrap_or_else(|| Rc::new(NoopEvaluator)),
            }),
        }
    }

    fn fail<T>(
        &self,
        detail: impl AsRef<str>,
        code: Option<&'static str>,
    ) -> Result<T, ModuleLoadError> {
        let chain = self.inner.stack.borrow();
        let suffix = if chain.is_empty() {
            String::new()
        } else {
            format!(" (importer chain: {})", chain.join(" -> "))
        };
        Err(ModuleLoadError {
            code,
            message: format!("webworker modules: {}{}", detail.as_ref(), suffix),
        })
    }

    /// Directory a base path or URL resolves specifiers from.
    pub fn base_directory_of(&self, base: &str) -> String {
        let path = if base.starts_with("file://") {
            file_url_to_path(base).unwrap_or_else(|_| base.into())
        } else {
            base.into()
        };
        if path.ends_with('/') {
            return resolve_path(&[&path]);
        }
        let vfs = self.inner.vfs.borrow();
        if vfs.exists(&path) && vfs.stat(&path).is_ok_and(|stats| stats.is_directory()) {
            resolve_path(&[&path])
        } else {
            dirname(&path)
        }
    }

    fn manifest_of(&self, directory: &str) -> Result<PackageManifest, ModuleLoadError> {
        if let Some(cached) = self.inner.manifests.borrow().get(directory) {
            return Ok(cached.clone());
        }
        let path = join(&[directory, "package.json"]);
        let text = match self.inner.vfs.borrow().read_to_string(&path) {
            Ok(text) => text,
            Err(error) => return self.fail(format!("{path} cannot be read: {error}"), None),
        };
        let parsed = match parse_ordered_json(&text) {
            Ok(parsed) => parsed,
            Err(reason) => return self.fail(format!("{path} is not valid JSON: {reason}"), None),
        };
        let manifest = match parse_manifest(&parsed) {
            Ok(manifest) => manifest,
            Err(reason) => return self.fail(format!("{path} {reason}"), None),
        };
        self.inner
            .manifests
            .borrow_mut()
            .insert(directory.into(), manifest.clone());
        Ok(manifest)
    }

    fn select_condition(&self, field: &ExportsField, subpath: &str) -> Option<String> {
        match field {
            ExportsField::Null | ExportsField::Other => None,
            ExportsField::String(value) => Some(value.clone()),
            ExportsField::Array(values) => values
                .iter()
                .find_map(|candidate| self.select_condition(candidate, subpath)),
            ExportsField::Object(entries) => entries.iter().find_map(|(key, value)| {
                if self.inner.conditions.contains(key) {
                    self.select_condition(value, subpath)
                } else {
                    None
                }
            }),
        }
    }

    /// Walk one `exports` value against the condition set and requested subpath.
    fn select_export(&self, field: &ExportsField, subpath: &str) -> Option<String> {
        match field {
            ExportsField::Null | ExportsField::Other => None,
            ExportsField::String(value) => (subpath == ".").then(|| value.clone()),
            ExportsField::Array(values) => values
                .iter()
                .find_map(|candidate| self.select_export(candidate, subpath)),
            ExportsField::Object(entries) => {
                let is_subpath_map = entries
                    .iter()
                    .any(|(key, _)| key == "." || key.starts_with("./"));
                if !is_subpath_map {
                    if subpath != "." {
                        return None;
                    }
                    return self.select_condition(field, subpath);
                }
                for (key, value) in entries {
                    if key == subpath {
                        return match value {
                            ExportsField::String(target) => Some(target.clone()),
                            _ => self.select_condition(value, subpath),
                        };
                    }
                }
                for (key, value) in entries {
                    let Some(star) = key.find('*') else {
                        continue;
                    };
                    let prefix = &key[..star];
                    let suffix = &key[star + 1..];
                    if !subpath.starts_with(prefix) || !subpath.ends_with(suffix) {
                        continue;
                    }
                    let captured = &subpath[prefix.len()..subpath.len() - suffix.len()];
                    let target = match value {
                        ExportsField::String(target) => Some(target.clone()),
                        _ => self.select_condition(value, subpath),
                    };
                    if let Some(target) = target {
                        return Some(target.replace('*', captured));
                    }
                }
                None
            }
        }
    }

    /// Extension and directory probing for a concrete path.
    fn probe(&self, path: &str, specifier: &str) -> Result<String, ModuleLoadError> {
        let mut candidates = vec![path.to_owned()];
        candidates.extend(
            EXTENSIONS
                .iter()
                .map(|extension| format!("{path}{extension}")),
        );
        {
            let vfs = self.inner.vfs.borrow();
            for candidate in &candidates {
                if vfs.exists(candidate) && vfs.stat(candidate).is_ok_and(|stats| stats.is_file()) {
                    return Ok(candidate.clone());
                }
            }
            if vfs.exists(path) && vfs.stat(path).is_ok_and(|stats| stats.is_directory()) {
                let package_json = join(&[path, "package.json"]);
                if vfs.exists(&package_json) {
                    drop(vfs);
                    if let Some(main) = self.manifest_of(path)?.main {
                        return self.probe(&join(&[path, &main]), specifier);
                    }
                } else {
                    drop(vfs);
                }
                return self.probe(&join(&[path, "index"]), specifier);
            }
        }
        self.fail(
            format!(
                "cannot resolve \"{specifier}\": no file at {}",
                candidates.join(", ")
            ),
            Some("MODULE_NOT_FOUND"),
        )
    }

    /// The worker-provided implementation of a static specifier.
    fn static_module(&self, specifier: &str) -> Option<StaticModuleFactory> {
        if let Some(exact) = self.inner.static_modules.get(specifier) {
            return Some(exact.clone());
        }
        for (prefix, factory) in &self.inner.static_prefixes {
            if specifier.starts_with(prefix) {
                return Some(factory.clone());
            }
        }
        self.inner
            .static_modules
            .get(&format!("node:{specifier}"))
            .cloned()
    }

    /// Resolve a specifier the way the module that requested it would.
    pub fn resolve(
        &self,
        specifier: &str,
        from_directory: &str,
    ) -> Result<Resolution, ModuleLoadError> {
        if let Some(factory) = self.static_module(specifier) {
            return Ok(Resolution::Static {
                specifier: specifier.into(),
                factory,
            });
        }
        if specifier.starts_with("cordis:") || specifier.starts_with("node:") {
            return self.fail(
                format!("no static module is registered for \"{specifier}\""),
                None,
            );
        }
        if specifier.starts_with("file://") {
            let path = file_url_to_path(specifier).map_err(|error| ModuleLoadError {
                code: None,
                message: format!("webworker modules: {error}"),
            })?;
            return Ok(Resolution::File {
                path: self.probe(&path, specifier)?,
            });
        }
        if specifier.starts_with('.') {
            return Ok(Resolution::File {
                path: self.probe(&join(&[from_directory, specifier]), specifier)?,
            });
        }
        if is_absolute(specifier) {
            return Ok(Resolution::File {
                path: self.probe(specifier, specifier)?,
            });
        }
        let segments: Vec<&str> = specifier.split('/').collect();
        let package_name = if specifier.starts_with('@') {
            segments
                .get(..2)
                .map(|parts| parts.join("/"))
                .unwrap_or_else(|| specifier.into())
        } else {
            segments.first().copied().unwrap_or(specifier).into()
        };
        let rest = specifier
            .strip_prefix(&package_name)
            .unwrap_or("")
            .trim_start_matches('/');
        let package_directory = join(&[&self.inner.root, "node_modules", &package_name]);
        if !self
            .inner
            .vfs
            .borrow()
            .exists(&join(&[&package_directory, "package.json"]))
        {
            return self.fail(
                format!(
                    "cannot resolve \"{specifier}\": {package_directory}/package.json is not in the image"
                ),
                Some("MODULE_NOT_FOUND"),
            );
        }
        let manifest = self.manifest_of(&package_directory)?;
        let subpath = if rest.is_empty() {
            ".".into()
        } else {
            format!("./{rest}")
        };
        if let Some(exports) = &manifest.exports {
            let Some(target) = self.select_export(exports, &subpath) else {
                return self.fail(
                    format!(
                        "\"{package_name}\" does not export \"{subpath}\" under conditions [{}]",
                        self.inner.conditions.join(", ")
                    ),
                    Some("ERR_PACKAGE_PATH_NOT_EXPORTED"),
                );
            };
            return Ok(Resolution::File {
                path: self.probe(&join(&[&package_directory, &target]), specifier)?,
            });
        }
        let legacy = if subpath == "." {
            manifest.main.unwrap_or_else(|| "index.js".into())
        } else {
            rest.into()
        };
        Ok(Resolution::File {
            path: self.probe(&join(&[&package_directory, &legacy]), specifier)?,
        })
    }

    /// Internal ESM-loader resolution face.
    pub fn resolve_internal(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<WorkerInternalResolution, ModuleLoadError> {
        let from = parent_url.map_or(self.inner.root.clone(), |url| self.base_directory_of(url));
        match self.resolve(specifier, &from)? {
            Resolution::Static { specifier, .. } => Ok(WorkerInternalResolution {
                format: WorkerModuleFormat::Builtin,
                url: specifier,
            }),
            Resolution::File { path } => Ok(WorkerInternalResolution {
                format: if path.ends_with(".json") {
                    WorkerModuleFormat::Json
                } else {
                    WorkerModuleFormat::Commonjs
                },
                url: path_to_file_url(&path),
            }),
        }
    }

    /// Internal ESM-loader synchronous resolution face.
    pub fn internal_resolve_sync(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<WorkerInternalResolution, ModuleLoadError> {
        self.resolve_internal(specifier, parent_url)
    }

    /// Internal ESM-loader asynchronous resolution face. Resolution itself is
    /// synchronous over `MemoryVfs`; integration can place this result behind
    /// its async transport without changing semantics.
    pub fn internal_resolve(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<WorkerInternalResolution, ModuleLoadError> {
        self.resolve_internal(specifier, parent_url)
    }

    /// Internal ESM-loader import face: resolve then evaluate/load through the
    /// one CommonJS cache, exactly as the oracle's async method does.
    pub fn internal_import(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<Value, ModuleLoadError> {
        let from = parent_url.map_or(self.inner.root.clone(), |url| self.base_directory_of(url));
        self.load(self.resolve(specifier, &from)?)
    }

    /// Load a resolved module, reusing the cache and tolerating cycles with
    /// CommonJS partial-export semantics.
    pub fn load(&self, resolution: Resolution) -> Result<Value, ModuleLoadError> {
        match resolution {
            Resolution::Static { factory, .. } => Ok(factory()),
            Resolution::File { path } => {
                if let Some(cached) = self.inner.modules.borrow().get(&path) {
                    return Ok(cached.borrow().exports.clone());
                }
                if path.ends_with(".json") {
                    let text = self
                        .inner
                        .vfs
                        .borrow()
                        .read_to_string(&path)
                        .map_err(|error| ModuleLoadError {
                            code: None,
                            message: format!("webworker modules: cannot read {path}: {error}"),
                        })?;
                    let parsed: Value =
                        serde_json::from_str(&text).map_err(|error| ModuleLoadError {
                            code: None,
                            message: format!(
                                "webworker modules: {path} is not valid JSON: {error}"
                            ),
                        })?;
                    self.inner.modules.borrow_mut().insert(
                        path.clone(),
                        Rc::new(RefCell::new(ModuleRecord {
                            exports: parsed.clone(),
                        })),
                    );
                    return Ok(parsed);
                }

                let record = Rc::new(RefCell::new(ModuleRecord {
                    exports: Value::Object(Default::default()),
                }));
                self.inner
                    .modules
                    .borrow_mut()
                    .insert(path.clone(), record.clone());
                self.inner.stack.borrow_mut().push(path.clone());
                let outcome = (|| {
                    let source =
                        self.inner
                            .vfs
                            .borrow()
                            .read_to_string(&path)
                            .map_err(|error| ModuleLoadError {
                                code: None,
                                message: format!("webworker modules: cannot read {path}: {error}"),
                            })?;
                    let directory = dirname(&path);
                    let invocation = ModuleInvocation {
                        import_meta_url: path_to_file_url(&path),
                        filename: path.clone(),
                        dirname: directory.clone(),
                        path: path.clone(),
                        initial_exports: Value::Object(Default::default()),
                    };
                    validate_lowered_source(&source, &path)?;
                    let mut require =
                        |specifier: &str| self.load(self.resolve(specifier, &directory)?);
                    let evaluator = self.inner.evaluator.clone();
                    let exports = evaluator.evaluate(&source, &invocation, &mut require)?;
                    record.borrow_mut().exports = exports.clone();
                    Ok(exports)
                })();
                self.inner.stack.borrow_mut().pop();
                if outcome.is_err() {
                    self.inner.modules.borrow_mut().remove(&path);
                }
                outcome
            }
        }
    }

    /// Callable `require` bound to a directory.
    pub fn require_from(
        &self,
        from_directory: &str,
        specifier: &str,
    ) -> Result<Value, ModuleLoadError> {
        self.load(self.resolve(specifier, from_directory)?)
    }

    /// `require.resolve`: VFS files answer their path; worker-provided modules
    /// fail because they have no VFS path.
    pub fn require_resolve(
        &self,
        from_directory: &str,
        specifier: &str,
    ) -> Result<String, ModuleLoadError> {
        match self.resolve(specifier, from_directory)? {
            Resolution::File { path } => Ok(path),
            Resolution::Static { .. } => self.fail(
                format!("\"{specifier}\" is a worker-provided module and has no VFS path"),
                None,
            ),
        }
    }

    /// `require.resolve.paths` exactly as the oracle narrows it.
    pub fn require_resolve_paths(
        &self,
        from_directory: &str,
        specifier: &str,
    ) -> Option<Vec<String>> {
        if self.static_module(specifier).is_some() || specifier.starts_with("node:") {
            return None;
        }
        if specifier.starts_with('.') {
            return Some(vec![resolve_path(&[from_directory, "."])]);
        }
        Some(vec![join(&[&self.inner.root, "node_modules"])])
    }

    /// `node:module` `createRequire` base normalization.
    pub fn create_require(&self, base: &str) -> WorkerRequire {
        WorkerRequire {
            loader: self.clone(),
            directory: self.base_directory_of(base),
        }
    }

    /// The one cascaded loader face over this worker loader. Cloning the cheap
    /// facade preserves the underlying shared module cache, matching the
    /// oracle's memoized object semantically in Rust's ownership model.
    pub fn cascaded_loader(&self) -> WorkerCascadedLoader {
        WorkerCascadedLoader {
            loader: self.clone(),
        }
    }

    /// Report what this loader has done, for host boot diagnostics.
    pub fn usage(&self) -> ModuleUsage {
        ModuleUsage {
            modules: self.inner.modules.borrow().len(),
        }
    }
}

/// Cascaded ESM-loader facade. The worker never creates ES module jobs, so
/// the load cache is always empty; resolution errors translate Node's
/// CommonJS code into the ESM resolver's code exactly as the oracle does.
#[derive(Clone)]
pub struct WorkerCascadedLoader {
    loader: WorkerModuleLoader,
}

impl WorkerCascadedLoader {
    pub fn load_cache_is_empty(&self) -> bool {
        true
    }

    pub fn resolve_sync(
        &self,
        parent_url: Option<&str>,
        specifier: &str,
    ) -> Result<WorkerInternalResolution, ModuleLoadError> {
        self.loader
            .internal_resolve_sync(specifier, parent_url)
            .map_err(|mut error| {
                if error.code == Some("MODULE_NOT_FOUND") {
                    error.code = Some("ERR_MODULE_NOT_FOUND");
                }
                error
            })
    }

    pub fn import(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<Value, ModuleLoadError> {
        self.loader.internal_import(specifier, parent_url)
    }

    pub fn get_or_create_module_job(&self) -> ModuleLoadError {
        ModuleLoadError {
            code: Some("ERR_FEATURE_UNAVAILABLE_ON_PLATFORM"),
            message:
                "web-preview: internal/modules/esm/loader.getOrCreateModuleJob is not available in the worker host"
                    .into(),
        }
    }
}

/// Directory-bound require face.
pub struct WorkerRequire {
    loader: WorkerModuleLoader,
    directory: String,
}

impl WorkerRequire {
    pub fn call(&self, specifier: &str) -> Result<Value, ModuleLoadError> {
        self.loader.require_from(&self.directory, specifier)
    }

    pub fn resolve(&self, specifier: &str) -> Result<String, ModuleLoadError> {
        self.loader.require_resolve(&self.directory, specifier)
    }

    pub fn paths(&self, specifier: &str) -> Option<Vec<String>> {
        self.loader
            .require_resolve_paths(&self.directory, specifier)
    }

    /// Node parity for lowered `import.meta.resolve`: VFS paths answer file
    /// URLs and static modules answer their own specifier.
    pub fn import_meta_resolve(&self, specifier: &str) -> Result<String, ModuleLoadError> {
        match self.loader.resolve(specifier, &self.directory)? {
            Resolution::Static { specifier, .. } => Ok(specifier),
            Resolution::File { path } => Ok(path_to_file_url(&path)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleUsage {
    pub modules: usize,
}

thread_local! {
    static ACTIVE_LOADER: RefCell<Option<WorkerModuleLoader>> = const { RefCell::new(None) };
}

/// Publish the loader the `node:module` proxy resolves through.
pub fn set_active_module_loader(loader: WorkerModuleLoader) {
    ACTIVE_LOADER.with(|active| *active.borrow_mut() = Some(loader));
}

/// Read the published loader.
pub fn require_active_module_loader() -> Result<WorkerModuleLoader, ModuleLoadError> {
    ACTIVE_LOADER.with(|active| active.borrow().clone()).ok_or_else(|| ModuleLoadError {
        code: None,
        message: "webworker modules: no loader is mounted; the worker entry must call setActiveModuleLoader before any createRequire use".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vfs() -> Rc<RefCell<MemoryVfs>> {
        let vfs = Rc::new(RefCell::new(MemoryVfs::new()));
        {
            let mut vfs = vfs.borrow_mut();
            vfs.seed_directory("/dsh/node_modules/pkg/lib");
            vfs.seed(
                "/dsh/node_modules/pkg/package.json",
                br#"{"name":"pkg","main":"main.js"}"#.to_vec(),
            );
            vfs.seed(
                "/dsh/node_modules/pkg/main.js",
                b"module.exports = {}".to_vec(),
            );
            vfs.seed(
                "/dsh/node_modules/pkg/data.json",
                br#"{"answer":42}"#.to_vec(),
            );
            vfs.seed("/dsh/root.js", b"module.exports = {}".to_vec());
        }
        vfs
    }

    fn loader(vfs: Rc<RefCell<MemoryVfs>>) -> WorkerModuleLoader {
        WorkerModuleLoader::new(
            vfs,
            Some("/dsh"),
            BTreeMap::new(),
            BTreeMap::new(),
            None,
            None,
        )
    }

    #[test]
    fn resolves_relative_absolute_json_and_legacy_package_main() {
        let loader = loader(vfs());
        assert_eq!(
            loader.resolve("./root", "/dsh").unwrap_path_for_test(),
            "/dsh/root.js"
        );
        assert_eq!(
            loader.resolve("/dsh/root.js", "/").unwrap_path_for_test(),
            "/dsh/root.js"
        );
        assert_eq!(
            loader.resolve("pkg", "/dsh").unwrap_path_for_test(),
            "/dsh/node_modules/pkg/main.js"
        );
        assert_eq!(
            loader.resolve("pkg/data", "/dsh").unwrap_path_for_test(),
            "/dsh/node_modules/pkg/data.json"
        );
    }

    #[test]
    fn json_load_is_cached() {
        let loader = loader(vfs());
        let first = loader
            .load(loader.resolve("pkg/data", "/dsh").unwrap())
            .unwrap();
        assert_eq!(first["answer"], 42);
        assert_eq!(loader.usage().modules, 1);
    }

    #[test]
    fn errors_match_oracle_shape() {
        let loader = loader(vfs());
        let error = loader.resolve("missing", "/dsh").unwrap_err();
        assert_eq!(error.code, Some("MODULE_NOT_FOUND"));
        assert!(error.message.contains("package.json is not in the image"));
        let error = loader.resolve("node:missing", "/dsh").unwrap_err();
        assert!(
            error
                .message
                .contains("no static module is registered for \"node:missing\"")
        );
    }

    #[test]
    fn require_paths_and_meta_resolution_match_oracle() {
        let loader = loader(vfs());
        let require = loader.create_require("/dsh/root.js");
        assert_eq!(require.paths("./x"), Some(vec!["/dsh".into()]));
        assert_eq!(require.paths("pkg"), Some(vec!["/dsh/node_modules".into()]));
        assert_eq!(
            require.import_meta_resolve("./root").unwrap(),
            "file:///dsh/root.js"
        );
    }

    #[test]
    fn exports_conditions_subpaths_and_wildcards_follow_insertion_order() {
        let vfs = Rc::new(RefCell::new(MemoryVfs::new()));
        {
            let mut vfs = vfs.borrow_mut();
            vfs.seed_directory("/dsh/node_modules/pkg/lib");
            vfs.seed(
                "/dsh/node_modules/pkg/package.json",
                br##"{
                    "name":"pkg",
                    "exports":{
                        ".":{"import":"./esm.js","require":"./cjs.js"},
                        "./features/*":{"browser":"./browser/*.js","default":"./default/*.js"},
                        "./exact":"./exact.js"
                    }
                }"##
                .to_vec(),
            );
            for file in [
                "esm.js",
                "cjs.js",
                "exact.js",
                "browser/x.js",
                "default/x.js",
            ] {
                vfs.seed(
                    &format!("/dsh/node_modules/pkg/{file}"),
                    b"module.exports={}".to_vec(),
                );
            }
        }
        let loader = loader(vfs);
        // Import is listed first in the manifest, and ordered object keys are
        // semantic even though both require and import are configured.
        assert_eq!(
            loader.resolve("pkg", "/dsh").unwrap_path_for_test(),
            "/dsh/node_modules/pkg/esm.js"
        );
        assert_eq!(
            loader.resolve("pkg/exact", "/dsh").unwrap_path_for_test(),
            "/dsh/node_modules/pkg/exact.js"
        );
        assert_eq!(
            loader
                .resolve("pkg/features/x", "/dsh")
                .unwrap_path_for_test(),
            "/dsh/node_modules/pkg/browser/x.js"
        );
    }

    #[test]
    fn package_path_not_exported_names_conditions_in_fixed_order() {
        let vfs = Rc::new(RefCell::new(MemoryVfs::new()));
        {
            let mut vfs = vfs.borrow_mut();
            vfs.seed(
                "/dsh/node_modules/pkg/package.json",
                br#"{"name":"pkg","exports":{".":"./index.js"}}"#.to_vec(),
            );
            vfs.seed(
                "/dsh/node_modules/pkg/index.js",
                b"module.exports={}".to_vec(),
            );
        }
        let loader = loader(vfs);
        let error = loader.resolve("pkg/missing", "/dsh").unwrap_err();
        assert_eq!(error.code, Some("ERR_PACKAGE_PATH_NOT_EXPORTED"));
        assert!(error.message.contains(
            "\"pkg\" does not export \"./missing\" under conditions [browser, require, import, default]"
        ));
    }

    struct EchoEvaluator;
    impl ModuleEvaluator for EchoEvaluator {
        fn evaluate(
            &self,
            source: &str,
            invocation: &ModuleInvocation,
            require: &mut dyn FnMut(&str) -> Result<Value, ModuleLoadError>,
        ) -> Result<Value, ModuleLoadError> {
            if source == "require-cycle" {
                let nested = require("./cycle")?;
                return Ok(serde_json::json!({ "outer": true, "nested": nested }));
            }
            if source == "cycle" {
                // A cycle observes the already-installed partial exports object.
                let partial = require("./outer")?;
                return Ok(serde_json::json!({ "partial": partial }));
            }
            Ok(serde_json::json!({
                "filename": invocation.filename,
                "dirname": invocation.dirname,
                "url": invocation.import_meta_url,
            }))
        }
    }

    #[test]
    fn evaluator_receives_wrapper_facts_and_cycles_use_cache() {
        let vfs = Rc::new(RefCell::new(MemoryVfs::new()));
        {
            let mut vfs = vfs.borrow_mut();
            vfs.seed("/dsh/outer.js", b"require-cycle".to_vec());
            vfs.seed("/dsh/cycle.js", b"cycle".to_vec());
        }
        let loader = WorkerModuleLoader::new(
            vfs,
            Some("/dsh"),
            BTreeMap::new(),
            BTreeMap::new(),
            None,
            Some(Rc::new(EchoEvaluator)),
        );
        let value = loader.require_from("/dsh", "./outer").unwrap();
        assert_eq!(value["outer"], true);
        assert_eq!(value["nested"]["partial"], serde_json::json!({}));
        assert_eq!(loader.usage().modules, 2);
    }

    #[test]
    fn static_modules_resolve_without_evaluating_and_require_resolve_fails() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let factory_calls = calls.clone();
        let factory: StaticModuleFactory = Arc::new(move || {
            factory_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            serde_json::json!({"ok": true})
        });
        let loader = WorkerModuleLoader::new(
            vfs(),
            Some("/dsh"),
            BTreeMap::from([("node:events".into(), factory)]),
            BTreeMap::new(),
            None,
            None,
        );
        let resolution = loader.resolve("events", "/dsh").unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(loader.load(resolution).unwrap()["ok"], true);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        let error = loader.require_resolve("/dsh", "events").unwrap_err();
        assert!(
            error
                .message
                .contains("\"events\" is a worker-provided module and has no VFS path")
        );
    }

    trait ResolutionPathTest {
        fn unwrap_path_for_test(self) -> String;
    }
    impl ResolutionPathTest for Result<Resolution, ModuleLoadError> {
        fn unwrap_path_for_test(self) -> String {
            match self.unwrap() {
                Resolution::File { path } => path,
                Resolution::Static { specifier, .. } => panic!("unexpected static {specifier}"),
            }
        }
    }
    #[test]
    fn unlowered_module_syntax_and_top_level_await_fail_before_evaluation() {
        let vfs = Rc::new(RefCell::new(MemoryVfs::new()));
        {
            let mut vfs = vfs.borrow_mut();
            vfs.seed("/dsh/await.js", b"await boot()".to_vec());
            vfs.seed("/dsh/export.js", b"export const x = 1".to_vec());
            vfs.seed("/dsh/import.js", b"import x from 'y'".to_vec());
        }
        let loader = loader(vfs);
        let awaited = loader.require_from("/dsh", "./await").unwrap_err();
        assert!(
            awaited
                .message
                .contains("uses top-level await, which cannot run as CommonJS")
        );
        let exported = loader.require_from("/dsh", "./export").unwrap_err();
        assert!(
            exported
                .message
                .contains("still carries module syntax, so the image was not lowered")
        );
        let imported = loader.require_from("/dsh", "./import").unwrap_err();
        assert!(
            imported
                .message
                .contains("still carries module syntax, so the image was not lowered")
        );
        // Failed compile does not poison the cache: fixing the bytes permits a
        // later evaluator-backed load attempt rather than replaying stale exports.
        assert_eq!(loader.usage().modules, 0);
    }
}
