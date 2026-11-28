//! Compiler-independent Typert analysis model.
//!
//! This is the Rust representation of `packages/typert/generator/src/model.ts`.
//! TypeScript compiler objects are extraction inputs only; renderers and
//! emitters consume only these compiler-independent values.

use serde::{Deserialize, Serialize};

/// One independently compiled side of the workspace.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TypertFace {
    Host,
    Client,
}

impl TypertFace {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Client => "client",
        }
    }
}

/// Stable graph-local identifier of a type expression.
pub type TypeNodeId = String;

/// Stable workspace identifier of a declared symbol.
pub type SymbolId = String;

/// Keyword types accepted in ordinary TypeScript source declarations.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum KeywordTypeName {
    Any,
    Bigint,
    Boolean,
    Never,
    Number,
    Object,
    String,
    Symbol,
    Undefined,
    Unknown,
    Void,
}

impl KeywordTypeName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Bigint => "bigint",
            Self::Boolean => "boolean",
            Self::Never => "never",
            Self::Number => "number",
            Self::Object => "object",
            Self::String => "string",
            Self::Symbol => "symbol",
            Self::Undefined => "undefined",
            Self::Unknown => "unknown",
            Self::Void => "void",
        }
    }
}

/// Prefix operators accepted on TypeScript type nodes.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TypeOperatorName {
    Keyof,
    Readonly,
    Unique,
}

impl TypeOperatorName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyof => "keyof",
            Self::Readonly => "readonly",
            Self::Unique => "unique",
        }
    }
}

/// Source position retained for diagnostics and source-edit mode.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SourceLocation {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// One public package export and the declaration it resolves to.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ExportModel {
    pub subpath: String,
    pub name: String,
    pub symbol: SymbolId,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// One structured JSDoc tag, retaining its original text for unknown tags.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct JsDocTagModel {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub text: String,
}

/// JSDoc retained as a standard part of every documented model element.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocumentationModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub tags: Vec<JsDocTagModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js_doc: Option<String>,
}

/// One Cordis Context contribution.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ServiceModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub key: String,
    pub symbol: SymbolId,
    pub export: ExportModel,
    #[serde(default)]
    pub members: Vec<String>,
    pub location: SourceLocation,
}

/// One Cordis Events contribution.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct EventModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub name: String,
    pub signature: TypeNodeId,
    /// Body-free declaration text retained for byte-stable source projections.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub location: SourceLocation,
}

/// One explicitly exported reference-passed object.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ObjectModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub export: ExportModel,
    pub symbol: SymbolId,
    pub passing: ReferencePassing,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReferencePassing {
    Reference,
}

/// One explicitly selected value type for schema generation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct SchemaModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub export: ExportModel,
    pub symbol: SymbolId,
    #[serde(rename = "type")]
    pub ty: TypeNodeId,
}

/// One public business type import retained for a generated Remote declaration.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RemoteTypeImportModel {
    pub symbol: SymbolId,
    pub specifier: String,
    pub name: String,
}

/// One strict wire boundary and the public symbols needed to name it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteBoundaryModel {
    /// Authored public type retained for generated consumer declarations.
    #[serde(rename = "type")]
    pub ty: TypeNodeId,
    /// Checker-resolved projection used only to emit the runtime codec.
    pub codec_type: TypeNodeId,
    /// Whether the authored top-level boundary explicitly accepts `undefined`.
    pub accepts_undefined: bool,
    pub type_symbol: String,
    #[serde(default)]
    pub imports: Vec<RemoteTypeImportModel>,
}

/// One ordered business argument projected onto a Remote wire field.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct InvocationParameterModel {
    pub name: String,
    pub wire: String,
    pub source: InvocationParameterSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
    /// Authored as an optional parameter, so consumers may omit the wire field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
    pub boundary: RemoteBoundaryModel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InvocationParameterSource {
    Json,
    Lookup,
}

impl InvocationParameterSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Lookup => "lookup",
        }
    }
}

/// Receiver boundary of a Remote invocation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InvocationReceiverModel {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "context")]
    Context {
        context: String,
        wire: String,
        boundary: RemoteBoundaryModel,
    },
}

/// Optional scope object bound before invocation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InvocationScopeModel {
    pub context: String,
    pub wire: String,
}

/// Per-item boundary of the Client uplink.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct InvocationUplinkModel {
    pub boundary: RemoteBoundaryModel,
}

/// Cancellation wiring of a streaming invocation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InvocationCancellationModel {
    pub parameter: String,
}

/// One strictly analyzed Host method exported through Typert Gateway.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct InvocationModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub id: String,
    pub service: String,
    pub namespace: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<InvocationMode>,
    pub invocation: InvocationReceiverModel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<InvocationScopeModel>,
    #[serde(default)]
    pub parameters: Vec<InvocationParameterModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uplink: Option<InvocationUplinkModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancellation: Option<InvocationCancellationModel>,
    pub result: RemoteBoundaryModel,
    pub location: SourceLocation,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InvocationMode {
    Stream,
}

impl InvocationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stream => "stream",
        }
    }
}

/// Business semantics discovered in one package on one face.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct PackageModel {
    pub name: String,
    pub root: String,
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

/// One explicit import/re-export edge between independently compiled faces.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CrossFaceLink {
    pub from_face: TypertFace,
    pub from_package: String,
    pub to_face: TypertFace,
    pub to_package: String,
    pub subpath: String,
    pub name: String,
}

/// Complete analysis result for an independently compiled face.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct FaceModel {
    pub face: TypertFace,
    #[serde(default)]
    pub packages: Vec<PackageModel>,
    pub graph: TypeGraph,
}

/// Complete host/client analysis result.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceModel {
    #[serde(default)]
    pub faces: Vec<FaceModel>,
    #[serde(default)]
    pub cross_face_links: Vec<CrossFaceLink>,
}

/// One top-level authored type declaration indexed without making it a graph root.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct SourceDeclarationModel {
    pub face: TypertFace,
    pub package: String,
    pub name: String,
    pub kind: TypeDeclarationKind,
    pub location: SourceLocation,
    pub text: String,
}

/// Visibility recorded on class members.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MemberVisibility {
    Public,
    Protected,
    Private,
}

/// One generic type parameter, preserving its pre-evaluation constraint/default.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct TypeParameterModel {
    pub id: String,
    pub name: String,
    #[serde(rename = "const")]
    pub const_modifier: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint: Option<TypeNodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<TypeNodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variance: Option<TypeParameterVariance>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum TypeParameterVariance {
    #[serde(rename = "in")]
    In,
    #[serde(rename = "out")]
    Out,
    #[serde(rename = "in-out")]
    InOut,
}

/// One function-like parameter.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ParameterModel {
    pub name: String,
    pub binding: ParameterBinding,
    #[serde(rename = "type")]
    pub ty: TypeNodeId,
    pub optional: bool,
    pub rest: bool,
    pub receiver: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initializer: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ParameterBinding {
    Identifier,
    Object,
    Array,
}

/// A function/call/construct signature.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignatureModel {
    #[serde(default)]
    pub type_parameters: Vec<TypeParameterModel>,
    #[serde(default)]
    pub parameters: Vec<ParameterModel>,
    pub returns: TypeNodeId,
}

/// Shared flags of a class/interface/type-literal member.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct MemberBase {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub id: String,
    pub name: String,
    /// JSON property name when a literal computed key differs from source text.
    #[serde(default, rename = "jsonName", skip_serializing_if = "Option::is_none")]
    pub json_name: Option<String>,
    /// Non-literal computed keys; symbol keys are erased from JSON schemas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed: Option<ComputedMemberKey>,
    pub optional: bool,
    pub readonly: bool,
    #[serde(rename = "async")]
    pub async_modifier: bool,
    #[serde(rename = "abstract")]
    pub abstract_modifier: bool,
    #[serde(rename = "static")]
    pub static_modifier: bool,
    pub visibility: MemberVisibility,
    pub location: SourceLocation,
    /// Body-free declaration text retained for byte-stable source projections.
    pub text: String,
}

impl Default for MemberBase {
    fn default() -> Self {
        Self {
            documentation: DocumentationModel::default(),
            id: String::new(),
            name: String::new(),
            json_name: None,
            computed: None,
            optional: false,
            readonly: false,
            async_modifier: false,
            abstract_modifier: false,
            static_modifier: false,
            visibility: MemberVisibility::Public,
            location: SourceLocation {
                file: String::new(),
                line: 0,
                column: 0,
            },
            text: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ComputedMemberKey {
    Symbol,
    Dynamic,
}

/// One declaration or object-literal member.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MemberModel {
    #[serde(rename = "property")]
    Property {
        #[serde(flatten)]
        base: MemberBase,
        #[serde(rename = "type")]
        ty: TypeNodeId,
    },
    #[serde(rename = "method")]
    Method {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
    #[serde(rename = "getter")]
    Getter {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
    #[serde(rename = "setter")]
    Setter {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
    #[serde(rename = "call")]
    Call {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
    #[serde(rename = "construct")]
    Construct {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
    #[serde(rename = "index")]
    Index {
        #[serde(flatten)]
        base: MemberBase,
        signature: SignatureModel,
    },
}

impl MemberModel {
    pub fn base(&self) -> &MemberBase {
        match self {
            Self::Property { base, .. }
            | Self::Method { base, .. }
            | Self::Getter { base, .. }
            | Self::Setter { base, .. }
            | Self::Call { base, .. }
            | Self::Construct { base, .. }
            | Self::Index { base, .. } => base,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Property { .. } => "property",
            Self::Method { .. } => "method",
            Self::Getter { .. } => "getter",
            Self::Setter { .. } => "setter",
            Self::Call { .. } => "call",
            Self::Construct { .. } => "construct",
            Self::Index { .. } => "index",
        }
    }

    pub fn signature(&self) -> Option<&SignatureModel> {
        match self {
            Self::Property { .. } => None,
            Self::Method { signature, .. }
            | Self::Getter { signature, .. }
            | Self::Setter { signature, .. }
            | Self::Call { signature, .. }
            | Self::Construct { signature, .. }
            | Self::Index { signature, .. } => Some(signature),
        }
    }

    pub fn property_type(&self) -> Option<&TypeNodeId> {
        match self {
            Self::Property { ty, .. } => Some(ty),
            _ => None,
        }
    }
}

/// One enum member, retaining its developer-authored initializer.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct EnumMemberModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initializer: Option<String>,
    pub location: SourceLocation,
}

/// One authored part of a merged interface declaration.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypeDeclarationPartModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub package: String,
    pub location: SourceLocation,
    #[serde(default)]
    pub type_parameters: Vec<TypeParameterModel>,
    #[serde(default)]
    pub extends: Vec<TypeNodeId>,
    #[serde(default)]
    pub members: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TypeDeclarationKind {
    Interface,
    Class,
    Alias,
    Enum,
}

impl TypeDeclarationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interface => "interface",
            Self::Class => "class",
            Self::Alias => "alias",
            Self::Enum => "enum",
        }
    }
}

/// A declared interface, class, or alias.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypeDeclarationModel {
    #[serde(flatten)]
    pub documentation: DocumentationModel,
    pub id: SymbolId,
    pub package: String,
    pub name: String,
    pub kind: TypeDeclarationKind,
    #[serde(rename = "abstract")]
    pub abstract_modifier: bool,
    pub exported: bool,
    pub location: SourceLocation,
    /// Canonical body-free declaration text retained alongside the type tree.
    pub text: String,
    #[serde(default)]
    pub type_parameters: Vec<TypeParameterModel>,
    #[serde(default)]
    pub extends: Vec<TypeNodeId>,
    #[serde(default)]
    pub implements: Vec<TypeNodeId>,
    #[serde(default)]
    pub members: Vec<MemberModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<TypeDeclarationPartModel>>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<TypeNodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enum_members: Option<Vec<EnumMemberModel>>,
}

/// Target of a named type reference.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TypeTargetModel {
    #[serde(rename = "declaration")]
    Declaration { symbol: SymbolId },
    #[serde(rename = "type-parameter")]
    TypeParameter { parameter: String },
    #[serde(rename = "cross-face")]
    CrossFace {
        face: TypertFace,
        package: String,
        subpath: String,
        name: String,
    },
    #[serde(rename = "external")]
    External {
        module: String,
        subpath: String,
        name: String,
    },
    #[serde(rename = "standard")]
    Standard { name: String },
}

/// One tuple element, retaining labels and optional/rest modifiers.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct TupleElementModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub ty: TypeNodeId,
    pub optional: bool,
    pub rest: bool,
}

/// One template-literal interpolation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct TemplateSpanModel {
    #[serde(rename = "type")]
    pub ty: TypeNodeId,
    pub text: String,
}

/// Runtime literal value. TypeScript additionally distinguishes bigint from
/// number; the Rust model preserves that distinction even though JSON cannot.
#[derive(Clone, Debug, PartialEq)]
pub enum LiteralValue {
    String(String),
    Number(f64),
    BigInt(String),
    Boolean(bool),
    Null,
}

impl Serialize for LiteralValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::String(value) => serializer.serialize_str(value),
            Self::Number(value) => serializer.serialize_f64(*value),
            // JSON has no bigint representation. This shape is internal to
            // native analysis; serializing it as text is deterministic and
            // lossless for the digits even though it is not a JSON bigint.
            Self::BigInt(value) => serializer.serialize_str(value),
            Self::Boolean(value) => serializer.serialize_bool(*value),
            Self::Null => serializer.serialize_unit(),
        }
    }
}

impl<'de> Deserialize<'de> for LiteralValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Boolean(value),
            serde_json::Value::Number(value) => Self::Number(value.as_f64().unwrap_or_default()),
            serde_json::Value::String(value) => Self::String(value),
            other => {
                return Err(serde::de::Error::custom(format!(
                    "invalid literal value {other}"
                )));
            }
        })
    }
}

/// Compiler-independent TypeScript type expression.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind")]
pub enum TypeNodeModel {
    #[serde(rename = "keyword")]
    Keyword {
        id: TypeNodeId,
        name: KeywordTypeName,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "literal")]
    Literal {
        id: TypeNodeId,
        value: LiteralValue,
        text: String,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "parenthesized")]
    Parenthesized {
        id: TypeNodeId,
        #[serde(rename = "type")]
        ty: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "reference")]
    Reference {
        id: TypeNodeId,
        name: String,
        target: TypeTargetModel,
        #[serde(default)]
        arguments: Vec<TypeNodeId>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "union")]
    Union {
        id: TypeNodeId,
        #[serde(rename = "types")]
        types: Vec<TypeNodeId>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "intersection")]
    Intersection {
        id: TypeNodeId,
        #[serde(rename = "types")]
        types: Vec<TypeNodeId>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "array")]
    Array {
        id: TypeNodeId,
        element: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "tuple")]
    Tuple {
        id: TypeNodeId,
        elements: Vec<TupleElementModel>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "object")]
    Object {
        id: TypeNodeId,
        members: Vec<MemberModel>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "function")]
    Function {
        id: TypeNodeId,
        signature: SignatureModel,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "constructor")]
    Constructor {
        id: TypeNodeId,
        #[serde(rename = "abstract")]
        abstract_modifier: bool,
        signature: SignatureModel,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "indexed-access")]
    IndexedAccess {
        id: TypeNodeId,
        object: TypeNodeId,
        index: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "operator")]
    Operator {
        id: TypeNodeId,
        operator: TypeOperatorName,
        #[serde(rename = "type")]
        ty: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "conditional")]
    Conditional {
        id: TypeNodeId,
        check: TypeNodeId,
        #[serde(rename = "extends")]
        extends: TypeNodeId,
        #[serde(rename = "whenTrue")]
        when_true: TypeNodeId,
        #[serde(rename = "whenFalse")]
        when_false: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "infer")]
    Infer {
        id: TypeNodeId,
        parameter: TypeParameterModel,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "mapped")]
    Mapped {
        id: TypeNodeId,
        parameter: TypeParameterModel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[serde(rename = "nameType")]
        name_type: Option<TypeNodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<TypeNodeId>,
        readonly: MappedModifier,
        optional: MappedModifier,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "template-literal")]
    TemplateLiteral {
        id: TypeNodeId,
        head: String,
        spans: Vec<TemplateSpanModel>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "type-query")]
    TypeQuery {
        id: TypeNodeId,
        expression: String,
        #[serde(default)]
        arguments: Vec<TypeNodeId>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "import-type")]
    ImportType {
        id: TypeNodeId,
        module: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        qualifier: Option<String>,
        #[serde(default)]
        arguments: Vec<TypeNodeId>,
        #[serde(rename = "typeof")]
        typeof_modifier: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attributes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<TypeTargetModel>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "predicate")]
    Predicate {
        id: TypeNodeId,
        asserts: bool,
        parameter: String,
        #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
        ty: Option<TypeNodeId>,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
    #[serde(rename = "this")]
    This {
        id: TypeNodeId,
        #[serde(default, skip_serializing_if = "is_true")]
        json: bool,
    },
}

fn is_true(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MappedModifier {
    Add,
    Remove,
    Preserve,
}

impl TypeNodeModel {
    pub fn id(&self) -> &str {
        match self {
            Self::Keyword { id, .. }
            | Self::Literal { id, .. }
            | Self::Parenthesized { id, .. }
            | Self::Reference { id, .. }
            | Self::Union { id, .. }
            | Self::Intersection { id, .. }
            | Self::Array { id, .. }
            | Self::Tuple { id, .. }
            | Self::Object { id, .. }
            | Self::Function { id, .. }
            | Self::Constructor { id, .. }
            | Self::IndexedAccess { id, .. }
            | Self::Operator { id, .. }
            | Self::Conditional { id, .. }
            | Self::Infer { id, .. }
            | Self::Mapped { id, .. }
            | Self::TemplateLiteral { id, .. }
            | Self::TypeQuery { id, .. }
            | Self::ImportType { id, .. }
            | Self::Predicate { id, .. }
            | Self::This { id, .. } => id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Keyword { .. } => "keyword",
            Self::Literal { .. } => "literal",
            Self::Parenthesized { .. } => "parenthesized",
            Self::Reference { .. } => "reference",
            Self::Union { .. } => "union",
            Self::Intersection { .. } => "intersection",
            Self::Array { .. } => "array",
            Self::Tuple { .. } => "tuple",
            Self::Object { .. } => "object",
            Self::Function { .. } => "function",
            Self::Constructor { .. } => "constructor",
            Self::IndexedAccess { .. } => "indexed-access",
            Self::Operator { .. } => "operator",
            Self::Conditional { .. } => "conditional",
            Self::Infer { .. } => "infer",
            Self::Mapped { .. } => "mapped",
            Self::TemplateLiteral { .. } => "template-literal",
            Self::TypeQuery { .. } => "type-query",
            Self::ImportType { .. } => "import-type",
            Self::Predicate { .. } => "predicate",
            Self::This { .. } => "this",
        }
    }

    pub fn json(&self) -> bool {
        match self {
            Self::Keyword { json, .. }
            | Self::Literal { json, .. }
            | Self::Parenthesized { json, .. }
            | Self::Reference { json, .. }
            | Self::Union { json, .. }
            | Self::Intersection { json, .. }
            | Self::Array { json, .. }
            | Self::Tuple { json, .. }
            | Self::Object { json, .. }
            | Self::Function { json, .. }
            | Self::Constructor { json, .. }
            | Self::IndexedAccess { json, .. }
            | Self::Operator { json, .. }
            | Self::Conditional { json, .. }
            | Self::Infer { json, .. }
            | Self::Mapped { json, .. }
            | Self::TemplateLiteral { json, .. }
            | Self::TypeQuery { json, .. }
            | Self::ImportType { json, .. }
            | Self::Predicate { json, .. }
            | Self::This { json, .. } => *json,
        }
    }
}

/// Return the direct type-expression edges owned by one node.
pub fn child_type_node_ids(node: &TypeNodeModel) -> Vec<TypeNodeId> {
    match node {
        TypeNodeModel::Parenthesized { ty, .. } | TypeNodeModel::Operator { ty, .. } => {
            vec![ty.clone()]
        }
        TypeNodeModel::Reference { arguments, .. }
        | TypeNodeModel::TypeQuery { arguments, .. }
        | TypeNodeModel::ImportType { arguments, .. } => arguments.clone(),
        TypeNodeModel::Union { types, .. } | TypeNodeModel::Intersection { types, .. } => {
            types.clone()
        }
        TypeNodeModel::Array { element, .. } => vec![element.clone()],
        TypeNodeModel::Tuple { elements, .. } => {
            elements.iter().map(|element| element.ty.clone()).collect()
        }
        TypeNodeModel::IndexedAccess { object, index, .. } => vec![object.clone(), index.clone()],
        TypeNodeModel::Conditional {
            check,
            extends,
            when_true,
            when_false,
            ..
        } => vec![
            check.clone(),
            extends.clone(),
            when_true.clone(),
            when_false.clone(),
        ],
        TypeNodeModel::Mapped {
            parameter,
            name_type,
            value,
            ..
        } => [
            parameter.constraint.clone(),
            parameter.default.clone(),
            name_type.clone(),
            value.clone(),
        ]
        .into_iter()
        .flatten()
        .collect(),
        TypeNodeModel::TemplateLiteral { spans, .. } => {
            spans.iter().map(|span| span.ty.clone()).collect()
        }
        TypeNodeModel::Predicate { ty, .. } => ty.clone().into_iter().collect(),
        TypeNodeModel::Infer { parameter, .. } => {
            [parameter.constraint.clone(), parameter.default.clone()]
                .into_iter()
                .flatten()
                .collect()
        }
        TypeNodeModel::Keyword { .. }
        | TypeNodeModel::Literal { .. }
        | TypeNodeModel::Object { .. }
        | TypeNodeModel::Function { .. }
        | TypeNodeModel::Constructor { .. }
        | TypeNodeModel::This { .. } => Vec::new(),
    }
}

/// Type declarations and expressions owned by one face.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct TypeGraph {
    #[serde(default)]
    pub declarations: Vec<TypeDeclarationModel>,
    #[serde(default)]
    pub nodes: Vec<TypeNodeModel>,
}
