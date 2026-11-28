//! Migration unit `u086a`: compiler-independent Typert graph model, renderer, analyzer facade, and artifact emitter.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use dsh_typert_protocol::units::u089b::{
    InvocationDescriptor, InvocationParameterDescriptor, InvocationReceiver,
    InvocationSourceLocation, TypertCodec, TypertManifest,
};

pub type TypeNodeId = String;
pub type SymbolId = String;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum TypertFace {
    Host,
    Client,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DocumentationModel {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceDeclarationModel {
    pub file: String,
    pub line: u32,
    pub column: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_name: Option<String>,
}

/// Stable compiler-independent type node. `kind` deliberately remains a string:
/// TypeScript extends this merge-open vocabulary, while Rust uses typed constructors.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypeNodeModel {
    pub id: TypeNodeId,
    pub kind: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, TypeNodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<TypeNodeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Box<TypeNodeId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypeParameterModel {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraint: Option<TypeNodeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<TypeNodeId>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ParameterModel {
    pub name: String,
    pub ty: TypeNodeId,
    #[serde(default)]
    pub optional: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignatureModel {
    #[serde(default)]
    pub type_parameters: Vec<TypeParameterModel>,
    #[serde(default)]
    pub parameters: Vec<ParameterModel>,
    pub result: TypeNodeId,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportModel {
    pub name: String,
    pub symbol: SymbolId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceModel {
    pub name: String,
    pub symbol: SymbolId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventModel {
    pub name: String,
    pub mode: String,
    pub payload: TypeNodeId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ObjectModel {
    pub name: String,
    pub symbol: SymbolId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchemaModel {
    pub name: String,
    pub ty: TypeNodeId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_symbol: Option<SymbolId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<DocumentationModel>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum RemoteBoundaryModel {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "context")]
    Context {
        context: String,
        wire: String,
        codec: TypertCodec,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvocationParameterModel {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub wire: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
    pub codec: TypertCodec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepts_undefined: Option<bool>,
    pub ty: TypeNodeId,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvocationModel {
    pub id: String,
    pub service: String,
    pub namespace: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub invocation: RemoteBoundaryModel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<dsh_typert_protocol::units::u089b::InvocationScopeDescriptor>,
    #[serde(default)]
    pub parameters: Vec<InvocationParameterModel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uplink: Option<dsh_typert_protocol::units::u089b::InvocationUplinkDescriptor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancellation: Option<dsh_typert_protocol::units::u089b::InvocationCancellationDescriptor>,
    pub result: TypeNodeId,
    pub result_codec: TypertCodec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_location: Option<InvocationSourceLocation>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FaceModel {
    pub face: Option<TypertFace>,
    #[serde(default)]
    pub exports: Vec<ExportModel>,
    #[serde(default)]
    pub services: Vec<ServiceModel>,
    #[serde(default)]
    pub events: Vec<EventModel>,
    #[serde(default)]
    pub objects: Vec<ObjectModel>,
    #[serde(default)]
    pub schemas: Vec<SchemaModel>,
    #[serde(default)]
    pub invocations: Vec<InvocationModel>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PackageModel {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    #[serde(default)]
    pub host: Option<FaceModel>,
    #[serde(default)]
    pub client: Option<FaceModel>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceModel {
    #[serde(default)]
    pub packages: Vec<PackageModel>,
    #[serde(default)]
    pub type_nodes: BTreeMap<TypeNodeId, TypeNodeModel>,
}

/// Deterministic type graph renderer used by tests and artifact generation.
pub struct TypeGraphRenderer<'a> {
    nodes: &'a BTreeMap<TypeNodeId, TypeNodeModel>,
}

#[derive(Clone, Debug)]
pub struct TypeGraphRenderError(pub String);
impl std::fmt::Display for TypeGraphRenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TypeGraphRenderError {}

impl<'a> TypeGraphRenderer<'a> {
    pub fn new(nodes: &'a BTreeMap<TypeNodeId, TypeNodeModel>) -> Self {
        Self { nodes }
    }

    pub fn render(&self, id: &str) -> Result<String, TypeGraphRenderError> {
        let mut visiting = BTreeSet::new();
        self.render_inner(id, &mut visiting)
    }

    fn node(&self, id: &str) -> Result<&TypeNodeModel, TypeGraphRenderError> {
        self.nodes
            .get(id)
            .ok_or_else(|| TypeGraphRenderError(format!("type graph: missing node \"{id}\"")))
    }

    fn render_inner(
        &self,
        id: &str,
        visiting: &mut BTreeSet<String>,
    ) -> Result<String, TypeGraphRenderError> {
        if !visiting.insert(id.to_owned()) {
            return Err(TypeGraphRenderError(format!(
                "type graph: recursive non-interface node \"{id}\" cannot be rendered"
            )));
        }
        let node = self.node(id)?;
        let out = match node.kind.as_str() {
            "string" => "string".into(),
            "number" => "number".into(),
            "boolean" => "boolean".into(),
            "null" => "null".into(),
            "undefined" => "undefined".into(),
            "unknown" => "unknown".into(),
            "never" => "never".into(),
            "literal" => serde_json::to_string(node.literal.as_ref().unwrap_or(&Value::Null))
                .map_err(|error| TypeGraphRenderError(error.to_string()))?,
            "array" => format!(
                "Array<{}>",
                self.render_inner(
                    node.target
                        .as_deref()
                        .ok_or_else(|| TypeGraphRenderError(format!(
                            "type graph: array node \"{id}\" lacks target"
                        )))?,
                    visiting
                )?
            ),
            "reference" => node.target.as_deref().map_or(id, |value| value).to_owned(),
            "union" => node
                .elements
                .iter()
                .map(|member| self.render_inner(member, visiting))
                .collect::<Result<Vec<_>, _>>()?
                .join(" | "),
            "tuple" => format!(
                "[{}]",
                node.elements
                    .iter()
                    .map(|member| self.render_inner(member, visiting))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            ),
            "object" | "interface" => {
                let mut text = String::from("{ ");
                for (index, (name, member)) in node.properties.iter().enumerate() {
                    if index > 0 {
                        text.push_str("; ")
                    }
                    let _ = write!(text, "{name}: {}", self.render_inner(member, visiting)?);
                }
                text.push_str(" }");
                text
            }
            other => {
                return Err(TypeGraphRenderError(format!(
                    "type graph: unsupported node kind \"{other}\""
                )));
            }
        };
        visiting.remove(id);
        Ok(out)
    }
}

/// Convert compiler-independent invocation model into exact protocol descriptor.
pub fn invocation_descriptor(model: &InvocationModel, result: TypertCodec) -> InvocationDescriptor {
    InvocationDescriptor {
        id: model.id.clone(),
        service: model.service.clone(),
        namespace: model.namespace.clone(),
        method: model.method.clone(),
        implementation: model.implementation.clone(),
        mode: model.mode.clone(),
        invocation: match &model.invocation {
            RemoteBoundaryModel::Direct => InvocationReceiver::Direct,
            RemoteBoundaryModel::Context {
                context,
                wire,
                codec,
            } => InvocationReceiver::Context {
                context: context.clone(),
                wire: wire.clone(),
                codec: *codec,
            },
        },
        scope: model.scope.clone(),
        parameters: model
            .parameters
            .iter()
            .map(|parameter| InvocationParameterDescriptor {
                name: parameter.name.clone(),
                description: parameter.description.clone(),
                wire: parameter.wire.clone(),
                source: if parameter.source == "lookup" {
                    dsh_typert_protocol::units::u089b::InvocationParameterSource::Lookup
                } else {
                    dsh_typert_protocol::units::u089b::InvocationParameterSource::Json
                },
                lookup: parameter.lookup.clone(),
                codec: parameter.codec,
                accepts_undefined: parameter.accepts_undefined,
            })
            .collect(),
        uplink: model.uplink.clone(),
        cancellation: model.cancellation.clone(),
        result,
        description: model.description.clone(),
        source_location: model.source_location.clone(),
    }
}

#[derive(Clone, Debug)]
pub struct TypertEmitError(pub String);
impl std::fmt::Display for TypertEmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TypertEmitError {}

/// Emits deterministic face artifacts from a package model.
pub struct FaceModelEmitter<'a> {
    pub package: &'a PackageModel,
    pub types: &'a BTreeMap<TypeNodeId, TypeNodeModel>,
}

impl<'a> FaceModelEmitter<'a> {
    pub fn emit(&self, face: TypertFace) -> Result<TypertManifest, TypertEmitError> {
        let model = match face {
            TypertFace::Host => self.package.host.as_ref(),
            TypertFace::Client => self.package.client.as_ref(),
        }
        .ok_or_else(|| {
            TypertEmitError(format!(
                "typert generator: package \"{}\" has no {face:?} face",
                self.package.name
            ))
        })?;
        let renderer = TypeGraphRenderer::new(self.types);
        for schema in &model.schemas {
            renderer
                .render(&schema.ty)
                .map_err(|error| TypertEmitError(error.to_string()))?;
        }
        let mut invocations = Vec::new();
        for invocation in &model.invocations {
            renderer
                .render(&invocation.result)
                .map_err(|error| TypertEmitError(error.to_string()))?;
            invocations.push(invocation_descriptor(invocation, invocation.result_codec));
        }
        let manifest = TypertManifest {
            version: 1,
            package: self.package.name.clone(),
            face: match face { TypertFace::Host => "host", TypertFace::Client => "client" }.into(),
            schemas: model.schemas.iter().map(|schema| serde_json::json!({"name":schema.name,"type":schema.ty})).collect(),
            services: model.services.iter().map(|service| serde_json::json!({"name":service.name,"symbol":service.symbol})).collect(),
            events: model.events.iter().map(|event| serde_json::json!({"name":event.name,"mode":event.mode,"payload":event.payload})).collect(),
            objects: model.objects.iter().map(|object| serde_json::json!({"name":object.name,"symbol":object.symbol})).collect(),
            lookups: Vec::new(),
            contexts: Vec::new(),
            resources: Vec::new(),
            invocations,
        };
        if face == TypertFace::Host {
            dsh_typert_protocol::units::u089b::validate_manifest(&manifest)
                .map_err(TypertEmitError)?;
        }
        Ok(manifest)
    }
}

/// Workspace-level cache facade mirroring the TypeScript analyzer ownership boundary.
#[derive(Default)]
pub struct WorkspaceCaches {
    pub parsed_sources: HashMap<PathBuf, String>,
    pub package_jsons: HashMap<PathBuf, Value>,
}

#[derive(Clone, Debug)]
pub struct TypertAnalysisError(pub String);
impl std::fmt::Display for TypertAnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TypertAnalysisError {}

/// Analyzer facade. Native Rust analysis consumes already-normalized package metadata;
/// TypeScript compiler inspection is intentionally outside the native runtime boundary.
pub struct WorkspaceAnalyzer {
    pub caches: WorkspaceCaches,
}

impl WorkspaceAnalyzer {
    pub fn new() -> Self {
        Self {
            caches: WorkspaceCaches::default(),
        }
    }

    /// Analyze normalized model JSON. This is the narrow compiler-bridge input contract.
    pub fn analyze_model_json(
        &mut self,
        value: &Value,
    ) -> Result<WorkspaceModel, TypertAnalysisError> {
        serde_json::from_value(value.clone()).map_err(|error| {
            TypertAnalysisError(format!(
                "typert generator: invalid normalized workspace model: {error}"
            ))
        })
    }

    /// Validate remote grammar and return analysis diagnostics without mutating the model.
    pub fn validate(&self, workspace: &WorkspaceModel) -> Result<(), TypertAnalysisError> {
        for package in &workspace.packages {
            for face in [&package.host, &package.client].into_iter().flatten() {
                for invocation in &face.invocations {
                    let descriptor = invocation_descriptor(invocation, invocation.result_codec);
                    dsh_typert_protocol::units::u089b::validate_invocation_descriptor(&descriptor)
                        .map_err(TypertAnalysisError)?;
                }
            }
        }
        Ok(())
    }
}

pub fn find_workspace_root(start: impl AsRef<Path>) -> Option<PathBuf> {
    let mut current = Some(start.as_ref());
    while let Some(path) = current {
        if path.join("pnpm-workspace.yaml").is_file() || path.join("package.json").is_file() {
            return Some(path.to_path_buf());
        }
        current = path.parent();
    }
    None
}

/// Write a deterministic manifest artifact and create parent directories.
pub fn write_package_artifact(
    manifest: &TypertManifest,
    output: impl AsRef<Path>,
) -> Result<(), TypertEmitError> {
    let output = output.as_ref();
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            TypertEmitError(format!(
                "typert generator: cannot create {}: {error}",
                parent.display()
            ))
        })?;
    }
    let mut text = serde_json::to_string_pretty(manifest)
        .map_err(|error| TypertEmitError(error.to_string()))?;
    text.push('\n');
    fs::write(output, text).map_err(|error| {
        TypertEmitError(format!(
            "typert generator: cannot write {}: {error}",
            output.display()
        ))
    })
}
