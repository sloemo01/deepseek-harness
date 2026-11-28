//! Declarative preset configuration and entry-list validation.

use dsh_prelude::serde_json::Value;

/// Identity, display fields, and child Cordis plugins of one preset.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetDefinition {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub order: Option<f64>,
    pub plugins: Vec<Value>,
}

/// Validate a parsed Cordis entry list, including nested groups.
///
/// Diagnostics intentionally use the exact oracle wording because they are
/// surfaced in preset activation failures and user-authored YAML editing.
pub fn entry_list_problem(rows: &Value, at: &str) -> Option<String> {
    let Some(items) = rows.as_array() else {
        return Some(if at.is_empty() {
            "the composition must be a top-level list of plugin rows".to_owned()
        } else {
            format!("group {at} must hold a list of plugin rows")
        });
    };
    for (index, row) in items.iter().enumerate() {
        let label = if at.is_empty() {
            format!("row {}", index + 1)
        } else {
            format!("{at} row {}", index + 1)
        };
        if !row.is_object() {
            return Some(format!(
                "{label} is not a plugin row (expected a map with a \"name\")"
            ));
        }
        let name = row.get("name");
        if name.and_then(Value::as_str).is_none_or(str::is_empty) {
            return Some(format!(
                "{label} names no plugin (a \"name\" string is required)"
            ));
        }
        if row.get("group").and_then(Value::as_bool) == Some(true) {
            let nested = row.get("config").cloned().unwrap_or(Value::Null);
            if let Some(problem) = entry_list_problem(&nested, &label) {
                return Some(problem);
            }
        }
    }
    None
}

/// Validate the preset envelope without interpreting child plugin config.
pub fn validate_definition(value: &Value) -> Result<PresetDefinition, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "preset definition must be an object".to_owned())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "preset definition requires string field `id`".to_owned())?
        .to_owned();
    let plugins = object
        .get("plugins")
        .cloned()
        .ok_or_else(|| "preset definition requires field `plugins`".to_owned())?;
    if !plugins.is_array() {
        return Err("preset definition field `plugins` must be a list".to_owned());
    }
    let optional_string = |name: &str| -> Result<Option<String>, String> {
        match object.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            _ => Err(format!("preset definition field `{name}` must be a string")),
        }
    };
    let order = match object.get("order") {
        None | Some(Value::Null) => None,
        Some(value) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| "preset definition field `order` must be a number".to_owned())?,
    };
    Ok(PresetDefinition {
        id,
        name: optional_string("name")?,
        description: optional_string("description")?,
        order,
        plugins: plugins.as_array().cloned().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn nested_group_problem_names_path() {
        let rows = json!([{"name":"group","group":true,"config":[{"name":""}]}]);
        assert_eq!(
            entry_list_problem(&rows, ""),
            Some("row 1 row 1 names no plugin (a \"name\" string is required)".into())
        );
    }

    #[test]
    fn top_level_must_be_list() {
        assert_eq!(
            entry_list_problem(&json!({}), ""),
            Some("the composition must be a top-level list of plugin rows".into())
        );
    }
}
