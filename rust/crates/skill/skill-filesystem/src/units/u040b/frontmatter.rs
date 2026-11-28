//! YAML frontmatter parsing and validation for local Markdown skills.

use std::collections::HashMap;

use dsh_prelude::serde_json::{Map, Number, Value};
use dsh_prelude::yaml_rust2::{Yaml, YamlLoader};

use crate::units::u040b::model::{
    Result, SkillFilesystemError, SkillInvocationPolicy, is_skill_name,
};

/// Parsed frontmatter document: mapping fields plus the markdown body that follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct FrontmatterDocument {
    pub data: HashMap<String, Value>,
    pub body: String,
}

fn yaml_key_to_string(key: &Yaml) -> Option<String> {
    match key {
        Yaml::String(value) => Some(value.clone()),
        Yaml::Boolean(value) => Some(value.to_string()),
        Yaml::Integer(value) => Some(value.to_string()),
        Yaml::Real(value) => Some(value.clone()),
        _ => None,
    }
}

fn yaml_to_json(value: &Yaml) -> std::result::Result<Value, String> {
    match value {
        Yaml::Null | Yaml::BadValue => Ok(Value::Null),
        Yaml::Boolean(value) => Ok(Value::Bool(*value)),
        Yaml::Integer(value) => Ok(Value::Number(Number::from(*value))),
        Yaml::Real(value) => {
            let number = value
                .parse::<f64>()
                .map_err(|error| format!("invalid YAML number: {error}"))?;
            Number::from_f64(number)
                .map(Value::Number)
                .ok_or_else(|| "invalid YAML number".to_owned())
        }
        Yaml::String(value) => Ok(Value::String(value.clone())),
        Yaml::Array(values) => values
            .iter()
            .map(yaml_to_json)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map(Value::Array),
        Yaml::Hash(hash) => {
            let mut object = Map::new();
            for (key, value) in hash {
                let Some(key) = yaml_key_to_string(key) else {
                    return Err("YAML mapping keys must be scalar".to_owned());
                };
                object.insert(key, yaml_to_json(value)?);
            }
            Ok(Value::Object(object))
        }
        Yaml::Alias(_) => Err("YAML aliases are unsupported in skill frontmatter".to_owned()),
    }
}

/// Locate the exact closing `---` line using the TypeScript scanner's line semantics.
pub fn find_closing_frontmatter(raw: &str, start: usize) -> Option<(usize, usize)> {
    let mut line_start = start;
    while line_start <= raw.len() {
        let remainder = &raw[line_start..];
        let next_newline = remainder.find('\n').map(|index| line_start + index);
        let line_end = next_newline.unwrap_or(raw.len());
        let mut line = &raw[line_start..line_end];
        line = line.strip_suffix('\r').unwrap_or(line);
        if line == "---" {
            return Some((
                line_start,
                next_newline.map(|index| index + 1).unwrap_or(raw.len()),
            ));
        }
        if next_newline.is_none() {
            return None;
        }
        line_start = next_newline.expect("checked above") + 1;
    }
    None
}

/// Parse a `---` YAML frontmatter block. `Ok(None)` means no usable object frontmatter;
/// `Err` means the delimited YAML document itself is invalid.
pub fn parse_frontmatter(raw: &str) -> std::result::Result<Option<FrontmatterDocument>, String> {
    let Some(first_line_end) = raw.find('\n') else {
        return Ok(None);
    };
    let mut first_line = &raw[..first_line_end];
    first_line = first_line.strip_suffix('\r').unwrap_or(first_line);
    if first_line != "---" {
        return Ok(None);
    }
    let start = first_line_end + 1;
    let Some((closing_start, body_start)) = find_closing_frontmatter(raw, start) else {
        return Ok(None);
    };
    let yaml = &raw[start..closing_start];
    let documents = YamlLoader::load_from_str(yaml).map_err(|error| error.to_string())?;
    if documents.len() != 1 {
        return Ok(None);
    }
    let Yaml::Hash(hash) = &documents[0] else {
        return Ok(None);
    };
    let mut data = HashMap::new();
    for (key, value) in hash {
        let Some(key) = yaml_key_to_string(key) else {
            return Ok(None);
        };
        data.insert(key, yaml_to_json(value)?);
    }
    Ok(Some(FrontmatterDocument {
        data,
        body: raw[body_start..].to_owned(),
    }))
}

pub fn string_field(data: &HashMap<String, Value>, key: &str) -> Option<String> {
    match data.get(key) {
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        _ => None,
    }
}

pub fn optional_string(data: &HashMap<String, Value>, key: &str) -> Option<String> {
    string_field(data, key)
}

pub fn reject_legacy_invocation_key(
    data: &HashMap<String, Value>,
    legacy: &str,
    canonical: &str,
) -> Result<()> {
    if data.contains_key(legacy) {
        return Err(SkillFilesystemError::new(format!(
            "frontmatter field \"{legacy}\" is unsupported; use \"{canonical}\""
        )));
    }
    Ok(())
}

/// Parse the documented YAML boolean spellings accepted by invocation frontmatter.
pub fn frontmatter_boolean(data: &HashMap<String, Value>, key: &str) -> Result<Option<bool>> {
    let Some(value) = data.get(key) else {
        return Ok(None);
    };
    let parsed = match value {
        Value::Bool(value) => Some(*value),
        Value::Number(number) if number.as_i64() == Some(1) || number.as_u64() == Some(1) => {
            Some(true)
        }
        Value::Number(number) if number.as_i64() == Some(0) || number.as_u64() == Some(0) => {
            Some(false)
        }
        Value::String(value) if value == "1" => Some(true),
        Value::String(value) if value == "0" => Some(false),
        Value::String(value) => match value.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" => Some(true),
            "false" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    };
    parsed.map(Some).ok_or_else(|| {
        SkillFilesystemError::new(format!("frontmatter field \"{key}\" must be a boolean"))
    })
}

/// Parse invocation controls, rejecting legacy camelCase frontmatter keys loudly.
pub fn parse_invocation_policy(data: &HashMap<String, Value>) -> Result<SkillInvocationPolicy> {
    reject_legacy_invocation_key(data, "disableModelInvocation", "disable-model-invocation")?;
    reject_legacy_invocation_key(data, "modelInvocable", "disable-model-invocation")?;
    reject_legacy_invocation_key(data, "userInvocable", "user-invocable")?;
    let disable_model_invocation = frontmatter_boolean(data, "disable-model-invocation")?;
    let user_invocable = frontmatter_boolean(data, "user-invocable")?;
    Ok(SkillInvocationPolicy {
        model_invocable: disable_model_invocation != Some(true),
        user_invocable: user_invocable != Some(false),
    })
}

/// Metadata is exposed only when frontmatter carries a mapping object.
pub fn optional_metadata(data: &HashMap<String, Value>) -> Option<HashMap<String, Value>> {
    let Some(Value::Object(object)) = data.get("metadata") else {
        return None;
    };
    Some(
        object
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// Validate required skill identity fields and invocation controls.
pub fn validate_frontmatter_skill(
    data: &HashMap<String, Value>,
) -> std::result::Result<(String, String, SkillInvocationPolicy), SkillFilesystemError> {
    let name = string_field(data, "name");
    let description = string_field(data, "description");
    let (Some(name), Some(description)) = (name, description) else {
        return Err(SkillFilesystemError::new(
            "frontmatter requires name and description",
        ));
    };
    if !is_skill_name(&name) {
        return Err(SkillFilesystemError::new(format!(
            "invalid skill name \"{name}\""
        )));
    }
    let invocation = parse_invocation_policy(data)?;
    Ok((name, description, invocation))
}
