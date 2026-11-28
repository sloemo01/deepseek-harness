//! Runner-local synchronous import hooks for AsyncFunction and Node REPL evaluators.
//!
//! Node's implementation installs process-wide module hooks. Rust keeps the
//! same ownership state machine and generated module bridge while exposing the
//! hook decision points as explicit methods for the evaluator bridge.

use crate::units::u105b::types::{
    ProgramImportDecision, ProgramImportHandler, ProgramImportResult, ProgramModuleExports,
};
use dsh_prelude::uuid::Uuid;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Resolution result of the synchronous module `resolve` hook.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleHookResolution {
    /// Delegate to Node's loader with the importer retained as parent.
    Delegate {
        specifier: String,
        parent_url: String,
    },
    /// Load generated runner-local ESM source from `url`.
    GeneratedModule { url: String },
    /// A temporary process ended; the module remains pending forever so late
    /// rejection does not resume detached program catch handlers.
    PendingForever,
}

fn percent_encode_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    if encoded.starts_with('/') {
        encoded
    } else {
        format!("/{encoded}")
    }
}

/// file URL construction for absolute paths, matching Node's href shape for
/// ordinary POSIX paths used by the runtime.
pub fn path_to_file_url_href(path: impl AsRef<Path>) -> String {
    format!("file://{}", percent_encode_path(path.as_ref()))
}

fn dirname(path: &str) -> PathBuf {
    Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

/// Module hooks and an export bridge owned by one native evaluator.
pub struct ModuleHooksImportLoader {
    identity: String,
    bridge_name: String,
    handler: ProgramImportHandler,
    programs: HashMap<String, String>,
    repl_programs: HashMap<String, String>,
    repl_scope_active: bool,
    sources: HashMap<String, String>,
    bindings: HashMap<String, ProgramModuleExports>,
    modules: HashMap<usize, String>,
    sequence: u64,
    closed: bool,
}

impl ModuleHooksImportLoader {
    /// Install synchronous hooks for this evaluator's programs only.
    pub fn new(handler: ProgramImportHandler) -> Self {
        let identity = Uuid::new_v4().to_string();
        Self {
            bridge_name: format!("dsh.ptc.imports.{identity}"),
            identity,
            handler,
            programs: HashMap::new(),
            repl_programs: HashMap::new(),
            repl_scope_active: false,
            sources: HashMap::new(),
            bindings: HashMap::new(),
            modules: HashMap::new(),
            sequence: 0,
            closed: false,
        }
    }

    pub fn bridge_name(&self) -> &str {
        &self.bridge_name
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Register an AsyncFunction import parent owned by this evaluator.
    pub fn for_file(&mut self, filename: &str) -> String {
        let url = format!("{}?{}", path_to_file_url_href(filename), self.identity);
        self.programs.insert(url.clone(), filename.to_owned());
        url
    }

    /// Attribute Node REPL imports to this evaluator, including asynchronous callbacks.
    pub fn run_repl<R>(
        &mut self,
        filename: &str,
        evaluate: impl FnOnce() -> R,
    ) -> Result<R, String> {
        if self.closed {
            return Err("PTC evaluator is closed".into());
        }
        let repl_path = dirname(filename).join("repl");
        self.repl_programs
            .insert(path_to_file_url_href(repl_path), filename.to_owned());
        self.repl_scope_active = true;
        let result = evaluate();
        self.repl_scope_active = false;
        Ok(result)
    }

    /// The resolve-hook decision for one import. `parent_url` is the URL Node
    /// supplies for the importing module or REPL parent.
    pub fn resolve(
        &mut self,
        specifier: &str,
        parent_url: &str,
        attributes: &BTreeMap<String, Option<String>>,
    ) -> Result<ModuleHookResolution, String> {
        let filename = self
            .programs
            .get(parent_url)
            .or_else(|| {
                self.repl_scope_active
                    .then(|| self.repl_programs.get(parent_url))
                    .flatten()
            })
            .cloned();
        let Some(filename) = filename else {
            return Ok(ModuleHookResolution::Delegate {
                specifier: specifier.into(),
                parent_url: parent_url.into(),
            });
        };
        let decision = (self.handler)(crate::units::u105b::types::ProgramImportRequest {
            specifier: specifier.into(),
            referrer: filename.clone(),
            attributes: attributes.clone(),
        });
        let result = match decision {
            ProgramImportDecision::Ready(result) => match result {
                Ok(result) => result,
                Err(failure) => {
                    if failure.evaluation_ended == Some(false) {
                        return Ok(ModuleHookResolution::PendingForever);
                    }
                    return Err(failure.message);
                }
            },
            ProgramImportDecision::Pending(_future) => {
                // Native hooks cannot await. The JavaScript implementation also
                // consumes the rejection; the evaluator bridge owns that task.
                return Err("Native PTC imports require a synchronous importHandler".into());
            }
        };
        match result {
            ProgramImportResult::Module { exports } => Ok(ModuleHookResolution::GeneratedModule {
                url: self.module_url(exports),
            }),
            ProgramImportResult::Redirect {
                specifier: redirected,
            } => Ok(ModuleHookResolution::Delegate {
                specifier: redirected,
                parent_url: path_to_file_url_href(filename),
            }),
            ProgramImportResult::Default => Ok(ModuleHookResolution::Delegate {
                specifier: specifier.into(),
                parent_url: path_to_file_url_href(filename),
            }),
        }
    }

    /// Load hook behavior: generated source is consumed exactly once.
    pub fn load(&mut self, url: &str) -> Option<String> {
        self.sources.remove(url)
    }

    /// One-time export lookup backing the generated ESM bridge.
    pub fn take_exports(&mut self, url: &str) -> Option<ProgramModuleExports> {
        self.bindings.remove(url)
    }

    /// Deregister hooks and remove the export bridge; loaded namespaces remain
    /// owned by the JS engine until process exit.
    pub fn close(&mut self) {
        self.closed = true;
        self.programs.clear();
        self.repl_programs.clear();
        self.repl_scope_active = false;
        self.sources.clear();
        self.bindings.clear();
        self.modules.clear();
    }

    fn module_url(&mut self, exports: ProgramModuleExports) -> String {
        if let Some(existing) = self.modules.get(&exports.identity()) {
            return existing.clone();
        }
        self.sequence += 1;
        let url = format!("dsh-ptc-module:{}/{}", self.identity, self.sequence);
        let declarations = exports
            .names()
            .iter()
            .enumerate()
            .map(|(index, name)| {
                format!(
                    "const value{index} = bindings[{}]; export {{ value{index} as {} }};",
                    json_string(name),
                    json_string(name)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let lookup = format!(
            "globalThis[Symbol.for({})].get({})",
            json_string(&self.bridge_name),
            json_string(&url)
        );
        self.sources.insert(
            url.clone(),
            format!("const bindings = {lookup};\n{declarations}"),
        );
        self.bindings.insert(url.clone(), exports.clone());
        self.modules.insert(exports.identity(), url.clone());
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::sync::Arc;

    #[test]
    fn generated_module_source_is_consumed_once_and_exports_are_cached_by_identity() {
        let handler: ProgramImportHandler =
            Arc::new(|_| ProgramImportDecision::Ready(Ok(ProgramImportResult::Default)));
        let mut loader = ModuleHooksImportLoader::new(handler);
        let mut values = BTreeMap::new();
        values.insert("default".into(), Value::from(1));
        values.insert("odd name".into(), Value::from(2));
        let exports = ProgramModuleExports::new(values);
        let url = loader.module_url(exports.clone());
        assert_eq!(url, loader.module_url(exports));
        let source = loader.load(&url).unwrap();
        assert!(source.contains("globalThis[Symbol.for(\"dsh.ptc.imports."));
        assert!(source.contains("export { value1 as \"odd name\" };"));
        assert!(loader.load(&url).is_none());
    }
}
