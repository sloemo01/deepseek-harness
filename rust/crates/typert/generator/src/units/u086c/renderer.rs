//! Rendering and traversal over the compiler-independent [`TypeGraph`].

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::units::u086b::model::{
    MemberModel, ParameterModel, SignatureModel, SymbolId, TypeDeclarationKind,
    TypeDeclarationModel, TypeGraph, TypeNodeId, TypeNodeModel, TypeParameterModel,
    TypeParameterVariance, TypeTargetModel, child_type_node_ids,
};

/// Failure to render or traverse an internally inconsistent TypeGraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeGraphRenderError(pub String);

impl fmt::Display for TypeGraphRenderError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for TypeGraphRenderError {}

/// Read and render one TypeGraph without compiler objects.
pub struct TypeGraphRenderer<'a> {
    pub graph: &'a TypeGraph,
    nodes: HashMap<TypeNodeId, &'a TypeNodeModel>,
    declarations: HashMap<SymbolId, &'a TypeDeclarationModel>,
    members: HashMap<String, &'a MemberModel>,
    parameter_names: HashMap<String, String>,
}

impl<'a> TypeGraphRenderer<'a> {
    /// Index one complete graph.
    pub fn new(graph: &'a TypeGraph) -> Self {
        let nodes = graph
            .nodes
            .iter()
            .map(|node| (node.id().to_owned(), node))
            .collect();
        let declarations = graph
            .declarations
            .iter()
            .map(|declaration| (declaration.id.clone(), declaration))
            .collect();
        let members = graph
            .declarations
            .iter()
            .flat_map(|declaration| declaration.members.iter())
            .map(|member| (member.base().id.clone(), member))
            .collect();
        let mut renderer = Self {
            graph,
            nodes,
            declarations,
            members,
            parameter_names: HashMap::new(),
        };
        for declaration in &graph.declarations {
            renderer.index_parameters(&declaration.type_parameters);
            for member in &declaration.members {
                if let Some(signature) = member.signature() {
                    renderer.index_parameters(&signature.type_parameters);
                }
            }
        }
        renderer
    }

    /// Resolve a node id or fail with the broken edge.
    pub fn node(&self, id: &str) -> Result<&'a TypeNodeModel, TypeGraphRenderError> {
        self.nodes
            .get(id)
            .copied()
            .ok_or_else(|| TypeGraphRenderError(format!("type graph references missing node {id}")))
    }

    /// Resolve a declaration id or fail with the broken edge.
    pub fn declaration(&self, id: &str) -> Result<&'a TypeDeclarationModel, TypeGraphRenderError> {
        self.declarations.get(id).copied().ok_or_else(|| {
            TypeGraphRenderError(format!("type graph references missing declaration {id}"))
        })
    }

    /// Resolve a public member id.
    pub fn member(&self, id: &str) -> Result<&'a MemberModel, TypeGraphRenderError> {
        self.members.get(id).copied().ok_or_else(|| {
            TypeGraphRenderError(format!("type graph references missing member {id}"))
        })
    }

    /// Render one type expression from the retained source structure.
    pub fn render_type(
        &self,
        id: &str,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        let node = self.node(id)?;
        match node {
            TypeNodeModel::Keyword { name, .. } => Ok(name.as_str().to_owned()),
            TypeNodeModel::Literal { text, .. } => Ok(text.clone()),
            TypeNodeModel::Parenthesized { ty, .. } => {
                Ok(format!("({})", self.render_type(ty, references)?))
            }
            TypeNodeModel::Reference {
                name,
                target,
                arguments,
                ..
            } => {
                let rendered_name = match target {
                    TypeTargetModel::TypeParameter { parameter } => self
                        .parameter_names
                        .get(parameter)
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                    TypeTargetModel::Declaration { symbol } => references
                        .and_then(|values| values.get(symbol))
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                    _ => name.clone(),
                };
                if arguments.is_empty() {
                    Ok(rendered_name)
                } else {
                    let arguments = arguments
                        .iter()
                        .map(|argument| self.render_type(argument, references))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(", ");
                    Ok(format!("{rendered_name}<{arguments}>"))
                }
            }
            TypeNodeModel::Union { types, .. } => Ok(types
                .iter()
                .map(|ty| self.render_type(ty, references))
                .collect::<Result<Vec<_>, _>>()?
                .join(" | ")),
            TypeNodeModel::Intersection { types, .. } => Ok(types
                .iter()
                .map(|ty| self.render_type(ty, references))
                .collect::<Result<Vec<_>, _>>()?
                .join(" & ")),
            TypeNodeModel::Array { element, .. } => {
                let element_text = self.render_type(element, references)?;
                let wrapped = if needs_array_parentheses(self.node(element)?) {
                    format!("({element_text})")
                } else {
                    element_text
                };
                Ok(format!("{wrapped}[]"))
            }
            TypeNodeModel::Tuple { elements, .. } => {
                let mut rendered = Vec::new();
                for element in elements {
                    let ty = self.render_type(&element.ty, references)?;
                    let text = if let Some(name) = &element.name {
                        format!(
                            "{}{}{}: {}",
                            if element.rest { "..." } else { "" },
                            name,
                            if element.optional { "?" } else { "" },
                            ty
                        )
                    } else {
                        format!(
                            "{}{}{}",
                            if element.rest { "..." } else { "" },
                            ty,
                            if element.optional { "?" } else { "" }
                        )
                    };
                    rendered.push(text);
                }
                Ok(format!("[{}]", rendered.join(", ")))
            }
            TypeNodeModel::Object { members, .. } => self.render_object(members, references),
            TypeNodeModel::Function { signature, .. } => Ok(format!(
                "{} => {}",
                self.render_signature_head(signature, references)?,
                self.render_type(&signature.returns, references)?
            )),
            TypeNodeModel::Constructor {
                abstract_modifier,
                signature,
                ..
            } => Ok(format!(
                "{}new {} => {}",
                if *abstract_modifier { "abstract " } else { "" },
                self.render_signature_head(signature, references)?,
                self.render_type(&signature.returns, references)?
            )),
            TypeNodeModel::IndexedAccess { object, index, .. } => Ok(format!(
                "{}[{}]",
                self.render_type(object, references)?,
                self.render_type(index, references)?
            )),
            TypeNodeModel::Operator { operator, ty, .. } => Ok(format!(
                "{} {}",
                operator.as_str(),
                self.render_type(ty, references)?
            )),
            TypeNodeModel::Conditional {
                check,
                extends,
                when_true,
                when_false,
                ..
            } => Ok(format!(
                "{} extends {} ? {} : {}",
                self.render_type(check, references)?,
                self.render_type(extends, references)?,
                self.render_type(when_true, references)?,
                self.render_type(when_false, references)?
            )),
            TypeNodeModel::Infer { parameter, .. } => Ok(format!(
                "infer {}",
                self.render_type_parameter(parameter, false, references)?
            )),
            TypeNodeModel::Mapped {
                parameter,
                name_type,
                value,
                readonly,
                optional,
                ..
            } => {
                let readonly = match readonly {
                    crate::units::u086b::model::MappedModifier::Preserve => "",
                    crate::units::u086b::model::MappedModifier::Remove => "-readonly ",
                    crate::units::u086b::model::MappedModifier::Add => "readonly ",
                };
                let optional = match optional {
                    crate::units::u086b::model::MappedModifier::Preserve => "",
                    crate::units::u086b::model::MappedModifier::Remove => "-?",
                    crate::units::u086b::model::MappedModifier::Add => "?",
                };
                let constraint = parameter.constraint.as_ref().ok_or_else(|| {
                    TypeGraphRenderError(format!(
                        "mapped type parameter {} has no constraint",
                        parameter.name
                    ))
                })?;
                let parameter_text = format!(
                    "{} in {}",
                    parameter.name,
                    self.render_type(constraint, references)?
                );
                let name_type = match name_type {
                    None => String::new(),
                    Some(name_type) => format!(" as {}", self.render_type(name_type, references)?),
                };
                let value = match value {
                    None => "unknown".to_owned(),
                    Some(value) => self.render_type(value, references)?,
                };
                Ok(format!(
                    "{{ {readonly}[{parameter_text}{name_type}]{optional}: {value} }}"
                ))
            }
            TypeNodeModel::TemplateLiteral { head, spans, .. } => {
                let mut span_text = String::new();
                for span in spans {
                    span_text.push_str(&format!(
                        "${{{}}}{}",
                        self.render_type(&span.ty, references)?,
                        escape_template(&span.text)
                    ));
                }
                Ok(format!("`{}{}`", escape_template(head), span_text))
            }
            TypeNodeModel::TypeQuery {
                expression,
                arguments,
                ..
            } => {
                let arguments_text = if arguments.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.render_type(argument, references))
                            .collect::<Result<Vec<_>, _>>()?
                            .join(", ")
                    )
                };
                Ok(format!("typeof {expression}{arguments_text}"))
            }
            TypeNodeModel::ImportType {
                module,
                qualifier,
                arguments,
                typeof_modifier,
                attributes,
                ..
            } => {
                let attributes = attributes
                    .as_ref()
                    .map_or(String::new(), |value| format!(", {value}"));
                let imported = format!(
                    "import({}{}){}",
                    quote(module),
                    attributes,
                    qualifier
                        .as_ref()
                        .map_or(String::new(), |value| format!(".{value}"))
                );
                let arguments_text = if arguments.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.render_type(argument, references))
                            .collect::<Result<Vec<_>, _>>()?
                            .join(", ")
                    )
                };
                Ok(format!(
                    "{}{imported}{arguments_text}",
                    if *typeof_modifier { "typeof " } else { "" }
                ))
            }
            TypeNodeModel::Predicate {
                asserts,
                parameter,
                ty,
                ..
            } => {
                let assertion = if *asserts { "asserts " } else { "" };
                Ok(match ty {
                    None => format!("{assertion}{parameter}"),
                    Some(ty) => format!(
                        "{assertion}{parameter} is {}",
                        self.render_type(ty, references)?
                    ),
                })
            }
            TypeNodeModel::This { .. } => Ok("this".to_owned()),
        }
    }

    /// Render a callable signature without a member name.
    pub fn render_signature(
        &self,
        signature: &SignatureModel,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        Ok(format!(
            "{}: {}",
            self.render_signature_head(signature, references)?,
            self.render_type(&signature.returns, references)?
        ))
    }

    /// Render one class/interface member as a body-free declaration.
    pub fn render_member(
        &self,
        member: &MemberModel,
        source_modifiers: bool,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        if source_modifiers {
            return Ok(member.base().text.clone());
        }
        let base = member.base();
        let name = render_property_name(&base.name);
        let optional = if base.optional { "?" } else { "" };
        let readonly = if base.readonly { "readonly " } else { "" };
        let abstract_modifier = if base.abstract_modifier {
            "abstract "
        } else {
            ""
        };
        match member {
            MemberModel::Property { ty, .. } => Ok(format!(
                "{abstract_modifier}{readonly}{name}{optional}: {}",
                self.render_type(ty, references)?
            )),
            MemberModel::Method { signature, .. } => Ok(format!(
                "{abstract_modifier}{name}{optional}{}",
                self.render_signature(signature, references)?
            )),
            MemberModel::Getter { signature, .. } => Ok(format!(
                "{abstract_modifier}get {name}(){}",
                self.render_return(signature, references)?
            )),
            MemberModel::Setter { signature, .. } => Ok(format!(
                "{abstract_modifier}set {name}{}",
                self.render_signature_head(signature, references)?
            )),
            MemberModel::Call { signature, .. } => self.render_signature(signature, references),
            MemberModel::Construct { signature, .. } => Ok(format!(
                "new {}",
                self.render_signature(signature, references)?
            )),
            MemberModel::Index { signature, .. } => {
                let parameters = signature
                    .parameters
                    .iter()
                    .map(|parameter| self.render_parameter(parameter, references))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ");
                Ok(format!(
                    "{readonly}[{parameters}]: {}",
                    self.render_type(&signature.returns, references)?
                ))
            }
        }
    }

    /// Render a named declaration without JSDoc.
    pub fn render_declaration(&self, id: &str) -> Result<String, TypeGraphRenderError> {
        let declaration = self.declaration(id)?;
        let parameters = self.render_type_parameters(&declaration.type_parameters, None)?;
        if declaration.kind == TypeDeclarationKind::Enum {
            let members = declaration
                .enum_members
                .as_ref()
                .map(|members| {
                    members
                        .iter()
                        .map(|member| {
                            format!(
                                "    {}{},",
                                render_property_name(&member.name),
                                member
                                    .initializer
                                    .as_ref()
                                    .map_or(String::new(), |value| format!(" = {value}"))
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            return Ok([
                vec![format!("export enum {} {{", declaration.name)],
                members,
                vec!["}".to_owned()],
            ]
            .concat()
            .join("\n"));
        }
        if declaration.kind == TypeDeclarationKind::Alias {
            let ty = declaration
                .ty
                .as_ref()
                .ok_or_else(|| TypeGraphRenderError(format!("alias {id} has no type node")))?;
            return Ok(format!(
                "export type {}{} = {};",
                declaration.name,
                parameters,
                self.render_type(ty, None)?
            ));
        }
        let extends_types = declaration
            .extends
            .iter()
            .map(|ty| self.render_type(ty, None))
            .collect::<Result<Vec<_>, _>>()?;
        let implements_types = declaration
            .implements
            .iter()
            .map(|ty| self.render_type(ty, None))
            .collect::<Result<Vec<_>, _>>()?;
        let heritage = format!(
            "{}{}",
            if extends_types.is_empty() {
                String::new()
            } else {
                format!(" extends {}", extends_types.join(", "))
            },
            if implements_types.is_empty() {
                String::new()
            } else {
                format!(" implements {}", implements_types.join(", "))
            }
        );
        let prefix =
            if declaration.kind == TypeDeclarationKind::Class && declaration.abstract_modifier {
                "abstract "
            } else {
                ""
            };
        let members = declaration
            .members
            .iter()
            .map(|member| {
                self.render_member(member, false, None)
                    .map(|text| format!("    {text};"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok([
            vec![format!(
                "export {prefix}{} {}{parameters}{heritage} {{",
                declaration.kind.as_str(),
                declaration.name
            )],
            members,
            vec!["}".to_owned()],
        ]
        .concat()
        .join("\n"))
    }

    /// Find the transitive declaration closure referenced by members.
    pub fn declaration_closure_for_members(
        &self,
        member_ids: &[String],
    ) -> Result<Vec<&'a TypeDeclarationModel>, TypeGraphRenderError> {
        self.declaration_closure(member_ids, &[])
    }

    /// Find the transitive declaration closure referenced by type roots.
    pub fn declaration_closure_for_types(
        &self,
        type_ids: &[TypeNodeId],
    ) -> Result<Vec<&'a TypeDeclarationModel>, TypeGraphRenderError> {
        self.declaration_closure(&[], type_ids)
    }

    fn declaration_closure(
        &self,
        member_ids: &[String],
        type_ids: &[TypeNodeId],
    ) -> Result<Vec<&'a TypeDeclarationModel>, TypeGraphRenderError> {
        let mut visitor = ClosureVisitor {
            renderer: self,
            found: HashSet::new(),
            visiting: HashSet::new(),
        };
        for id in member_ids {
            let member = self.member(id)?;
            visitor.visit_member(member)?;
        }
        for id in type_ids {
            visitor.visit_node(id)?;
        }
        Ok(self
            .graph
            .declarations
            .iter()
            .filter(|declaration| visitor.found.contains(&declaration.id))
            .collect())
    }

    fn render_signature_head(
        &self,
        signature: &SignatureModel,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        let parameters = signature
            .parameters
            .iter()
            .map(|parameter| self.render_parameter(parameter, references))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        Ok(format!(
            "{}({parameters})",
            self.render_type_parameters(&signature.type_parameters, references)?
        ))
    }

    fn render_return(
        &self,
        signature: &SignatureModel,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        Ok(format!(
            ": {}",
            self.render_type(&signature.returns, references)?
        ))
    }

    fn render_parameter(
        &self,
        parameter: &ParameterModel,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        let name = match parameter.binding {
            crate::units::u086b::model::ParameterBinding::Identifier => {
                render_property_name(&parameter.name)
            }
            _ => parameter.name.clone(),
        };
        let optional = if parameter.initializer.is_none() && parameter.optional && !parameter.rest {
            "?"
        } else {
            ""
        };
        let initializer = parameter
            .initializer
            .as_ref()
            .map_or(String::new(), |value| format!(" = {value}"));
        Ok(format!(
            "{}{name}{optional}: {}{}",
            if parameter.rest { "..." } else { "" },
            self.render_type(&parameter.ty, references)?,
            initializer
        ))
    }

    fn render_type_parameters(
        &self,
        parameters: &[TypeParameterModel],
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        if parameters.is_empty() {
            return Ok(String::new());
        }
        Ok(format!(
            "<{}>",
            parameters
                .iter()
                .map(|parameter| self.render_type_parameter(parameter, true, references))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        ))
    }

    fn render_type_parameter(
        &self,
        parameter: &TypeParameterModel,
        include_default: bool,
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        let variance = match parameter.variance {
            None => "",
            Some(TypeParameterVariance::In) => "in ",
            Some(TypeParameterVariance::Out) => "out ",
            Some(TypeParameterVariance::InOut) => "in out ",
        };
        let const_modifier = if parameter.const_modifier {
            "const "
        } else {
            ""
        };
        let constraint = match &parameter.constraint {
            None => String::new(),
            Some(constraint) => format!(" extends {}", self.render_type(constraint, references)?),
        };
        let fallback = if !include_default || parameter.default.is_none() {
            String::new()
        } else {
            format!(
                " = {}",
                self.render_type(parameter.default.as_ref().expect("checked"), references)?
            )
        };
        Ok(format!(
            "{const_modifier}{variance}{}{constraint}{fallback}",
            parameter.name
        ))
    }

    fn render_object(
        &self,
        members: &[MemberModel],
        references: Option<&HashMap<SymbolId, String>>,
    ) -> Result<String, TypeGraphRenderError> {
        if members.is_empty() {
            return Ok("{}".to_owned());
        }
        let rendered = members
            .iter()
            .map(|member| {
                self.render_member(member, false, references)
                    .map(|text| format!("{text};"))
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        Ok(format!("{{ {rendered} }}"))
    }

    fn index_parameters(&mut self, parameters: &[TypeParameterModel]) {
        for parameter in parameters {
            self.parameter_names
                .insert(parameter.id.clone(), parameter.name.clone());
        }
    }
}

struct ClosureVisitor<'a, 'r> {
    renderer: &'r TypeGraphRenderer<'a>,
    found: HashSet<SymbolId>,
    visiting: HashSet<SymbolId>,
}

impl<'a, 'r> ClosureVisitor<'a, 'r> {
    fn visit_node(&mut self, id: &str) -> Result<(), TypeGraphRenderError> {
        let node = self.renderer.node(id)?;
        if let TypeNodeModel::Reference {
            target: TypeTargetModel::Declaration { symbol },
            ..
        } = node
        {
            self.visit_declaration(symbol)?;
        }
        if let TypeNodeModel::ImportType {
            target: Some(TypeTargetModel::Declaration { symbol }),
            ..
        } = node
        {
            self.visit_declaration(symbol)?;
        }
        for child in child_type_node_ids(node) {
            self.visit_node(&child)?;
        }
        for signature in node_signatures(node) {
            self.visit_signature(signature)?;
        }
        if let TypeNodeModel::Object { members, .. } = node {
            for member in members {
                self.visit_member(member)?;
            }
        }
        Ok(())
    }

    fn visit_signature(&mut self, signature: &SignatureModel) -> Result<(), TypeGraphRenderError> {
        for parameter in &signature.type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.visit_node(constraint)?;
            }
            if let Some(default) = &parameter.default {
                self.visit_node(default)?;
            }
        }
        for parameter in &signature.parameters {
            self.visit_node(&parameter.ty)?;
        }
        self.visit_node(&signature.returns)
    }

    fn visit_member(&mut self, member: &MemberModel) -> Result<(), TypeGraphRenderError> {
        match member {
            MemberModel::Property { ty, .. } => self.visit_node(ty),
            _ => self.visit_signature(
                member
                    .signature()
                    .expect("non-property members have signatures"),
            ),
        }
    }

    fn visit_declaration(&mut self, id: &str) -> Result<(), TypeGraphRenderError> {
        if self.found.contains(id) || self.visiting.contains(id) {
            return Ok(());
        }
        self.visiting.insert(id.to_owned());
        let declaration = self.renderer.declaration(id)?;
        for parameter in &declaration.type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.visit_node(constraint)?;
            }
            if let Some(default) = &parameter.default {
                self.visit_node(default)?;
            }
        }
        for ty in declaration
            .extends
            .iter()
            .chain(declaration.implements.iter())
        {
            self.visit_node(ty)?;
        }
        if let Some(ty) = &declaration.ty {
            self.visit_node(ty)?;
        }
        for member in &declaration.members {
            self.visit_member(member)?;
        }
        self.visiting.remove(id);
        self.found.insert(id.to_owned());
        Ok(())
    }
}

pub fn node_signatures(node: &TypeNodeModel) -> Vec<&SignatureModel> {
    match node {
        TypeNodeModel::Function { signature, .. }
        | TypeNodeModel::Constructor { signature, .. } => {
            vec![signature]
        }
        _ => Vec::new(),
    }
}

pub fn needs_array_parentheses(node: &TypeNodeModel) -> bool {
    matches!(
        node,
        TypeNodeModel::Union { .. }
            | TypeNodeModel::Intersection { .. }
            | TypeNodeModel::Function { .. }
            | TypeNodeModel::Constructor { .. }
            | TypeNodeModel::Conditional { .. }
    )
}

pub fn render_property_name(name: &str) -> String {
    if name.starts_with('[') && name.ends_with(']') {
        return name.to_owned();
    }
    if is_identifier_or_decimal(name) {
        return name.to_owned();
    }
    quote(name)
}

fn is_identifier_or_decimal(name: &str) -> bool {
    if !name.is_empty() && name.chars().all(|character| character.is_ascii_digit()) {
        return true;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first == '$' || first == '_' || first.is_ascii_alphabetic()) {
        return false;
    }
    chars.all(|character| character == '$' || character == '_' || character.is_ascii_alphanumeric())
}

pub fn quote(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('\n', "\\n");
    format!("'{escaped}'")
}

fn escape_template(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
}
