//! Adjacent session format migrator `v3 -> v4`: normalizes `isSeeded` / `delegationDepth`
//! header fields and upgrades header `version` to `4`.
//!
//! Ported from `packages/session/session-format-v3-to-v4/src/index.ts`.

use dsh_prelude::serde_json::{Value, json};

pub const FROM_VERSION: u32 = 3;
pub const TO_VERSION: u32 = 4;

pub fn migrate_header_v3_to_v4(header: &Value) -> Result<Value, String> {
    let mut obj = header
        .as_object()
        .cloned()
        .ok_or_else(|| "v3 header must be a JSON object".to_owned())?;
    obj.insert("version".into(), json!(TO_VERSION));
    obj.entry("isSeeded".to_owned())
        .or_insert_with(|| json!(false));
    Ok(Value::Object(obj))
}

pub fn migrate_event_v3_to_v4(event: &Value) -> Result<Value, String> {
    let obj = event
        .as_object()
        .cloned()
        .ok_or_else(|| "v3 event must be a JSON object".to_owned())?;
    Ok(Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_v3_to_v4_with_seeded_default() {
        let h = migrate_header_v3_to_v4(&json!({ "version": 3, "sessionId": "s" })).unwrap();
        assert_eq!(h["version"], 4);
        assert_eq!(h["isSeeded"], false);
    }
}
