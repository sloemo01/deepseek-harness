//! Whitelisted operation records for diagnostics.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginOperationRecord {
    pub run_id: String,
    pub operation: Value,
    pub transport_dropped: u64,
}

fn uuid(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        let parts: Vec<&str> = text.split('-').collect();
        parts.len() == 5
            && parts[0].len() == 8
            && parts[1].len() == 4
            && parts[2].len() == 4
            && parts[3].len() == 4
            && parts[4].len() == 12
            && text.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
    })
}

/// Validate transport/file data and discard malformed, oversized, or unsupported records.
pub fn parse_plugin_operation_record(value: &Value) -> Option<PluginOperationRecord> {
    let object = value.as_object()?;
    if !uuid(object.get("runId")?) {
        return None;
    }
    let dropped = object.get("transportDropped")?.as_u64()?;
    if dropped > 9_007_199_254_740_991 {
        return None;
    }
    let operation = object.get("operation")?.as_object()?;
    if !uuid(operation.get("id")?) {
        return None;
    }
    let time = operation.get("time")?.as_str()?;
    if !time.contains('T') {
        return None;
    }
    let reason = operation.get("reason")?.as_str()?;
    if !matches!(reason, "plugin" | "bundle" | "install" | "remove") {
        return None;
    }
    let stage = operation.get("stage")?.as_str()?;
    if !matches!(stage, "install" | "enable" | "remove") {
        return None;
    }
    if operation
        .get("target")
        .is_some_and(|target| target.as_str().is_none_or(|s| s.len() > 256))
    {
        return None;
    }
    match operation.get("phase")?.as_str()? {
        "started" | "unknown" => {}
        "settled" => {
            if !matches!(
                operation.get("application")?.as_str()?,
                "applied" | "restart-required" | "overridden" | "failed" | "cancelled"
            ) || operation.get("changed")?.as_bool().is_none()
            {
                return None;
            }
            if let Some(code) = operation.get("errorCode").and_then(Value::as_str) {
                if !matches!(
                    code,
                    "management-required"
                        | "unaddressable"
                        | "unknown-plugin"
                        | "invalid-spec"
                        | "already-installed"
                        | "ambiguous-install"
                        | "not-bundle"
                        | "not-removable"
                        | "stop-profile"
                        | "bundle-in-use"
                        | "stale-approval"
                        | "incompatible-version"
                        | "unsupported-platform"
                        | "unexpected-package"
                        | "operation-error"
                ) {
                    return None;
                }
            }
        }
        _ => return None,
    }
    Some(PluginOperationRecord {
        run_id: object.get("runId")?.as_str()?.into(),
        operation: object.get("operation")?.clone(),
        transport_dropped: dropped,
    })
}
