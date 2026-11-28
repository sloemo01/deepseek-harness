//! Parse and validate one recorded-session snapshot manifest.
//!
//! Ported from `packages/test-support/session-snapshot/src/manifest.ts`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::{Display, Formatter};
use std::path::Path;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Number, Value};
use dsh_prelude::yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use dsh_prelude::yaml_rust2::scanner::{Marker, TScalarStyle};

/// Public `dsh` profile used to control a recorded-session scenario.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotProfile {
    Headless,
    Sdk,
    SdkMinimal,
    Acp,
    Web,
}

/// How a canonical session may be regenerated.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotRecording {
    Live,
    Authored,
}

/// Request-header ownership metadata for one composition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SnapshotHeaderManifest {
    /// Stable class name shared only by byte-identical request headers.
    #[serde(rename = "class")]
    pub class_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_schemas_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_system_prompts: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_tool_schemas: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_changes: Option<u64>,
}

/// Scenario behavior absent from the selected fixture.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SnapshotReplayManifest {
    pub override_: bool,
}

/// Host requirements for a scenario's process-level controller.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotPlatform {
    Posix,
    Pwsh,
}

/// Deployment permission preset selected before the scenario starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotPermission {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// Workspace preparation and expected-state metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotWorkspaceParent {
    OutsideTemp,
}

/// Scenario-local workspace preparation and expected-state metadata.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SnapshotWorkspaceManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<SnapshotWorkspaceParent>,
}

/// Controller input that cannot enter a session because admission rejects it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SnapshotInputAttachment {
    pub id: String,
    pub media_type: String,
    pub data: String,
}

/// Controller input bytes or rejected text that the persisted session cannot retain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SnapshotInputManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<SnapshotInputAttachment>>,
}

/// Optional reference to another scenario's canonical session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SnapshotSessionReference {
    pub source: String,
}

/// Historical format or retired capability one retained scenario permanently exercises.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotSessionFormatCoverage {
    MultiHop,
    PackedRow,
    RetryFailure,
    ShippedProfile,
    AdjacentMigration,
    RetiredTools,
}

/// Explicit historical generation retained by an owning scenario.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SnapshotSessionFormatManifest {
    pub version: u64,
    pub coverage: Vec<SnapshotSessionFormatCoverage>,
}

/// Declarative ownership metadata stored beside a recorded session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SnapshotManifest {
    pub version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    pub profile: SnapshotProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<SnapshotRecording>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<SnapshotHeaderManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<SnapshotReplayManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<SnapshotPlatform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<SnapshotPermission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<SnapshotWorkspaceManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<SnapshotInputManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SnapshotSessionReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_format: Option<SnapshotSessionFormatManifest>,
}

/// Snapshot execution modes that may read or replace committed fixture generations.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SnapshotSessionWriteMode {
    Replay,
    Record,
    Refresh,
}

/// Manifest parsing and validation failure with the TypeScript diagnostic text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotManifestError(pub String);

impl Display for SnapshotManifestError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SnapshotManifestError {}

type Result<T> = std::result::Result<T, SnapshotManifestError>;

fn err<T>(message: impl Into<String>) -> Result<T> {
    Err(SnapshotManifestError(message.into()))
}

/// Whether one run writes current-writer Session fixtures for this scenario.
pub fn writes_current_session_fixtures(
    manifest: &SnapshotManifest,
    mode: SnapshotSessionWriteMode,
) -> bool {
    mode != SnapshotSessionWriteMode::Replay
        && manifest.session.is_none()
        && manifest.session_format.is_none()
}

fn lower_kebab(value: &str) -> bool {
    !value.is_empty()
        && value.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn name<'a>(value: &'a Value, label: &str) -> Result<&'a str> {
    let Some(text) = value.as_str() else {
        return err(format!("{label} must be a lower-kebab-case name"));
    };
    if !lower_kebab(text) {
        return err(format!("{label} must be a lower-kebab-case name"));
    }
    Ok(text)
}

fn scenario_source<'a>(value: &'a Value, label: &str) -> Result<&'a str> {
    let Some(text) = value.as_str() else {
        return err(format!(
            "{label} must be a lower-kebab-case name or corpus-relative path"
        ));
    };
    if !text.split('/').all(lower_kebab) {
        return err(format!(
            "{label} must be a lower-kebab-case name or corpus-relative path"
        ));
    }
    Ok(text)
}

fn record<'a>(value: &'a Value, label: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| SnapshotManifestError(format!("{label} must be a mapping")))
}

fn exact_keys(value: &Map<String, Value>, allowed: &[&str], label: &str) -> Result<()> {
    let allowed = allowed.iter().copied().collect::<HashSet<_>>();
    let unknown = value
        .keys()
        .filter(|key| !allowed.contains(key.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>();
    if !unknown.is_empty() {
        return err(format!(
            "{label} has unknown field(s): {}",
            unknown.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

fn non_negative_integer(value: &Value) -> Option<u64> {
    let number = value.as_u64()?;
    if number <= (1u64 << 53) {
        Some(number)
    } else {
        None
    }
}

fn positive_indexes(value: &Value, label: &str) -> Result<Vec<u64>> {
    let Some(items) = value.as_array() else {
        return err(format!(
            "{label} must be an array of unique positive integers"
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    let mut seen = HashSet::new();
    for item in items {
        let Some(integer) = non_negative_integer(item).filter(|value| *value >= 1) else {
            return err(format!(
                "{label} must be an array of unique positive integers"
            ));
        };
        if !seen.insert(integer) {
            return err(format!(
                "{label} must be an array of unique positive integers"
            ));
        }
        out.push(integer);
    }
    Ok(out)
}

fn coverage(value: &str) -> Option<SnapshotSessionFormatCoverage> {
    Some(match value {
        "multi-hop" => SnapshotSessionFormatCoverage::MultiHop,
        "packed-row" => SnapshotSessionFormatCoverage::PackedRow,
        "retry-failure" => SnapshotSessionFormatCoverage::RetryFailure,
        "shipped-profile" => SnapshotSessionFormatCoverage::ShippedProfile,
        "adjacent-migration" => SnapshotSessionFormatCoverage::AdjacentMigration,
        "retired-tools" => SnapshotSessionFormatCoverage::RetiredTools,
        _ => return None,
    })
}

/// Parse one `snapshot.yml` without admitting JavaScript YAML tags or unknown fields.
pub fn parse_snapshot_manifest(source: &str, path: &str) -> Result<SnapshotManifest> {
    let parsed = parse_json_schema_yaml(source).map_err(|message| {
        SnapshotManifestError(format!("session-snapshot: {path}: invalid YAML: {message}"))
    })?;
    parse_validated(&parsed).map_err(|error| {
        if error.0.starts_with("session-snapshot:") {
            error
        } else {
            SnapshotManifestError(format!("session-snapshot: {path}: {}", error.0))
        }
    })
}

/// Compatibility convenience using the TypeScript default diagnostic path.
pub fn parse_snapshot_manifest_default(source: &str) -> Result<SnapshotManifest> {
    parse_snapshot_manifest(source, "snapshot.yml")
}

fn parse_validated(parsed: &Value) -> Result<SnapshotManifest> {
    let root = record(parsed, "manifest")?;
    exact_keys(
        root,
        &[
            "version",
            "scenario",
            "profile",
            "composition",
            "recording",
            "header",
            "replay",
            "platform",
            "permission",
            "environment",
            "workspace",
            "input",
            "session",
            "sessionFormat",
        ],
        "manifest",
    )?;
    if root.get("version") != Some(&Value::Number(Number::from(1))) {
        return err("manifest.version must equal 1");
    }
    let scenario = match root.get("scenario") {
        None => None,
        Some(value) => Some(name(value, "manifest.scenario")?.to_string()),
    };
    let profile = match root.get("profile").and_then(Value::as_str) {
        Some("headless") => SnapshotProfile::Headless,
        Some("sdk") => SnapshotProfile::Sdk,
        Some("sdk-minimal") => SnapshotProfile::SdkMinimal,
        Some("acp") => SnapshotProfile::Acp,
        Some("web") => SnapshotProfile::Web,
        _ => return err("manifest.profile must be headless, sdk, sdk-minimal, acp, or web"),
    };
    let composition = match root.get("composition") {
        None => None,
        Some(value) => Some(name(value, "manifest.composition")?.to_string()),
    };
    let recording = match root.get("recording") {
        None => None,
        Some(Value::String(value)) if value == "live" => Some(SnapshotRecording::Live),
        Some(Value::String(value)) if value == "authored" => Some(SnapshotRecording::Authored),
        _ => return err("manifest.recording must be live or authored"),
    };

    let header = match root.get("header") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.header")?;
            exact_keys(
                value,
                &[
                    "class",
                    "pin",
                    "systemPromptSource",
                    "toolSchemasSource",
                    "childSystemPrompts",
                    "childToolSchemas",
                    "changes",
                    "promptChanges",
                ],
                "manifest.header",
            )?;
            if let Some(pin) = value.get("pin") {
                if pin != &Value::Bool(true) {
                    return err("manifest.header.pin must equal true when present");
                }
            }
            for field in ["changes", "promptChanges"] {
                if let Some(number) = value.get(field) {
                    if non_negative_integer(number).is_none() {
                        return err(format!(
                            "manifest.header.{field} must be a non-negative integer"
                        ));
                    }
                }
            }
            Some(SnapshotHeaderManifest {
                class_name: name(
                    value.get("class").unwrap_or(&Value::Null),
                    "manifest.header.class",
                )?
                .to_string(),
                pin: value.get("pin").and_then(Value::as_bool),
                system_prompt_source: match value.get("systemPromptSource") {
                    None => None,
                    Some(item) => Some(
                        scenario_source(item, "manifest.header.systemPromptSource")?.to_string(),
                    ),
                },
                tool_schemas_source: match value.get("toolSchemasSource") {
                    None => None,
                    Some(item) => Some(
                        scenario_source(item, "manifest.header.toolSchemasSource")?.to_string(),
                    ),
                },
                child_system_prompts: match value.get("childSystemPrompts") {
                    None => None,
                    Some(item) => Some(positive_indexes(
                        item,
                        "manifest.header.childSystemPrompts",
                    )?),
                },
                child_tool_schemas: match value.get("childToolSchemas") {
                    None => None,
                    Some(item) => Some(positive_indexes(item, "manifest.header.childToolSchemas")?),
                },
                changes: value.get("changes").and_then(non_negative_integer),
                prompt_changes: value.get("promptChanges").and_then(non_negative_integer),
            })
        }
    };

    let replay = match root.get("replay") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.replay")?;
            exact_keys(value, &["override"], "manifest.replay")?;
            if value.get("override") != Some(&Value::Bool(true)) {
                return err("manifest.replay.override must equal true");
            }
            Some(SnapshotReplayManifest { override_: true })
        }
    };

    let platform = match root.get("platform") {
        None => None,
        Some(Value::String(value)) if value == "posix" => Some(SnapshotPlatform::Posix),
        Some(Value::String(value)) if value == "pwsh" => Some(SnapshotPlatform::Pwsh),
        _ => return err("manifest.platform must be posix or pwsh"),
    };
    let permission = match root.get("permission") {
        None => None,
        Some(Value::String(value)) if value == "read-only" => Some(SnapshotPermission::ReadOnly),
        Some(Value::String(value)) if value == "workspace-write" => {
            Some(SnapshotPermission::WorkspaceWrite)
        }
        Some(Value::String(value)) if value == "danger-full-access" => {
            Some(SnapshotPermission::DangerFullAccess)
        }
        _ => {
            return err(
                "manifest.permission must be read-only, workspace-write, or danger-full-access",
            );
        }
    };

    let environment = match root.get("environment") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.environment")?;
            let mut environment = HashMap::new();
            for (key, item) in value {
                let uppercase = key.bytes().enumerate().all(|(index, byte)| {
                    byte.is_ascii_uppercase()
                        || byte == b'_'
                        || (index > 0 && byte.is_ascii_digit())
                });
                if !uppercase || item.as_str().is_none() {
                    return err(
                        "manifest.environment must map uppercase environment names to strings",
                    );
                }
                environment.insert(key.clone(), item.as_str().unwrap().to_string());
            }
            Some(environment)
        }
    };

    let workspace = match root.get("workspace") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.workspace")?;
            exact_keys(value, &["setup", "final", "parent"], "manifest.workspace")?;
            if let Some(final_) = value.get("final") {
                if final_ != &Value::Bool(true) {
                    return err("manifest.workspace.final must equal true when present");
                }
            }
            if let Some(parent) = value.get("parent") {
                if parent.as_str() != Some("outside-temp") {
                    return err("manifest.workspace.parent must equal outside-temp");
                }
            }
            let workspace = SnapshotWorkspaceManifest {
                setup: match value.get("setup") {
                    None => None,
                    Some(item) => Some(name(item, "manifest.workspace.setup")?.to_string()),
                },
                final_: value.get("final").and_then(Value::as_bool),
                parent: value
                    .get("parent")
                    .map(|_| SnapshotWorkspaceParent::OutsideTemp),
            };
            if workspace.setup.is_none() && workspace.final_.is_none() && workspace.parent.is_none()
            {
                return err("manifest.workspace must not be empty");
            }
            Some(workspace)
        }
    };

    let input = match root.get("input") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.input")?;
            exact_keys(value, &["task", "attachments"], "manifest.input")?;
            if let Some(task) = value.get("task") {
                if task.as_str().is_none_or(|text| text.trim().is_empty()) {
                    return err("manifest.input.task must be a non-empty string when present");
                }
            }
            let attachments = match value.get("attachments") {
                None => None,
                Some(raw_attachments) => {
                    let Some(items) = raw_attachments.as_array().filter(|items| !items.is_empty())
                    else {
                        return err("manifest.input.attachments must be a non-empty array");
                    };
                    let mut attachments = Vec::with_capacity(items.len());
                    for (index, item) in items.iter().enumerate() {
                        let label = format!("manifest.input.attachments[{index}]");
                        let attachment = record(item, &label)?;
                        exact_keys(attachment, &["id", "mediaType", "data"], &label)?;
                        let id = attachment.get("id").and_then(Value::as_str).unwrap_or("");
                        if !id.starts_with("sha256:") {
                            return err(format!("{label}.id must start with sha256:"));
                        }
                        let media_type = attachment
                            .get("mediaType")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if !media_type.contains('/') {
                            return err(format!("{label}.mediaType must be a MIME type"));
                        }
                        let data = attachment.get("data").and_then(Value::as_str).unwrap_or("");
                        if data.is_empty() {
                            return err(format!("{label}.data must be non-empty base64"));
                        }
                        attachments.push(SnapshotInputAttachment {
                            id: id.to_string(),
                            media_type: media_type.to_string(),
                            data: data.to_string(),
                        });
                    }
                    let unique = attachments
                        .iter()
                        .map(|item| item.id.as_str())
                        .collect::<HashSet<_>>();
                    if unique.len() != attachments.len() {
                        return err("manifest.input.attachments must have unique ids");
                    }
                    Some(attachments)
                }
            };
            if value.get("task").is_none() && attachments.is_none() {
                return err("manifest.input must declare task or attachments");
            }
            Some(SnapshotInputManifest {
                task: value
                    .get("task")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                attachments,
            })
        }
    };

    let session = match root.get("session") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.session")?;
            exact_keys(value, &["source"], "manifest.session")?;
            let source = value.get("source").and_then(Value::as_str).unwrap_or("");
            if source.trim().is_empty() {
                return err("manifest.session.source must be a non-empty string");
            }
            if Path::new(source).is_absolute() || source.contains('\\') || source.contains('\0') {
                return err("manifest.session.source must be a relative POSIX path");
            }
            Some(SnapshotSessionReference {
                source: source.to_string(),
            })
        }
    };

    let session_format = match root.get("sessionFormat") {
        None => None,
        Some(raw) => {
            let value = record(raw, "manifest.sessionFormat")?;
            exact_keys(value, &["version", "coverage"], "manifest.sessionFormat")?;
            let version = value
                .get("version")
                .and_then(non_negative_integer)
                .ok_or_else(|| {
                    SnapshotManifestError(
                        "manifest.sessionFormat.version must be a non-negative safe integer"
                            .to_string(),
                    )
                })?;
            let Some(items) = value
                .get("coverage")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
            else {
                return err(
                    "manifest.sessionFormat.coverage must be a non-empty array of unique supported coverage names",
                );
            };
            let mut coverage_values = Vec::with_capacity(items.len());
            let mut seen = HashSet::new();
            for item in items {
                let Some(parsed) = item.as_str().and_then(coverage) else {
                    return err(
                        "manifest.sessionFormat.coverage must be a non-empty array of unique supported coverage names",
                    );
                };
                if !seen.insert(parsed) {
                    return err(
                        "manifest.sessionFormat.coverage must be a non-empty array of unique supported coverage names",
                    );
                }
                coverage_values.push(parsed);
            }
            if session.is_some() {
                return err(
                    "manifest.sessionFormat is only valid when the scenario owns its Session fixtures",
                );
            }
            Some(SnapshotSessionFormatManifest {
                version,
                coverage: coverage_values,
            })
        }
    };

    Ok(SnapshotManifest {
        version: 1,
        scenario,
        profile,
        composition,
        recording,
        header,
        replay,
        platform,
        permission,
        environment,
        workspace,
        input,
        session,
        session_format,
    })
}

// YAML JSON-schema subset parser. The low-level event parser is used rather than
// YamlLoader because explicit tags must remain visible: js-yaml's JSON_SCHEMA
// rejects the `!!js` extension instead of silently coercing its scalar.
fn parse_json_schema_yaml(source: &str) -> std::result::Result<Value, String> {
    let mut parser = Parser::new_from_str(source);
    let mut builder = JsonSchemaYamlBuilder::default();
    parser
        .load(&mut builder, false)
        .map_err(|error| error.info().to_string())?;
    if let Some(error) = builder.error {
        return Err(error);
    }
    Ok(builder.root.unwrap_or(Value::Null))
}

#[derive(Debug)]
enum YamlContainer {
    Sequence {
        items: Vec<Value>,
        anchor_id: usize,
    },
    Mapping {
        entries: Map<String, Value>,
        pending_key: Option<String>,
        anchor_id: usize,
    },
}

#[derive(Default)]
struct JsonSchemaYamlBuilder {
    stack: Vec<YamlContainer>,
    anchors: HashMap<usize, Value>,
    root: Option<Value>,
    error: Option<String>,
}

impl JsonSchemaYamlBuilder {
    fn fail(&mut self, marker: Marker, message: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(format!("{} at line {}", message.into(), marker.line()));
        }
    }

    fn push_value(&mut self, value: Value, anchor_id: usize, marker: Marker) {
        if anchor_id > 0 {
            self.anchors.insert(anchor_id, value.clone());
        }
        match self.stack.last_mut() {
            None => self.root = Some(value),
            Some(YamlContainer::Sequence { items, .. }) => items.push(value),
            Some(YamlContainer::Mapping {
                entries,
                pending_key,
                ..
            }) => {
                if let Some(key) = pending_key.take() {
                    entries.insert(key, value);
                } else {
                    match value {
                        Value::String(key) => *pending_key = Some(key),
                        Value::Number(number) => *pending_key = Some(number.to_string()),
                        Value::Bool(boolean) => *pending_key = Some(boolean.to_string()),
                        Value::Null => *pending_key = Some("null".to_string()),
                        _ => self.fail(marker, "mapping keys must be scalars"),
                    }
                }
            }
        }
    }
}

fn core_tag(tag: &Tag) -> bool {
    tag.handle == "tag:yaml.org,2002:" || tag.handle == "!!"
}

fn parse_yaml_scalar(
    raw: &str,
    style: TScalarStyle,
    tag: Option<&Tag>,
) -> std::result::Result<Value, String> {
    if let Some(tag) = tag {
        if core_tag(tag) {
            match tag.suffix.as_str() {
                "str" => return Ok(Value::String(raw.to_string())),
                "null" if matches!(raw, "~" | "null" | "Null" | "NULL") => return Ok(Value::Null),
                "bool" if matches!(raw, "true" | "True" | "TRUE") => return Ok(Value::Bool(true)),
                "bool" if matches!(raw, "false" | "False" | "FALSE") => {
                    return Ok(Value::Bool(false));
                }
                "int" => {
                    if let Ok(value) = raw.parse::<i64>() {
                        return Ok(Value::Number(Number::from(value)));
                    }
                    return Err(format!("invalid !!int scalar {raw:?}"));
                }
                "float" => {
                    if let Ok(value) = raw.parse::<f64>() {
                        if let Some(number) = Number::from_f64(value) {
                            return Ok(Value::Number(number));
                        }
                    }
                    return Err(format!("invalid !!float scalar {raw:?}"));
                }
                other => return Err(format!("unsupported YAML tag !!{other}")),
            }
        }
        return Err(format!("unsupported YAML tag {}{}", tag.handle, tag.suffix));
    }
    if style != TScalarStyle::Plain {
        return Ok(Value::String(raw.to_string()));
    }
    if raw.is_empty() || matches!(raw, "~" | "null" | "Null" | "NULL") {
        return Ok(Value::Null);
    }
    if matches!(raw, "true" | "True" | "TRUE") {
        return Ok(Value::Bool(true));
    }
    if matches!(raw, "false" | "False" | "FALSE") {
        return Ok(Value::Bool(false));
    }
    if raw
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'+' || b == b'-')
    {
        if let Ok(value) = raw.parse::<i64>() {
            return Ok(Value::Number(Number::from(value)));
        }
    }
    if raw.contains('.') || raw.contains('e') || raw.contains('E') {
        if let Ok(value) = raw.parse::<f64>() {
            if let Some(number) = Number::from_f64(value) {
                return Ok(Value::Number(number));
            }
        }
    }
    Ok(Value::String(raw.to_string()))
}

impl MarkedEventReceiver for JsonSchemaYamlBuilder {
    fn on_event(&mut self, event: Event, marker: Marker) {
        if self.error.is_some() {
            return;
        }
        match event {
            Event::Nothing
            | Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart
            | Event::DocumentEnd => {}
            Event::Alias(anchor) => {
                if let Some(value) = self.anchors.get(&anchor).cloned() {
                    self.push_value(value, 0, marker);
                } else {
                    self.fail(marker, "unresolved YAML alias");
                }
            }
            Event::Scalar(raw, style, anchor, tag) => {
                match parse_yaml_scalar(&raw, style, tag.as_ref()) {
                    Ok(value) => self.push_value(value, anchor, marker),
                    Err(error) => self.fail(marker, error),
                }
            }
            Event::SequenceStart(anchor, tag) => {
                if let Some(tag) = tag {
                    if !(core_tag(&tag) && tag.suffix == "seq") {
                        self.fail(
                            marker,
                            format!("unsupported YAML tag {}{}", tag.handle, tag.suffix),
                        );
                        return;
                    }
                }
                self.stack.push(YamlContainer::Sequence {
                    items: Vec::new(),
                    anchor_id: anchor,
                });
            }
            Event::SequenceEnd => {
                if let Some(YamlContainer::Sequence { items, anchor_id }) = self.stack.pop() {
                    self.push_value(Value::Array(items), anchor_id, marker);
                }
            }
            Event::MappingStart(anchor, tag) => {
                if let Some(tag) = tag {
                    if !(core_tag(&tag) && tag.suffix == "map") {
                        self.fail(
                            marker,
                            format!("unsupported YAML tag {}{}", tag.handle, tag.suffix),
                        );
                        return;
                    }
                }
                self.stack.push(YamlContainer::Mapping {
                    entries: Map::new(),
                    pending_key: None,
                    anchor_id: anchor,
                });
            }
            Event::MappingEnd => {
                if let Some(YamlContainer::Mapping {
                    entries,
                    pending_key,
                    anchor_id,
                }) = self.stack.pop()
                {
                    let mut entries = entries;
                    if let Some(key) = pending_key {
                        entries.insert(key, Value::Null);
                    }
                    self.push_value(Value::Object(entries), anchor_id, marker);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_and_sdk_minimal_manifests() {
        let manifest =
            parse_snapshot_manifest("version: 1\nprofile: headless\n", "snapshot.yml").unwrap();
        assert_eq!(manifest.version, 1);
        assert_eq!(manifest.profile, SnapshotProfile::Headless);
        let sdk_minimal =
            parse_snapshot_manifest("version: 1\nprofile: sdk-minimal\n", "snapshot.yml").unwrap();
        assert_eq!(sdk_minimal.profile, SnapshotProfile::SdkMinimal);
    }

    #[test]
    fn parses_full_metadata() {
        let source = [
            "version: 1",
            "scenario: sdk-case",
            "profile: sdk",
            "composition: continuable-subagent",
            "recording: authored",
            "header:",
            "  class: continuable-subagent",
            "  pin: true",
            "  systemPromptSource: session/text-turn",
            "  toolSchemasSource: session/text-turn",
            "  childSystemPrompts: [1]",
            "  childToolSchemas: [1, 2]",
            "  changes: 1",
            "  promptChanges: 2",
            "replay:",
            "  override: true",
            "platform: posix",
            "permission: workspace-write",
            "environment:",
            "  DSH_SNAPSHOT_FAILURE: enabled",
            "workspace:",
            "  setup: fixed-mtimes",
            "  final: true",
            "  parent: outside-temp",
            "input:",
            "  task: Rejected before persistence.",
            "  attachments:",
            "    - id: sha256:abc",
            "      mediaType: image/png",
            "      data: aGVsbG8=",
            "",
        ]
        .join("\n");
        let manifest = parse_snapshot_manifest(&source, "snapshot.yml").unwrap();
        assert_eq!(manifest.scenario.as_deref(), Some("sdk-case"));
        assert_eq!(
            manifest.header.as_ref().unwrap().child_tool_schemas,
            Some(vec![1, 2])
        );
        assert_eq!(
            manifest.workspace.as_ref().unwrap().parent,
            Some(SnapshotWorkspaceParent::OutsideTemp)
        );
        assert_eq!(
            manifest
                .input
                .as_ref()
                .unwrap()
                .attachments
                .as_ref()
                .unwrap()[0]
                .media_type,
            "image/png",
        );
    }

    #[test]
    fn write_mode_tracks_only_owned_current_generation() {
        let current =
            parse_snapshot_manifest("version: 1\nprofile: headless\n", "snapshot.yml").unwrap();
        assert!(!writes_current_session_fixtures(
            &current,
            SnapshotSessionWriteMode::Replay
        ));
        assert!(writes_current_session_fixtures(
            &current,
            SnapshotSessionWriteMode::Record
        ));
        let retained = parse_snapshot_manifest(
            "version: 1\nprofile: headless\nsessionFormat:\n  version: 0\n  coverage: [multi-hop]\n",
            "snapshot.yml",
        )
        .unwrap();
        assert!(!writes_current_session_fixtures(
            &retained,
            SnapshotSessionWriteMode::Refresh
        ));
    }

    #[test]
    fn rejects_invalid_metadata_with_stable_messages() {
        let cases = [
            (
                "version: 2\nprofile: acp\n",
                "manifest.version must equal 1",
            ),
            (
                "version: 1\nprofile: private\n",
                "manifest.profile must be headless, sdk, sdk-minimal, acp, or web",
            ),
            (
                "version: 1\nprofile: acp\nextra: true\n",
                "manifest has unknown field(s): extra",
            ),
            (
                "version: 1\nprofile: acp\nworkspace: {}\n",
                "manifest.workspace must not be empty",
            ),
            ("version: 1\nprofile: !!js acp\n", "invalid YAML"),
        ];
        for (source, expected) in cases {
            let error = parse_snapshot_manifest(source, "case/snapshot.yml").unwrap_err();
            assert!(
                error.0.contains(expected),
                "expected {error} to contain {expected}",
            );
        }
    }
}
