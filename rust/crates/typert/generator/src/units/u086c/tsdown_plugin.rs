//! Optional tsdown/rolldown-facing Typert generation orchestration.
//!
//! Rust has no rolldown plugin runtime, so this module exposes the same state
//! machine as native library operations. Artifact emission, workspace-root
//! selection, worker outcome handling, and error text follow the TypeScript
//! oracle exactly; decorator lowering is isolated behind a fallible transform
//! because the TypeScript compiler itself belongs to the analyzer/toolchain
//! integration boundary.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use serde_json::Value;

use super::worker::{WorkspaceWorkerRequest, WorkspaceWorkerResponse, run_worker};
use super::workspace::{
    TypertAnalysisError, WorkspaceEmitResult, WorkspaceTypertGenerator,
    WorkspaceTypertGeneratorOptions, find_workspace_root, has_typert_export,
    write_package_artifacts, write_workspace_artifacts,
};
use crate::units::u086b::model::TypertFace;

/// A workspace-mode generation failure reported by, or observed on, the Typert worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypertWorkerError(pub String);

impl fmt::Display for TypertWorkerError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for TypertWorkerError {}

fn worker_error(request: &WorkspaceWorkerRequest, problem: impl AsRef<str>) -> TypertWorkerError {
    TypertWorkerError(format!(
        "typert-generator: workspace generation for {} {}",
        request.root,
        problem.as_ref()
    ))
}

/// Generation scope selected by a tsdown build phase.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypertPluginOptions {
    /// Package mode emits only the package being bundled; workspace mode emits every explicit contributor once.
    pub mode: Option<TypertPluginMode>,
    /// Independent TypeScript program faces included in this phase.
    pub faces: Option<Vec<TypertFace>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypertPluginMode {
    Package,
    Workspace,
}

/// JavaScript emitted by decorator lowering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoratorTransformResult {
    pub code: String,
    pub map: Option<String>,
}

/// Decorator lowering failure. The native rewrite intentionally reports this
/// instead of silently leaving semantic decorator behavior unlowered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoratorTransformError(pub String);

impl fmt::Display for DecoratorTransformError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for DecoratorTransformError {}

/// The decorator-transform half of the rolldown plugin contract.
pub struct DecoratorPlugin;

impl DecoratorPlugin {
    pub fn name(&self) -> &'static str {
        "dsh-decorators"
    }

    pub fn filter_id(&self, id: &str) -> bool {
        typescript_module(id)
    }

    pub fn transform(
        &self,
        code: &str,
        id: &str,
    ) -> Result<Option<DecoratorTransformResult>, DecoratorTransformError> {
        if !typescript_module(id) || !decorator_syntax(code) {
            return Ok(None);
        }
        Err(DecoratorTransformError(format!(
            "dsh-decorators: TypeScript decorator lowering for {} requires the compiler integration hook",
            id.split('?').next().unwrap_or(id)
        )))
    }
}

/// Lower standard TypeScript decorators without metadata generation.
pub fn decorator_plugin() -> DecoratorPlugin {
    DecoratorPlugin
}

/// Settled workspace generation; failures are values.
#[derive(Clone, Debug)]
pub enum GenerationOutcome {
    Ok(Vec<WorkspaceEmitResult>),
    Err(TypertWorkerError),
}

impl GenerationOutcome {
    pub fn ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

/// Native state machine corresponding to the TypeScript `typertPlugin` instance.
pub struct TypertPlugin {
    options: TypertPluginOptions,
    artifacts_by_root: HashMap<PathBuf, Vec<WorkspaceEmitResult>>,
    generations: HashMap<PathBuf, thread::JoinHandle<GenerationOutcome>>,
    emitted_workspaces: HashSet<PathBuf>,
}

impl TypertPlugin {
    pub fn name(&self) -> &'static str {
        "dsh-typert-generator"
    }

    pub fn decorator_plugin(&self) -> DecoratorPlugin {
        decorator_plugin()
    }

    /// Start workspace generation at the pass's first buildStart.
    pub fn build_start(&mut self, cwd: impl AsRef<Path>) -> Result<(), TypertAnalysisError> {
        if self.options.mode == Some(TypertPluginMode::Workspace) {
            let root = find_workspace_root(cwd)?;
            self.ensure_workspace_generation(root);
        }
        Ok(())
    }

    /// Write generated artifacts for one finished bundle. This is async in the
    /// TypeScript contract because it awaits a worker; the native version is
    /// synchronous and joins the worker thread only for the claiming bundle.
    pub fn write_bundle(&mut self, dir: Option<&Path>) -> Result<(), TypertWorkerError> {
        let Some(dir) = dir else { return Ok(()) };
        let root =
            find_workspace_root(dir).map_err(|error| TypertWorkerError(error.to_string()))?;
        if self.emitted_workspaces.contains(&root) {
            return Ok(());
        }
        if self.options.mode == Some(TypertPluginMode::Workspace) {
            self.emitted_workspaces.insert(root.clone());
            let outcome = self.await_workspace_generation(&root);
            return match outcome {
                GenerationOutcome::Ok(artifacts) => write_workspace_artifacts(&root, &artifacts)
                    .map_err(|error| {
                        TypertWorkerError(format!(
                            "typert-generator: workspace generation for {} could not write artifacts: {error}",
                            root.display()
                        ))
                    }),
                GenerationOutcome::Err(error) => Err(error),
            };
        }
        let Some(package_dir) = package_root(dir, &root) else {
            return Ok(());
        };
        let manifest_path = package_dir.join("package.json");
        let Ok(text) = fs::read_to_string(&manifest_path) else {
            return Ok(());
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
            return Ok(());
        };
        let Some(name) = manifest
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Ok(());
        };
        if !has_typert_export(manifest.get("exports")) {
            return Ok(());
        }
        if !self.artifacts_by_root.contains_key(&root) {
            let generator = WorkspaceTypertGenerator::new(
                root.clone(),
                WorkspaceTypertGeneratorOptions {
                    check_diagnostics: Some(false),
                    reject_build_outputs: None,
                },
            );
            let artifacts = generator
                .generate(None, self.options.faces.as_deref())
                .map_err(|error| TypertWorkerError(error.to_string()))?;
            self.artifacts_by_root.insert(root.clone(), artifacts);
        }
        let artifacts = self
            .artifacts_by_root
            .get(&root)
            .expect("artifact cache inserted above")
            .iter()
            .filter(|candidate| candidate.package == name)
            .cloned()
            .collect::<Vec<_>>();
        write_package_artifacts(&package_dir, &artifacts).map_err(|error| {
            TypertWorkerError(format!(
                "typert-generator: could not write package artifacts for {}: {error}",
                package_dir.display()
            ))
        })
    }

    fn ensure_workspace_generation(&mut self, root: PathBuf) {
        if self.generations.contains_key(&root) {
            return;
        }
        let request = WorkspaceWorkerRequest {
            root: root.to_string_lossy().into_owned(),
            faces: self.options.faces.clone(),
            options: WorkspaceTypertGeneratorOptions {
                check_diagnostics: Some(false),
                reject_build_outputs: None,
            },
        };
        self.generations
            .insert(root, thread::spawn(move || generate_in_worker(request)));
    }

    fn await_workspace_generation(&mut self, root: &Path) -> GenerationOutcome {
        self.ensure_workspace_generation(root.to_path_buf());
        let Some(handle) = self.generations.remove(root) else {
            return GenerationOutcome::Err(TypertWorkerError(format!(
                "typert-generator: workspace generation for {} stopped: no generation is running",
                root.display()
            )));
        };
        handle.join().unwrap_or_else(|_| {
            GenerationOutcome::Err(TypertWorkerError(format!(
                "typert-generator: workspace generation for {} crashed: worker thread panicked",
                root.display()
            )))
        })
    }
}

/// Create the decorator-lowering and Typert-generation plugin state machine.
pub fn typert_plugin(options: TypertPluginOptions) -> TypertPlugin {
    TypertPlugin {
        options,
        artifacts_by_root: HashMap::new(),
        generations: HashMap::new(),
        emitted_workspaces: HashSet::new(),
    }
}

/// Run workspace generation in a native worker thread. Terminal paths produce
/// exactly one outcome and the thread exits after sending it.
fn generate_in_worker(request: WorkspaceWorkerRequest) -> GenerationOutcome {
    let worker_root = request.root.clone();
    let worker_faces = request.faces.clone();
    let worker_options = request.options;
    let response = run_worker(serde_json::to_value(&request).unwrap_or(Value::Null));
    match response {
        WorkspaceWorkerResponse::Artifacts { artifacts } => GenerationOutcome::Ok(artifacts),
        WorkspaceWorkerResponse::Failure { name, message, .. } => {
            GenerationOutcome::Err(worker_error(
                &WorkspaceWorkerRequest {
                    root: worker_root,
                    faces: worker_faces,
                    options: worker_options,
                },
                format!("failed: {name}: {message}"),
            ))
        }
    }
}

/// Validate and decode a worker response with the same structural rules as the
/// TypeScript plugin.
pub fn parse_worker_response(value: &Value) -> Option<WorkspaceWorkerResponse> {
    let object = value.as_object()?;
    match object.get("kind").and_then(Value::as_str) {
        Some("failure") => {
            let name = object.get("name").and_then(Value::as_str)?;
            let message = object.get("message").and_then(Value::as_str)?;
            let stack = match object.get("stack") {
                None => None,
                Some(value) => Some(value.as_str()?.to_owned()),
            };
            Some(WorkspaceWorkerResponse::Failure {
                name: name.to_owned(),
                message: message.to_owned(),
                stack,
            })
        }
        Some("artifacts") => {
            let artifacts_value = object.get("artifacts")?.as_array()?;
            let mut artifacts = Vec::new();
            for artifact in artifacts_value {
                artifacts.push(parse_artifact(artifact)?);
            }
            Some(WorkspaceWorkerResponse::Artifacts { artifacts })
        }
        _ => None,
    }
}

fn parse_artifact(value: &Value) -> Option<WorkspaceEmitResult> {
    let object = value.as_object()?;
    let package = object.get("package").and_then(Value::as_str)?.to_owned();
    let package_root = object
        .get("packageRoot")
        .and_then(Value::as_str)?
        .to_owned();
    let face = match object.get("face").and_then(Value::as_str)? {
        "host" => TypertFace::Host,
        "client" => TypertFace::Client,
        _ => return None,
    };
    let exports = object
        .get("exports")?
        .as_array()?
        .iter()
        .map(|entry| entry.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let js = object.get("js").and_then(Value::as_str)?.to_owned();
    let dts = object.get("dts").and_then(Value::as_str)?.to_owned();
    let remote = match object.get("remote") {
        None => None,
        Some(value) => Some(parse_remote_artifact(value)?),
    };
    Some(WorkspaceEmitResult {
        package,
        package_root,
        face,
        exports,
        js,
        dts,
        remote,
    })
}

fn parse_remote_artifact(
    value: &Value,
) -> Option<crate::units::u086b::emitter::RemoteModelEmitResult> {
    let object = value.as_object()?;
    Some(crate::units::u086b::emitter::RemoteModelEmitResult {
        js: object.get("js").and_then(Value::as_str)?.to_owned(),
        dts: object.get("dts").and_then(Value::as_str)?.to_owned(),
        dts_map: object.get("dtsMap").and_then(Value::as_str)?.to_owned(),
    })
}

fn typescript_module(id: &str) -> bool {
    let before_query = id.split('?').next().unwrap_or(id);
    before_query.ends_with(".ts")
        || before_query.ends_with(".tsx")
        || before_query.ends_with(".cts")
        || before_query.ends_with(".ctsx")
        || before_query.ends_with(".mts")
        || before_query.ends_with(".mtsx")
}

fn decorator_syntax(code: &str) -> bool {
    code.lines().any(|line| {
        let trimmed = line.trim_start();
        let mut chars = trimmed.chars();
        chars.next().is_some_and(|first| first == '@')
            && chars.next().is_some_and(|character| {
                character == '_' || character == '$' || character.is_ascii_alphabetic()
            })
    })
}

fn package_root(start: &Path, workspace: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    while current != workspace {
        if current.join("package.json").is_file() {
            return Some(current);
        }
        current = current.parent()?.to_path_buf();
    }
    None
}
