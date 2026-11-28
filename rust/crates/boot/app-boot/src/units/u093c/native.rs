//! Identity checks at the plugin-export and lazy-builder boundaries.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/native.ts`. The TypeScript
//! check reads the live `Symbol.for('schemastery')` marker off the plugin's
//! `Config` export. The native migration never holds live JavaScript objects:
//! the module boundary serializes graphs that already passed the marker check,
//! so the native check validates the serialized protocol shape — a string
//! `type` and an object `meta` — and rejects anything the serializer could not
//! have produced from a marked schema.

use super::types::NativeConfigSchema;
use serde_json::Value;

/// Recognize the serialized native Schemastery graph protocol without invoking
/// a validator or serialization hook.
pub fn is_native_config_schema(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object
        .get("type")
        .is_some_and(|type_| type_.as_str().is_some())
        && object.get("meta").is_some_and(Value::is_object)
}

/// Decode a serialized graph into its typed form.
pub fn decode_native_config_schema(value: &Value) -> Option<NativeConfigSchema> {
    if !is_native_config_schema(value) {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shape_requires_string_type_and_object_meta() {
        assert!(is_native_config_schema(
            &json!({"type": "string", "meta": {}})
        ));
        assert!(!is_native_config_schema(&json!({"type": "string"})));
        assert!(!is_native_config_schema(&json!({"meta": {}})));
        assert!(!is_native_config_schema(&json!({"type": 1, "meta": {}})));
        assert!(!is_native_config_schema(&Value::Null));
        assert!(!is_native_config_schema(&json!("string")));
    }
}
