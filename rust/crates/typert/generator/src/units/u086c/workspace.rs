//! Workspace-level discovery and model-driven Typert generation.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u086b::emitter::{FaceModelEmitter, ModelEmitResult};
use crate::units::u086b::model::{TypertFace, WorkspaceModel};

/// Analysis failure with a source-oriented diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypertAnalysisError(pub String);

impl fmt::Display for TypertAnalysisError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for TypertAnalysisError {}

impl From<crate::units::u086b::emitter::TypertEmitError> for TypertAnalysisError {
    fn from(error: crate::units::u086b::emitter::TypertEmitError) -> Self {
        Self(error.to_string())
    }
}

fn analysis_error(message: impl Into<String>) -> TypertAnalysisError {
    TypertAnalysisError(message.into())
}

/// One package face whose public export graph contains Typert business declarations.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredTypertPackage {
    pub package: String,
    pub root: String,
    pub faces: Vec<TypertFace>,
}

/// One emitted artifact paired with its source package root.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEmitResult {
    pub package: String,
    pub face: TypertFace,
    pub exports: Vec<String>,
    pub js: String,
    pub dts: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<crate::units::u086b::emitter::RemoteModelEmitResult>,
    pub package_root: String,
}

impl WorkspaceEmitResult {
    pub fn from_model(artifact: ModelEmitResult, package_root: String) -> Self {
        Self {
            package: artifact.package,
            face: artifact.face,
            exports: artifact.exports,
            js: artifact.js,
            dts: artifact.dts,
            remote: artifact.remote,
            package_root,
        }
    }

    pub fn as_model(&self) -> ModelEmitResult {
        ModelEmitResult {
            package: self.package.clone(),
            face: self.face,
            exports: self.exports.clone(),
            js: self.js.clone(),
            dts: self.dts.clone(),
            remote: self.remote.clone(),
        }
    }
}

/// Behavior switches for one [`WorkspaceTypertGenerator`].
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTypertGeneratorOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_diagnostics: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_build_outputs: Option<bool>,
}

/// Discover, analyze, and emit package reflection from independent faces.
pub struct WorkspaceTypertGenerator {
    pub root: PathBuf,
    pub options: WorkspaceTypertGeneratorOptions,
}

impl WorkspaceTypertGenerator {
    /// Bind generation to one workspace root.
    pub fn new(root: impl Into<PathBuf>, options: WorkspaceTypertGeneratorOptions) -> Self {
        Self {
            root: root.into(),
            options,
        }
    }

    /// Discover package faces using the filesystem manifest inventory available
    /// to native Rust. Semantic surface discovery remains the analyzer unit's
    /// responsibility; this method is deliberately deterministic and performs
    /// no TypeScript compilation.
    pub fn discover(
        &self,
        faces: Option<&[TypertFace]>,
        include_manifest: Option<&dyn Fn(&serde_json::Map<String, Value>) -> bool>,
    ) -> Vec<DiscoveredTypertPackage> {
        let wanted_faces = faces
            .map(|values| values.to_vec())
            .unwrap_or_else(|| vec![TypertFace::Host, TypertFace::Client]);
        let mut packages = Vec::new();
        let packages_root = self.root.join("packages");
        if packages_root.is_dir() {
            let mut manifests = Vec::new();
            collect_package_manifests(&packages_root, &mut manifests);
            for manifest_path in manifests {
                let Ok(text) = fs::read_to_string(&manifest_path) else {
                    continue;
                };
                let Ok(Value::Object(manifest)) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if include_manifest.is_some_and(|predicate| !predicate(&manifest)) {
                    continue;
                }
                let Some(name) = manifest.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some(package_dir) = manifest_path.parent() else {
                    continue;
                };
                let mut package_faces = Vec::new();
                for face in &wanted_faces {
                    let leaf = match face {
                        TypertFace::Host => package_dir.join("tsconfig.host.json"),
                        TypertFace::Client => package_dir.join("tsconfig.client.json"),
                    };
                    if leaf.is_file() || package_dir.join("tsconfig.json").is_file() {
                        package_faces.push(*face);
                    }
                }
                if package_faces.is_empty() {
                    continue;
                }
                let root = package_dir
                    .strip_prefix(&self.root)
                    .unwrap_or(package_dir)
                    .to_string_lossy()
                    .replace('\\', "/");
                packages.push(DiscoveredTypertPackage {
                    package: name.to_owned(),
                    root,
                    faces: package_faces,
                });
            }
        }
        packages.sort_by(|left, right| left.package.cmp(&right.package));
        packages.dedup_by(|left, right| left.package == right.package);
        packages
    }

    /// Generate artifacts from a complete analyzed workspace model. This is the
    /// exact model-driven half of the TypeScript implementation; construction
    /// of that model is owned by the analyzer migration unit.
    pub fn generate_from_workspace(
        &self,
        workspace: &WorkspaceModel,
        packages: Option<&[String]>,
        faces: Option<&[TypertFace]>,
    ) -> Result<Vec<WorkspaceEmitResult>, TypertAnalysisError> {
        let contributors = self
            .discover(faces, None)
            .into_iter()
            .map(|candidate| candidate.package)
            .collect::<Vec<_>>();
        let selected = packages
            .map(|values| values.iter().cloned().collect::<BTreeSet<_>>())
            .unwrap_or_else(|| contributors.into_iter().collect());
        let wanted_faces = faces
            .map(|values| values.to_vec())
            .unwrap_or_else(|| vec![TypertFace::Host, TypertFace::Client]);
        let mut artifacts = Vec::new();
        for face in &workspace.faces {
            if !wanted_faces.contains(&face.face) {
                continue;
            }
            let emitter = FaceModelEmitter::new(face);
            for package_model in &face.packages {
                if !selected.contains(&package_model.name) {
                    continue;
                }
                let artifact = WorkspaceEmitResult::from_model(
                    emitter.emit(&package_model.name)?,
                    package_model.root.clone(),
                );
                self.validate_export(&artifact)?;
                artifacts.push(artifact);
            }
        }
        Ok(artifacts)
    }

    /// Generate all discovered contributors. Native generation requires the
    /// analyzer unit's `WorkspaceModel`; without that integration hook this
    /// operation fails loudly instead of emitting partial reflection.
    pub fn generate(
        &self,
        _packages: Option<&[String]>,
        _faces: Option<&[TypertFace]>,
    ) -> Result<Vec<WorkspaceEmitResult>, TypertAnalysisError> {
        Err(analysis_error(format!(
            "typert-generator: TypeScript workspace analysis for {} is unavailable to this native unit; supply a WorkspaceModel with generate_from_workspace",
            self.root.display()
        )))
    }

    /// Generate every explicit contributor from a complete analyzed workspace.
    pub fn generate_contributors_from_workspace(
        &self,
        workspace: &WorkspaceModel,
        faces: Option<&[TypertFace]>,
    ) -> Result<Vec<WorkspaceEmitResult>, TypertAnalysisError> {
        let explicit_contributor =
            |manifest: &serde_json::Map<String, Value>| has_typert_export(manifest.get("exports"));
        let packages = self
            .discover(faces, Some(&explicit_contributor))
            .into_iter()
            .map(|candidate| candidate.package)
            .collect::<Vec<_>>();
        if packages.is_empty() {
            return Ok(Vec::new());
        }
        self.generate_from_workspace(workspace, Some(&packages), faces)
    }

    /// Generate every explicit contributor. See [`Self::generate`] for the
    /// analyzer integration requirement.
    pub fn generate_contributors(
        &self,
        faces: Option<&[TypertFace]>,
    ) -> Result<Vec<WorkspaceEmitResult>, TypertAnalysisError> {
        let explicit_contributor =
            |manifest: &serde_json::Map<String, Value>| has_typert_export(manifest.get("exports"));
        let packages = self
            .discover(faces, Some(&explicit_contributor))
            .into_iter()
            .map(|candidate| candidate.package)
            .collect::<Vec<_>>();
        if packages.is_empty() {
            return Ok(Vec::new());
        }
        self.generate(Some(&packages), faces)
    }

    fn validate_export(&self, artifact: &WorkspaceEmitResult) -> Result<(), TypertAnalysisError> {
        let manifest_path = self.root.join(&artifact.package_root).join("package.json");
        let text = fs::read_to_string(&manifest_path).map_err(|error| {
            analysis_error(format!(
                "typert({}): cannot read {}: {error}",
                artifact.face.as_str(),
                manifest_path.display()
            ))
        })?;
        let manifest: Value = serde_json::from_str(&text).map_err(|error| {
            analysis_error(format!(
                "typert({}): cannot parse {}: {error}",
                artifact.face.as_str(),
                manifest_path.display()
            ))
        })?;
        let subpath = if artifact.face == TypertFace::Host {
            "./typert"
        } else {
            "./client/typert"
        };
        let expected_types = format!("./lib/typert.{}.d.ts", artifact.face.as_str());
        let expected_default = format!("./lib/typert.{}.js", artifact.face.as_str());
        let actual = manifest
            .get("exports")
            .and_then(Value::as_object)
            .and_then(|exports| exports.get(subpath));
        if !same_export(actual, &expected_types, &expected_default) {
            return Err(analysis_error(format!(
                "typert({}): {} must export {} as {{\"types\":\"{}\",\"default\":\"{}\"}}",
                artifact.face.as_str(),
                artifact.package,
                subpath,
                expected_types,
                expected_default
            )));
        }
        let files = manifest
            .get("files")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for file in [
            format!("lib/typert.{}.js", artifact.face.as_str()),
            format!("lib/typert.{}.d.ts", artifact.face.as_str()),
        ] {
            if !files
                .iter()
                .any(|candidate| candidate.as_str() == Some(&file))
            {
                return Err(analysis_error(format!(
                    "typert({}): {} package files must include {file}",
                    artifact.face.as_str(),
                    artifact.package
                )));
            }
        }
        if artifact.face != TypertFace::Host {
            return Ok(());
        }
        let remote_expected_types = "./lib/typert.remote-client.d.ts";
        let remote_expected_default = "./lib/typert.remote-client.js";
        let remote_actual = manifest
            .get("exports")
            .and_then(Value::as_object)
            .and_then(|exports| exports.get("./remote"));
        let remote_files = [
            "lib/typert.remote-client.js",
            "lib/typert.remote-client.d.ts",
            "lib/typert.remote-client.d.ts.map",
        ];
        if artifact.remote.is_none() {
            if remote_actual.is_some()
                || remote_files.iter().any(|file| {
                    files
                        .iter()
                        .any(|candidate| candidate.as_str() == Some(*file))
                })
            {
                return Err(analysis_error(format!(
                    "typert(host): {} publishes Remote artifacts but has no Remote methods",
                    artifact.package
                )));
            }
            return Ok(());
        }
        if !same_export(
            remote_actual,
            remote_expected_types,
            remote_expected_default,
        ) {
            return Err(analysis_error(format!(
                "typert(host): {} must export ./remote as {{\"types\":\"{}\",\"default\":\"{}\"}}",
                artifact.package, remote_expected_types, remote_expected_default
            )));
        }
        for file in remote_files {
            if !files
                .iter()
                .any(|candidate| candidate.as_str() == Some(file))
            {
                return Err(analysis_error(format!(
                    "typert(host): {} package files must include {file}",
                    artifact.package
                )));
            }
        }
        Ok(())
    }
}

fn collect_package_manifests(root: &Path, output: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy() == "node_modules"
            || name.to_string_lossy() == "lib"
            || name.to_string_lossy() == "target"
        {
            continue;
        }
        let name_text = name.to_string_lossy();
        if path.is_dir() {
            collect_package_manifests(&path, output);
        } else if name_text == "package.json" {
            output.push(path);
        }
    }
}

/// Find the workspace root that Typert generation runs against.
pub fn find_workspace_root(start: impl AsRef<Path>) -> Result<PathBuf, TypertAnalysisError> {
    let start_path = start.as_ref();
    let mut current = fs::canonicalize(start_path).unwrap_or_else(|_| {
        if start_path.is_absolute() {
            start_path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(start_path)
        }
    });
    loop {
        if current.join("tsconfig.host.json").is_file() && current.join("packages").exists() {
            return Ok(current);
        }
        let Some(parent) = current.parent().map(Path::to_path_buf) else {
            return Err(analysis_error(format!(
                "typert-generator: cannot find workspace root above {}",
                start.as_ref().display()
            )));
        };
        if parent == current {
            return Err(analysis_error(format!(
                "typert-generator: cannot find workspace root above {}",
                start.as_ref().display()
            )));
        }
        current = parent;
    }
}

/// Whether a `package.json#exports` field declares a Typert artifact subpath.
pub fn has_typert_export(exports_field: Option<&Value>) -> bool {
    let Some(Value::Object(exports)) = exports_field else {
        return false;
    };
    exports.contains_key("./typert")
        || exports.contains_key("./client/typert")
        || exports.contains_key("./remote")
}

fn same_export(actual: Option<&Value>, expected_types: &str, expected_default: &str) -> bool {
    let Some(Value::Object(value)) = actual else {
        return false;
    };
    value.get("types").and_then(Value::as_str) == Some(expected_types)
        && value.get("default").and_then(Value::as_str) == Some(expected_default)
}

/// Write one package's generated artifacts under `<packageDir>/lib`.
pub fn write_package_artifacts(
    package_dir: impl AsRef<Path>,
    artifacts: &[WorkspaceEmitResult],
) -> std::io::Result<()> {
    let output = package_dir.as_ref().join("lib");
    fs::create_dir_all(&output)?;
    let mut emitted_remote = false;
    for artifact in artifacts {
        fs::write(
            output.join(format!("typert.{}.js", artifact.face.as_str())),
            &artifact.js,
        )?;
        fs::write(
            output.join(format!("typert.{}.d.ts", artifact.face.as_str())),
            &artifact.dts,
        )?;
        if let Some(remote) = &artifact.remote {
            emitted_remote = true;
            fs::write(output.join("typert.remote-client.js"), &remote.js)?;
            fs::write(output.join("typert.remote-client.d.ts"), &remote.dts)?;
            fs::write(
                output.join("typert.remote-client.d.ts.map"),
                &remote.dts_map,
            )?;
        }
    }
    if !emitted_remote
        && artifacts
            .iter()
            .any(|artifact| artifact.face == TypertFace::Host)
    {
        for file in [
            "typert.remote-client.js",
            "typert.remote-client.d.ts",
            "typert.remote-client.d.ts.map",
        ] {
            let path = output.join(file);
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Write every artifact of one workspace pass into its own package.
pub fn write_workspace_artifacts(
    root: impl AsRef<Path>,
    artifacts: &[WorkspaceEmitResult],
) -> std::io::Result<()> {
    for artifact in artifacts {
        write_package_artifacts(
            root.as_ref().join(&artifact.package_root),
            std::slice::from_ref(artifact),
        )?;
    }
    Ok(())
}
