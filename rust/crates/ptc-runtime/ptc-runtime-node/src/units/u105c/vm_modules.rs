//! Engine-neutral VM module loader state and URL resolution.
//!
//! The TypeScript adapter binds these decisions to `node:vm` SourceTextModule
//! and SyntheticModule objects. Rust preserves the evaluator-owned cache,
//! cancellation, redirection, file-module and synthetic-module rules behind an
//! explicit VM record representation so the engine bridge does not duplicate
//! loader policy.

use crate::units::u105b::types::{
    ProgramImportDecision, ProgramImportHandler, ProgramImportRequest, ProgramImportResult,
    ProgramModuleExports,
};
use crate::units::u105c::evaluation_ended::ImportEvaluationEndedError;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// Output of native import resolution relevant to this loader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveFnOutput {
    pub url: String,
    pub format: Option<String>,
}

/// Minimal URL representation used by the file-only portions of the loader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleUrl {
    pub href: String,
    pub protocol: String,
    pub path: String,
}

pub fn parse_module_url(href: &str) -> ModuleUrl {
    let protocol = href
        .find(':')
        .map(|index| format!("{}:", &href[..index]))
        .unwrap_or_default();
    let path = if protocol == "file:" {
        percent_decode(href.strip_prefix("file://").unwrap_or(href))
    } else {
        href.to_owned()
    };
    ModuleUrl {
        href: href.into(),
        protocol,
        path,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &text[index + 1..index + 3];
            if let Ok(value) = u8::from_str_radix(hex, 16) {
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

fn normalize_absolute(path: &Path) -> PathBuf {
    let mut output = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            Component::Normal(part) => output.push(part),
            Component::Prefix(prefix) => output.push(prefix.as_os_str()),
        }
    }
    output
}

fn file_url(path: &Path) -> String {
    crate::units::u105c::module_hooks::path_to_file_url_href(path)
}

/// Resolve a specifier using file-URL and scheme semantics while retaining the
/// importing filename. Package resolution and Node conditions remain owned by
/// the Node-compatible engine bridge; those specifiers pass through unchanged.
pub fn resolve_import(specifier: &str, parent_url: &str) -> ResolveFnOutput {
    if specifier.contains("://") || specifier.starts_with("node:") || specifier.starts_with("data:")
    {
        return ResolveFnOutput {
            url: specifier.into(),
            format: None,
        };
    }
    let parent = parse_module_url(parent_url);
    let parent_path = PathBuf::from(parent.path);
    let base = parent_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/"));
    let path = if specifier.starts_with('/') {
        normalize_absolute(Path::new(specifier))
    } else if specifier.starts_with("./") || specifier.starts_with("../") {
        normalize_absolute(&base.join(specifier))
    } else {
        // Bare package specifiers are delegated to the native loader in the
        // TypeScript implementation. Their URL is resolution-dependent, so the
        // bridge receives the bare form unchanged.
        return ResolveFnOutput {
            url: specifier.into(),
            format: None,
        };
    };
    let format = match path.extension().and_then(|extension| extension.to_str()) {
        Some("mjs") => Some("module".into()),
        Some("js") => Some("module".into()),
        Some("cjs") => Some("commonjs".into()),
        Some("json") => Some("json".into()),
        _ => None,
    };
    ResolveFnOutput {
        url: file_url(&path),
        format,
    }
}

/// Explicit file ESM stays in the evaluator; other formats retain Node's loader.
pub fn is_source_module(url: &ModuleUrl, format: Option<&str>) -> bool {
    if url.protocol != "file:" {
        return false;
    }
    let extension = Path::new(&url.path)
        .extension()
        .and_then(|extension| extension.to_str());
    if extension == Some("mjs") {
        return true;
    }
    extension == Some("js") && format == Some("module")
}

/// A VM module record in the loader graph. Source modules retain the exact
/// source and import metadata; synthetic modules represent runner-owned export
/// objects; native namespaces are boxed so Promise assimilation cannot consume
/// a `then` export.
#[derive(Debug, Clone, PartialEq)]
pub enum VmModuleKind {
    Source {
        source: String,
        filename: String,
        import_meta_url: String,
    },
    Synthetic {
        exports: ProgramModuleExports,
    },
    NativeNamespace {
        exports: ProgramModuleExports,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct VmModuleRecord {
    pub identifier: String,
    pub kind: VmModuleKind,
    pub dependencies: Vec<String>,
    pub expired: bool,
}

impl VmModuleRecord {
    fn synthetic(identifier: String, exports: ProgramModuleExports, native: bool) -> Self {
        Self {
            identifier,
            kind: if native {
                VmModuleKind::NativeNamespace { exports }
            } else {
                VmModuleKind::Synthetic { exports }
            },
            dependencies: Vec::new(),
            expired: false,
        }
    }
}

/// Import result before linking: either a module record or a native namespace
/// object accepted by Node's dynamic-import callback.
#[derive(Debug, Clone, PartialEq)]
pub enum VmImportResult {
    Module(VmModuleRecord),
    Namespace(ProgramModuleExports),
}

/// Native-module execution supplied by the Node-compatible engine bridge.
/// The bridge owns `import()` and module-namespace detection; this loader owns
/// cancellation, attributes, caching and synthetic/module wrapping policy.
#[dsh_prelude::async_trait]
pub trait VmNativeImportLoader: Send + Sync {
    /// Import a non-file-ESM URL. `static_import` selects the oracle's
    /// namespace-boxing path that prevents Promise assimilation of a `then`
    /// export; dynamic imports use the native namespace or then-unwrapping
    /// object represented by the returned exports carrier.
    async fn import_native(
        &self,
        url: &str,
        attributes: BTreeMap<String, Option<String>>,
        static_import: bool,
    ) -> Result<ProgramModuleExports, String>;
}

/// Modules belong to one evaluator; each compiled program retains its own
/// resolution filename.
pub struct VmModuleImportLoader {
    modules: HashMap<usize, VmModuleRecord>,
    files: HashMap<String, VmModuleRecord>,
    handler: ProgramImportHandler,
    native_loader: Option<std::sync::Arc<dyn VmNativeImportLoader>>,
    closed: bool,
    synthetic_sequence: u64,
}

impl VmModuleImportLoader {
    pub fn new(handler: ProgramImportHandler) -> Result<Self, String> {
        // Node checks that SyntheticModule exists at construction time. In the
        // Rust bridge the VM engine advertises support by choosing this loader;
        // construction itself therefore cannot fail for a missing VM flag.
        Ok(Self {
            modules: HashMap::new(),
            files: HashMap::new(),
            handler,
            native_loader: None,
            closed: false,
            synthetic_sequence: 0,
        })
    }

    pub fn with_native_loader(mut self, loader: std::sync::Arc<dyn VmNativeImportLoader>) -> Self {
        self.native_loader = Some(loader);
        self
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.modules.clear();
        self.files.clear();
    }

    fn assert_open(&self, late: bool) -> Result<(), String> {
        if self.closed {
            Err(if late {
                "PTC evaluator closed before its import completed".into()
            } else {
                "PTC evaluator is closed".into()
            })
        } else {
            Ok(())
        }
    }

    /// Load one import for `referrer`, an absolute file URL. Cancellation of a
    /// temporary process is represented by [`ImportEvaluationEndedError`] in
    /// the handler error string and never becomes a cached module failure.
    pub async fn request(
        &mut self,
        specifier: &str,
        referrer: &str,
        attributes: BTreeMap<String, Option<String>>,
        phase: &str,
        static_import: bool,
    ) -> Result<VmImportResult, String> {
        self.assert_open(false)?;
        if phase != "evaluation" {
            return Err("PTC importHandler supports evaluation-phase imports only".into());
        }
        let referrer_file = parse_module_url(referrer).path;
        let decision = (self.handler)(ProgramImportRequest {
            specifier: specifier.into(),
            referrer: referrer_file,
            attributes: attributes.clone(),
        });
        let result = match decision {
            ProgramImportDecision::Ready(result) => result,
            ProgramImportDecision::Pending(future) => future.await,
        };
        let result = match result {
            Ok(result) => result,
            Err(failure) => {
                if failure.evaluation_ended == Some(false) {
                    // A closing temporary process must not resume detached
                    // program catch handlers; this future intentionally never settles.
                    std::future::pending::<()>().await;
                }
                return Err(failure.message);
            }
        };
        self.assert_open(true)?;
        let mut effective_specifier = specifier.to_owned();
        match result {
            ProgramImportResult::Module { exports } => {
                return Ok(VmImportResult::Module(self.module(exports)));
            }
            ProgramImportResult::Redirect { specifier } => effective_specifier = specifier,
            ProgramImportResult::Default => {}
        }
        let resolved = resolve_import(&effective_specifier, referrer);
        let url = parse_module_url(&resolved.url);
        if is_source_module(&url, resolved.format.as_deref()) {
            if !attributes.is_empty() {
                return Err(format!(
                    "PTC ESM imports do not accept import attributes: {}",
                    url.href
                ));
            }
            return self.file(url).await.map(VmImportResult::Module);
        }
        let Some(native_loader) = self.native_loader.clone() else {
            return Err("PTC native module loader is unavailable".into());
        };
        let exports = native_loader
            .import_native(&url.href, attributes, static_import)
            .await?;
        self.assert_open(true)?;
        Ok(VmImportResult::Namespace(exports))
    }

    /// Read or reuse one evaluator-owned source module. Failed imports caused
    /// by evaluation cancellation expire the cache entry and are retried by a
    /// later evaluation rather than reused.
    pub async fn file(&mut self, url: ModuleUrl) -> Result<VmModuleRecord, String> {
        if let Some(record) = self.files.get(&url.href) {
            if !record.expired {
                return Ok(record.clone());
            }
            self.files.remove(&url.href);
        }
        self.assert_open(false)?;
        let source = tokio::fs::read_to_string(&url.path)
            .await
            .map_err(|error| error.to_string())?;
        self.assert_open(true)?;
        let filename = url.path.clone();
        let dependencies = scan_static_imports(&source);
        let record = VmModuleRecord {
            identifier: url.href.clone(),
            kind: VmModuleKind::Source {
                source,
                filename,
                import_meta_url: url.href.clone(),
            },
            dependencies,
            expired: false,
        };
        self.files.insert(url.href, record.clone());
        Ok(record)
    }

    /// Create or reuse the evaluator-owned synthetic module identified by one
    /// exports object.
    pub fn module(&mut self, exports: ProgramModuleExports) -> VmModuleRecord {
        if let Some(existing) = self.modules.get(&exports.identity()) {
            return existing.clone();
        }
        self.synthetic_sequence += 1;
        let record = VmModuleRecord::synthetic(
            format!("dsh-ptc-synthetic:{}", self.synthetic_sequence),
            exports.clone(),
            false,
        );
        self.modules.insert(exports.identity(), record.clone());
        record
    }

    /// Mark cancellation-expired records. This is explicit because module
    /// evaluation belongs to the engine bridge, while cache expiry policy is
    /// externally visible loader behavior.
    pub fn expire_for_evaluation_end(
        &mut self,
        identifier: &str,
        error: &ImportEvaluationEndedError,
    ) {
        let _ = error;
        if let Some(record) = self.files.get_mut(identifier) {
            record.expired = true;
        }
    }

    /// Depth-first dependency-link bookkeeping with cycle protection. Engine
    /// adapters supply identifiers in module-request order; this method
    /// preserves exactly-once linking of cyclic graphs.
    pub fn link_order(records: &HashMap<String, VmModuleRecord>, root: &str) -> Vec<String> {
        fn visit(
            records: &HashMap<String, VmModuleRecord>,
            identifier: &str,
            visiting: &mut HashSet<String>,
            output: &mut Vec<String>,
        ) {
            if !visiting.insert(identifier.to_owned()) {
                return;
            }
            if let Some(record) = records.get(identifier) {
                for dependency in &record.dependencies {
                    visit(records, dependency, visiting, output);
                }
            }
            output.push(identifier.to_owned());
        }
        let mut visiting = HashSet::new();
        let mut output = Vec::new();
        visit(records, root, &mut visiting, &mut output);
        output
    }
}

fn module_string_literal(raw: &str) -> Option<String> {
    if raw.starts_with('"') {
        return serde_json::from_str::<String>(raw).ok();
    }
    if !raw.starts_with('\'') || !raw.ends_with('\'') || raw.len() < 2 {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    let mut output = String::new();
    let mut escaped = false;
    for character in inner.chars() {
        if escaped {
            output.push(match character {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else {
            output.push(character);
        }
    }
    if escaped { None } else { Some(output) }
}

/// Static dependency scanning for module records. This is deliberately limited
/// to statement-level `import` and `export ... from` forms; dynamic `import()`
/// is resolved by the evaluation-phase callback instead.
fn scan_static_imports(source: &str) -> Vec<String> {
    let Ok(tokens) = crate::units::u105b::scoped_repl::lex(source) else {
        return Vec::new();
    };
    let mut dependencies = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let static_import = token.is("import")
            && crate::units::u105b::scoped_repl::statement_start(&tokens, index)
            && !tokens.get(index + 1).is_some_and(|next| next.is("("));
        let export_from =
            token.is("export") && crate::units::u105b::scoped_repl::statement_start(&tokens, index);
        if !static_import && !export_from {
            continue;
        }
        let mut cursor = index + 1;
        let mut parens = 0usize;
        let mut brackets = 0usize;
        let mut braces = 0usize;
        while cursor < tokens.len() {
            let current = &tokens[cursor];
            if parens == 0 && brackets == 0 && braces == 0 {
                if current.is(";") || current.line_break_before && cursor > index + 1 {
                    break;
                }
                if (current.text.starts_with('"') || current.text.starts_with('\''))
                    && let Some(specifier) = module_string_literal(&current.text)
                {
                    dependencies.push(specifier);
                    break;
                }
            }
            match current.text.as_str() {
                "(" => parens += 1,
                ")" => parens = parens.saturating_sub(1),
                "[" => brackets += 1,
                "]" => brackets = brackets.saturating_sub(1),
                "{" => braces += 1,
                "}" => braces = braces.saturating_sub(1),
                _ => {}
            }
            cursor += 1;
        }
    }
    dependencies
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_esm_detection_matches_extension_and_format_rules() {
        assert!(is_source_module(&parse_module_url("file:///x.mjs"), None));
        assert!(is_source_module(
            &parse_module_url("file:///x.js"),
            Some("module")
        ));
        assert!(!is_source_module(
            &parse_module_url("file:///x.js"),
            Some("commonjs")
        ));
        assert!(!is_source_module(&parse_module_url("node:path"), None));
    }

    #[test]
    fn relative_file_imports_resolve_against_the_importing_file() {
        let resolved = resolve_import("../lib/x.mjs", "file:///work/programs/main.js");
        assert_eq!(resolved.url, "file:///work/lib/x.mjs");
        assert_eq!(resolved.format.as_deref(), Some("module"));
    }
}
