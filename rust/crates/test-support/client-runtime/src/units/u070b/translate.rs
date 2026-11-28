//! Locale lookup test double over ordered plain dictionaries.

use std::collections::HashMap;

use serde_json::Value;

/// JavaScript's `String(value)` conversion for JSON-representable values.
fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                other => js_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Interpolate `{name}` placeholders exactly as the LocaleRuntime test double
/// does: ASCII `\w+` names only, unknown names remain unchanged.
pub fn interpolate_template(template: &str, params: &HashMap<String, Value>) -> String {
    let mut output = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'{' {
            let ch = template[index..]
                .chars()
                .next()
                .expect("byte index is a char boundary");
            output.push(ch);
            index += ch.len_utf8();
            continue;
        }
        let mut end = index + 1;
        while end < bytes.len() && is_word_byte(bytes[end]) {
            end += 1;
        }
        if end > index + 1 && end < bytes.len() && bytes[end] == b'}' {
            let name = &template[index + 1..end];
            if let Some(value) = params.get(name) {
                output.push_str(&js_string(value));
            } else {
                output.push_str(&template[index..=end]);
            }
            index = end + 1;
        } else {
            output.push('{');
            index += 1;
        }
    }
    output
}

/// Resolve through dictionaries in order, falling back to the key, then apply
/// `{name}` template interpolation when parameters are supplied.
pub fn translate_with_dicts(
    dicts: &[HashMap<String, String>],
    key: &str,
    params: Option<&HashMap<String, Value>>,
) -> String {
    let template = dicts
        .iter()
        .find_map(|dict| dict.get(key))
        .map_or(key, String::as_str);
    match params {
        None => template.to_string(),
        Some(params) => interpolate_template(template, params),
    }
}

/// Cloneable translate stub equivalent to the function returned by
/// `makeTranslate` in the TypeScript oracle.
#[derive(Clone)]
pub struct Translate {
    dicts: Vec<HashMap<String, String>>,
}

impl Translate {
    pub fn translate(&self, key: &str, params: Option<&HashMap<String, Value>>) -> String {
        translate_with_dicts(&self.dicts, key, params)
    }
}

/// Build a translate stub resolving through `dicts` in order.
pub fn make_translate(dicts: Vec<HashMap<String, String>>) -> Translate {
    Translate { dicts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dictionaries_resolve_in_order_and_interpolate() {
        let mut namespace = HashMap::new();
        namespace.insert("hello".to_string(), "你好 {name}".to_string());
        namespace.insert("shared".to_string(), "namespace".to_string());
        let mut common = HashMap::new();
        common.insert("shared".to_string(), "common".to_string());
        let translate = make_translate(vec![namespace, common]);
        let params = HashMap::from([("name".to_string(), json!("世界"))]);
        assert_eq!(translate.translate("hello", Some(&params)), "你好 世界");
        assert_eq!(translate.translate("shared", None), "namespace");
        assert_eq!(translate.translate("missing", None), "missing");
        assert_eq!(translate.translate("hello", None), "你好 {name}");
    }
}
