//! Keyless-by-default ACP snapshot suite support.
//!
//! Ported from `packages/test-support/session-snapshot/src/suite.ts`. Vitest
//! registration is represented by an explicit validated suite definition and
//! asynchronous fixture validation/runner entry points; all pure fixture
//! transformations retain the source behavior exactly.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dsh_core::events::SESSION_FORMAT_VERSION;
use dsh_prelude::anyhow::{Context as _, Result, anyhow};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value, json};
use dsh_prelude::tokio::fs;
use regex::Regex;

use crate::units::u043a::harness::{HarvestedLog, PrepareWorkspace};
use crate::units::u043a::identity::redact_session_snapshot_ids;
use crate::units::u043a::manifest::{
    SnapshotSessionFormatManifest, SnapshotSessionWriteMode, parse_snapshot_manifest,
    writes_current_session_fixtures,
};
use crate::units::u043a::normalize_internal::{
    CwdPathMode, NormalizeContext, extract_snapshot_spill_paths, normalize_session_log,
    normalize_session_snapshots, scrub_session_snapshot, scrub_system_prompts, scrub_tool_schemas,
    tokenize_session_fixture_cwd,
};
use crate::units::u043a::workspace::capture_expected_workspace_snapshot;

/// The readable system-prompt snapshot beside its owning header pin.
pub const SYSTEM_PROMPT_SNAPSHOT: &str = "system-prompt.expected.md";
/// The structured tool-schema snapshot beside its owning header pin.
pub const TOOL_SCHEMAS_SNAPSHOT: &str = "tool-schemas.expected.json";
/// The optional full Windows-native stdout transcript.
pub const WINDOWS_STDOUT_SNAPSHOT: &str = "stdout.expected.windows.jsonl";
/// Stable session-log token standing in for the sidecar's initial schemas.
pub const TOOLS_TOKEN: &str = "{{tools}}";

const SYSTEM_PROMPT_CHANGE_MARKER: &str = "\n<!-- system/message change ";

/// Return the dedicated tool-schema sidecar for one child fixture index.
pub fn child_tool_schemas_snapshot(index: usize) -> String {
    format!("tool-schemas.{index}.expected.json")
}

/// Return the dedicated system-prompt sidecar for one child fixture index.
pub fn child_system_prompt_snapshot(index: usize) -> String {
    format!("system-prompt.{index}.expected.md")
}

fn packed_chunk_row_type(value: &str) -> bool {
    matches!(
        value,
        "text-chunks" | "reasoning-chunks" | "tool-call-chunks"
    )
}

fn uuid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
    })
}

/// A snapshot scenario and how its fixtures are produced.
#[derive(Clone)]
pub struct Scenario {
    pub name: String,
    /// Deployment environment for this scenario's subprocess.
    pub env: Option<HashMap<String, String>>,
    /// Whether the scenario drives at least one model turn.
    pub has_model_turn: bool,
    /// Whether the run persists a comparable session log.
    pub compares_log: Option<bool>,
    /// Whether record mode regenerates current-version fixtures from the live API.
    pub recorded: bool,
    /// Historical generation retained as a read-only migration fixture.
    pub session_format: Option<SnapshotSessionFormatManifest>,
    /// Whether replay is driven by a hand-written `replay.override.json` sidecar.
    pub overridden: Option<bool>,
    /// Whether this scenario is its header class's sole tokenized request-header pin.
    pub pins_header: Option<bool>,
    /// Header-pinning scenario whose prompt sidecar this pin reuses.
    pub system_prompt_source: Option<String>,
    /// Header-pinning scenario whose schema sidecar this pin reuses.
    pub tool_schemas_source: Option<String>,
    /// Child fixture indices whose own schema sequence is pinned separately.
    pub pins_child_tool_schemas: Option<Vec<usize>>,
    /// Child fixture indices whose own system prompt is pinned separately.
    pub pins_child_system_prompts: Option<Vec<usize>>,
    /// Legitimate changed primary `request/header` snapshots.
    pub expected_header_changes: Option<usize>,
    /// Legitimate later `system/message` events.
    pub expected_prompt_changes: Option<usize>,
    /// Header-composition class; defaults to `default`.
    pub header_class: Option<String>,
    /// Alternate live profile patch.
    pub config_path: Option<String>,
    /// Parent directory for the generated session cwd.
    pub workspace_parent: Option<String>,
    /// Nonportable final workspace preparation hook.
    pub prepare_workspace: Option<PrepareWorkspace>,
    /// Whether Windows additionally compares a native-separator stdout transcript.
    pub pins_native_windows_stdout: Option<bool>,
    /// Whether the scenario requires a non-Windows host.
    pub posix_only: Option<bool>,
    /// Whether the scenario requires a usable `pwsh` executable.
    pub pwsh_only: Option<bool>,
}

impl Scenario {
    /// Construct a scenario with the fields every table entry must explicitly own.
    pub fn new(name: impl Into<String>, has_model_turn: bool, recorded: bool) -> Self {
        Self {
            name: name.into(),
            env: None,
            has_model_turn,
            compares_log: None,
            recorded,
            session_format: None,
            overridden: None,
            pins_header: None,
            system_prompt_source: None,
            tool_schemas_source: None,
            pins_child_tool_schemas: None,
            pins_child_system_prompts: None,
            expected_header_changes: None,
            expected_prompt_changes: None,
            header_class: None,
            config_path: None,
            workspace_parent: None,
            prepare_workspace: None,
            pins_native_windows_stdout: None,
            posix_only: None,
            pwsh_only: None,
        }
    }
}

/// Whether a scenario's run test is skipped for this mode and host.
pub fn scenario_skipped(
    scenario: &Scenario,
    recording: bool,
    platform: &str,
    has_pwsh: Option<bool>,
) -> bool {
    if recording && (!scenario.recorded || scenario.session_format.is_some()) {
        return true;
    }
    if scenario.posix_only == Some(true) && platform == "win32" {
        return true;
    }
    scenario.pwsh_only == Some(true) && has_pwsh != Some(true)
}

/// One stdout expected output selected for a platform run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StdoutExpectedVariant {
    pub file: String,
    pub cwd_path_mode: CwdPathMode,
}

/// Select the shared stdout expected output plus any platform-native assertion declared by a scenario.
pub fn stdout_expected_variants(scenario: &Scenario, platform: &str) -> Vec<StdoutExpectedVariant> {
    let canonical = StdoutExpectedVariant {
        file: "stdout.expected.jsonl".to_string(),
        cwd_path_mode: CwdPathMode::Canonical,
    };
    if platform != "win32" || scenario.pins_native_windows_stdout != Some(true) {
        return vec![canonical];
    }
    vec![
        canonical,
        StdoutExpectedVariant {
            file: WINDOWS_STDOUT_SNAPSHOT.to_string(),
            cwd_path_mode: CwdPathMode::Native,
        },
    ]
}

/// One suite's inputs: the agent to boot, where its fixtures live, and its scenario table.
#[derive(Clone)]
pub struct SnapshotSuiteOptions {
    pub agent: crate::units::u043a::launcher::AgentUnderTest,
    pub snapshots_dir: PathBuf,
    pub scenarios: Vec<Scenario>,
    pub mode: SnapshotSessionWriteMode,
    pub has_pwsh: Option<bool>,
}

/// One scenario's generated claim on a shared snapshot file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SharedSnapshotClaim {
    pub scenario: String,
    pub content: String,
}

/// One committed snapshot file and its complete content.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct NamedSnapshotContent {
    pub path: String,
    pub content: String,
}

/// Record one scenario's generated content for a shared snapshot source.
pub fn claim_shared_snapshot(
    claims: &mut HashMap<String, SharedSnapshotClaim>,
    source: &str,
    scenario: &str,
    content: &str,
) -> Result<()> {
    if let Some(previous) = claims.get(source) {
        if previous.content != content {
            return Err(anyhow!(
                "acp-snapshot: shared snapshot {source} diverged between {} and {scenario}",
                previous.scenario,
            ));
        }
        return Ok(());
    }
    claims.insert(
        source.to_string(),
        SharedSnapshotClaim {
            scenario: scenario.to_string(),
            content: content.to_string(),
        },
    );
    Ok(())
}

/// Reject byte-identical committed snapshots stored under different paths.
pub fn assert_unique_snapshot_contents(
    kind: &str,
    snapshots: &[NamedSnapshotContent],
) -> Result<()> {
    let mut first_path_by_content = HashMap::<&str, &str>::new();
    for snapshot in snapshots {
        if let Some(first_path) = first_path_by_content.get(snapshot.content.as_str()) {
            return Err(anyhow!(
                "acp-snapshot: identical {kind} snapshots appear in {first_path} and {}; reuse one source",
                snapshot.path,
            ));
        }
        first_path_by_content.insert(snapshot.content.as_str(), snapshot.path.as_str());
    }
    Ok(())
}

fn fixture_file_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^session(?:\.([1-9]\d*))?(?:\.v([1-9]\d*))?\.jsonl$").unwrap())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SessionFixtureFile {
    pub(crate) index: usize,
    pub(crate) version: u64,
    pub(crate) name: String,
}

pub(crate) fn session_fixture_name(index: usize, version: u64) -> String {
    let ordinal = if index == 0 {
        String::new()
    } else {
        format!(".{index}")
    };
    let generation = if version == 0 {
        String::new()
    } else {
        format!(".v{version}")
    };
    format!("session{ordinal}{generation}.jsonl")
}

pub(crate) fn parse_session_fixture_name(name: &str) -> Result<Option<SessionFixtureFile>> {
    let Some(captures) = fixture_file_re().captures(name) else {
        if name.starts_with("session") && name.ends_with(".jsonl") {
            return Err(anyhow!("invalid session fixture name: {name}"));
        }
        return Ok(None);
    };
    let index = captures
        .get(1)
        .map(|value| value.as_str().parse::<usize>())
        .transpose()
        .map_err(|_| anyhow!("invalid session fixture name: {name}"))?
        .unwrap_or(0);
    let version = captures
        .get(2)
        .map(|value| value.as_str().parse::<u64>())
        .transpose()
        .map_err(|_| anyhow!("invalid session fixture name: {name}"))?
        .unwrap_or(0);
    Ok(Some(SessionFixtureFile {
        index,
        version,
        name: name.to_string(),
    }))
}

pub(crate) fn session_fixture_files(names: &[String]) -> Result<Vec<SessionFixtureFile>> {
    let mut selected = HashMap::<usize, SessionFixtureFile>::new();
    let mut identities = HashSet::new();
    for name in names {
        let Some(fixture) = parse_session_fixture_name(name)? else {
            continue;
        };
        let identity = format!("{}/{}", fixture.index, fixture.version);
        if !identities.insert(identity) {
            return Err(anyhow!("duplicate session fixture generation: {name}"));
        }
        let replace = selected
            .get(&fixture.index)
            .is_none_or(|previous| fixture.version > previous.version);
        if replace {
            selected.insert(fixture.index, fixture);
        }
    }
    if !selected.contains_key(&0) {
        return Err(anyhow!("missing parent session fixture"));
    }
    let mut ordered = selected.into_values().collect::<Vec<_>>();
    ordered.sort_by_key(|fixture| fixture.index);
    for (offset, fixture) in ordered.iter().enumerate() {
        if fixture.index != offset {
            return Err(anyhow!(
                "session fixture roles must be contiguous: expected index {offset}, found {}",
                fixture.name,
            ));
        }
    }
    Ok(ordered)
}

pub(crate) fn session_fixture_names(names: &[String]) -> Result<Vec<String>> {
    Ok(session_fixture_files(names)?
        .into_iter()
        .map(|fixture| fixture.name)
        .collect())
}

pub(crate) fn session_header_version(content: &str, label: &str) -> Result<u64> {
    crate::units::u043a::normalize_internal::session_header_version(content, label)
}

pub(crate) fn assert_session_fixture_version(name: &str, content: &str) -> Result<u64> {
    let Some(fixture) = parse_session_fixture_name(name)? else {
        return Err(anyhow!("not a session fixture name: {name}"));
    };
    if let Some(first) = content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .find(|line| !line.trim().is_empty())
    {
        if let Ok(value) = serde_json::from_str::<Value>(first) {
            if value.get("type").and_then(Value::as_str) == Some("session")
                && value
                    .as_object()
                    .is_some_and(|object| !object.contains_key("version"))
            {
                if fixture.version != 0 {
                    return Err(anyhow!(
                        "{name}: a versionless projected Session header is format v0"
                    ));
                }
                return Ok(0);
            }
        }
    }
    let header_version = session_header_version(content, name)?;
    if header_version != fixture.version {
        return Err(anyhow!(
            "{name}: filename declares Session format v{}, header declares v{header_version}",
            fixture.version,
        ));
    }
    Ok(header_version)
}

/// Read one scenario directory's validated session-fixture inventory.
pub(crate) async fn session_fixtures(dir: &Path) -> Result<Vec<String>> {
    let mut read = fs::read_dir(dir).await?;
    let mut names = Vec::new();
    while let Some(entry) = read.next_entry().await? {
        if entry.file_type().await?.is_file() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    let names = session_fixture_names(&names)?;
    for name in &names {
        let content = fs::read_to_string(dir.join(name)).await?;
        assert_session_fixture_version(name, &content)?;
    }
    Ok(names)
}

/// Derive normalization values from a fixture's own session header.
pub fn fixture_context(fixture: &str) -> Result<NormalizeContext> {
    let first_line = fixture
        .split('\n')
        .find(|line| !line.trim().is_empty())
        .unwrap_or("{}");
    let header: Value = serde_json::from_str(first_line)?;
    Ok(NormalizeContext {
        session_ids: header
            .get("id")
            .and_then(Value::as_str)
            .map(|id| vec![id.to_string()])
            .unwrap_or_default(),
        cwd: header
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or("\0no-cwd\0")
            .to_string(),
        cwd_aliases: Vec::new(),
    })
}

/// One normalized request-header payload and the reason selecting its pin revision.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalizedHeaderEvent {
    pub header: Value,
    pub reason: Value,
}

fn parse_jsonl_records(text: &str) -> Result<Vec<Map<String, Value>>> {
    text.split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: Value = serde_json::from_str(line)?;
            value
                .as_object()
                .cloned()
                .ok_or_else(|| anyhow!("JSONL record must be an object"))
        })
        .collect()
}

fn normalize_options() -> crate::units::u043a::normalize_internal::NormalizeOptions {
    Default::default()
}

fn normalized_header_events(
    raw_log: &str,
    ctx: &NormalizeContext,
) -> Result<Vec<NormalizedHeaderEvent>> {
    Ok(
        parse_jsonl_records(&normalize_session_log(raw_log, ctx, &normalize_options())?)?
            .into_iter()
            .filter(|record| record.get("type").and_then(Value::as_str) == Some("request/header"))
            .map(|record| {
                let data = record.get("data").and_then(Value::as_object);
                NormalizedHeaderEvent {
                    header: data
                        .and_then(|data| data.get("header"))
                        .cloned()
                        .unwrap_or(Value::Null),
                    reason: data
                        .and_then(|data| data.get("reason"))
                        .cloned()
                        .unwrap_or(Value::Null),
                }
            })
            .collect(),
    )
}

fn pinning_header_payloads(raw_log: &str, ctx: &NormalizeContext) -> Result<Vec<Value>> {
    Ok(normalized_header_events(raw_log, ctx)?
        .into_iter()
        .filter(|event| event.reason.as_str() != Some("series"))
        .map(|event| event.header)
        .collect())
}

fn system_prompt_of(record: &Map<String, Value>) -> Option<String> {
    if record.get("type").and_then(Value::as_str) != Some("system/message") {
        return None;
    }
    let content = record
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("message"))
        .and_then(Value::as_object)
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)?;
    let mut texts = Vec::with_capacity(content.len());
    for block in content {
        texts.push(block.get("text")?.as_str()?.trim());
    }
    Some(
        texts
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

fn tool_schemas_from(headers: &[Value]) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    for header in headers {
        let Some(object) = header.as_object() else {
            continue;
        };
        match object.get("tools") {
            None => out.push(Vec::new()),
            Some(Value::Array(tools)) => out.push(tools.clone()),
            _ => {}
        }
    }
    out
}

/// The normalized `data.header` payload of every `request/header` event, in log order.
pub fn normalized_headers(raw_log: &str, ctx: &NormalizeContext) -> Result<Vec<Value>> {
    Ok(normalized_header_events(raw_log, ctx)?
        .into_iter()
        .map(|event| event.header)
        .collect())
}

/// The normalized prompt text of every `system/message` event, in log order.
pub fn normalized_system_prompts(raw_log: &str, ctx: &NormalizeContext) -> Result<Vec<String>> {
    Ok(
        parse_jsonl_records(&normalize_session_log(raw_log, ctx, &normalize_options())?)?
            .iter()
            .filter_map(system_prompt_of)
            .collect(),
    )
}

/// Whether every model request in a session JSONL is preceded by its system prompt.
pub fn system_prompt_precedes_requests(raw_log: &str) -> Result<bool> {
    let records = parse_jsonl_records(raw_log)?;
    let types = records
        .iter()
        .map(|record| record.get("type").and_then(Value::as_str).unwrap_or(""))
        .collect::<Vec<_>>();
    let first_header = types.iter().position(|kind| *kind == "request/header");
    let first_prompt = types.iter().position(|kind| *kind == "system/message");
    Ok(first_header.is_none() || first_prompt.is_some_and(|prompt| Some(prompt) < first_header))
}

/// The normalized tool-schema arrays carried by request headers, in log order.
pub fn normalized_tool_schemas(raw_log: &str, ctx: &NormalizeContext) -> Result<Vec<Vec<Value>>> {
    Ok(tool_schemas_from(&normalized_headers(raw_log, ctx)?))
}

/// The structured contents of a tool-schema sidecar.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSchemasSnapshot {
    pub initial: Vec<Value>,
    pub changes: Vec<Vec<Value>>,
}

/// Render the full tool-schema sequence as canonical, readable JSON ending in one newline.
pub fn format_tool_schemas_snapshot(initial: &[Value], changes: &[Vec<Value>]) -> String {
    let document = json!({ "initial": initial, "changes": changes });
    format!(
        "{}\n",
        serde_json::to_string_pretty(&document).expect("JSON serialization cannot fail")
    )
}

/// Parse and validate the stable top-level fields of a tool-schema sidecar.
pub fn parse_tool_schemas_snapshot(snapshot: &str) -> Result<ToolSchemasSnapshot> {
    let parsed: Value = serde_json::from_str(snapshot)?;
    let Some(object) = parsed.as_object() else {
        return Err(anyhow!(
            "acp-snapshot: tool-schema snapshot must be an object"
        ));
    };
    let initial = object.get("initial").and_then(Value::as_array);
    let changes = object.get("changes").and_then(Value::as_array);
    if initial.is_none()
        || changes.is_none()
        || changes.is_some_and(|changes| changes.iter().any(|change| change.as_array().is_none()))
    {
        return Err(anyhow!(
            "acp-snapshot: tool-schema snapshot must carry array-valued initial and changes fields",
        ));
    }
    Ok(ToolSchemasSnapshot {
        initial: initial.unwrap().clone(),
        changes: changes
            .unwrap()
            .iter()
            .map(|change| change.as_array().unwrap().clone())
            .collect(),
    })
}

/// Restore one sidecar schema set into a tokenized pinned header.
pub fn restore_pinned_tool_schemas(header: &Value, schemas: &[Value]) -> Result<Value> {
    let Some(object) = header.as_object() else {
        return Err(anyhow!(
            "acp-snapshot: pinned request header must be an object"
        ));
    };
    let tools = object.get("tools");
    if tools.is_none() && schemas.is_empty() {
        return Ok(header.clone());
    }
    let names_match = tools.and_then(Value::as_array).is_some_and(|names| {
        names.len() == schemas.len()
            && names.iter().zip(schemas).all(|(name, schema)| {
                name.as_str().is_some()
                    && schema.as_object().and_then(|schema| schema.get("name")) == Some(name)
            })
    });
    if tools.and_then(Value::as_str) != Some(TOOLS_TOKEN) && !names_match {
        return Err(anyhow!(
            "acp-snapshot: pinned request header tools must equal {TOOLS_TOKEN} or the ordered sidecar tool names",
        ));
    }
    let mut restored = object.clone();
    restored.insert("tools".to_string(), Value::Array(schemas.to_vec()));
    Ok(Value::Object(restored))
}

/// Render a normalized prompt as a repository-friendly Markdown snapshot.
pub fn format_system_prompt_snapshot(prompt: &str, changes: &[String]) -> String {
    let mut snapshot = if prompt.ends_with('\n') {
        prompt.to_string()
    } else {
        format!("{prompt}\n")
    };
    for (index, change) in changes.iter().enumerate() {
        snapshot.push_str(&format!(
            "{SYSTEM_PROMPT_CHANGE_MARKER}{} -->\n\n",
            index + 1
        ));
        if change.ends_with('\n') {
            snapshot.push_str(change);
        } else {
            snapshot.push_str(change);
            snapshot.push('\n');
        }
    }
    snapshot
}

/// Initial and changed prompts parsed from a Markdown sidecar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SystemPromptSnapshot {
    pub initial: String,
    pub changes: Vec<String>,
}

fn prompt_change_marker_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\n<!-- system/message change [1-9]\d* -->\n\n").unwrap())
}

/// Split a prompt sidecar into its initial prompt and each later change.
pub fn parse_system_prompt_snapshot(snapshot: &str) -> SystemPromptSnapshot {
    let parts = prompt_change_marker_re()
        .split(snapshot)
        .collect::<Vec<_>>();
    SystemPromptSnapshot {
        initial: parts.first().copied().unwrap_or("").to_string(),
        changes: parts
            .iter()
            .skip(1)
            .map(|part| (*part).to_string())
            .collect(),
    }
}

/// Reject a child prompt sidecar that cannot own distinct, canonical prompt text.
pub fn assert_child_system_prompt_snapshot(
    sidecar: &str,
    class_pin: &str,
    label: &str,
) -> Result<()> {
    if sidecar.trim().is_empty() {
        return Err(anyhow!("{label} must pin a non-empty prompt"));
    }
    if !sidecar.ends_with('\n') {
        return Err(anyhow!("{label} must end in a newline"));
    }
    if sidecar == class_pin {
        return Err(anyhow!("{label} must differ from its class pin"));
    }
    Ok(())
}

fn initial_system_prompt_snapshot(snapshot: &str) -> String {
    parse_system_prompt_snapshot(snapshot).initial
}

/// Count changed `request/header` snapshots in a session JSONL.
pub fn header_change_count(raw_log: &str) -> Result<usize> {
    Ok(parse_jsonl_records(raw_log)?
        .iter()
        .filter(|record| {
            record.get("type").and_then(Value::as_str) == Some("request/header")
                && record
                    .get("data")
                    .and_then(Value::as_object)
                    .and_then(|data| data.get("reason"))
                    .and_then(Value::as_str)
                    == Some("change")
        })
        .count())
}

/// A literal replacement from a fresh replay-run volatile to its existing fixture value.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct FixtureReplacement {
    pub from: String,
    pub to: String,
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn complete_message(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| uuid_re().is_match(id))
        && object.get("role").and_then(Value::as_str).is_some()
        && object.get("content").and_then(Value::as_array).is_some()
        && object.get("source").and_then(Value::as_object).is_some()
}

fn is_surface_eligible_type(kind: &str) -> bool {
    matches!(
        kind,
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

fn record_messages(record: &Map<String, Value>) -> Vec<Value> {
    let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
    let mut messages = Vec::new();
    if is_surface_eligible_type(kind) {
        if let Some(data) = record.get("data").and_then(Value::as_object) {
            let candidate = if kind == "user/message" {
                Some(Value::Object(data.clone()))
            } else {
                data.get("message").cloned()
            };
            if candidate.as_ref().is_some_and(complete_message) {
                messages.push(candidate.unwrap());
            }
        }
        return messages;
    }
    if kind != "agent/inbox/spliced" {
        return messages;
    }
    if let Some(inserted) = record
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("inserted"))
        .and_then(Value::as_array)
    {
        messages.extend(
            inserted
                .iter()
                .filter(|item| complete_message(item))
                .cloned(),
        );
    }
    messages
}

/// Serialize parsed JSON by value rather than insertion order.
fn canonical_json(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(","),
        ),
        Value::Object(object) => {
            let keys = object.keys().cloned().collect::<BTreeSet<_>>();
            format!(
                "{{{}}}",
                keys.into_iter()
                    .map(|key| format!(
                        "{}:{}",
                        serde_json::to_string(&key).unwrap(),
                        canonical_json(&object[&key])
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
            )
        }
        _ => serde_json::to_string(value).expect("JSON serialization cannot fail"),
    }
}

fn unique_message_ids(logs: &[String]) -> Result<HashMap<String, String>> {
    let mut fingerprints_by_id = HashMap::<String, HashSet<String>>::new();
    let mut ids_by_fingerprint = HashMap::<String, HashSet<String>>::new();
    for log in logs {
        for record in parse_jsonl_records(log)? {
            for message in record_messages(&record) {
                let object = message.as_object().expect("complete messages are objects");
                let id = object
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string();
                let mut without_id = object.clone();
                without_id.remove("id");
                let fingerprint = canonical_json(&Value::Object(without_id));
                fingerprints_by_id
                    .entry(id.clone())
                    .or_default()
                    .insert(fingerprint.clone());
                ids_by_fingerprint
                    .entry(fingerprint)
                    .or_default()
                    .insert(id);
            }
        }
    }
    let mut unique = HashMap::new();
    for (id, fingerprints) in fingerprints_by_id {
        if fingerprints.len() != 1 {
            continue;
        }
        let fingerprint = fingerprints.into_iter().next().unwrap();
        if ids_by_fingerprint
            .get(&fingerprint)
            .is_some_and(|ids| ids.len() == 1)
        {
            unique.insert(fingerprint, id);
        }
    }
    Ok(unique)
}

fn fixture_message_id_replacements(
    logs: &[String],
    fixtures: &[String],
) -> Result<HashMap<String, String>> {
    let fresh_ids = unique_message_ids(logs)?;
    let existing_ids = unique_message_ids(fixtures)?;
    let mut replacements = HashMap::new();
    for (fingerprint, fresh) in fresh_ids {
        let Some(existing) = existing_ids.get(&fingerprint) else {
            continue;
        };
        if fresh != *existing {
            replacements.insert(fresh, existing.clone());
        }
    }
    Ok(replacements)
}

fn apply_fixture_replacements(content: &str, replacements: &[FixtureReplacement]) -> String {
    let mut stable = content.to_string();
    for replacement in replacements {
        stable = stable.replace(&replacement.from, &replacement.to);
    }
    stable
}

fn mutate_message_ids_in_value(value: &mut Value, replacements: &HashMap<String, String>) -> bool {
    if complete_message(value) {
        let object = value.as_object_mut().unwrap();
        let id = object.get("id").and_then(Value::as_str).unwrap_or("");
        if let Some(replacement) = replacements.get(id) {
            object.insert("id".to_string(), Value::String(replacement.clone()));
            return true;
        }
    }
    false
}

fn apply_fixture_message_ids(
    content: &str,
    replacements: &HashMap<String, String>,
) -> Result<String> {
    let mut out = Vec::new();
    for line in content.split('\n') {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        let mut record = value
            .as_object()
            .cloned()
            .ok_or_else(|| anyhow!("JSONL record must be an object"))?;
        let mut changed = false;
        let kind = record
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if is_surface_eligible_type(&kind) {
            if let Some(data) = record.get_mut("data") {
                if kind == "user/message" {
                    changed |= mutate_message_ids_in_value(data, replacements);
                } else if let Some(message) = data.get_mut("message") {
                    changed |= mutate_message_ids_in_value(message, replacements);
                }
            }
        } else if kind == "agent/inbox/spliced" {
            if let Some(inserted) = record
                .get_mut("data")
                .and_then(Value::as_object_mut)
                .and_then(|data| data.get_mut("inserted"))
                .and_then(Value::as_array_mut)
            {
                for message in inserted {
                    changed |= mutate_message_ids_in_value(message, replacements);
                }
            }
        }
        out.push(if changed {
            serde_json::to_string(&record)?
        } else {
            line.to_string()
        });
    }
    Ok(out.join("\n"))
}

/// Carry committed UUIDs into unchanged, unambiguous messages in fresh session fixtures.
pub fn stabilize_fixture_message_ids(logs: &[String], fixtures: &[String]) -> Result<Vec<String>> {
    let replacements = fixture_message_id_replacements(logs, fixtures)?;
    logs.iter()
        .map(|log| apply_fixture_message_ids(log, &replacements))
        .collect()
}

fn packed_times(record: &Map<String, Value>) -> Option<Vec<i64>> {
    if !record
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(packed_chunk_row_type)
    {
        return None;
    }
    let data = record.get("data").and_then(Value::as_object)?;
    let dt = data.get("dt").and_then(Value::as_array)?;
    let mut times = vec![record.get("time0").and_then(Value::as_i64).unwrap_or(0)];
    for gap in dt {
        times.push(times.last()? + gap.as_i64()?);
    }
    Some(times)
}

fn logical_records(records: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    for record in records {
        if let Some(times) = packed_times(record) {
            for time in times {
                let mut projected = Map::new();
                projected.insert(
                    "type".to_string(),
                    Value::String("assistant/chunk".to_string()),
                );
                projected.insert("time".to_string(), Value::Number(time.into()));
                out.push(projected);
            }
        } else {
            out.push(record.clone());
        }
    }
    out
}

/// Find tool calls whose structured result reports `UNKNOWN_TOOL`.
pub fn unknown_tool_call_ids(raw_log: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for record in parse_jsonl_records(raw_log)? {
        if record.get("type").and_then(Value::as_str) != Some("tool/result") {
            continue;
        }
        let Some(data) = record.get("data").and_then(Value::as_object) else {
            continue;
        };
        let Some(error) = data.get("error").and_then(Value::as_object) else {
            continue;
        };
        if error.get("code").and_then(Value::as_str) != Some("UNKNOWN_TOOL") {
            continue;
        }
        let call_id = data
            .get("message")
            .and_then(Value::as_object)
            .and_then(|message| message.get("source"))
            .and_then(Value::as_object)
            .and_then(|source| source.get("callId"))
            .and_then(Value::as_str);
        out.push(call_id.unwrap_or("<missing callId>").to_string());
    }
    Ok(out)
}

/// Build refresh write-back replacements for per-log session ids, cwd values, and spill paths.
pub fn refresh_fixture_replacements(
    logs: &[HarvestedLog],
    fixtures: &[String],
) -> Result<Vec<FixtureReplacement>> {
    let mut replacements = Vec::new();
    for (index, log) in logs.iter().enumerate() {
        let fresh = parse_jsonl_records(&log.content)?.into_iter().next();
        let existing = parse_jsonl_records(fixtures.get(index).map(String::as_str).unwrap_or(""))?
            .into_iter()
            .next();
        for field in ["id", "cwd"] {
            let from = fresh
                .as_ref()
                .and_then(|record| record.get(field))
                .and_then(Value::as_str);
            let to = existing
                .as_ref()
                .and_then(|record| record.get(field))
                .and_then(Value::as_str);
            if let (Some(from), Some(to)) = (from, to) {
                if !from.is_empty() && from != to {
                    replacements.push(FixtureReplacement {
                        from: from.to_string(),
                        to: to.to_string(),
                    });
                }
            }
        }
        let fresh_spills = extract_snapshot_spill_paths(&log.content);
        let existing_spills =
            extract_snapshot_spill_paths(fixtures.get(index).map(String::as_str).unwrap_or(""));
        for (name, existing_path) in existing_spills {
            if let Some(fresh_path) = fresh_spills.get(&name) {
                if *fresh_path != existing_path {
                    replacements.push(FixtureReplacement {
                        from: fresh_path.clone(),
                        to: existing_path,
                    });
                }
            }
        }
    }
    Ok(replacements)
}

fn js_display(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// Check raw parent/child clocks before normalization, or preserve equality during refresh.
pub fn reconcile_catalog_creation_times(logs: &[String], policy: &str) -> Result<Vec<String>> {
    let mut headers = HashMap::new();
    for log in logs {
        if let Some(header) = parse_jsonl_records(log)?.into_iter().next() {
            if let Some(id) = header.get("id").cloned() {
                headers.insert(id, header);
            }
        }
    }
    let mut output = Vec::with_capacity(logs.len());
    for log in logs {
        let mut lines_out = Vec::new();
        for line in log.split('\n') {
            if line.is_empty() {
                lines_out.push(line.to_string());
                continue;
            }
            let value: Value = serde_json::from_str(line)?;
            let mut record = value
                .as_object()
                .cloned()
                .ok_or_else(|| anyhow!("JSONL record must be an object"))?;
            if record.get("type").and_then(Value::as_str) != Some("subagent/catalog")
                || record.get("data").and_then(Value::as_object).is_none()
            {
                lines_out.push(line.to_string());
                continue;
            }
            let child_id = record
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("childId"))
                .cloned();
            let child = child_id.as_ref().and_then(|id| headers.get(id));
            let child_created = record
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("childCreatedAt"))
                .cloned();
            let header_created = child.and_then(|header| header.get("createdAt")).cloned();
            if child.is_none() || child_created == header_created {
                lines_out.push(line.to_string());
                continue;
            }
            if policy == "validate" {
                return Err(anyhow!(
                    "catalog child {} creation time {} disagrees with child header {}",
                    js_display(child_id.as_ref()),
                    js_display(child_created.as_ref()),
                    js_display(header_created.as_ref()),
                ));
            }
            if let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) {
                data.insert(
                    "childCreatedAt".to_string(),
                    header_created.unwrap_or(Value::Null),
                );
            }
            lines_out.push(serde_json::to_string(&record)?);
        }
        output.push(lines_out.join("\n"));
    }
    Ok(output)
}

fn preserve_fixture_volatiles(
    record: &mut Map<String, Value>,
    existing: Option<&Map<String, Value>>,
) {
    let Some(existing) = existing else { return };
    if existing.get("type") != record.get("type") {
        return;
    }
    if record.get("type").and_then(Value::as_str) == Some("session") {
        for field in ["id", "createdAt", "cwd", "parentSession"] {
            if record.contains_key(field) && existing.contains_key(field) {
                if let Some(value) = existing.get(field).cloned() {
                    record.insert(field.to_string(), value);
                }
            }
        }
        return;
    }
    if record.contains_key("time") && existing.contains_key("time") {
        if let Some(value) = existing.get("time").cloned() {
            record.insert("time".to_string(), value);
        }
    }
    if record.get("type").and_then(Value::as_str) != Some("hook/result") {
        return;
    }
    let existing_duration = existing
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("durationMs"))
        .cloned();
    if let Some(duration) = existing_duration {
        if let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) {
            if data.contains_key("durationMs") {
                data.insert("durationMs".to_string(), duration);
            }
        }
    }
}

fn preserve_packed_member_times(
    record: &mut Map<String, Value>,
    existing_members: &[Map<String, Value>],
) {
    if !record
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(packed_chunk_row_type)
    {
        return;
    }
    let first_time = existing_members
        .first()
        .and_then(|member| member.get("time"))
        .and_then(Value::as_i64)
        .filter(|value| *value <= (1i64 << 53));
    let Some(first_time) = first_time else { return };
    let dt_len = record
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("dt"))
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    record.insert("time0".to_string(), Value::Number(first_time.into()));
    if existing_members.len() != dt_len + 1 {
        return;
    }
    let mut times = Vec::with_capacity(existing_members.len());
    for member in existing_members {
        let Some(time) = member
            .get("time")
            .and_then(Value::as_i64)
            .filter(|value| *value <= (1i64 << 53))
        else {
            return;
        };
        times.push(time);
    }
    let mut gaps = Vec::with_capacity(times.len().saturating_sub(1));
    for index in 1..times.len() {
        let gap = times[index] - times[index - 1];
        if gap.unsigned_abs() > (1u64 << 53) {
            return;
        }
        gaps.push(Value::Number(gap.into()));
    }
    if let Some(data) = record.get_mut("data").and_then(Value::as_object_mut) {
        data.insert("dt".to_string(), Value::Array(gaps));
    }
}

fn preserve_normalized_volatiles(
    fresh: &Value,
    existing: &Value,
    normalized_fresh: &Value,
    normalized_existing: &Value,
    string_mappings: &HashMap<String, String>,
) -> Value {
    if fresh.is_array()
        && existing.is_array()
        && normalized_fresh.is_array()
        && normalized_existing.is_array()
    {
        let fresh_items = fresh.as_array().unwrap();
        let existing_items = existing.as_array().unwrap();
        let normalized_fresh_items = normalized_fresh.as_array().unwrap();
        let normalized_existing_items = normalized_existing.as_array().unwrap();
        if fresh_items.len() != existing_items.len()
            || fresh_items.len() != normalized_fresh_items.len()
            || fresh_items.len() != normalized_existing_items.len()
        {
            return fresh.clone();
        }
        return Value::Array(
            fresh_items
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    preserve_normalized_volatiles(
                        value,
                        &existing_items[index],
                        &normalized_fresh_items[index],
                        &normalized_existing_items[index],
                        string_mappings,
                    )
                })
                .collect(),
        );
    }
    if is_record(fresh)
        && is_record(existing)
        && is_record(normalized_fresh)
        && is_record(normalized_existing)
    {
        let fresh_object = fresh.as_object().unwrap();
        let existing_object = existing.as_object().unwrap();
        let normalized_fresh_object = normalized_fresh.as_object().unwrap();
        let normalized_existing_object = normalized_existing.as_object().unwrap();
        let mut out = Map::new();
        for (key, value) in fresh_object {
            let replacement = if existing_object.contains_key(key)
                && normalized_fresh_object.contains_key(key)
                && normalized_existing_object.contains_key(key)
            {
                preserve_normalized_volatiles(
                    value,
                    &existing_object[key],
                    &normalized_fresh_object[key],
                    &normalized_existing_object[key],
                    string_mappings,
                )
            } else {
                value.clone()
            };
            out.insert(key.clone(), replacement);
        }
        return Value::Object(out);
    }
    if fresh.is_string()
        && existing.is_string()
        && normalized_fresh.is_string()
        && normalized_fresh == normalized_existing
    {
        let key = serde_json::to_string(&json!([normalized_fresh, fresh])).unwrap();
        return if string_mappings.get(&key) == existing.as_str().map(str::to_string).as_ref() {
            existing.clone()
        } else {
            fresh.clone()
        };
    }
    if normalized_fresh == normalized_existing {
        existing.clone()
    } else {
        fresh.clone()
    }
}

fn normalized_refresh_records(
    records: &[Map<String, Value>],
    context: &NormalizeContext,
) -> Result<Vec<Map<String, Value>>> {
    let text = records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    parse_jsonl_records(&normalize_session_log(
        &text,
        context,
        &normalize_options(),
    )?)
}

fn collect_normalized_string_mappings(
    fresh: &Value,
    existing: &Value,
    normalized_fresh: &Value,
    normalized_existing: &Value,
    excluded_strings: &HashSet<String>,
    forward: &mut HashMap<String, String>,
    reverse: &mut HashMap<String, String>,
) -> bool {
    if fresh.is_array()
        && existing.is_array()
        && normalized_fresh.is_array()
        && normalized_existing.is_array()
    {
        let fresh_items = fresh.as_array().unwrap();
        let existing_items = existing.as_array().unwrap();
        let normalized_fresh_items = normalized_fresh.as_array().unwrap();
        let normalized_existing_items = normalized_existing.as_array().unwrap();
        if fresh_items.len() != existing_items.len()
            || fresh_items.len() != normalized_fresh_items.len()
            || fresh_items.len() != normalized_existing_items.len()
        {
            return true;
        }
        return fresh_items.iter().enumerate().all(|(index, value)| {
            collect_normalized_string_mappings(
                value,
                &existing_items[index],
                &normalized_fresh_items[index],
                &normalized_existing_items[index],
                excluded_strings,
                forward,
                reverse,
            )
        });
    }
    if is_record(fresh)
        && is_record(existing)
        && is_record(normalized_fresh)
        && is_record(normalized_existing)
    {
        let fresh_object = fresh.as_object().unwrap();
        let existing_object = existing.as_object().unwrap();
        let normalized_fresh_object = normalized_fresh.as_object().unwrap();
        let normalized_existing_object = normalized_existing.as_object().unwrap();
        return fresh_object.iter().all(|(key, value)| {
            !existing_object.contains_key(key)
                || !normalized_fresh_object.contains_key(key)
                || !normalized_existing_object.contains_key(key)
                || collect_normalized_string_mappings(
                    value,
                    &existing_object[key],
                    &normalized_fresh_object[key],
                    &normalized_existing_object[key],
                    excluded_strings,
                    forward,
                    reverse,
                )
        });
    }
    let (Some(fresh_text), Some(existing_text), Some(normalized_text)) =
        (fresh.as_str(), existing.as_str(), normalized_fresh.as_str())
    else {
        return true;
    };
    if normalized_fresh != normalized_existing
        || fresh_text == existing_text
        || excluded_strings.contains(fresh_text)
        || excluded_strings.contains(existing_text)
    {
        return true;
    }
    let fresh_key = serde_json::to_string(&json!([normalized_text, fresh_text])).unwrap();
    let existing_key = serde_json::to_string(&json!([normalized_text, existing_text])).unwrap();
    if forward
        .get(&fresh_key)
        .is_some_and(|mapped| mapped != existing_text)
        || reverse
            .get(&existing_key)
            .is_some_and(|mapped| mapped != fresh_text)
    {
        return false;
    }
    forward.insert(fresh_key, existing_text.to_string());
    reverse.insert(existing_key, fresh_text.to_string());
    true
}

fn normalized_string_mappings(
    records: &[Map<String, Value>],
    fresh_records: &[Map<String, Value>],
    existing_records: &[Map<String, Value>],
    normalized_fresh: &[Map<String, Value>],
    normalized_existing: &[Map<String, Value>],
) -> Option<HashMap<String, String>> {
    let mut excluded_strings = HashSet::new();
    for record in fresh_records.iter().chain(existing_records.iter()) {
        for message in record_messages(record) {
            if let Some(id) = message.get("id").and_then(Value::as_str) {
                excluded_strings.insert(id.to_string());
            }
        }
    }
    let mut forward = HashMap::new();
    let mut reverse = HashMap::new();
    let mut existing_index = 0usize;
    for (record_index, record) in records.iter().enumerate() {
        let existing_record = existing_records.get(existing_index);
        let member_count = packed_times(record).map(|times| times.len()).unwrap_or(1);
        if record.get("type").and_then(Value::as_str) == Some("session/title")
            && existing_record
                .and_then(|existing| existing.get("type"))
                .and_then(Value::as_str)
                != Some("session/title")
        {
            continue;
        }
        if member_count > 1 {
            let end = existing_index + member_count;
            let existing_members = existing_records.get(existing_index..end).unwrap_or(&[]);
            if existing_members.len() != member_count
                || existing_members.iter().any(|member| {
                    member.get("type").and_then(Value::as_str) != Some("assistant/chunk")
                })
            {
                return None;
            }
        } else {
            let Some(existing_record) = existing_record else {
                return None;
            };
            if existing_record.get("type") != record.get("type") {
                return None;
            }
            if !collect_normalized_string_mappings(
                &Value::Object(record.clone()),
                &Value::Object(existing_record.clone()),
                &Value::Object(normalized_fresh.get(record_index)?.clone()),
                &Value::Object(normalized_existing.get(existing_index)?.clone()),
                &excluded_strings,
                &mut forward,
                &mut reverse,
            ) {
                return None;
            }
        }
        existing_index += member_count;
    }
    (existing_index == existing_records.len()).then_some(forward)
}

/// Rewrite a fresh replay-produced log so repeated refreshes do not churn volatile fixture fields.
pub fn stabilize_refresh_log(
    fresh: &str,
    existing: &str,
    replacements: &[FixtureReplacement],
    fresh_context: &NormalizeContext,
) -> Result<String> {
    let fresh_records = parse_jsonl_records(fresh)?;
    let stable = apply_fixture_replacements(fresh, replacements);
    let existing_records = logical_records(&parse_jsonl_records(existing)?);
    let mut records = parse_jsonl_records(&stable)?;
    let existing_context = fixture_context(existing)?;
    let normalized_fresh = normalized_refresh_records(&fresh_records, fresh_context)?;
    let normalized_existing = normalized_refresh_records(&existing_records, &existing_context)?;
    let string_mappings = normalized_string_mappings(
        &records,
        &fresh_records,
        &existing_records,
        &normalized_fresh,
        &normalized_existing,
    );
    let mut existing_index = 0usize;
    let mut previous_event_time: Option<i64> = None;
    for index in 0..records.len() {
        let mut record = records[index].clone();
        let existing_record = existing_records.get(existing_index);
        let member_count = packed_times(&record).map(|times| times.len()).unwrap_or(1);
        let inserted_title = record.get("type").and_then(Value::as_str) == Some("session/title")
            && existing_record
                .and_then(|existing| existing.get("type"))
                .and_then(Value::as_str)
                != Some("session/title");
        if inserted_title {
            let Some(time) = previous_event_time else {
                return Err(anyhow!(
                    "acp-snapshot: inserted title has no preceding event time"
                ));
            };
            record.insert("time".to_string(), Value::Number(time.into()));
        } else {
            if string_mappings.is_some()
                && member_count == 1
                && existing_record.is_some()
                && existing_record.unwrap().get("type") == record.get("type")
            {
                let preserved = preserve_normalized_volatiles(
                    &Value::Object(record.clone()),
                    &Value::Object(existing_record.unwrap().clone()),
                    &Value::Object(normalized_fresh[index].clone()),
                    &Value::Object(normalized_existing[existing_index].clone()),
                    string_mappings.as_ref().unwrap(),
                );
                record = preserved.as_object().cloned().ok_or_else(|| {
                    anyhow!("normalized volatile preservation must produce an object")
                })?;
                records[index] = record.clone();
            }
            let end = (existing_index + member_count).min(existing_records.len());
            preserve_packed_member_times(
                &mut record,
                &existing_records[existing_index.min(end)..end],
            );
            preserve_fixture_volatiles(&mut record, existing_record);
            existing_index += member_count;
        }
        if let Some(time) = record.get("time").and_then(Value::as_i64) {
            previous_event_time = Some(time);
        }
        records[index] = record;
    }
    Ok(records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n")
}

/// Check every selected role for tool/path defects and canonical prompt/identity storage.
pub async fn assert_session_fixture_storage(dir: &Path, scenario_name: &str) -> Result<()> {
    let files = session_fixtures(dir).await?;
    let mut current_fixtures = Vec::new();
    for file in &files {
        let fixture = fs::read_to_string(dir.join(file)).await?;
        let version = assert_session_fixture_version(file, &fixture)?;
        let unknown = unknown_tool_call_ids(&fixture)?;
        if !unknown.is_empty() {
            return Err(anyhow!(
                "{scenario_name}/{file} contains UNKNOWN_TOOL: {}",
                unknown.join(", ")
            ));
        }
        if fixture.contains("/private{{cwd}}") {
            return Err(anyhow!(
                "{scenario_name}/{file} carries a non-canonical macOS cwd token"
            ));
        }
        if version != u64::from(SESSION_FORMAT_VERSION) {
            continue;
        }
        current_fixtures.push(fixture.clone());
        if scrub_system_prompts(&fixture)? != fixture {
            return Err(anyhow!(
                "{scenario_name}/{file} carries an unscrubbed system prompt"
            ));
        }
        if scrub_tool_schemas(&fixture)? != fixture {
            return Err(anyhow!(
                "{scenario_name}/{file} carries unscrubbed tool schemas"
            ));
        }
        if !system_prompt_precedes_requests(&fixture)? {
            return Err(anyhow!(
                "{scenario_name}/{file} has a request/header with no preceding system/message",
            ));
        }
    }
    if redact_session_snapshot_ids(&current_fixtures)? != current_fixtures {
        return Err(anyhow!("{scenario_name}: identity redaction fixed point"));
    }
    Ok(())
}

fn class_of(scenario: &Scenario) -> &str {
    scenario.header_class.as_deref().unwrap_or("default")
}

/// Collection-time resolved suite metadata, replacing Vitest's hidden global registration state.
#[derive(Clone)]
pub struct SnapshotSuiteDefinition {
    pub options: SnapshotSuiteOptions,
    pub pinning_by_class: BTreeMap<String, String>,
    pub prompt_source_by_class: BTreeMap<String, String>,
    pub schema_source_by_class: BTreeMap<String, String>,
}

fn resolve_source(
    scenarios_by_name: &HashMap<String, usize>,
    scenarios: &[Scenario],
    pinning_scenario: &Scenario,
    system_prompt: bool,
    label: &str,
) -> Result<String> {
    let field = if system_prompt {
        pinning_scenario.system_prompt_source.as_deref()
    } else {
        pinning_scenario.tool_schemas_source.as_deref()
    };
    let source_name = field.unwrap_or(&pinning_scenario.name);
    let Some(index) = scenarios_by_name.get(source_name).copied() else {
        return Err(anyhow!(
            "acp-snapshot: {} names unknown {label} source \"{source_name}\"",
            pinning_scenario.name,
        ));
    };
    let source = &scenarios[index];
    if source.pins_header != Some(true) {
        return Err(anyhow!(
            "acp-snapshot: {} names non-pinning {label} source \"{source_name}\"",
            pinning_scenario.name,
        ));
    }
    let source_field = if system_prompt {
        source.system_prompt_source.as_deref()
    } else {
        source.tool_schemas_source.as_deref()
    };
    if source_field.is_some_and(|value| value != source.name) {
        return Err(anyhow!(
            "acp-snapshot: {} names {label} source \"{source_name}\", which does not own its sidecar",
            pinning_scenario.name,
        ));
    }
    let (source_count, pinning_count, count_field) = if system_prompt {
        (
            source.expected_prompt_changes.unwrap_or(0),
            pinning_scenario.expected_prompt_changes.unwrap_or(0),
            "expectedPromptChanges",
        )
    } else {
        (
            source.expected_header_changes.unwrap_or(0),
            pinning_scenario.expected_header_changes.unwrap_or(0),
            "expectedHeaderChanges",
        )
    };
    if source_count != pinning_count {
        return Err(anyhow!(
            "acp-snapshot: {} and {source_name} declare different {count_field} counts for shared {label}",
            pinning_scenario.name,
        ));
    }
    Ok(source.name.clone())
}

/// Validate the scenario table exactly as collection time does and return its resolved ownership maps.
pub fn define_acp_snapshot_suite(options: SnapshotSuiteOptions) -> Result<SnapshotSuiteDefinition> {
    let mut scenarios_by_name = HashMap::new();
    for (index, scenario) in options.scenarios.iter().enumerate() {
        if scenarios_by_name
            .insert(scenario.name.clone(), index)
            .is_some()
        {
            return Err(anyhow!(
                "acp-snapshot: duplicate scenario name \"{}\"",
                scenario.name
            ));
        }
        let fields = [
            (
                "systemPromptSource",
                scenario.system_prompt_source.is_some(),
            ),
            ("toolSchemasSource", scenario.tool_schemas_source.is_some()),
            (
                "expectedHeaderChanges",
                scenario.expected_header_changes.is_some(),
            ),
            (
                "expectedPromptChanges",
                scenario.expected_prompt_changes.is_some(),
            ),
        ];
        for (field, present) in fields {
            if present && scenario.pins_header != Some(true) {
                return Err(anyhow!(
                    "acp-snapshot: {}.{field} is only valid on a header-pinning scenario",
                    scenario.name,
                ));
            }
        }
    }

    let mut pinning_by_class = BTreeMap::new();
    for scenario in &options.scenarios {
        if scenario.pins_header != Some(true) {
            continue;
        }
        let class_name = class_of(scenario).to_string();
        if let Some(existing) = pinning_by_class.get(&class_name) {
            return Err(anyhow!(
                "acp-snapshot: header class \"{class_name}\" pinned by both {existing} and {}",
                scenario.name,
            ));
        }
        pinning_by_class.insert(class_name, scenario.name.clone());
    }
    for scenario in &options.scenarios {
        let class_name = class_of(scenario);
        if !pinning_by_class.contains_key(class_name) {
            return Err(anyhow!(
                "acp-snapshot: no scenario pins the request-header content of class \"{class_name}\" (needed by {})",
                scenario.name,
            ));
        }
    }

    let mut prompt_source_by_class = BTreeMap::new();
    let mut schema_source_by_class = BTreeMap::new();
    for (class_name, pin_name) in &pinning_by_class {
        let pin = &options.scenarios[scenarios_by_name[pin_name]];
        prompt_source_by_class.insert(
            class_name.clone(),
            resolve_source(
                &scenarios_by_name,
                &options.scenarios,
                pin,
                true,
                "system-prompt snapshot",
            )?,
        );
        schema_source_by_class.insert(
            class_name.clone(),
            resolve_source(
                &scenarios_by_name,
                &options.scenarios,
                pin,
                false,
                "tool-schema snapshot",
            )?,
        );
    }
    Ok(SnapshotSuiteDefinition {
        options,
        pinning_by_class,
        prompt_source_by_class,
        schema_source_by_class,
    })
}

/// Validate committed fixture inventory, sidecars, uniqueness, and canonical session storage.
///
/// This is the Rust executable form of the TypeScript `describe('snapshot fixtures')` block.
pub async fn validate_snapshot_fixtures(definition: &SnapshotSuiteDefinition) -> Result<()> {
    let options = &definition.options;
    let mut read = fs::read_dir(&options.snapshots_dir)
        .await
        .with_context(|| format!("failed to read {}", options.snapshots_dir.display()))?;
    let mut on_disk = Vec::new();
    while let Some(entry) = read.next_entry().await? {
        if entry.file_type().await?.is_dir() {
            on_disk.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    on_disk.sort();
    let mut registered = options
        .scenarios
        .iter()
        .map(|scenario| scenario.name.clone())
        .collect::<Vec<_>>();
    registered.sort();
    if on_disk != registered {
        return Err(anyhow!(
            "snapshot scenario directories differ: on disk [{}], registered [{}]",
            on_disk.join(", "),
            registered.join(", "),
        ));
    }

    let prompt_owners = definition
        .prompt_source_by_class
        .values()
        .cloned()
        .collect::<HashSet<_>>();
    let schema_owners = definition
        .schema_source_by_class
        .values()
        .cloned()
        .collect::<HashSet<_>>();

    for scenario in &options.scenarios {
        let dir = options.snapshots_dir.join(&scenario.name);
        let mut read = fs::read_dir(&dir).await?;
        let mut files = Vec::new();
        while let Some(entry) = read.next_entry().await? {
            if entry.file_type().await?.is_file() {
                files.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        let manifest_path = dir.join("snapshot.yml");
        if !manifest_path.exists() {
            return Err(anyhow!("{}/snapshot.yml", scenario.name));
        }
        let manifest = parse_snapshot_manifest(
            &fs::read_to_string(&manifest_path).await?,
            &manifest_path.to_string_lossy(),
        )
        .map_err(|error| anyhow!(error.to_string()))?;
        let expected_profile = options.agent.profile.as_deref().unwrap_or("acp");
        let actual_profile = serde_json::to_value(manifest.profile)?
            .as_str()
            .unwrap_or("")
            .to_string();
        if actual_profile != expected_profile {
            return Err(anyhow!("{}: manifest profile", scenario.name));
        }
        if manifest.session.is_some() {
            return Err(anyhow!(
                "{}: ACP scenarios own their session",
                scenario.name
            ));
        }
        let child_indices = |pattern: &Regex| {
            files
                .iter()
                .filter_map(|file| pattern.captures(file))
                .filter_map(|captures| {
                    captures
                        .get(1)
                        .and_then(|m| m.as_str().parse::<usize>().ok())
                })
                .collect::<HashSet<_>>()
        };
        let schema_pattern = Regex::new(r"^tool-schemas\.([1-9]\d*)\.expected\.json$").unwrap();
        let schema_indices = child_indices(&schema_pattern);
        if schema_indices
            != scenario
                .pins_child_tool_schemas
                .clone()
                .unwrap_or_default()
                .into_iter()
                .collect()
        {
            return Err(anyhow!(
                "{}: child tool-schema sidecars must match `pinsChildToolSchemas`",
                scenario.name,
            ));
        }
        let prompt_pattern = Regex::new(r"^system-prompt\.([1-9]\d*)\.expected\.md$").unwrap();
        let prompt_indices = child_indices(&prompt_pattern);
        if prompt_indices
            != scenario
                .pins_child_system_prompts
                .clone()
                .unwrap_or_default()
                .into_iter()
                .collect()
        {
            return Err(anyhow!(
                "{}: child system-prompt sidecars must match `pinsChildSystemPrompts`",
                scenario.name,
            ));
        }
        for required in ["input.json", "stdout.expected.jsonl"] {
            if !dir.join(required).exists() {
                return Err(anyhow!("{}/{required}", scenario.name));
            }
        }
        if dir.join(WINDOWS_STDOUT_SNAPSHOT).exists()
            != (scenario.pins_native_windows_stdout == Some(true))
        {
            return Err(anyhow!(
                "{}/{} presence must match `pinsNativeWindowsStdout`",
                scenario.name,
                WINDOWS_STDOUT_SNAPSHOT,
            ));
        }
        if dir.join("replay.override.json").exists() != (scenario.overridden == Some(true)) {
            return Err(anyhow!(
                "{}/replay.override.json presence must match `overridden`",
                scenario.name,
            ));
        }
        if dir.join(SYSTEM_PROMPT_SNAPSHOT).exists() != prompt_owners.contains(&scenario.name) {
            return Err(anyhow!(
                "{}/{} presence must match snapshot-source ownership",
                scenario.name,
                SYSTEM_PROMPT_SNAPSHOT,
            ));
        }
        if dir.join(TOOL_SCHEMAS_SNAPSHOT).exists() != schema_owners.contains(&scenario.name) {
            return Err(anyhow!(
                "{}/{} presence must match snapshot-source ownership",
                scenario.name,
                TOOL_SCHEMAS_SNAPSHOT,
            ));
        }
        session_fixtures(&dir).await?;
    }

    for (class_name, pin_name) in &definition.pinning_by_class {
        let scenario = options
            .scenarios
            .iter()
            .find(|scenario| scenario.name == *pin_name)
            .expect("pinning names are validated");
        let prompt_source_name = &definition.prompt_source_by_class[class_name];
        let schema_source_name = &definition.schema_source_by_class[class_name];
        let fixture_dir = options.snapshots_dir.join(&scenario.name);
        let fixture_files = session_fixtures(&fixture_dir).await?;
        let fixture = fs::read_to_string(fixture_dir.join(&fixture_files[0])).await?;
        let context = fixture_context(&fixture)?;
        let headers = pinning_header_payloads(&fixture, &context)?;
        if headers.len() != 1 + scenario.expected_header_changes.unwrap_or(0) {
            return Err(anyhow!(
                "{}: unexpected request/header count",
                scenario.name
            ));
        }
        let prompt_path = options
            .snapshots_dir
            .join(prompt_source_name)
            .join(SYSTEM_PROMPT_SNAPSHOT);
        let prompt_snapshot = fs::read_to_string(&prompt_path).await?;
        let schema_path = options
            .snapshots_dir
            .join(schema_source_name)
            .join(TOOL_SCHEMAS_SNAPSHOT);
        let tool_schemas_snapshot_text = fs::read_to_string(&schema_path).await?;
        let tool_schemas = parse_tool_schemas_snapshot(&tool_schemas_snapshot_text)?;
        let mut schema_sets = vec![tool_schemas.initial.clone()];
        schema_sets.extend(tool_schemas.changes.clone());
        if schema_sets.len() != headers.len() {
            return Err(anyhow!(
                "{schema_source_name}: tool-schema sequence must match {}'s header sequence",
                scenario.name,
            ));
        }
        for (index, header) in headers.iter().enumerate() {
            restore_pinned_tool_schemas(header, &schema_sets[index]).map_err(|error| {
                anyhow!(
                    "{}: tools must use the sidecar token: {error}",
                    scenario.name
                )
            })?;
        }
        if prompt_snapshot.is_empty() {
            return Err(anyhow!(
                "{prompt_source_name}/{SYSTEM_PROMPT_SNAPSHOT} must not be empty",
            ));
        }
        if !prompt_snapshot.ends_with('\n') {
            return Err(anyhow!(
                "{prompt_source_name}/{SYSTEM_PROMPT_SNAPSHOT} must end in a newline",
            ));
        }
        if parse_system_prompt_snapshot(&prompt_snapshot).changes.len()
            != scenario.expected_prompt_changes.unwrap_or(0)
        {
            return Err(anyhow!(
                "{prompt_source_name}: prompt change count must match {}'s expectedPromptChanges",
                scenario.name,
            ));
        }
        if normalized_system_prompts(&fixture, &context)?.len()
            != 1 + scenario.expected_prompt_changes.unwrap_or(0)
        {
            return Err(anyhow!(
                "{}: a pinning fixture must carry exactly its declared system/message count",
                scenario.name,
            ));
        }
        if tool_schemas_snapshot_text
            != format_tool_schemas_snapshot(&tool_schemas.initial, &tool_schemas.changes)
        {
            return Err(anyhow!(
                "{schema_source_name}/{TOOL_SCHEMAS_SNAPSHOT} must use canonical JSON formatting",
            ));
        }
        if header_change_count(&fixture)? != scenario.expected_header_changes.unwrap_or(0) {
            return Err(anyhow!(
                "{}: a pinning fixture must carry exactly its declared changed headers",
                scenario.name,
            ));
        }
    }

    let mut prompts = Vec::new();
    for owner in &prompt_owners {
        prompts.push(NamedSnapshotContent {
            path: format!("{owner}/{SYSTEM_PROMPT_SNAPSHOT}"),
            content: fs::read_to_string(
                options
                    .snapshots_dir
                    .join(owner)
                    .join(SYSTEM_PROMPT_SNAPSHOT),
            )
            .await?,
        });
    }
    let mut schemas = Vec::new();
    for owner in &schema_owners {
        schemas.push(NamedSnapshotContent {
            path: format!("{owner}/{TOOL_SCHEMAS_SNAPSHOT}"),
            content: fs::read_to_string(
                options
                    .snapshots_dir
                    .join(owner)
                    .join(TOOL_SCHEMAS_SNAPSHOT),
            )
            .await?,
        });
    }
    assert_unique_snapshot_contents("system-prompt", &prompts)?;
    assert_unique_snapshot_contents("tool-schema", &schemas)?;

    for scenario in &options.scenarios {
        let dir = options.snapshots_dir.join(&scenario.name);
        let files = session_fixtures(&dir).await?;
        for index in scenario.pins_child_tool_schemas.clone().unwrap_or_default() {
            if files.get(index).is_none() {
                return Err(anyhow!(
                    "{}: child schema pin {index} must name an existing session.<n>.jsonl fixture",
                    scenario.name,
                ));
            }
            let file = child_tool_schemas_snapshot(index);
            let sidecar = fs::read_to_string(dir.join(&file)).await?;
            let parsed = parse_tool_schemas_snapshot(&sidecar)?;
            if sidecar != format_tool_schemas_snapshot(&parsed.initial, &parsed.changes) {
                return Err(anyhow!(
                    "{}/{} must use canonical JSON formatting",
                    scenario.name,
                    file
                ));
            }
            if parsed.initial.is_empty() {
                return Err(anyhow!(
                    "{}/{} must pin at least one schema",
                    scenario.name,
                    file
                ));
            }
        }
        for index in scenario
            .pins_child_system_prompts
            .clone()
            .unwrap_or_default()
        {
            if files.get(index).is_none() {
                return Err(anyhow!(
                    "{}: child prompt pin {index} must name an existing session.<n>.jsonl fixture",
                    scenario.name,
                ));
            }
            let file = child_system_prompt_snapshot(index);
            let sidecar = fs::read_to_string(dir.join(&file)).await?;
            let class_name = class_of(scenario);
            let prompt_source_name = &definition.prompt_source_by_class[class_name];
            let class_pin = fs::read_to_string(
                options
                    .snapshots_dir
                    .join(prompt_source_name)
                    .join(SYSTEM_PROMPT_SNAPSHOT),
            )
            .await?;
            assert_child_system_prompt_snapshot(
                &sidecar,
                &initial_system_prompt_snapshot(&class_pin),
                &format!("{}/{}", scenario.name, file),
            )?;
        }
    }

    for scenario in &options.scenarios {
        assert_session_fixture_storage(&options.snapshots_dir.join(&scenario.name), &scenario.name)
            .await?;
    }
    Ok(())
}

fn harness_mode(mode: SnapshotSessionWriteMode) -> crate::units::u043a::harness::SnapshotMode {
    match mode {
        SnapshotSessionWriteMode::Record => crate::units::u043a::harness::SnapshotMode::Record,
        SnapshotSessionWriteMode::Replay | SnapshotSessionWriteMode::Refresh => {
            crate::units::u043a::harness::SnapshotMode::Replay
        }
    }
}

fn normalize_options_for_mode(
    cwd_path_mode: CwdPathMode,
) -> crate::units::u043a::normalize_internal::NormalizeOptions {
    crate::units::u043a::normalize_internal::NormalizeOptions {
        cwd_path_mode,
        identity_mode: Default::default(),
    }
}

async fn expect_file_text(path: &Path, actual: &str, update: bool, label: &str) -> Result<()> {
    if update {
        fs::write(path, actual).await?;
        return Ok(());
    }
    let expected = fs::read_to_string(path).await?;
    if expected != actual {
        return Err(anyhow!("{label} mismatch"));
    }
    Ok(())
}

/// Execute one scenario in a validated snapshot suite.
///
/// This is the native Rust equivalent of the Vitest test body registered by
/// `defineAcpSnapshotSuite`; it returns `false` when the platform/mode skip rule
/// selects the scenario out.
pub async fn execute_snapshot_scenario(
    definition: &SnapshotSuiteDefinition,
    scenario_name: &str,
    platform: &str,
    update_expected_outputs: bool,
    prompt_claims: &mut HashMap<String, SharedSnapshotClaim>,
    schema_claims: &mut HashMap<String, SharedSnapshotClaim>,
) -> Result<bool> {
    let options = &definition.options;
    let scenario = options
        .scenarios
        .iter()
        .find(|scenario| scenario.name == scenario_name)
        .ok_or_else(|| anyhow!("unregistered snapshot scenario: {scenario_name}"))?;
    let recording = options.mode == SnapshotSessionWriteMode::Record;
    let refreshing = options.mode == SnapshotSessionWriteMode::Refresh;
    if scenario_skipped(scenario, recording, platform, options.has_pwsh) {
        return Ok(false);
    }

    let dir = options.snapshots_dir.join(&scenario.name);
    let manifest_path = dir.join("snapshot.yml");
    let manifest = parse_snapshot_manifest(
        &fs::read_to_string(&manifest_path).await?,
        &manifest_path.to_string_lossy(),
    )
    .map_err(|error| anyhow!(error.to_string()))?;
    let input: crate::units::u043a::harness::InputScript =
        serde_json::from_str(&fs::read_to_string(dir.join("input.json")).await?)?;
    let override_file = dir.join("replay.override.json");
    let workspace_dir = dir.join("workspace");
    let mut fixture_files = if recording {
        Vec::new()
    } else {
        session_fixture_names(&read_file_names(&dir).await?)?
    };
    let child_fixture_files = fixture_files.iter().skip(1).cloned().collect::<Vec<_>>();
    let primary_fixture_file = fixture_files
        .first()
        .cloned()
        .unwrap_or_else(|| session_fixture_name(0, 0));
    let compares_log = scenario
        .compares_log
        .unwrap_or(scenario.has_model_turn && manifest.session_format.is_none());

    let result = crate::units::u043a::harness::run_scenario(
        input,
        crate::units::u043a::harness::RunOptions {
            agent: options.agent.clone(),
            mode: harness_mode(options.mode),
            env: scenario.env.clone().unwrap_or_default(),
            fixture_file: dir
                .join(&primary_fixture_file)
                .to_string_lossy()
                .into_owned(),
            override_file: override_file
                .exists()
                .then(|| override_file.to_string_lossy().into_owned()),
            child_files: (!recording && !child_fixture_files.is_empty()).then(|| {
                child_fixture_files
                    .iter()
                    .map(|file| dir.join(file).to_string_lossy().into_owned())
                    .collect()
            }),
            workspace_dir: workspace_dir
                .exists()
                .then(|| workspace_dir.to_string_lossy().into_owned()),
            prepare_workspace: scenario.prepare_workspace.clone(),
            workspace_parent: scenario.workspace_parent.clone(),
            config_path: scenario.config_path.clone(),
        },
    )
    .await?;

    reconcile_catalog_creation_times(
        &result
            .session_logs
            .iter()
            .map(|log| log.content.clone())
            .collect::<Vec<_>>(),
        "validate",
    )?;
    for log in &result.session_logs {
        let unknown = unknown_tool_call_ids(&log.content)?;
        if !unknown.is_empty() {
            return Err(anyhow!(
                "session {}: snapshot scenarios must not accept UNKNOWN_TOOL",
                log.id
            ));
        }
    }

    let mut session_ids = Vec::new();
    if let Some(id) = &result.session_id {
        session_ids.push(id.clone());
    }
    session_ids.extend(result.session_logs.iter().map(|log| log.id.clone()));
    let ctx = NormalizeContext {
        session_ids,
        cwd: result.cwd.clone(),
        cwd_aliases: result.cwd_aliases.clone(),
    };
    let child_schema_pins = scenario.pins_child_tool_schemas.clone().unwrap_or_default();
    let child_prompt_pins = scenario
        .pins_child_system_prompts
        .clone()
        .unwrap_or_default();
    let portable_fixture = |log: &str| -> Result<String> {
        if scenario.workspace_parent.is_none() {
            tokenize_session_fixture_cwd(log, None)
        } else {
            Ok(log.to_string())
        }
    };
    let writes_session_fixtures = writes_current_session_fixtures(&manifest, options.mode)
        && ((recording && scenario.recorded && scenario.has_model_turn)
            || (refreshing && compares_log));
    if writes_session_fixtures {
        if result.session_logs.is_empty() {
            return Err(anyhow!(
                "{:?} produced no session log to harvest",
                options.mode
            ));
        }
        if refreshing && result.session_logs.len() != fixture_files.len() {
            return Err(anyhow!(
                "expected {} session logs (parent + children)",
                fixture_files.len()
            ));
        }
        let output_fixture_files = result
            .session_logs
            .iter()
            .enumerate()
            .map(|(index, log)| {
                session_fixture_name(
                    index,
                    session_header_version(&log.content, &format!("harvested Session {index}"))
                        .unwrap_or(0),
                )
            })
            .collect::<Vec<_>>();
        let mut existing_fixtures = Vec::new();
        for index in 0..output_fixture_files.len() {
            existing_fixtures.push(match fixture_files.get(index) {
                Some(file) => fs::read_to_string(dir.join(file)).await?,
                None => String::new(),
            });
        }
        let refresh_replacements = if refreshing {
            refresh_fixture_replacements(&result.session_logs, &existing_fixtures)?
        } else {
            Vec::new()
        };
        let mut fresh = Vec::new();
        for (index, log) in result.session_logs.iter().enumerate() {
            let content = if refreshing {
                stabilize_refresh_log(
                    &log.content,
                    &existing_fixtures[index],
                    &refresh_replacements,
                    &ctx,
                )?
            } else {
                log.content.clone()
            };
            fresh.push(scrub_session_snapshot(&portable_fixture(&content)?)?);
        }
        let stable = stabilize_fixture_message_ids(
            &reconcile_catalog_creation_times(&fresh, "preserve-headers")?,
            &existing_fixtures,
        )?;
        let output_fixtures = redact_session_snapshot_ids(&stable)?;
        for (index, fixture) in output_fixtures.iter().enumerate() {
            fs::write(dir.join(&output_fixture_files[index]), fixture).await?;
        }
        fixture_files = output_fixture_files;

        if scenario.pins_header == Some(true) {
            let primary = result
                .session_logs
                .first()
                .ok_or_else(|| anyhow!("missing primary session log"))?;
            let prompts = normalized_system_prompts(&primary.content, &ctx)?;
            if prompts.len() != 1 + scenario.expected_prompt_changes.unwrap_or(0) {
                return Err(anyhow!(
                    "{}: produced a system prompt count that differs from 1 + expectedPromptChanges",
                    scenario.name
                ));
            }
            let prompt_snapshot = format_system_prompt_snapshot(&prompts[0], &prompts[1..]);
            let prompt_source = &definition.prompt_source_by_class[class_of(scenario)];
            let prompt_path = options
                .snapshots_dir
                .join(prompt_source)
                .join(SYSTEM_PROMPT_SNAPSHOT);
            claim_shared_snapshot(
                prompt_claims,
                &prompt_path.to_string_lossy(),
                &scenario.name,
                &prompt_snapshot,
            )?;
            fs::write(&prompt_path, prompt_snapshot).await?;

            let schema_sets = tool_schemas_from(&pinning_header_payloads(&primary.content, &ctx)?);
            if schema_sets.len() != 1 + scenario.expected_header_changes.unwrap_or(0) {
                return Err(anyhow!(
                    "{}: produced a tool-schema count that differs from 1 + expectedHeaderChanges",
                    scenario.name
                ));
            }
            let schema_snapshot = format_tool_schemas_snapshot(&schema_sets[0], &schema_sets[1..]);
            let schema_source = &definition.schema_source_by_class[class_of(scenario)];
            let schema_path = options
                .snapshots_dir
                .join(schema_source)
                .join(TOOL_SCHEMAS_SNAPSHOT);
            claim_shared_snapshot(
                schema_claims,
                &schema_path.to_string_lossy(),
                &scenario.name,
                &schema_snapshot,
            )?;
            fs::write(&schema_path, schema_snapshot).await?;
        }
        for index in &child_schema_pins {
            let log = result.session_logs.get(*index).ok_or_else(|| {
                anyhow!("no child session log at index {index} to snapshot schemas from")
            })?;
            let schema_sets = tool_schemas_from(&pinning_header_payloads(&log.content, &ctx)?);
            if schema_sets.is_empty() {
                return Err(anyhow!(
                    "child {index} produced no tool schemas to snapshot"
                ));
            }
            fs::write(
                dir.join(child_tool_schemas_snapshot(*index)),
                format_tool_schemas_snapshot(&schema_sets[0], &schema_sets[1..]),
            )
            .await?;
        }
        for index in &child_prompt_pins {
            let log = result.session_logs.get(*index).ok_or_else(|| {
                anyhow!("no child session log at index {index} to snapshot a prompt from")
            })?;
            let prompts = normalized_system_prompts(&log.content, &ctx)?;
            if prompts.is_empty() {
                return Err(anyhow!(
                    "child {index} produced no system prompt to snapshot"
                ));
            }
            fs::write(
                dir.join(child_system_prompt_snapshot(*index)),
                format_system_prompt_snapshot(&prompts[0], &[]),
            )
            .await?;
        }
    }

    for expected in stdout_expected_variants(scenario, platform) {
        let stdout = crate::units::u043a::normalize_internal::normalize_stdout(
            &result.raw_stdout,
            &ctx,
            &normalize_options_for_mode(expected.cwd_path_mode),
        )?;
        expect_file_text(
            &dir.join(&expected.file),
            &stdout,
            refreshing || update_expected_outputs,
            &expected.file,
        )
        .await?;
    }

    if compares_log {
        if result.session_logs.len() != fixture_files.len() {
            return Err(anyhow!(
                "this scenario must persist one log per session fixture"
            ));
        }
        let harvested = result
            .session_logs
            .iter()
            .map(|log| log.content.clone())
            .collect::<Vec<_>>();
        let mut fixtures = Vec::new();
        for file in &fixture_files {
            fixtures.push(fs::read_to_string(dir.join(file)).await?);
        }
        let fixture_contexts = fixtures
            .iter()
            .map(|fixture| fixture_context(fixture))
            .collect::<Result<Vec<_>>>()?;
        let fixture_ctx = NormalizeContext {
            session_ids: fixture_contexts
                .iter()
                .flat_map(|context| context.session_ids.clone())
                .collect(),
            cwd: fixture_contexts
                .first()
                .map(|context| context.cwd.clone())
                .unwrap_or_default(),
            cwd_aliases: Vec::new(),
        };
        let comparison =
            crate::units::u043a::normalize_internal::SessionSnapshotComparisonOptions {
                native_writer_output: true,
                ..Default::default()
            };
        let actual = normalize_session_snapshots(&harvested, &ctx, &comparison)?;
        let expected = normalize_session_snapshots(&fixtures, &fixture_ctx, &comparison)?;
        for (index, actual_log) in actual.iter().enumerate() {
            if Some(actual_log) != expected.get(index) {
                return Err(anyhow!(
                    "{} mismatch",
                    fixture_files
                        .get(index)
                        .cloned()
                        .unwrap_or_else(|| format!("session.{index}.jsonl"))
                ));
            }
        }
    }

    // Validate live headers and prompts against the class/child pins.
    let class_name = class_of(scenario);
    let pinning_name = &definition.pinning_by_class[class_name];
    let prompt_source_name = &definition.prompt_source_by_class[class_name];
    let schema_source_name = &definition.schema_source_by_class[class_name];
    let pinning_dir = options.snapshots_dir.join(pinning_name);
    let pinning_files = session_fixture_names(&read_file_names(&pinning_dir).await?)?;
    let pinned_fixture = fs::read_to_string(pinning_dir.join(&pinning_files[0])).await?;
    let pinned_context = fixture_context(&pinned_fixture)?;
    let pinned = pinning_header_payloads(&pinned_fixture, &pinned_context)?;
    let prompt_snapshot = fs::read_to_string(
        options
            .snapshots_dir
            .join(prompt_source_name)
            .join(SYSTEM_PROMPT_SNAPSHOT),
    )
    .await?;
    let initial_prompt_snapshot = initial_system_prompt_snapshot(&prompt_snapshot);
    let tool_schemas = parse_tool_schemas_snapshot(
        &fs::read_to_string(
            options
                .snapshots_dir
                .join(schema_source_name)
                .join(TOOL_SCHEMAS_SNAPSHOT),
        )
        .await?,
    )?;
    let mut pinned_schema_sets = vec![tool_schemas.initial.clone()];
    pinned_schema_sets.extend(tool_schemas.changes.clone());
    let pinned_headers = pinned
        .iter()
        .enumerate()
        .map(|(index, header)| restore_pinned_tool_schemas(header, &pinned_schema_sets[index]))
        .collect::<Result<Vec<_>>>()?;
    let mut child_pinned_schemas = HashMap::new();
    for index in &child_schema_pins {
        let parsed = parse_tool_schemas_snapshot(
            &fs::read_to_string(dir.join(child_tool_schemas_snapshot(*index))).await?,
        )?;
        let mut sets = vec![parsed.initial];
        sets.extend(parsed.changes);
        child_pinned_schemas.insert(*index, sets);
    }
    let mut child_pinned_prompts = HashMap::new();
    for index in &child_prompt_pins {
        child_pinned_prompts.insert(
            *index,
            fs::read_to_string(dir.join(child_system_prompt_snapshot(*index))).await?,
        );
    }
    for (log_index, log) in result.session_logs.iter().enumerate() {
        let pins_primary = scenario.pins_header == Some(true) && log_index == 0;
        let expected_changes = if pins_primary {
            scenario.expected_header_changes.unwrap_or(0)
        } else {
            0
        };
        let expected_prompt_changes = if pins_primary {
            scenario.expected_prompt_changes.unwrap_or(0)
        } else {
            0
        };
        if header_change_count(&log.content)? != expected_changes {
            return Err(anyhow!("session {}: changed request/header count", log.id));
        }
        let header_events = normalized_header_events(&log.content, &ctx)?;
        let prompts = normalized_system_prompts(&log.content, &ctx)?;
        let schema_sets = normalized_tool_schemas(&log.content, &ctx)?;
        if schema_sets.len() != header_events.len() {
            return Err(anyhow!(
                "session {}: every request/header must carry an array-valued tools field",
                log.id
            ));
        }
        if !header_events.is_empty() {
            if !system_prompt_precedes_requests(&log.content)? {
                return Err(anyhow!(
                    "session {}: a system/message must precede the first request/header",
                    log.id
                ));
            }
            if prompts.len() != 1 + expected_prompt_changes {
                return Err(anyhow!("session {}: system/message count", log.id));
            }
        }
        let mut revision = 0usize;
        for event in &header_events {
            if event.reason.as_str() == Some("change") {
                revision += 1;
            }
            let class_pin = pinned_headers
                .get(if expected_changes > 0 { revision } else { 0 })
                .ok_or_else(|| {
                    anyhow!("pinning fixture lacks request/header revision {revision}")
                })?;
            let expected = if let Some(child_sets) = child_pinned_schemas.get(&log_index) {
                let mut object = class_pin.as_object().cloned().unwrap_or_default();
                object.insert(
                    "tools".to_string(),
                    Value::Array(child_sets.get(revision).cloned().unwrap_or_default()),
                );
                Value::Object(object)
            } else {
                class_pin.clone()
            };
            if event.header != expected {
                return Err(anyhow!(
                    "session {}: request/header diverged from the pinned ({pinning_name}) header",
                    log.id
                ));
            }
        }
        if expected_prompt_changes == 0 {
            for prompt in &prompts {
                let expected_prompt = child_pinned_prompts
                    .get(&log_index)
                    .cloned()
                    .unwrap_or_else(|| initial_prompt_snapshot.clone());
                if format_system_prompt_snapshot(prompt, &[]) != expected_prompt {
                    return Err(anyhow!(
                        "session {}: system prompt diverged from its pinned snapshot",
                        log.id
                    ));
                }
            }
        }
        if pins_primary {
            let pinning_schemas = tool_schemas_from(&pinning_header_payloads(&log.content, &ctx)?);
            if format_system_prompt_snapshot(&prompts[0], &prompts[1..]) != prompt_snapshot {
                return Err(anyhow!(
                    "session {}: changed system prompts diverged from {prompt_source_name}/{SYSTEM_PROMPT_SNAPSHOT}",
                    log.id
                ));
            }
            if format_tool_schemas_snapshot(&pinning_schemas[0], &pinning_schemas[1..])
                != fs::read_to_string(
                    options
                        .snapshots_dir
                        .join(schema_source_name)
                        .join(TOOL_SCHEMAS_SNAPSHOT),
                )
                .await?
            {
                return Err(anyhow!(
                    "session {}: changed tool schemas diverged from {schema_source_name}/{TOOL_SCHEMAS_SNAPSHOT}",
                    log.id
                ));
            }
        }
    }

    if manifest
        .workspace
        .as_ref()
        .is_some_and(|workspace| workspace.final_ == Some(true))
    {
        let expected_workspace =
            capture_expected_workspace_snapshot(dir.join("workspace.expected")).await?;
        if result.final_workspace != expected_workspace {
            return Err(anyhow!("{}: complete final workspace", scenario.name));
        }
    } else if result.final_workspace != result.initial_workspace {
        return Err(anyhow!(
            "{}: a changed workspace requires workspace.final",
            scenario.name
        ));
    }
    Ok(true)
}

async fn read_file_names(dir: &Path) -> Result<Vec<String>> {
    let mut entries = fs::read_dir(dir).await?;
    let mut files = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        if entry.file_type().await?.is_file() {
            files.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(files)
}

/// Execute every non-skipped scenario in registration order.
pub async fn execute_acp_snapshot_suite(
    definition: &SnapshotSuiteDefinition,
    platform: &str,
    update_expected_outputs: bool,
) -> Result<Vec<String>> {
    let mut prompt_claims = HashMap::new();
    let mut schema_claims = HashMap::new();
    let mut executed = Vec::new();
    let names = definition
        .options
        .scenarios
        .iter()
        .map(|scenario| scenario.name.clone())
        .collect::<Vec<_>>();
    for name in names {
        if execute_snapshot_scenario(
            definition,
            &name,
            platform,
            update_expected_outputs,
            &mut prompt_claims,
            &mut schema_claims,
        )
        .await?
        {
            executed.push(name);
        }
    }
    Ok(executed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenario_skip_and_stdout_variants_match_platform_rules() {
        let mut scenario = Scenario::new("case", true, true);
        assert!(!scenario_skipped(&scenario, false, "linux", None));
        assert!(!scenario_skipped(&scenario, true, "linux", None));
        scenario.pins_native_windows_stdout = Some(true);
        assert_eq!(stdout_expected_variants(&scenario, "linux").len(), 1);
        assert_eq!(stdout_expected_variants(&scenario, "win32").len(), 2);
    }

    #[test]
    fn shared_snapshot_claims_reject_divergence() {
        let mut claims = HashMap::new();
        claim_shared_snapshot(&mut claims, "source", "one", "content").unwrap();
        claim_shared_snapshot(&mut claims, "source", "two", "content").unwrap();
        assert!(claim_shared_snapshot(&mut claims, "source", "two", "other").is_err());
    }

    #[test]
    fn prompt_snapshots_round_trip_changes() {
        let text = format_system_prompt_snapshot(
            "initial",
            &["second".to_string(), "third\n".to_string()],
        );
        let parsed = parse_system_prompt_snapshot(&text);
        assert_eq!(parsed.initial, "initial\n");
        assert_eq!(parsed.changes, vec!["second\n", "third\n"]);
    }

    #[test]
    fn tool_schema_sidecars_validate_shape_and_restore_tokens() {
        let schemas = vec![json!({"name":"read","inputSchema":{}})];
        let text = format_tool_schemas_snapshot(&schemas, &[]);
        let parsed = parse_tool_schemas_snapshot(&text).unwrap();
        assert_eq!(parsed.initial, schemas);
        let restored =
            restore_pinned_tool_schemas(&json!({"tools":"{{tools}}"}), &schemas).unwrap();
        assert_eq!(restored["tools"], json!(schemas));
    }

    #[test]
    fn unknown_tool_ids_are_reported() {
        let log = concat!(
            "{\"type\":\"session\",\"id\":\"s\"}\n",
            "{\"type\":\"tool/result\",\"data\":{\"message\":{\"source\":{\"callId\":\"call-1\"}},\"error\":{\"code\":\"UNKNOWN_TOOL\"}}}\n"
        );
        assert_eq!(unknown_tool_call_ids(log).unwrap(), vec!["call-1"]);
    }
}
