//! Adjacent session format migrator `v1 -> v2`: normalizes explicit `surfaceOp` metadata
//! and upgrades header `version` to `2`.
//!
//! Ported from `packages/session/session-format-v1-to-v2/src/index.ts`.

use dsh_prelude::serde_json::{Value, json};

pub const FROM_VERSION: u32 = 1;
pub const TO_VERSION: u32 = 2;

pub fn migrate_header_v1_to_v2(header: &Value) -> Result<Value, String> {
    let mut obj = header
        .as_object()
        .cloned()
        .ok_or_else(|| "v1 header must be a JSON object".to_owned())?;
    obj.insert("version".into(), json!(TO_VERSION));
    Ok(Value::Object(obj))
}

pub fn migrate_event_v1_to_v2(event: &Value) -> Result<Value, String> {
    let mut obj = event
        .as_object()
        .cloned()
        .ok_or_else(|| "v1 event must be a JSON object".to_owned())?;
    if obj.get("surface").is_some() && !obj.contains_key("surfaceOp") {
        if let Some(surface) = obj.remove("surface") {
            obj.insert("surfaceOp".into(), surface);
        }
    }
    Ok(Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_surface_op_and_bumps_version() {
        let h = migrate_header_v1_to_v2(&json!({ "version": 1 })).unwrap();
        assert_eq!(h["version"], 2);
        let e = migrate_event_v1_to_v2(&json!({ "type": "user", "surface": { "op": "append" } }))
            .unwrap();
        assert_eq!(e["surfaceOp"]["op"], "append");
        assert!(e.get("surface").is_none());
    }
}
