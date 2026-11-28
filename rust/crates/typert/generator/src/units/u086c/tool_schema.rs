//! Lossless projection into the harness tool-schema subset.

use std::collections::HashSet;
use std::fmt;

use serde_json::{Map, Value, json};

use super::renderer::{TypeGraphRenderError, TypeGraphRenderer};
use crate::units::u086b::model::{
    ComputedMemberKey, KeywordTypeName, LiteralValue, MemberModel, MemberVisibility, TypeNodeId,
    TypeTargetModel,
};

/// A resolved codec whose type the tool-schema subset cannot represent without weakening constraints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSchemaError(pub String);

impl fmt::Display for ToolSchemaError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for ToolSchemaError {}

impl From<TypeGraphRenderError> for ToolSchemaError {
    fn from(error: TypeGraphRenderError) -> Self {
        Self(error.to_string())
    }
}

fn fail<T>(subject: impl Into<String>) -> Result<T, ToolSchemaError> {
    Err(ToolSchemaError(format!(
        "typert tool schema: {}",
        subject.into()
    )))
}

/// Project one resolved type into the harness tool-schema subset.
pub fn project_tool_schema(
    renderer: &TypeGraphRenderer<'_>,
    ty: &TypeNodeId,
    closed_objects: bool,
    optional: bool,
) -> Result<Value, ToolSchemaError> {
    let mut projector = ToolSchemaProjector {
        renderer,
        closed_objects,
        active: HashSet::new(),
    };
    projector.project(ty, optional)
}

struct ToolSchemaProjector<'a, 'r> {
    renderer: &'r TypeGraphRenderer<'a>,
    closed_objects: bool,
    active: HashSet<TypeNodeId>,
}

impl ToolSchemaProjector<'_, '_> {
    fn project(&mut self, id: &str, optional: bool) -> Result<Value, ToolSchemaError> {
        let node = self.renderer.node(id)?;
        if node.json() {
            return Ok(json!({}));
        }
        if self.active.contains(id) {
            return fail("recursive selected type requires a supported JSON value declaration");
        }
        self.active.insert(id.to_owned());
        let result = self.project_node(node, optional);
        self.active.remove(id);
        result
    }

    fn project_node(
        &mut self,
        node: &crate::units::u086b::model::TypeNodeModel,
        optional: bool,
    ) -> Result<Value, ToolSchemaError> {
        use crate::units::u086b::model::TypeNodeModel as N;
        match node {
            N::Keyword { name, .. } => match name {
                KeywordTypeName::String | KeywordTypeName::Number | KeywordTypeName::Boolean => {
                    Ok(json!({ "type": name.as_str() }))
                }
                _ => fail(format!("unsupported {} value", name.as_str())),
            },
            N::Literal { value, .. } => match value {
                LiteralValue::BigInt(_) => fail("bigint is not JSON"),
                LiteralValue::String(value) => Ok(json!({ "type": "string", "const": value })),
                LiteralValue::Number(value) => Ok(json!({ "type": "number", "const": value })),
                LiteralValue::Boolean(value) => Ok(json!({ "type": "boolean", "const": value })),
                LiteralValue::Null => Ok(json!({ "type": "null", "const": Value::Null })),
            },
            N::Parenthesized { ty, .. } => self.project(ty, optional),
            N::Array { element, .. } => {
                Ok(json!({ "type": "array", "items": self.project(element, false)? }))
            }
            N::Object { members, .. } => self.object(members),
            N::Reference {
                name,
                target,
                arguments,
                ..
            } => {
                let TypeTargetModel::Declaration { symbol } = target else {
                    return fail(format!("unsupported selected reference {name}"));
                };
                if !arguments.is_empty() {
                    return fail(format!("unsupported selected reference {name}"));
                }
                let declaration = self.renderer.declaration(symbol)?;
                let mut schema = if declaration.kind
                    == crate::units::u086b::model::TypeDeclarationKind::Alias
                    && declaration.ty.is_some()
                {
                    self.project(declaration.ty.as_ref().expect("checked"), optional)?
                } else {
                    self.object(&declaration.members)?
                };
                if !declaration.extends.is_empty() {
                    return fail("unresolved inherited selected type");
                }
                if let Some(description) = &declaration.documentation.description {
                    object_mut(&mut schema)
                        .insert("description".to_owned(), Value::String(description.clone()));
                }
                Ok(schema)
            }
            N::Union { types, .. } => {
                let mut branches = Vec::new();
                for item in types {
                    let branch = self.renderer.node(item)?;
                    let omit = optional
                        && matches!(
                            branch,
                            N::Keyword {
                                name: KeywordTypeName::Undefined,
                                ..
                            }
                        );
                    if !omit {
                        branches.push(self.project(item, false)?);
                    }
                }
                self.union(branches)
            }
            other => fail(format!("unsupported selected {} type", other.kind())),
        }
    }

    fn object(&mut self, members: &[MemberModel]) -> Result<Value, ToolSchemaError> {
        let mut properties = Map::new();
        let mut required = Vec::new();
        let mut indexed = false;
        for member in members {
            let base = member.base();
            if base.static_modifier
                || base.visibility != MemberVisibility::Public
                || base.computed == Some(ComputedMemberKey::Symbol)
            {
                continue;
            }
            if let MemberModel::Index { signature, .. } = member {
                let Some(key) = signature.parameters.first() else {
                    return fail(
                        "selected dictionaries require string keys and unconstrained JSON values",
                    );
                };
                let key_schema = self.project(&key.ty, false)?;
                let value_schema = self.project(&signature.returns, false)?;
                if key_schema.get("type").and_then(Value::as_str) != Some("string")
                    || value_schema.as_object().map_or(0, Map::len) != 0
                {
                    return fail(
                        "selected dictionaries require string keys and unconstrained JSON values",
                    );
                }
                indexed = true;
                continue;
            }
            let MemberModel::Property { ty, .. } = member else {
                return fail(format!("unsupported member {}", base.name));
            };
            if base.computed == Some(ComputedMemberKey::Dynamic) {
                return fail(format!("unsupported member {}", base.name));
            }
            let name = base.json_name.clone().unwrap_or_else(|| base.name.clone());
            let mut schema = self.project(ty, base.optional)?;
            if let Some(description) = &base.documentation.description {
                object_mut(&mut schema)
                    .insert("description".to_owned(), Value::String(description.clone()));
            }
            properties.insert(name.clone(), schema);
            if !base.optional {
                required.push(Value::String(name));
            }
        }
        Ok(json!({
            "type": "object",
            "properties": Value::Object(properties),
            "required": Value::Array(required),
            "additionalProperties": indexed || !self.closed_objects,
        }))
    }

    fn union(&mut self, input: Vec<Value>) -> Result<Value, ToolSchemaError> {
        if input
            .iter()
            .any(|branch| branch.as_object().map_or(0, Map::len) == 0)
        {
            return Ok(json!({}));
        }
        let mut branches: Vec<Value> = Vec::new();
        for branch in input {
            let branch_type = branch
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let scalar = branch_type
                .as_deref()
                .is_some_and(|ty| ty != "object" && ty != "array");
            let previous_index = if scalar {
                branches.iter().position(|candidate| {
                    candidate.get("type").and_then(Value::as_str) == branch_type.as_deref()
                })
            } else {
                None
            };
            let Some(index) = previous_index else {
                branches.push(branch);
                continue;
            };
            let values = literals(&branches[index]);
            let next = literals(&branch);
            let previous_object = object_mut(&mut branches[index]);
            if values.is_none() || next.is_none() {
                previous_object.remove("const");
                previous_object.remove("enum");
            } else {
                let mut merged = values.expect("checked");
                for value in next.expect("checked") {
                    if !merged.contains(&value) {
                        merged.push(value);
                    }
                }
                previous_object.remove("const");
                previous_object.insert("enum".to_owned(), Value::Array(merged));
            }
            // `branch` is intentionally consumed by the merge, matching the
            // TypeScript implementation's scalar-literal compaction.
        }
        if branches.len() == 1 {
            return Ok(branches.remove(0));
        }
        if branches.is_empty() {
            return fail("empty selected union");
        }
        for (index, left) in branches.iter().enumerate() {
            for right in &branches[index + 1..] {
                if !disjoint(left, right) {
                    return fail(
                        "selected union branches overlap or have no required discriminator",
                    );
                }
            }
        }
        Ok(json!({ "oneOf": branches }))
    }
}

fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    value.as_object_mut().expect("schema values are objects")
}

fn literals(schema: &Value) -> Option<Vec<Value>> {
    let object = schema.as_object()?;
    if let Some(value) = object.get("const") {
        return Some(vec![value.clone()]);
    }
    object.get("enum").and_then(Value::as_array).cloned()
}

fn disjoint(left: &Value, right: &Value) -> bool {
    if let Some(branches) = left.get("oneOf").and_then(Value::as_array) {
        return branches.iter().all(|branch| disjoint(branch, right));
    }
    if let Some(branches) = right.get("oneOf").and_then(Value::as_array) {
        return branches.iter().all(|branch| disjoint(left, branch));
    }
    let left_type = left.get("type").and_then(Value::as_str);
    let right_type = right.get("type").and_then(Value::as_str);
    if left_type != right_type {
        return left_type.is_some() && right_type.is_some();
    }
    if left_type != Some("object") || right_type != Some("object") {
        return false;
    }
    let empty = Vec::new();
    let left_required = left
        .get("required")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    left_required.iter().any(|name_value| {
        let Some(name) = name_value.as_str() else {
            return false;
        };
        let right_required = right.get("required").and_then(Value::as_array);
        if !right_required.is_some_and(|required| {
            required
                .iter()
                .any(|candidate| candidate.as_str() == Some(name))
        }) {
            return false;
        }
        let a = left
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|properties| properties.get(name));
        let b = right
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|properties| properties.get(name));
        let (Some(a), Some(b)) = (a, b) else {
            return false;
        };
        let (Some(first), Some(second)) = (literals(a), literals(b)) else {
            return false;
        };
        first.iter().all(|value| !second.contains(value))
    })
}
