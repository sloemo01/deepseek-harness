//! Model-driven Typert artifact emitter.
//!
//! The emitter consumes only [`FaceModel`] and [`TypeGraph`] data. It preserves
//! the generated JavaScript/declaration text contract of the TypeScript oracle.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::{
    DocumentationModel, FaceModel, InvocationMode, InvocationModel, InvocationReceiverModel,
    MemberModel, PackageModel, RemoteBoundaryModel, RemoteTypeImportModel, SchemaModel, SymbolId,
    TypeDeclarationKind, TypeDeclarationModel, TypeNodeId, TypeNodeModel, TypeTargetModel,
    TypertFace, child_type_node_ids,
};
use crate::units::u086c::renderer::{
    TypeGraphRenderError, TypeGraphRenderer, quote as renderer_quote,
};
use crate::units::u086c::tool_schema::{ToolSchemaError, project_tool_schema};

/// Failure to project a modeled construct into an emitted artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypertEmitError(pub String);

impl fmt::Display for TypertEmitError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for TypertEmitError {}

impl From<TypeGraphRenderError> for TypertEmitError {
    fn from(error: TypeGraphRenderError) -> Self {
        Self(error.to_string())
    }
}

fn emit_error(message: impl Into<String>) -> TypertEmitError {
    TypertEmitError(message.into())
}

/// JavaScript and declaration artifacts for one package on one face.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelEmitResult {
    pub package: String,
    pub face: TypertFace,
    pub exports: Vec<String>,
    pub js: String,
    pub dts: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteModelEmitResult>,
}

/// Host-for-Client Remote contribution generated from the Host Program.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteModelEmitResult {
    pub js: String,
    pub dts: String,
    pub dts_map: String,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeMemberModel {
    kind: &'static str,
    name: String,
    signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    #[serde(rename = "jsDoc", skip_serializing_if = "Option::is_none")]
    js_doc: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeTypeModel {
    name: String,
    declaration: String,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeServiceModel {
    #[serde(flatten)]
    documentation: DocumentationModel,
    key: String,
    #[serde(rename = "exportName")]
    export_name: String,
    members: Vec<RuntimeMemberModel>,
    types: Vec<RuntimeTypeModel>,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeEventModel {
    #[serde(flatten)]
    documentation: DocumentationModel,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    signature: String,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeObjectModel {
    #[serde(flatten)]
    documentation: DocumentationModel,
    name: String,
    #[serde(rename = "exportName")]
    export_name: String,
    members: Vec<RuntimeMemberModel>,
    types: Vec<RuntimeTypeModel>,
}

#[derive(Clone, Debug, Serialize)]
struct RuntimePackageModel {
    services: Vec<RuntimeServiceModel>,
    events: Vec<RuntimeEventModel>,
    objects: Vec<RuntimeObjectModel>,
}

/// Emit generated runtime and type artifacts from one independently analyzed face.
pub struct FaceModelEmitter<'a> {
    pub face: &'a FaceModel,
    renderer: TypeGraphRenderer<'a>,
}

impl<'a> FaceModelEmitter<'a> {
    /// Create an emitter for one face graph.
    pub fn new(face: &'a FaceModel) -> Self {
        Self {
            face,
            renderer: TypeGraphRenderer::new(&face.graph),
        }
    }

    /// Emit one modeled package.
    pub fn emit(&self, package_name: &str) -> Result<ModelEmitResult, TypertEmitError> {
        let Some(package_model) = self
            .face
            .packages
            .iter()
            .find(|candidate| candidate.name == package_name)
        else {
            return Err(emit_error(format!(
                "typert emitter({}): package {package_name} is not modeled on this face",
                self.face.face.as_str()
            )));
        };
        let schema_artifact = invocation_schemas(
            &self.renderer,
            &package_model.schemas,
            &invocation_boundary_roots(&package_model.invocations),
        )?;
        let runtime_model = self.runtime_model(package_model)?;
        let js = self.render_js(package_model, &schema_artifact, &runtime_model)?;
        let dts = self.render_dts(package_model, &schema_artifact);
        let remote = if self.face.face == TypertFace::Host && !package_model.invocations.is_empty()
        {
            Some(self.emit_remote(package_model)?)
        } else {
            None
        };
        Ok(ModelEmitResult {
            package: package_name.to_owned(),
            face: self.face.face,
            exports: package_model
                .schemas
                .iter()
                .map(|schema| schema.export.name.clone())
                .collect(),
            js,
            dts,
            remote,
        })
    }

    fn runtime_model(
        &self,
        package_model: &PackageModel,
    ) -> Result<RuntimePackageModel, TypertEmitError> {
        let mut services = Vec::new();
        for service in &package_model.services {
            let members = service
                .members
                .iter()
                .map(|id| self.runtime_member(self.renderer.member(id)?))
                .collect::<Result<Vec<_>, _>>()?;
            let closure = self
                .renderer
                .declaration_closure_for_members(&service.members)?;
            services.push(RuntimeServiceModel {
                documentation: documentation_literal(&service.documentation),
                key: service.key.clone(),
                export_name: service.export.name.clone(),
                members,
                types: self.runtime_types(&closure, &service.symbol)?,
            });
        }
        let mut events = Vec::new();
        for event in &package_model.events {
            let node = self.renderer.node(&event.signature)?;
            let TypeNodeModel::Function { signature, .. } = node else {
                return Err(emit_error(format!(
                    "typert emitter({}): event {} is not a function type",
                    self.face.face.as_str(),
                    event.name
                )));
            };
            events.push(RuntimeEventModel {
                documentation: documentation_literal(&event.documentation),
                name: event.name.clone(),
                mode: event.mode.clone(),
                signature: format!(
                    "{}{}",
                    quote(&event.name),
                    self.renderer.render_signature(signature, None)?
                ),
            });
        }
        let mut objects = Vec::new();
        for object in &package_model.objects {
            let declaration = self.renderer.declaration(&object.symbol)?;
            let member_ids = declaration
                .members
                .iter()
                .map(|member| member.base().id.clone())
                .collect::<Vec<_>>();
            let closure = self.renderer.declaration_closure_for_members(&member_ids)?;
            objects.push(RuntimeObjectModel {
                documentation: documentation_literal(&object.documentation),
                name: declaration.name.clone(),
                export_name: object.export.name.clone(),
                members: declaration
                    .members
                    .iter()
                    .map(|member| self.runtime_member(member))
                    .collect::<Result<Vec<_>, _>>()?,
                types: self.runtime_types(&closure, &declaration.id)?,
            });
        }
        Ok(RuntimePackageModel {
            services,
            events,
            objects,
        })
    }

    fn runtime_member(&self, member: &MemberModel) -> Result<RuntimeMemberModel, TypertEmitError> {
        Ok(RuntimeMemberModel {
            kind: member.kind(),
            name: member.base().name.clone(),
            signature: self.renderer.render_member(member, true, None)?,
            summary: member.base().documentation.summary.clone(),
            js_doc: member.base().documentation.js_doc.clone(),
        })
    }

    fn runtime_types(
        &self,
        declarations: &[&TypeDeclarationModel],
        root: &str,
    ) -> Result<Vec<RuntimeTypeModel>, TypertEmitError> {
        let mut result = Vec::new();
        for declaration in declarations {
            if declaration.id == root {
                continue;
            }
            result.push(RuntimeTypeModel {
                name: declaration.name.clone(),
                declaration: self.renderer.render_declaration(&declaration.id)?,
            });
        }
        result.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(result)
    }

    fn render_js(
        &self,
        package_model: &PackageModel,
        schemas: &SchemaArtifact,
        runtime_model: &RuntimePackageModel,
    ) -> Result<String, TypertEmitError> {
        let mut lines = vec![
            "/* Generated by @deepseek-ai/dsh-typert-generator from FaceModel — do not edit. */"
                .to_owned(),
        ];
        if !schemas.definitions.is_empty() {
            lines.push("import { z } from 'zod'".to_owned());
            lines.push(String::new());
        }
        if !package_model.invocations.is_empty() {
            lines.push("import { createTypertRemoteInfo } from '@deepseek-ai/dsh-typert-protocol/remote-info'".to_owned());
            lines.push(String::new());
        }
        lines.extend(schemas.definitions.iter().cloned());
        if !schemas.definitions.is_empty() {
            lines.push(String::new());
        }
        for schema in &schemas.exports {
            lines.push(format!(
                "export const {} = {}",
                schema.export_name, schema.internal_name
            ));
        }
        if !schemas.exports.is_empty() {
            lines.push(String::new());
        }
        if !package_model.invocations.is_empty() {
            lines.push(format!(
                "const $remote = {}",
                self.remote_info_literal(package_model, schemas)?
            ));
            lines.push(String::new());
        }
        let model = serde_json::to_string_pretty(runtime_model).map_err(|error| {
            emit_error(format!(
                "typert emitter: runtime model is not serializable: {error}"
            ))
        })?;
        lines.push("export const TYPERT = {".to_owned());
        lines.push(format!("  package: {},", quote(&package_model.name)));
        lines.push(format!("  face: {},", quote(self.face.face.as_str())));
        lines.push("  schemas: [".to_owned());
        for schema in &schemas.exports {
            lines.push(format!(
                "    {{ name: {}, create: {} }},",
                quote(&schema.export_name),
                schema.export_name
            ));
        }
        lines.push("  ],".to_owned());
        if !package_model.invocations.is_empty() {
            lines.push("  get invocations() { return $remote.descriptors },".to_owned());
        } else {
            lines.push("  invocations: [".to_owned());
            lines.push("  ],".to_owned());
        }
        lines.push(format!("  model: {},", indent(&model, 2).trim_start()));
        lines.push("}".to_owned());
        Ok(format!("{}\n", lines.join("\n")))
    }

    fn render_dts(&self, package_model: &PackageModel, schemas: &SchemaArtifact) -> String {
        let mut imports: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for schema in &schemas.exports {
            let specifier =
                package_export_specifier(&package_model.name, &schema.model.export.subpath);
            imports.entry(specifier).or_default().push(format!(
                "{} as {}$source",
                schema.model.export.name, schema.export_name
            ));
        }
        let mut lines = vec![
            "/* Generated by @deepseek-ai/dsh-typert-generator from FaceModel — do not edit. */"
                .to_owned(),
        ];
        if !schemas.exports.is_empty() {
            lines.insert(1, "import type { z } from 'zod'".to_owned());
        }
        for (specifier, mut names) in imports {
            names.sort();
            lines.push(format!(
                "import type {{ {} }} from {}",
                names.join(", "),
                quote(&specifier)
            ));
        }
        lines.push(String::new());
        for schema in &schemas.exports {
            lines.push(format!(
                "export declare const {}: () => z.ZodType<{}$source>",
                schema.export_name, schema.export_name
            ));
        }
        if !schemas.exports.is_empty() {
            lines.push(String::new());
        }
        lines.push("export declare const TYPERT: unknown".to_owned());
        format!("{}\n", lines.join("\n"))
    }

    fn emit_remote(
        &self,
        package_model: &PackageModel,
    ) -> Result<RemoteModelEmitResult, TypertEmitError> {
        let schemas = invocation_schemas(
            &self.renderer,
            &[],
            &invocation_boundary_roots(&package_model.invocations),
        )?;
        let mut lines = vec![
            "/* Generated by @deepseek-ai/dsh-typert-generator from the Host FaceModel — do not edit. */".to_owned(),
        ];
        if !schemas.definitions.is_empty() {
            lines.push("import { z } from 'zod'".to_owned());
            lines.push(String::new());
        }
        lines.push(
            "import { createTypertRemoteInfo } from '@deepseek-ai/dsh-typert-protocol/remote-info'"
                .to_owned(),
        );
        lines.push(String::new());
        lines.extend(schemas.definitions.iter().cloned());
        if !schemas.definitions.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!(
            "export const TYPERT_REMOTE = {}",
            self.remote_info_literal(package_model, &schemas)?
        ));
        lines.push(String::new());
        lines.push("export default TYPERT_REMOTE".to_owned());
        let (dts, dts_map) = self.render_remote_dts(package_model)?;
        Ok(RemoteModelEmitResult {
            js: format!("{}\n", lines.join("\n")),
            dts,
            dts_map,
        })
    }

    fn remote_method_types(&self, package_model: &PackageModel) -> Result<String, TypertEmitError> {
        let names = allocate_remote_import_names(&remote_imports(&package_model.invocations)?);
        let mut entries = Vec::new();
        for invocation in package_model
            .invocations
            .iter()
            .filter(|invocation| matches!(&invocation.invocation, InvocationReceiverModel::Direct))
        {
            let input = self.remote_input_type(invocation, &names)?;
            let result = self
                .renderer
                .render_type(&invocation.result.ty, Some(&names))?;
            let uplink = match &invocation.uplink {
                None => String::new(),
                Some(uplink) => format!(
                    ", {}",
                    self.renderer
                        .render_type(&uplink.boundary.ty, Some(&names))?
                ),
            };
            let mode = if invocation.mode == Some(InvocationMode::Stream) {
                format!(", {}", quote("stream")) + &uplink
            } else if contains_bytes(
                &self.renderer,
                &invocation.result.codec_type,
                true,
                &mut HashSet::new(),
            )? {
                format!(", 'unary', never, RemoteDecoded<{result}>")
            } else {
                String::new()
            };
            entries.push(format!(
                "  readonly {}: TypertRemoteMethod<{}, {}{}>",
                quote(&format!("{}/{}", invocation.namespace, invocation.method)),
                input,
                result,
                mode
            ));
        }
        Ok(format!("{{\n{}\n}}", entries.join("\n")))
    }

    fn remote_input_type(
        &self,
        invocation: &InvocationModel,
        names: &HashMap<SymbolId, String>,
    ) -> Result<String, TypertEmitError> {
        let mut fields = Vec::new();
        for parameter in &invocation.parameters {
            fields.push(format!(
                "readonly {}{}: {}",
                quote(&parameter.wire),
                if parameter.boundary.accepts_undefined {
                    "?"
                } else {
                    ""
                },
                self.renderer
                    .render_type(&parameter.boundary.ty, Some(names))?
            ));
        }
        Ok(format!("{{ {} }}", fields.join("; ")))
    }

    fn remote_info_literal(
        &self,
        package_model: &PackageModel,
        schemas: &SchemaArtifact,
    ) -> Result<String, TypertEmitError> {
        let mut lines = vec![
            "createTypertRemoteInfo({".to_owned(),
            format!("  package: {},", quote(&package_model.name)),
            "  methods: {".to_owned(),
        ];
        for invocation in &package_model.invocations {
            lines.push(format!(
                "    {}: {},",
                quote(&format!("{}/{}", invocation.namespace, invocation.method)),
                indent(&self.invocation_literal(invocation, schemas)?, 4).trim_start()
            ));
        }
        lines.push("  },".to_owned());
        lines.push("}, z)".to_owned());
        Ok(lines.join("\n"))
    }

    fn invocation_literal(
        &self,
        invocation: &InvocationModel,
        schemas: &SchemaArtifact,
    ) -> Result<String, TypertEmitError> {
        let mut lines = vec![
            "{".to_owned(),
            format!("  service: {},", quote(&invocation.service)),
        ];
        if let Some(description) = &invocation.documentation.description {
            lines.push(format!("  description: {},", quote(description)));
        }
        if let Some(implementation) = &invocation.implementation {
            lines.push(format!("  implementation: {},", quote(implementation)));
        }
        if let Some(mode) = invocation.mode {
            lines.push(format!("  mode: {},", quote(mode.as_str())));
        }
        match &invocation.invocation {
            InvocationReceiverModel::Direct => {
                lines.push("  invocation: { kind: 'direct' },".to_owned())
            }
            InvocationReceiverModel::Context {
                context,
                wire,
                boundary,
            } => {
                lines.push("  invocation: {".to_owned());
                lines.push("    kind: 'context',".to_owned());
                lines.push(format!("    context: {},", quote(context)));
                lines.push(format!("    wire: {},", quote(wire)));
                lines.push(format!(
                    "    codec: {},",
                    indent(
                        &strict_codec(
                            boundary,
                            schemas.boundary(&context_boundary_key(invocation))?,
                            None,
                            None,
                            None,
                        ),
                        4,
                    )
                    .trim_start()
                ));
                lines.push("  },".to_owned());
            }
        }
        if let Some(scope) = &invocation.scope {
            lines.push("  scope: {".to_owned());
            lines.push(format!("    context: {},", quote(&scope.context)));
            lines.push(format!("    wire: {},", quote(&scope.wire)));
            lines.push("  },".to_owned());
        }
        lines.push("  parameters: [".to_owned());
        for (index, parameter) in invocation.parameters.iter().enumerate() {
            lines.push("    {".to_owned());
            lines.push(format!("      name: {},", quote(&parameter.name)));
            if parameter.wire != parameter.name {
                lines.push(format!("      wire: {},", quote(&parameter.wire)));
            }
            if let Some(description) = &parameter.description {
                lines.push(format!("      description: {},", quote(description)));
            }
            lines.push(format!(
                "      source: {},",
                quote(parameter.source.as_str())
            ));
            if let Some(lookup) = &parameter.lookup {
                lines.push(format!("      lookup: {},", quote(lookup)));
            }
            if parameter.boundary.accepts_undefined {
                lines.push("      acceptsUndefined: true,".to_owned());
            }
            for strict in [false, true] {
                let key = parameter_boundary_key(invocation, index, strict);
                let projection = tool_projection(|| {
                    project_tool_schema(
                        &self.renderer,
                        &parameter.boundary.codec_type,
                        strict,
                        parameter.boundary.accepts_undefined,
                    )
                });
                lines.push(format!(
                    "      {}: {},",
                    if strict { "strictCodec" } else { "codec" },
                    indent(
                        &strict_codec(
                            &parameter.boundary,
                            schemas.boundary(&key)?,
                            None,
                            Some(&projection),
                            None,
                        ),
                        6,
                    )
                    .trim_start()
                ));
            }
            lines.push("    },".to_owned());
        }
        lines.push("  ],".to_owned());
        if let Some(uplink) = &invocation.uplink {
            lines.push("  uplink: {".to_owned());
            lines.push(format!(
                "    codec: {},",
                indent(
                    &strict_codec(
                        &uplink.boundary,
                        schemas.boundary(&uplink_boundary_key(invocation))?,
                        None,
                        None,
                        None,
                    ),
                    4,
                )
                .trim_start()
            ));
            lines.push("  },".to_owned());
        }
        if invocation.cancellation.is_some() {
            lines.push("  cancellation: { parameter: 'signal' },".to_owned());
        }
        let returns = invocation
            .documentation
            .tags
            .iter()
            .find(|tag| tag.name == "returns" || tag.name == "return")
            .and_then(|tag| tag.comment.as_ref())
            .map(|comment| {
                let without_marker = comment
                    .strip_prefix('-')
                    .or_else(|| comment.strip_prefix('—'))
                    .or_else(|| comment.strip_prefix('–'))
                    .unwrap_or(comment);
                without_marker.trim_start().to_owned()
            })
            .filter(|comment| !comment.is_empty());
        let result_key = result_boundary_key(invocation);
        let projection = tool_projection(|| {
            project_tool_schema(&self.renderer, &invocation.result.codec_type, false, false)
        });
        lines.push(format!(
            "  result: {},",
            indent(
                &strict_codec(
                    &invocation.result,
                    schemas.boundary(&result_key)?,
                    schemas.encoder(&result_key),
                    Some(&projection),
                    returns.as_deref(),
                ),
                2,
            )
            .trim_start()
        ));
        lines.push(format!(
            "  sourceLocation: {},",
            serde_json::to_string(&invocation.location)
                .map_err(|error| emit_error(error.to_string()))?
        ));
        lines.push("}".to_owned());
        Ok(lines.join("\n"))
    }

    fn render_remote_dts(
        &self,
        package_model: &PackageModel,
    ) -> Result<(String, String), TypertEmitError> {
        let imports = remote_imports(&package_model.invocations)?;
        let reference_names = allocate_remote_import_names(&imports);
        let mut grouped: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for imported in &imports {
            let local = reference_names
                .get(&imported.symbol)
                .cloned()
                .ok_or_else(|| {
                    emit_error(format!(
                        "typert Remote emitter: symbol {} has no allocated import name",
                        imported.symbol
                    ))
                })?;
            grouped
                .entry(imported.specifier.clone())
                .or_default()
                .push((imported.name.clone(), local));
        }
        let mut lines = vec![
            "/* Generated by @deepseek-ai/dsh-typert-generator from the Host FaceModel — do not edit. */".to_owned(),
            "import type {".to_owned(),
        ];
        if package_model.invocations.iter().any(|invocation| {
            contains_bytes(
                &self.renderer,
                &invocation.result.codec_type,
                true,
                &mut HashSet::new(),
            )
            .unwrap_or(false)
        }) {
            lines.push("  RemoteDecoded,".to_owned());
        }
        lines.push("  RemoteResult,".to_owned());
        if package_model
            .invocations
            .iter()
            .any(|invocation| invocation.mode == Some(InvocationMode::Stream))
        {
            lines.push("  RemoteStreamHandle,".to_owned());
        }
        lines.push("  TypertRemoteInfo,".to_owned());
        if package_model
            .invocations
            .iter()
            .any(|invocation| matches!(&invocation.invocation, InvocationReceiverModel::Direct))
        {
            lines.push("  TypertRemoteMethod,".to_owned());
        }
        lines.push("} from '@deepseek-ai/dsh-typert-protocol'".to_owned());
        let mut source_map = SourceMap::new("typert.remote-client.d.ts");
        for (specifier, mut values) in grouped {
            values.sort_by(|left, right| left.1.cmp(&right.1));
            let names = values
                .into_iter()
                .map(|(name, local)| {
                    if name == local {
                        name
                    } else {
                        format!("{name} as {local}")
                    }
                })
                .collect::<Vec<_>>();
            lines.push(format!(
                "import type {{ {} }} from {}",
                names.join(", "),
                quote(&specifier)
            ));
        }
        lines.push(String::new());
        lines.push("declare module '@deepseek-ai/dsh-typert-protocol' {".to_owned());
        let direct = package_model
            .invocations
            .iter()
            .filter(|invocation| matches!(&invocation.invocation, InvocationReceiverModel::Direct))
            .collect::<Vec<_>>();
        let scoped = package_model
            .invocations
            .iter()
            .filter(|invocation| {
                matches!(
                    &invocation.invocation,
                    InvocationReceiverModel::Context { .. }
                ) || invocation.scope.is_some()
            })
            .collect::<Vec<_>>();
        if !direct.is_empty() {
            for namespace in unique_namespaces(direct.iter().copied()) {
                lines.push(format!(
                    "  interface {} {{",
                    remote_namespace_interface(&namespace)
                ));
                for invocation in direct
                    .iter()
                    .copied()
                    .filter(|candidate| candidate.namespace == namespace)
                {
                    self.push_remote_namespace_signature(
                        &mut lines,
                        &mut source_map,
                        package_model,
                        invocation,
                        &reference_names,
                    )?;
                }
                lines.push("  }".to_owned());
            }
            lines.push("  interface TypertRemoteMap {".to_owned());
            for invocation in direct.iter().copied() {
                self.push_remote_signature(
                    &mut lines,
                    &mut source_map,
                    package_model,
                    invocation,
                    &reference_names,
                    false,
                )?;
            }
            lines.push("  }".to_owned());
            lines.push("  interface TypertRemoteNamespaceMap {".to_owned());
            for namespace in unique_namespaces(direct.iter().copied()) {
                lines.push(format!(
                    "    {}: {}",
                    quote(&namespace),
                    remote_namespace_interface(&namespace)
                ));
            }
            lines.push("  }".to_owned());
        }
        if !scoped.is_empty() {
            lines.push("  interface TypertRemoteScopeMap {".to_owned());
            for invocation in scoped.iter().copied() {
                self.push_remote_signature(
                    &mut lines,
                    &mut source_map,
                    package_model,
                    invocation,
                    &reference_names,
                    true,
                )?;
            }
            lines.push("  }".to_owned());
        }
        lines.push("}".to_owned());
        lines.push(String::new());
        lines.push(format!(
            "export declare const TYPERT_REMOTE: TypertRemoteInfo<{}>",
            self.remote_method_types(package_model)?
        ));
        lines.push("export default TYPERT_REMOTE".to_owned());
        lines.push("//# sourceMappingURL=typert.remote-client.d.ts.map".to_owned());
        Ok((
            format!("{}\n", lines.join("\n")),
            format!("{}\n", source_map.to_json_string()?),
        ))
    }

    fn push_remote_signature(
        &self,
        lines: &mut Vec<String>,
        source_map: &mut SourceMap,
        package_model: &PackageModel,
        invocation: &InvocationModel,
        reference_names: &HashMap<SymbolId, String>,
        scoped: bool,
    ) -> Result<(), TypertEmitError> {
        let signature = self.remote_signature(invocation, reference_names, scoped)?;
        let Some(key_length) = signature.find(": (") else {
            return Err(emit_error(format!(
                "Remote signature {} has no property delimiter",
                invocation.id
            )));
        };
        self.push_mapped_remote_signature(
            lines,
            source_map,
            package_model,
            invocation,
            &signature,
            key_length,
        )
    }

    fn push_remote_namespace_signature(
        &self,
        lines: &mut Vec<String>,
        source_map: &mut SourceMap,
        package_model: &PackageModel,
        invocation: &InvocationModel,
        reference_names: &HashMap<SymbolId, String>,
    ) -> Result<(), TypertEmitError> {
        let key = render_remote_property_name(&invocation.method);
        let signature = format!(
            "{key}: {}",
            self.remote_function_type(invocation, reference_names, false)?
        );
        self.push_mapped_remote_signature(
            lines,
            source_map,
            package_model,
            invocation,
            &signature,
            key.len(),
        )
    }

    fn push_mapped_remote_signature(
        &self,
        lines: &mut Vec<String>,
        source_map: &mut SourceMap,
        package_model: &PackageModel,
        invocation: &InvocationModel,
        signature: &str,
        key_length: usize,
    ) -> Result<(), TypertEmitError> {
        lines.push(format!("    {signature}"));
        let generated_line = lines.len() as u32;
        let source = remote_declaration_source(package_model, invocation)?;
        source_map.add_mapping(
            generated_line,
            4,
            Some((
                source,
                invocation.location.line,
                invocation.location.column.saturating_sub(1),
            )),
            Some(invocation.method.clone()),
        );
        source_map.add_mapping(generated_line, 4 + key_length as u32, None, None);
        Ok(())
    }

    fn remote_signature(
        &self,
        invocation: &InvocationModel,
        reference_names: &HashMap<SymbolId, String>,
        scoped: bool,
    ) -> Result<String, TypertEmitError> {
        let context = match &invocation.invocation {
            InvocationReceiverModel::Context { context, .. } => Some(context.as_str()),
            InvocationReceiverModel::Direct => invocation
                .scope
                .as_ref()
                .map(|scope| scope.context.as_str()),
        };
        let key = if scoped {
            format!(
                "{}:{}/{}",
                context.unwrap_or("undefined"),
                invocation.namespace,
                invocation.method
            )
        } else {
            format!("{}/{}", invocation.namespace, invocation.method)
        };
        Ok(format!(
            "{}: {}",
            quote(&key),
            self.remote_function_type(invocation, reference_names, scoped)?
        ))
    }

    fn remote_function_type(
        &self,
        invocation: &InvocationModel,
        reference_names: &HashMap<SymbolId, String>,
        scoped: bool,
    ) -> Result<String, TypertEmitError> {
        let mut parameters = Vec::new();
        for parameter in &invocation.parameters {
            let omit_scoped = scoped
                && !matches!(
                    &invocation.invocation,
                    InvocationReceiverModel::Context { .. }
                )
                && invocation
                    .scope
                    .as_ref()
                    .is_some_and(|scope| parameter.wire == scope.wire);
            if omit_scoped {
                continue;
            }
            parameters.push(format!(
                "{}{}: {}",
                safe_identifier(&parameter.wire),
                if parameter.optional == Some(true) {
                    "?"
                } else {
                    ""
                },
                self.renderer
                    .render_type(&parameter.boundary.ty, Some(reference_names))?
            ));
        }
        if invocation.cancellation.is_some() {
            parameters.push("signal?: AbortSignal".to_owned());
        }
        let authored_result = self
            .renderer
            .render_type(&invocation.result.ty, Some(reference_names))?;
        let result = if contains_bytes(
            &self.renderer,
            &invocation.result.codec_type,
            true,
            &mut HashSet::new(),
        )? {
            format!("RemoteDecoded<{authored_result}>")
        } else {
            authored_result
        };
        if invocation.mode == Some(InvocationMode::Stream) {
            let uplink = match &invocation.uplink {
                None => "never".to_owned(),
                Some(uplink) => self
                    .renderer
                    .render_type(&uplink.boundary.ty, Some(reference_names))?,
            };
            return Ok(format!(
                "({}) => RemoteStreamHandle<{result}, {uplink}>",
                parameters.join(", ")
            ));
        }
        Ok(format!(
            "({}) => Promise<RemoteResult<{result}>>",
            parameters.join(", ")
        ))
    }
}

fn remote_declaration_source(
    package_model: &PackageModel,
    invocation: &InvocationModel,
) -> Result<String, TypertEmitError> {
    let root = Path::new(&package_model.root);
    let file = Path::new(&invocation.location.file);
    let relative = file
        .strip_prefix(root)
        .ok()
        .filter(|value| value.as_os_str() != "")
        .map(|value| {
            value
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        });
    let Some(relative_source) = relative else {
        return Err(emit_error(format!(
            "Remote declaration {} is outside its package root {}",
            invocation.id, package_model.root
        )));
    };
    if relative_source.starts_with("../")
        || relative_source == ".."
        || relative_source.starts_with('/')
    {
        return Err(emit_error(format!(
            "Remote declaration {} is outside its package root {}",
            invocation.id, package_model.root
        )));
    }
    Ok(format!("../{relative_source}"))
}

fn unique_namespaces<'b>(invocations: impl Iterator<Item = &'b InvocationModel>) -> Vec<String> {
    let mut result = invocations
        .map(|invocation| invocation.namespace.clone())
        .collect::<Vec<_>>();
    result.sort();
    result.dedup();
    result
}

fn remote_namespace_interface(namespace: &str) -> String {
    let hex = namespace
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("TypertRemoteNamespace${hex}")
}

#[derive(Clone, Debug)]
pub struct SchemaExport {
    pub model: SchemaModel,
    pub export_name: String,
    pub internal_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct SchemaArtifact {
    pub definitions: Vec<String>,
    pub exports: Vec<SchemaExport>,
    ordinary_boundaries: HashMap<String, String>,
    closed_boundaries: HashMap<String, String>,
    ordinary_encoders: HashMap<String, String>,
    closed_encoders: HashMap<String, String>,
}

impl SchemaArtifact {
    pub fn boundary(&self, key: &str) -> Result<&str, TypertEmitError> {
        self.closed_boundaries
            .get(key)
            .or_else(|| self.ordinary_boundaries.get(key))
            .map(String::as_str)
            .ok_or_else(|| emit_error(format!("typert Zod emitter: {key}: invocation boundary is outside the selected schema roots")))
    }

    pub fn encoder(&self, key: &str) -> Option<&str> {
        self.closed_encoders
            .get(key)
            .or_else(|| self.ordinary_encoders.get(key))
            .map(String::as_str)
    }
}

#[derive(Clone, Debug)]
pub struct BoundarySchemaRoot {
    pub key: String,
    pub ty: TypeNodeId,
    pub closed_objects: bool,
}

fn tool_projection<F>(project: F) -> String
where
    F: FnOnce() -> Result<Value, ToolSchemaError>,
{
    match project() {
        Ok(schema) => format!(
            "jsonSchema: {}",
            serde_json::to_string(&schema).unwrap_or_else(|_| "null".to_owned())
        ),
        Err(error) => format!("jsonSchemaError: {}", quote(&error.to_string())),
    }
}

struct SchemaEmitParts {
    definitions: Vec<String>,
    exports: Vec<SchemaExport>,
    boundaries: HashMap<String, String>,
    encoders: HashMap<String, String>,
}

fn invocation_schemas(
    renderer: &TypeGraphRenderer<'_>,
    schemas: &[SchemaModel],
    roots: &[BoundarySchemaRoot],
) -> Result<SchemaArtifact, TypertEmitError> {
    let mut identifiers = HashSet::new();
    let ordinary_roots = roots
        .iter()
        .filter(|root| !root.closed_objects)
        .cloned()
        .collect::<Vec<_>>();
    let ordinary =
        SchemaEmitter::new(renderer, schemas, &ordinary_roots, false, &mut identifiers)?.emit()?;
    let closed_roots = roots
        .iter()
        .filter(|root| root.closed_objects)
        .cloned()
        .collect::<Vec<_>>();
    let closed =
        SchemaEmitter::new(renderer, &[], &closed_roots, true, &mut identifiers)?.emit()?;
    let closed_keys = closed_roots
        .iter()
        .map(|root| root.key.clone())
        .collect::<HashSet<_>>();
    let mut ordinary_boundaries = ordinary.boundaries;
    let mut closed_boundaries = closed.boundaries;
    for key in closed_boundaries.keys().cloned().collect::<Vec<_>>() {
        if !closed_keys.contains(&key) {
            closed_boundaries.remove(&key);
        }
    }
    ordinary_boundaries.retain(|key, _| !closed_keys.contains(key));
    Ok(SchemaArtifact {
        definitions: [ordinary.definitions, closed.definitions].concat(),
        exports: ordinary.exports,
        ordinary_boundaries,
        closed_boundaries,
        ordinary_encoders: ordinary.encoders,
        closed_encoders: closed.encoders,
    })
}

struct ResultEncoderEmitter<'a, 'r> {
    renderer: &'r TypeGraphRenderer<'a>,
    names: HashMap<TypeNodeId, String>,
    bodies: Vec<(TypeNodeId, String)>,
    name_index: HashMap<TypeNodeId, usize>,
}

impl<'a, 'r> ResultEncoderEmitter<'a, 'r> {
    fn new(renderer: &'r TypeGraphRenderer<'a>) -> Self {
        Self {
            renderer,
            names: HashMap::new(),
            bodies: Vec::new(),
            name_index: HashMap::new(),
        }
    }

    fn reference(&mut self, id: &str) -> Result<Option<String>, TypertEmitError> {
        if !contains_bytes(self.renderer, id, true, &mut HashSet::new())? {
            return Ok(None);
        }
        if let Some(existing) = self.names.get(id) {
            return Ok(Some(existing.clone()));
        }
        let name = format!("$encode{}", self.names.len());
        self.names.insert(id.to_owned(), name.clone());
        self.name_index.insert(id.to_owned(), self.bodies.len());
        self.bodies.push((id.to_owned(), String::new()));
        let node = self.renderer.node(id)?;
        let container = matches!(
            node,
            TypeNodeModel::Object { .. }
                | TypeNodeModel::Array { .. }
                | TypeNodeModel::Tuple { .. }
        );
        let body = if container
            || matches!(
                node,
                TypeNodeModel::Union { .. } | TypeNodeModel::Intersection { .. }
            ) {
            format!(
                "return $resultContainer(value, path, ancestors, value => {{\n{}\n}}, {})",
                indent(&self.body(id)?, 2),
                container
            )
        } else {
            self.body(id)?
        };
        let index = self.name_index[id];
        self.bodies[index].1 = format!(
            "const {name} = (value, writeBytes, path, ancestors) => {{\n{}\n}}",
            indent(&body, 2)
        );
        Ok(Some(name))
    }

    fn definitions(&self) -> Vec<String> {
        if self.bodies.is_empty() {
            Vec::new()
        } else {
            [
                vec![RESULT_SNAPSHOT.to_owned()],
                self.bodies.iter().map(|(_, body)| body.clone()).collect(),
            ]
            .concat()
        }
    }

    fn call(
        &mut self,
        id: &str,
        value: &str,
        path: Option<&str>,
    ) -> Result<String, TypertEmitError> {
        Ok(match self.reference(id)? {
            None => value.to_owned(),
            Some(reference) => format!(
                "{reference}({value}, writeBytes, {}, ancestors)",
                path.unwrap_or("path")
            ),
        })
    }

    fn body(&mut self, id: &str) -> Result<String, TypertEmitError> {
        let node = self.renderer.node(id)?.clone();
        let node_kind = node.kind();
        match node {
            TypeNodeModel::Reference { target, .. } => {
                if matches!(&target, TypeTargetModel::Standard { name } if name == "Uint8Array") {
                    return Ok(
                        "return value instanceof Uint8Array ? writeBytes(value, path) : value"
                            .to_owned(),
                    );
                }
                if let TypeTargetModel::Declaration { symbol } = &target {
                    if let Some(ty) = &self.renderer.declaration(symbol)?.ty {
                        let call = self.call(ty, "value", None)?;
                        return Ok(format!("return {call}"));
                    }
                }
            }
            TypeNodeModel::Union { types, .. } | TypeNodeModel::Intersection { types, .. } => {
                let mut lines = Vec::new();
                for ty in types {
                    if contains_bytes(self.renderer, &ty, true, &mut HashSet::new())? {
                        lines.push(format!("value = {}", self.call(&ty, "value", None)?));
                    }
                }
                lines.push("return value".to_owned());
                return Ok(lines.join("\n"));
            }
            TypeNodeModel::Array { element, .. } => {
                let call = self.call(&element, "value[index]", Some("[...path, index]"))?;
                return Ok([
                    "if (!Array.isArray(value)) return value".to_owned(),
                    format!(
                        "for (let index = 0; index < value.length; index++) value[index] = {call}"
                    ),
                    "return value".to_owned(),
                ]
                .join("\n"));
            }
            TypeNodeModel::Tuple { elements, .. } => {
                let mut lines = vec!["if (!Array.isArray(value)) return value".to_owned()];
                for (index, element) in elements.iter().enumerate() {
                    if !contains_bytes(self.renderer, &element.ty, true, &mut HashSet::new())? {
                        continue;
                    }
                    if element.rest {
                        let rest = self.renderer.node(&element.ty)?;
                        let TypeNodeModel::Array {
                            element: rest_element,
                            ..
                        } = rest
                        else {
                            break;
                        };
                        let call =
                            self.call(rest_element, "value[index]", Some("[...path, index]"))?;
                        lines.push(format!(
                            "for (let index = {index}; index < value.length; index++) value[index] = {call}"
                        ));
                    } else {
                        let value = format!("value[{index}]");
                        let path = format!("[...path, {index}]");
                        let call = self.call(&element.ty, &value, Some(&path))?;
                        lines.push(format!(
                            "if (value.length > {index}) value[{index}] = {call}"
                        ));
                    }
                }
                lines.push("return value".to_owned());
                return Ok(lines.join("\n"));
            }
            TypeNodeModel::Object { members, .. } => {
                let mut lines = vec![
                    "if (value === null || typeof value !== 'object' || Array.isArray(value) || value instanceof Uint8Array) return value".to_owned(),
                ];
                for member in members {
                    match member {
                        MemberModel::Property { base, ty }
                            if contains_bytes(self.renderer, &ty, true, &mut HashSet::new())? =>
                        {
                            let key = quote(&base.name);
                            let value = format!("value[{key}]");
                            let path = format!("[...path, {key}]");
                            let call = self.call(&ty, &value, Some(&path))?;
                            lines.push(format!(
                                "if (Object.hasOwn(value, {key})) value[{key}] = {call}"
                            ));
                        }
                        MemberModel::Index { signature, .. }
                            if contains_bytes(
                                self.renderer,
                                &signature.returns,
                                true,
                                &mut HashSet::new(),
                            )? =>
                        {
                            let call = self.call(
                                &signature.returns,
                                "value[key]",
                                Some("[...path, key]"),
                            )?;
                            lines.push(format!(
                                "for (const key of Object.keys(value)) value[key] = {call}"
                            ));
                        }
                        _ => {}
                    }
                }
                lines.push("return value".to_owned());
                return Ok(lines.join("\n"));
            }
            _ => {}
        }
        Err(emit_error(format!(
            "typert result encoder: {} has no binary field projection",
            node_kind
        )))
    }
}

const RESULT_SNAPSHOT: &str = r"const $resultSnapshot = (input, path) => {
  if (input === null || typeof input !== 'object' || input instanceof Uint8Array) return input
  const toJSON = input.toJSON
  const value = typeof toJSON === 'function' ? toJSON.call(input, path.at(-1)?.toString() ?? 'value') : input
  if (value === null || typeof value !== 'object' || value instanceof Uint8Array) return value
  if (Array.isArray(value)) {
    const items = []
    for (let index = 0, length = value.length; index < length; index++) items.push(value[index])
    return items
  }
  const fields = {}
  for (const key of Object.keys(value)) {
    const item = key === 'toJSON' && value === input ? toJSON : value[key]
    if (key === 'toJSON' && typeof item === 'function') continue
    Object.defineProperty(fields, key, { value: item, enumerable: true, writable: true, configurable: true })
  }
  return fields
}
const $resultContainer = (input, path, ancestors, project, snapshot) => {
  if (input === null || typeof input !== 'object') return project(input)
  const owner = !ancestors.has(input)
  if (!owner && ancestors.get(input) !== path.length) throw new TypeError('Remote result contains a circular object')
  if (owner) ancestors.set(input, path.length)
  try { return project(snapshot ? $resultSnapshot(input, path) : input) }
  finally { if (owner) ancestors.delete(input) }
}";

struct SchemaEmitter<'a, 'r> {
    renderer: &'r TypeGraphRenderer<'a>,
    schemas: &'r [SchemaModel],
    boundaries: &'r [BoundarySchemaRoot],
    closed_objects: bool,
    names: HashMap<SymbolId, String>,
    boundary_names: HashMap<String, String>,
    declarations: Vec<&'a TypeDeclarationModel>,
}

impl<'a, 'r> SchemaEmitter<'a, 'r> {
    fn new(
        renderer: &'r TypeGraphRenderer<'a>,
        schemas: &'r [SchemaModel],
        boundaries: &'r [BoundarySchemaRoot],
        closed_objects: bool,
        identifiers: &mut HashSet<String>,
    ) -> Result<Self, TypertEmitError> {
        let mut selected = HashSet::new();
        for schema in schemas {
            for declaration in renderer.declaration_closure_for_types(&[schema.ty.clone()])? {
                selected.insert(declaration.id.clone());
            }
        }
        for boundary in boundaries {
            for declaration in renderer.declaration_closure_for_types(&[boundary.ty.clone()])? {
                selected.insert(declaration.id.clone());
            }
        }
        let declarations = renderer
            .graph
            .declarations
            .iter()
            .filter(|declaration| selected.contains(&declaration.id))
            .collect::<Vec<_>>();
        let mut names = HashMap::new();
        for declaration in &declarations {
            let base = format!(
                "{}{}$schema",
                if closed_objects { "closed$" } else { "" },
                safe_identifier(&declaration.name)
            );
            let mut name = base.clone();
            let mut suffix = 2;
            while identifiers.contains(&name) {
                name = format!("{base}{suffix}");
                suffix += 1;
            }
            identifiers.insert(name.clone());
            names.insert(declaration.id.clone(), name);
        }
        let mut boundary_names = HashMap::new();
        for boundary in boundaries {
            let base = format!("{}$schema", safe_identifier(&boundary.key));
            let mut name = base.clone();
            let mut suffix = 2;
            while identifiers.contains(&name) {
                name = format!("{base}{suffix}");
                suffix += 1;
            }
            identifiers.insert(name.clone());
            boundary_names.insert(boundary.key.clone(), name);
        }
        Ok(Self {
            renderer,
            schemas,
            boundaries,
            closed_objects,
            names,
            boundary_names,
            declarations,
        })
    }

    fn emit(&self) -> Result<SchemaEmitParts, TypertEmitError> {
        let mut definitions = self
            .declarations
            .iter()
            .map(|declaration| self.declaration_definition(declaration))
            .collect::<Result<Vec<_>, _>>()?;
        let mut encoder = ResultEncoderEmitter::new(self.renderer);
        let mut encoders = HashMap::new();
        for boundary in self.boundaries {
            if let Some(encode) = encoder.reference(&boundary.ty)? {
                encoders.insert(boundary.key.clone(), encode);
            }
            let name = self.boundary_name(&boundary.key)?;
            let expression = self.type_schema(&boundary.ty, &HashMap::new())?;
            definitions.push(self.cached_factory(&name, &expression));
        }
        definitions.extend(encoder.definitions());
        let exports = self
            .schemas
            .iter()
            .map(|model| {
                Ok(SchemaExport {
                    model: model.clone(),
                    export_name: safe_identifier(&model.export.name),
                    internal_name: self.export_schema_name(model)?,
                })
            })
            .collect::<Result<Vec<_>, TypertEmitError>>()?;
        Ok(SchemaEmitParts {
            definitions,
            exports,
            boundaries: self.boundary_names.clone(),
            encoders,
        })
    }

    fn declaration_definition(
        &self,
        declaration: &TypeDeclarationModel,
    ) -> Result<String, TypertEmitError> {
        let name = self.schema_name(&declaration.id)?;
        if declaration.type_parameters.is_empty() {
            return Ok(self.cached_factory(
                &name,
                &self.declaration_schema(declaration, &HashMap::new())?,
            ));
        }
        let parameters = declaration
            .type_parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| (format!("type{index}$schema"), parameter.id.clone()))
            .collect::<Vec<_>>();
        let substitutions = parameters
            .iter()
            .map(|(schema, id)| (id.clone(), schema.clone()))
            .collect::<HashMap<_, _>>();
        Ok(format!(
            "const {name} = ({}) => {}",
            parameters
                .iter()
                .map(|(schema, _)| schema.clone())
                .collect::<Vec<_>>()
                .join(", "),
            self.declaration_schema(declaration, &substitutions)?
        ))
    }

    fn cached_factory(&self, name: &str, expression: &str) -> String {
        format!("let {name}$value\nconst {name} = () => ({name}$value ??= {expression})")
    }

    fn declaration_schema(
        &self,
        declaration: &TypeDeclarationModel,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        if declaration.kind == TypeDeclarationKind::Enum {
            return self.fail(
                &declaration.name,
                "enum declarations have no Zod projection",
            );
        }
        if declaration.kind == TypeDeclarationKind::Alias {
            let Some(ty) = &declaration.ty else {
                return self.fail(&declaration.name, "alias has no modeled type");
            };
            return Ok(self.describe(
                &self.type_schema(ty, substitutions)?,
                &declaration.documentation,
            ));
        }
        let own = self.object_schema(&declaration.members, &declaration.name, substitutions)?;
        let mut result = own;
        for heritage in &declaration.extends {
            result = format!(
                "z.intersection({}, {result})",
                self.type_schema(heritage, substitutions)?
            );
        }
        Ok(self.describe(&result, &declaration.documentation))
    }

    fn type_schema(
        &self,
        id: &str,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        let node = self.renderer.node(id)?;
        if node.json() {
            return Ok("z.json()".to_owned());
        }
        match node {
            TypeNodeModel::Keyword { name, .. } => self.keyword_schema(*name),
            TypeNodeModel::Literal { text, .. } => Ok(format!("z.literal({text})")),
            TypeNodeModel::Parenthesized { ty, .. } => self.type_schema(ty, substitutions),
            TypeNodeModel::Reference { .. } => self.reference_schema(node, substitutions),
            TypeNodeModel::Union { types, .. } => {
                if types.is_empty() {
                    return Ok("z.never()".to_owned());
                }
                if types.len() == 1 {
                    return self.type_schema(&types[0], substitutions);
                }
                Ok(format!(
                    "z.union([{}])",
                    types
                        .iter()
                        .map(|ty| self.type_schema(ty, substitutions))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(", ")
                ))
            }
            TypeNodeModel::Intersection { types, .. } => {
                let Some((head, tail)) = types.split_first() else {
                    return Ok("z.unknown()".to_owned());
                };
                let mut result = self.type_schema(head, substitutions)?;
                for right in tail {
                    result = format!(
                        "z.intersection({result}, {})",
                        self.type_schema(right, substitutions)?
                    );
                }
                Ok(result)
            }
            TypeNodeModel::Array { element, .. } => Ok(format!(
                "z.array({})",
                self.type_schema(element, substitutions)?
            )),
            TypeNodeModel::Tuple { elements, .. } => {
                let fixed = elements
                    .iter()
                    .filter(|element| !element.rest)
                    .map(|element| {
                        self.type_schema(&element.ty, substitutions)
                            .map(|schema| self.optional(&schema, element.optional))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut schema = format!("z.tuple([{}])", fixed.join(", "));
                if let Some(rest) = elements.iter().find(|element| element.rest) {
                    schema.push_str(&format!(
                        ".rest({})",
                        self.tuple_rest_schema(&rest.ty, substitutions)?
                    ));
                }
                Ok(schema)
            }
            TypeNodeModel::Object { members, .. } => self.object_schema(members, id, substitutions),
            TypeNodeModel::Operator { .. }
            | TypeNodeModel::IndexedAccess { .. }
            | TypeNodeModel::Conditional { .. }
            | TypeNodeModel::Infer { .. }
            | TypeNodeModel::Mapped { .. }
            | TypeNodeModel::TemplateLiteral { .. }
            | TypeNodeModel::TypeQuery { .. }
            | TypeNodeModel::ImportType { .. }
            | TypeNodeModel::Predicate { .. }
            | TypeNodeModel::Function { .. }
            | TypeNodeModel::Constructor { .. }
            | TypeNodeModel::This { .. } => self.unsupported(node),
        }
    }

    fn reference_schema(
        &self,
        node: &TypeNodeModel,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        let TypeNodeModel::Reference {
            name,
            target,
            arguments,
            ..
        } = node
        else {
            return self.fail(
                "reference",
                "internal reference projection received another node kind",
            );
        };
        match target {
            TypeTargetModel::Declaration { symbol } => {
                let schema_name = self.schema_name(symbol)?;
                let declaration = self.renderer.declaration(symbol)?;
                if declaration.type_parameters.is_empty() {
                    if !arguments.is_empty() {
                        return self.fail(
                            name,
                            format!(
                                "non-generic declaration received {} type arguments",
                                arguments.len()
                            ),
                        );
                    }
                    return Ok(format!("z.lazy(() => {schema_name}())"));
                }
                let arguments = self.declaration_arguments(node, declaration, substitutions)?;
                Ok(format!(
                    "z.lazy(() => {schema_name}({}))",
                    arguments.join(", ")
                ))
            }
            TypeTargetModel::TypeParameter { parameter } => {
                if !arguments.is_empty() {
                    return self.fail(
                        name,
                        "type parameter reference cannot receive type arguments",
                    );
                }
                let Some(schema) = substitutions.get(parameter) else {
                    return self.fail(name, "type parameter has no schema substitution");
                };
                Ok(schema.clone())
            }
            TypeTargetModel::Standard { name: standard } => match standard.as_str() {
                "Array" | "ReadonlyArray" => {
                    let Some(element) = arguments.first() else {
                        return self.fail(name, "array reference has no element type");
                    };
                    Ok(self.readonly(
                        &format!("z.array({})", self.type_schema(element, substitutions)?),
                        standard == "ReadonlyArray",
                    ))
                }
                "Record" => {
                    let (Some(key), Some(value)) = (arguments.first(), arguments.get(1)) else {
                        return self.fail(name, "Record requires key and value types");
                    };
                    Ok(format!(
                        "z.record({}, {})",
                        self.type_schema(key, substitutions)?,
                        self.type_schema(value, substitutions)?
                    ))
                }
                "Date" => Ok("z.date()".to_owned()),
                "Uint8Array" => Ok("z.instanceof(Uint8Array)".to_owned()),
                _ => self.fail(
                    name,
                    format!("standard type {standard} has no Zod projection"),
                ),
            },
            TypeTargetModel::CrossFace { .. } | TypeTargetModel::External { .. } => self.fail(
                name,
                format!(
                    "{} reference has no Zod projection",
                    match target {
                        TypeTargetModel::CrossFace { .. } => "cross-face",
                        TypeTargetModel::External { .. } => "external",
                        TypeTargetModel::Declaration { .. }
                        | TypeTargetModel::TypeParameter { .. }
                        | TypeTargetModel::Standard { .. } => "unknown",
                    }
                ),
            ),
        }
    }

    fn declaration_arguments(
        &self,
        node: &TypeNodeModel,
        declaration: &TypeDeclarationModel,
        substitutions: &HashMap<String, String>,
    ) -> Result<Vec<String>, TypertEmitError> {
        let TypeNodeModel::Reference {
            name, arguments, ..
        } = node
        else {
            return self.fail(
                "reference",
                "internal declaration arguments received another node kind",
            );
        };
        if arguments.len() > declaration.type_parameters.len() {
            return self.fail(
                name,
                format!(
                    "generic declaration accepts {} type arguments but received {}",
                    declaration.type_parameters.len(),
                    arguments.len()
                ),
            );
        }
        let mut resolved = substitutions.clone();
        let mut result = Vec::new();
        for (index, parameter) in declaration.type_parameters.iter().enumerate() {
            let schema = match arguments.get(index) {
                Some(argument) => self.type_schema(argument, substitutions)?,
                None => match &parameter.default {
                    None => {
                        return self
                            .fail(name, format!("missing type argument {}", parameter.name));
                    }
                    Some(default) => self.type_schema(default, &resolved)?,
                },
            };
            result.push(schema.clone());
            resolved.insert(parameter.id.clone(), schema);
        }
        Ok(result)
    }

    fn tuple_rest_schema(
        &self,
        id: &str,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        let node = self.renderer.node(id)?;
        match node {
            TypeNodeModel::Array { element, .. } => self.type_schema(element, substitutions),
            TypeNodeModel::Reference {
                name,
                target: TypeTargetModel::Standard { name: standard },
                arguments,
                ..
            } if standard == "Array" || standard == "ReadonlyArray" => {
                let Some(element) = arguments.first() else {
                    return self.fail(name, "tuple rest array has no element type");
                };
                self.type_schema(element, substitutions)
            }
            _ => self.fail(id, "tuple rest element must retain an array type"),
        }
    }

    fn object_schema(
        &self,
        members: &[MemberModel],
        subject: &str,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        let mut properties = Vec::new();
        let mut indices = Vec::new();
        let mut string_index_value: Option<String> = None;
        let mut string_index_type: Option<TypeNodeId> = None;
        let mut symbol_members = 0usize;
        for member in members {
            let base = member.base();
            if base.static_modifier
                || base.visibility != crate::units::u086b::model::MemberVisibility::Public
            {
                continue;
            }
            if base.computed == Some(crate::units::u086b::model::ComputedMemberKey::Symbol) {
                symbol_members += 1;
                continue;
            }
            if base.computed == Some(crate::units::u086b::model::ComputedMemberKey::Dynamic) {
                return self.fail(
                    subject,
                    format!(
                        "computed member {} has no fixed JSON property name",
                        base.name
                    ),
                );
            }
            if let MemberModel::Index { signature, .. } = member {
                if signature.parameters.len() != 1 || signature.parameters.first().is_none() {
                    return self.fail(
                        subject,
                        "index signature must have exactly one key parameter",
                    );
                }
                let parameter = signature.parameters.first().expect("length checked");
                let key = self.type_schema(&parameter.ty, substitutions)?;
                let value = self.type_schema(&signature.returns, substitutions)?;
                if key == "z.string()" {
                    string_index_value = Some(value.clone());
                    string_index_type = Some(signature.returns.clone());
                }
                indices.push(self.readonly(&format!("z.record({key}, {value})"), base.readonly));
                continue;
            }
            let MemberModel::Property { .. } = member else {
                return self.fail(
                    subject,
                    format!(
                        "{} member {} is not data-schema projectable",
                        member.kind(),
                        base.name
                    ),
                );
            };
            properties.push(member);
        }
        if indices.len() > 1 {
            return self.fail(
                subject,
                "object type has more than one JSON index signature",
            );
        }
        if properties.is_empty() && indices.is_empty() && symbol_members > 0 {
            return Ok("z.unknown()".to_owned());
        }
        let mut fields = Vec::new();
        for member in properties {
            let MemberModel::Property { base, ty } = member else {
                unreachable!()
            };
            let projected = if self.closed_objects && string_index_type.is_some() {
                self.indexed_property_schema(
                    ty,
                    string_index_type.as_ref().expect("checked"),
                    substitutions,
                )?
            } else {
                self.type_schema(ty, substitutions)?
            };
            let readonly = self.readonly(
                &projected,
                base.readonly && !contains_bytes(self.renderer, ty, false, &mut HashSet::new())?,
            );
            let schema = self.describe(
                &self.optional(&readonly, base.optional),
                &base.documentation,
            );
            fields.push(format!(
                "{}: {schema}",
                quote(&base.json_name.clone().unwrap_or_else(|| base.name.clone()))
            ));
        }
        let object = format!(
            "z.{}({{{}}})",
            if self.closed_objects && indices.is_empty() {
                "strictObject"
            } else {
                "object"
            },
            if fields.is_empty() {
                String::new()
            } else {
                format!(
                    "\n{}\n",
                    fields
                        .iter()
                        .map(|field| format!("  {field},"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }
        );
        let Some(index) = indices.first() else {
            return Ok(object);
        };
        if fields.is_empty() {
            return Ok(index.clone());
        }
        if self.closed_objects {
            if let Some(string_index_value) = string_index_value {
                return Ok(format!("{object}.catchall({string_index_value})"));
            }
        }
        Ok(format!("z.intersection({object}, {index})"))
    }

    fn indexed_property_schema(
        &self,
        declared: &str,
        indexed: &str,
        substitutions: &HashMap<String, String>,
    ) -> Result<String, TypertEmitError> {
        if declared == indexed {
            return self.type_schema(declared, substitutions);
        }
        let own = self.renderer.node(declared)?;
        let value = self.renderer.node(indexed)?;
        if let TypeNodeModel::Union { types, .. } = own {
            return Ok(format!(
                "z.union([{}])",
                types
                    .iter()
                    .map(|ty| self.indexed_property_schema(ty, indexed, substitutions))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            ));
        }
        if let TypeNodeModel::Union { types, .. } = value {
            return Ok(format!(
                "z.union([{}])",
                types
                    .iter()
                    .map(|ty| self.indexed_property_schema(declared, ty, substitutions))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            ));
        }
        let own_properties = object_data_properties(own);
        let value_properties = object_data_properties(value);
        if matches!(own, TypeNodeModel::Object { .. })
            && matches!(value, TypeNodeModel::Object { .. })
            && !own.json()
            && !value.json()
            && object_has_only_properties(own)
            && object_has_only_properties(value)
            && own_properties
                .iter()
                .chain(value_properties.iter())
                .all(|member| {
                    let base = member.base();
                    !base.static_modifier
                        && base.visibility == crate::units::u086b::model::MemberVisibility::Public
                        && base.computed.is_none()
                })
        {
            let mut indexed_fields = HashMap::new();
            for member in value_properties {
                let base = member.base();
                indexed_fields.insert(
                    base.json_name.clone().unwrap_or_else(|| base.name.clone()),
                    member,
                );
            }
            let mut overlaps = Vec::new();
            for member in own_properties {
                let base = member.base();
                let key = base.json_name.clone().unwrap_or_else(|| base.name.clone());
                let Some(inherited) = indexed_fields.get(&key) else {
                    continue;
                };
                let (Some(own_ty), Some(inherited_ty)) =
                    (member.property_type(), inherited.property_type())
                else {
                    continue;
                };
                let combined = self.indexed_property_schema(own_ty, inherited_ty, substitutions)?;
                let inherited_base = inherited.base();
                let schema = self.readonly(
                    &self.optional(&combined, base.optional && inherited_base.optional),
                    (base.readonly || inherited_base.readonly)
                        && !contains_bytes(self.renderer, own_ty, false, &mut HashSet::new())?,
                );
                overlaps.push(format!(
                    "{}: {}",
                    quote(&key),
                    self.describe(&schema, &base.documentation)
                ));
            }
            return Ok(format!(
                "z.strictObject({{ ...{}.shape, ...{}.shape{} }})",
                self.type_schema(indexed, substitutions)?,
                self.type_schema(declared, substitutions)?,
                if overlaps.is_empty() {
                    String::new()
                } else {
                    format!(", {}", overlaps.join(", "))
                }
            ));
        }
        Ok(format!(
            "z.intersection({}, {})",
            self.type_schema(declared, substitutions)?,
            self.type_schema(indexed, substitutions)?
        ))
    }

    fn export_schema_name(&self, model: &SchemaModel) -> Result<String, TypertEmitError> {
        let name = self.schema_name(&model.symbol)?;
        let declaration = self.renderer.declaration(&model.symbol)?;
        if !declaration.type_parameters.is_empty() {
            return self.fail(
                &model.export.name,
                "generic schema exports require a concrete declaration",
            );
        }
        Ok(name)
    }

    fn keyword_schema(
        &self,
        name: crate::units::u086b::model::KeywordTypeName,
    ) -> Result<String, TypertEmitError> {
        use crate::units::u086b::model::KeywordTypeName as K;
        Ok(match name {
            K::Any => "z.any()".to_owned(),
            K::Unknown => "z.unknown()".to_owned(),
            K::Never => "z.never()".to_owned(),
            K::String => "z.string()".to_owned(),
            K::Number => "z.number()".to_owned(),
            K::Bigint => "z.bigint()".to_owned(),
            K::Boolean => "z.boolean()".to_owned(),
            K::Symbol => "z.symbol()".to_owned(),
            K::Undefined => "z.undefined()".to_owned(),
            K::Void => "z.void()".to_owned(),
            K::Object => "z.custom((value) => (typeof value === 'object' && value !== null) || typeof value === 'function')".to_owned(),
        })
    }

    fn schema_name(&self, symbol: &str) -> Result<String, TypertEmitError> {
        self.names.get(symbol).cloned().ok_or_else(|| {
            emit_error(format!(
                "typert Zod emitter: {symbol}: referenced declaration is outside the selected schema closure"
            ))
        })
    }

    fn boundary_name(&self, key: &str) -> Result<String, TypertEmitError> {
        self.boundary_names.get(key).cloned().ok_or_else(|| {
            emit_error(format!(
                "typert Zod emitter: {key}: invocation boundary is outside the selected schema roots"
            ))
        })
    }

    fn describe(&self, schema: &str, documentation: &DocumentationModel) -> String {
        match &documentation.description {
            None => schema.to_owned(),
            Some(description) => format!("{schema}.describe({})", quote(description)),
        }
    }

    fn optional(&self, schema: &str, optional: bool) -> String {
        if optional {
            format!("{schema}.optional()")
        } else {
            schema.to_owned()
        }
    }

    fn readonly(&self, schema: &str, readonly: bool) -> String {
        if readonly {
            format!("{schema}.readonly()")
        } else {
            schema.to_owned()
        }
    }

    fn unsupported<T>(&self, node: &TypeNodeModel) -> Result<T, TypertEmitError> {
        self.fail(
            node.id(),
            format!("type node {} has no Zod projection", node.kind()),
        )
    }

    fn fail<T>(&self, subject: &str, message: impl AsRef<str>) -> Result<T, TypertEmitError> {
        Err(emit_error(format!(
            "typert Zod emitter: {subject}: {}",
            message.as_ref()
        )))
    }
}

fn object_data_properties(node: &TypeNodeModel) -> Vec<&MemberModel> {
    match node {
        TypeNodeModel::Object { members, .. } => members
            .iter()
            .filter(|member| matches!(member, MemberModel::Property { .. }))
            .collect(),
        _ => Vec::new(),
    }
}

fn object_has_only_properties(node: &TypeNodeModel) -> bool {
    match node {
        TypeNodeModel::Object { members, .. } => members
            .iter()
            .all(|member| matches!(member, MemberModel::Property { .. })),
        _ => false,
    }
}

fn documentation_literal(documentation: &DocumentationModel) -> DocumentationModel {
    documentation.clone()
}

pub fn invocation_boundary_roots(invocations: &[InvocationModel]) -> Vec<BoundarySchemaRoot> {
    let mut result = Vec::new();
    for invocation in invocations {
        if let InvocationReceiverModel::Context { boundary, .. } = &invocation.invocation {
            result.push(BoundarySchemaRoot {
                key: context_boundary_key(invocation),
                ty: boundary.codec_type.clone(),
                closed_objects: false,
            });
        }
        for (index, parameter) in invocation.parameters.iter().enumerate() {
            result.push(BoundarySchemaRoot {
                key: parameter_boundary_key(invocation, index, false),
                ty: parameter.boundary.codec_type.clone(),
                closed_objects: false,
            });
            result.push(BoundarySchemaRoot {
                key: parameter_boundary_key(invocation, index, true),
                ty: parameter.boundary.codec_type.clone(),
                closed_objects: true,
            });
        }
        if let Some(uplink) = &invocation.uplink {
            result.push(BoundarySchemaRoot {
                key: uplink_boundary_key(invocation),
                ty: uplink.boundary.codec_type.clone(),
                closed_objects: false,
            });
        }
        result.push(BoundarySchemaRoot {
            key: result_boundary_key(invocation),
            ty: invocation.result.codec_type.clone(),
            closed_objects: false,
        });
    }
    result
}

pub fn context_boundary_key(invocation: &InvocationModel) -> String {
    format!("{}:context", invocation.id)
}

pub fn uplink_boundary_key(invocation: &InvocationModel) -> String {
    format!("{}:uplink", invocation.id)
}

pub fn parameter_boundary_key(invocation: &InvocationModel, index: usize, strict: bool) -> String {
    format!(
        "{}:parameter:{index}{}",
        invocation.id,
        if strict { ":strict" } else { "" }
    )
}

pub fn result_boundary_key(invocation: &InvocationModel) -> String {
    format!("{}:result", invocation.id)
}

pub fn contains_bytes(
    renderer: &TypeGraphRenderer<'_>,
    id: &str,
    nested: bool,
    visited: &mut HashSet<TypeNodeId>,
) -> Result<bool, TypertEmitError> {
    if visited.contains(id) {
        return Ok(false);
    }
    visited.insert(id.to_owned());
    let node = renderer.node(id)?;
    if let TypeNodeModel::Reference { target, .. } = node {
        if matches!(target, TypeTargetModel::Standard { name } if name == "Uint8Array") {
            return Ok(true);
        }
        if let TypeTargetModel::Declaration { symbol } = target {
            let declaration = renderer.declaration(symbol)?;
            if let Some(ty) = &declaration.ty {
                if contains_bytes(renderer, ty, nested, visited)? {
                    return Ok(true);
                }
            }
        }
        if !nested {
            return Ok(false);
        }
    }
    if !nested
        && !matches!(
            node,
            TypeNodeModel::Reference { .. }
                | TypeNodeModel::Parenthesized { .. }
                | TypeNodeModel::Union { .. }
                | TypeNodeModel::Intersection { .. }
        )
    {
        return Ok(false);
    }
    if let TypeNodeModel::Object { members, .. } = node {
        for member in members {
            let ty = match member {
                MemberModel::Property { ty, .. } => ty,
                _ => {
                    &member
                        .signature()
                        .expect("non-property members have signatures")
                        .returns
                }
            };
            if contains_bytes(renderer, ty, nested, visited)? {
                return Ok(true);
            }
        }
    }
    for child in child_type_node_ids(node) {
        if contains_bytes(renderer, &child, nested, visited)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn strict_codec(
    boundary: &RemoteBoundaryModel,
    schema: &str,
    encoder: Option<&str>,
    projection: Option<&str>,
    description: Option<&str>,
) -> String {
    let mut lines = vec![
        "{".to_owned(),
        "  mode: 'strict',".to_owned(),
        format!("  typeSymbol: {},", quote(&boundary.type_symbol)),
        format!("  create: {schema},"),
    ];
    if let Some(description) = description {
        lines.push(format!("  description: {},", quote(description)));
    }
    if let Some(projection) = projection {
        lines.push(format!("  {projection},"));
    }
    if let Some(encoder) = encoder {
        lines.push(format!("  decode: value => {schema}().parse(value),"));
        lines.push(format!(
            "  encode: (value, writeBytes) => {encoder}(value, writeBytes, [], new Map()),"
        ));
    }
    lines.push("}".to_owned());
    lines.join("\n")
}

pub fn remote_imports(
    invocations: &[InvocationModel],
) -> Result<Vec<RemoteTypeImportModel>, TypertEmitError> {
    let mut imports: HashMap<SymbolId, RemoteTypeImportModel> = HashMap::new();
    fn add(
        imports: &mut HashMap<SymbolId, RemoteTypeImportModel>,
        boundary: &RemoteBoundaryModel,
    ) -> Result<(), TypertEmitError> {
        for imported in &boundary.imports {
            if let Some(current) = imports.get(&imported.symbol) {
                if current.specifier != imported.specifier || current.name != imported.name {
                    return Err(emit_error(format!(
                        "typert Remote emitter: symbol {} has inconsistent public imports",
                        imported.symbol
                    )));
                }
            }
            imports.insert(imported.symbol.clone(), imported.clone());
        }
        Ok(())
    }
    for invocation in invocations {
        if let InvocationReceiverModel::Context { boundary, .. } = &invocation.invocation {
            add(&mut imports, boundary)?;
        }
        for parameter in &invocation.parameters {
            add(&mut imports, &parameter.boundary)?;
        }
        if let Some(uplink) = &invocation.uplink {
            add(&mut imports, &uplink.boundary)?;
        }
        add(&mut imports, &invocation.result)?;
    }
    let mut result = imports.into_values().collect::<Vec<_>>();
    result.sort_by(|left, right| {
        left.specifier
            .cmp(&right.specifier)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(result)
}

pub fn allocate_remote_import_names(
    imports: &[RemoteTypeImportModel],
) -> HashMap<SymbolId, String> {
    let mut used = HashSet::from([
        "RemoteDecoded".to_owned(),
        "RemoteResult".to_owned(),
        "RemoteStreamHandle".to_owned(),
        "TypertRemoteInfo".to_owned(),
        "TypertRemoteMethod".to_owned(),
        "TYPERT_REMOTE".to_owned(),
    ]);
    let mut names = HashMap::new();
    for imported in imports {
        let base = safe_identifier(&imported.name);
        let mut name = base.clone();
        let mut suffix = 2;
        while used.contains(&name) {
            name = format!("{base}$remote{suffix}");
            suffix += 1;
        }
        used.insert(name.clone());
        names.insert(imported.symbol.clone(), name);
    }
    names
}

pub fn package_export_specifier(package_name: &str, subpath: &str) -> String {
    if subpath == "." {
        package_name.to_owned()
    } else {
        format!(
            "{package_name}{}",
            subpath.chars().skip(1).collect::<String>()
        )
    }
}

pub fn safe_identifier(name: &str) -> String {
    let normalized = name
        .chars()
        .map(|character| {
            if character == '$' || character == '_' || character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if normalized.chars().next().is_some_and(|character| {
        character == '$' || character == '_' || character.is_ascii_alphabetic()
    }) {
        normalized
    } else {
        format!("_{normalized}")
    }
}

pub fn render_remote_property_name(name: &str) -> String {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first == '$' || first == '_' || first.is_ascii_alphabetic())
        && chars.all(|character| {
            character == '$' || character == '_' || character.is_ascii_alphanumeric()
        });
    if valid { name.to_owned() } else { quote(name) }
}

pub fn quote(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!("'{escaped}'")
}

pub fn indent(value: &str, spaces: usize) -> String {
    let prefix = " ".repeat(spaces);
    value
        .split('\n')
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Debug)]
struct SourceMapSegment {
    generated_column: u32,
    source: Option<usize>,
    original_line: Option<u32>,
    original_column: Option<u32>,
    name: Option<usize>,
}

/// Minimal encoded source-map builder matching the mappings GenMapping emits
/// for this emitter: generated lines are one-based and original lines are
/// accepted one-based, while encoded original lines are zero-based.
struct SourceMap {
    file: String,
    sources: Vec<String>,
    names: Vec<String>,
    lines: BTreeMap<u32, Vec<SourceMapSegment>>,
}

impl SourceMap {
    fn new(file: &str) -> Self {
        Self {
            file: file.to_owned(),
            sources: Vec::new(),
            names: Vec::new(),
            lines: BTreeMap::new(),
        }
    }

    fn add_mapping(
        &mut self,
        generated_line: u32,
        generated_column: u32,
        original: Option<(String, u32, u32)>,
        name: Option<String>,
    ) {
        let (source, original_line, original_column) =
            if let Some((source, line, column)) = original {
                let index = self
                    .sources
                    .iter()
                    .position(|candidate| candidate == &source)
                    .unwrap_or_else(|| {
                        self.sources.push(source);
                        self.sources.len() - 1
                    });
                (Some(index), Some(line.saturating_sub(1)), Some(column))
            } else {
                (None, None, None)
            };
        let name = name.map(|value| {
            self.names
                .iter()
                .position(|candidate| candidate == &value)
                .unwrap_or_else(|| {
                    self.names.push(value);
                    self.names.len() - 1
                })
        });
        self.lines
            .entry(generated_line)
            .or_default()
            .push(SourceMapSegment {
                generated_column,
                source,
                original_line,
                original_column,
                name,
            });
    }

    fn to_json_string(&self) -> Result<String, TypertEmitError> {
        let max_line = self.lines.keys().next_back().copied().unwrap_or(0);
        let mut source_index_state = 0i64;
        let mut original_line_state = 0i64;
        let mut original_column_state = 0i64;
        let mut name_state = 0i64;
        let mut lines = Vec::new();
        for line in 1..=max_line {
            let mut generated_column_state = 0i64;
            let mut encoded_segments = Vec::new();
            if let Some(segments) = self.lines.get(&line) {
                for segment in segments {
                    let generated_column = i64::from(segment.generated_column);
                    let mut encoded = encode_vlq(generated_column - generated_column_state);
                    generated_column_state = generated_column;
                    if let (Some(source), Some(original_line), Some(original_column)) = (
                        segment.source,
                        segment.original_line,
                        segment.original_column,
                    ) {
                        let source = source as i64;
                        let original_line = i64::from(original_line);
                        let original_column = i64::from(original_column);
                        encoded.push_str(&encode_vlq(source - source_index_state));
                        encoded.push_str(&encode_vlq(original_line - original_line_state));
                        encoded.push_str(&encode_vlq(original_column - original_column_state));
                        source_index_state = source;
                        original_line_state = original_line;
                        original_column_state = original_column;
                        if let Some(name) = segment.name {
                            let name = name as i64;
                            encoded.push_str(&encode_vlq(name - name_state));
                            name_state = name;
                        }
                    }
                    encoded_segments.push(encoded);
                }
            }
            lines.push(encoded_segments.join(","));
        }
        let file =
            serde_json::to_string(&self.file).map_err(|error| emit_error(error.to_string()))?;
        let sources =
            serde_json::to_string(&self.sources).map_err(|error| emit_error(error.to_string()))?;
        let names =
            serde_json::to_string(&self.names).map_err(|error| emit_error(error.to_string()))?;
        let sources_content = format!(
            "[{}]",
            self.sources
                .iter()
                .map(|_| "null")
                .collect::<Vec<_>>()
                .join(",")
        );
        let mappings = serde_json::to_string(&lines.join(";"))
            .map_err(|error| emit_error(error.to_string()))?;
        Ok(format!(
            r#"{{"version":3,"file":{file},"names":{names},"sources":{sources},"sourcesContent":{sources_content},"mappings":{mappings},"ignoreList":[]}}"#
        ))
    }
}

fn encode_vlq(value: i64) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut value = if value < 0 {
        ((-value) << 1) + 1
    } else {
        value << 1
    } as u64;
    let mut result = String::new();
    loop {
        let mut digit = (value & 31) as usize;
        value >>= 5;
        if value > 0 {
            digit |= 32;
        }
        result.push(CHARS[digit] as char);
        if value == 0 {
            break;
        }
    }
    result
}
