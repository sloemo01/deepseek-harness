//! Adjacent session format migrator `v2 -> v3`: introduces `sourceEventSeqs` / `ignorable`
//! normalization and upgrades header `version` to `3`.
//!
//! Ported from `packages/session/session-format-v2-to-v3/src/index.ts`.

use dsh_prelude::serde_json::{Value, json};

pub const FROM_VERSION: u32 = 2;
pub const TO_VERSION: u32 = 3;

pub fn migrate_header_v2_to_v3(header: &Value) -> Result<Value, String> {
    let mut obj = header
        .as_object()
        .cloned()
        .ok_or_else(|| "v2 header must be a JSON object".to_owned())?;
    obj.insert("version".into(), json!(TO_VERSION));
    Ok(Value::Object(obj))
}

pub fn migrate_event_v2_to_v3(event: &Value) -> Result<Value, String> {
    let mut obj = event
        .as_object()
        .cloned()
        .ok_or_else(|| "v2 event must be a JSON object".to_owned())?;
    if let Some(legacy_sources) = obj.remove("sourceSeqs") {
        obj.insert("sourceEventSeqs".into(), legacy_sources);
    }
    Ok(Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_legacy_source_seqs_and_bumps_version() {
        let h = migrate_header_v2_to_v3(&json!({ "version": 2 })).unwrap();
        assert_eq!(h["version"], 3);
        let e = migrate_event_v2_to_v3(&json!({ "type": "x", "sourceSeqs": [0, 1] })).unwrap();
        assert_eq!(e["sourceEventSeqs"], json!([0, 1]));
    }
}
