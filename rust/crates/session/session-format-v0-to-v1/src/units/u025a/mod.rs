//! Adjacent session format migrator `v0 -> v1`: assigns contiguous 0-based `seq` numbers
//! and upgrades header `version` to `1`.
//!
//! Ported from `packages/session/session-format-v0-to-v1/src/index.ts`.

use dsh_prelude::serde_json::{Map, Value, json};

pub const FROM_VERSION: u32 = 0;
pub const TO_VERSION: u32 = 1;

pub fn migrate_header_v0_to_v1(header: &Value) -> Result<Value, String> {
    let mut obj = header
        .as_object()
        .cloned()
        .ok_or_else(|| "v0 header must be a JSON object".to_owned())?;
    obj.insert("version".into(), json!(TO_VERSION));
    Ok(Value::Object(obj))
}

pub fn migrate_event_v0_to_v1(event: &Value, index: u64) -> Result<Value, String> {
    let mut obj = event
        .as_object()
        .cloned()
        .ok_or_else(|| "v0 event must be a JSON object".to_owned())?;
    obj.insert("seq".into(), json!(index));
    if !obj.contains_key("data") {
        obj.insert("data".into(), Value::Object(Map::new()));
    }
    Ok(Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_v0_header_and_assigns_seq() {
        let h = migrate_header_v0_to_v1(&json!({ "version": 0, "sessionId": "s" })).unwrap();
        assert_eq!(h["version"], 1);
        let e = migrate_event_v0_to_v1(&json!({ "type": "turn/start", "time": 1 }), 3).unwrap();
        assert_eq!(e["seq"], 3);
    }
}
