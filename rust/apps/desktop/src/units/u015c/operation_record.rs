//! Whitelisted plugin operation diagnostic records shared by journal readers and host IPC.
//!
//! This is a narrow local projection of `packages/boot/plugin-manager/src/diagnostic.ts`. It is
//! deliberately owned by this desktop unit until the plugin-manager Rust lane lands; the wire
//! representation and rejection rules are the contract.

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::Value,
    uuid::Uuid,
};

const MAX_SAFE_INTEGER: u64 = (1u64 << 53) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum PluginChangeReason {
    Plugin,
    Bundle,
    Install,
    Remove,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum PluginChangeStage {
    Install,
    Enable,
    Remove,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum PluginChangeApplication {
    Applied,
    RestartRequired,
    Overridden,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum PluginManagementErrorCode {
    ManagementRequired,
    Unaddressable,
    UnknownPlugin,
    InvalidSpec,
    AlreadyInstalled,
    AmbiguousInstall,
    NotBundle,
    NotRemovable,
    StopProfile,
    BundleInUse,
    StaleApproval,
    IncompatibleVersion,
    UnsupportedPlatform,
    UnexpectedPackage,
    OperationError,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum PluginRestartReason {
    NoHmr,
    PackageMoved,
    HostModule,
    UnmanagedPlugin,
    ModuleComparison,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct PluginOperationFields {
    pub id: Uuid,
    pub time: String,
    pub reason: PluginChangeReason,
    pub target: Option<String>,
    pub stage: PluginChangeStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "phase", rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum PluginOperation {
    Started {
        #[serde(flatten)]
        fields: PluginOperationFields,
    },
    Unknown {
        #[serde(flatten)]
        fields: PluginOperationFields,
    },
    Settled {
        #[serde(flatten)]
        fields: PluginOperationFields,
        application: PluginChangeApplication,
        changed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_code: Option<PluginManagementErrorCode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        restart_reason: Option<PluginRestartReason>,
    },
}

impl<'de> Deserialize<'de> for PluginOperation {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        use dsh_prelude::serde::de::Error;
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| D::Error::custom("invalid operation"))?;
        let phase = object
            .get("phase")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("invalid operation phase"))?;
        let fields: PluginOperationFields = dsh_prelude::serde_json::from_value(value.clone())
            .map_err(|error| D::Error::custom(error.to_string()))?;
        fn decode<T: for<'de> Deserialize<'de>, E: Error>(
            object: &dsh_prelude::serde_json::Map<String, Value>,
            name: &str,
        ) -> Result<T, E> {
            dsh_prelude::serde_json::from_value(object.get(name).cloned().unwrap_or(Value::Null))
                .map_err(|error| E::custom(error.to_string()))
        }
        match phase {
            "started" => Ok(Self::Started { fields }),
            "unknown" => Ok(Self::Unknown { fields }),
            "settled" => Ok(Self::Settled {
                fields,
                application: decode(object, "application")?,
                changed: decode(object, "changed")?,
                error_code: decode(object, "errorCode")?,
                restart_reason: decode(object, "restartReason")?,
            }),
            _ => Err(D::Error::custom("invalid operation phase")),
        }
    }
}

impl PluginOperation {
    pub fn fields(&self) -> &PluginOperationFields {
        match self {
            Self::Started { fields } | Self::Unknown { fields } | Self::Settled { fields, .. } => {
                fields
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct PluginOperationRecord {
    pub run_id: Uuid,
    pub operation: PluginOperation,
    pub transport_dropped: u64,
}

fn valid_iso_datetime(value: &str) -> bool {
    dsh_prelude::chrono::DateTime::parse_from_rfc3339(value).is_ok()
}

fn bounded(value: &Option<String>, max: usize) -> bool {
    value
        .as_ref()
        .is_none_or(|value| value.chars().count() <= max)
}

fn valid_fields(fields: &PluginOperationFields) -> bool {
    valid_iso_datetime(&fields.time)
        && bounded(&fields.target, 256)
        && bounded(&fields.version, 128)
}

fn validate(record: PluginOperationRecord) -> Option<PluginOperationRecord> {
    if record.transport_dropped > MAX_SAFE_INTEGER || !valid_fields(record.operation.fields()) {
        return None;
    }
    Some(record)
}

/// Validate transport/file data and discard fields outside the diagnostic whitelist.
///
/// Serde performs the structural whitelisting; explicit validation below implements the zod
/// constraints that serde cannot express (RFC datetime, string bounds, safe integer).
pub fn parse_plugin_operation_record(value: &Value) -> Option<PluginOperationRecord> {
    let record =
        dsh_prelude::serde_json::from_value::<PluginOperationRecord>(value.clone()).ok()?;
    validate(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn value() -> Value {
        json!({
            "runId": "123e4567-e89b-42d3-a456-426614174000",
            "operation": {
                "phase": "settled",
                "id": "123e4567-e89b-42d3-a456-426614174001",
                "time": "2026-09-22T10:30:00.123Z",
                "reason": "install",
                "target": null,
                "stage": "install",
                "application": "applied",
                "changed": true,
                "extra": "discarded"
            },
            "transportDropped": 0,
            "extra": "discarded"
        })
    }

    #[test]
    fn accepts_whitelisted_valid_records() {
        let record = parse_plugin_operation_record(&value()).unwrap();
        assert!(matches!(
            record.operation,
            PluginOperation::Settled { changed: true, .. }
        ));
    }

    #[test]
    fn rejects_oversized_or_malformed_records() {
        let mut malformed = value();
        malformed["transportDropped"] = json!(-1);
        assert!(parse_plugin_operation_record(&malformed).is_none());
        let mut long = value();
        long["operation"]["target"] = json!("x".repeat(257));
        assert!(parse_plugin_operation_record(&long).is_none());
    }
}
