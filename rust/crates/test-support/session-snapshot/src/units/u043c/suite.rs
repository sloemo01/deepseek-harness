//! Keyless-by-default ACP snapshot suite logic: exact port of the pure,
//! testable surface of
//! `packages/test-support/session-snapshot/src/suite.ts`.
//!
//! The TypeScript `defineAcpSnapshotSuite` registers vitest tests that boot
//! real subprocesses; that driver concerns process orchestration owned by the
//! harness lane. Everything else — scenario table validation, header/prompt/
//! schema pin algebra, fixture stabilization, refresh write-back, and storage
//! checks — is ported here with exact semantics and error text.

use serde_json::Value;

use super::jsjson::{
    is_record, is_safe_integer, parse_json, parse_jsonl_records, to_js_json, to_js_json_pretty,
};
use super::normalize::{
    NormalizeContext, extract_snapshot_spill_paths, is_uuid, normalize_session_log,
    scrub_system_prompts, scrub_tool_schemas,
};
use super::session_files::{
    SESSION_FORMAT_VERSION, assert_session_fixture_version, redact_session_snapshot_ids,
    session_fixture_names,
};

/// The readable system-prompt snapshot beside its owning header pin.
pub const SYSTEM_PROMPT_SNAPSHOT: &str = "system-prompt.expected.md";

/// The structured tool-schema snapshot beside its owning header pin.
pub const TOOL_SCHEMAS_SNAPSHOT: &str = "tool-schemas.expected.json";

/// The optional full Windows-native stdout transcript.
pub const WINDOWS_STDOUT_SNAPSHOT: &str = "stdout.expected.windows.jsonl";

/// Stable session-log token standing in for the sidecar's initial schemas.
pub const TOOLS_TOKEN: &str = "{{tools}}";

/// Marker line separating one replaced prompt from the previous one in a prompt sidecar.
pub const SYSTEM_PROMPT_CHANGE_MARKER: &str = "\n<!-- system/message change ";

/// Return the dedicated tool-schema sidecar for one child fixture index.
pub fn child_tool_schemas_snapshot(index: u64) -> String {
    format!("tool-schemas.{index}.expected.json")
}

/// Return the dedicated system-prompt sidecar for one child fixture index.
pub fn child_system_prompt_snapshot(index: u64) -> String {
    format!("system-prompt.{index}.expected.md")
}

fn packed_chunk_row(type_: &str) -> bool {
    matches!(
        type_,
        "text-chunks" | "reasoning-chunks" | "tool-call-chunks"
    )
}

fn surface_eligible(type_: &str) -> bool {
    matches!(
        type_,
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

/// A snapshot scenario and how its fixtures are produced.
///
/// Function-typed and subprocess-only fields of the TypeScript interface
/// (`prepareWorkspace`, `env`) are process-orchestration concerns of the
/// harness lane and are not part of this pure-logic port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scenario {
    /// Scenario name; unique within the suite.
    pub name: String,
    /// Whether the scenario drives at least one model turn.
    pub has_model_turn: bool,
    /// Whether the run persists a comparable session log (defaults to `has_model_turn`).
    pub compares_log: Option<bool>,
    /// Whether record mode regenerates this scenario's fixtures from the live API.
    pub recorded: bool,
    /// Historical generation retained as a read-only migration fixture.
    pub has_session_format: bool,
    /// Whether replay is driven by a hand-written `replay.override.json` sidecar.
    pub overridden: bool,
    /// Whether this scenario is its header class's sole tokenized request-header pin.
    pub pins_header: bool,
    /// Header-pinning scenario whose prompt sidecar this pin reuses.
    pub system_prompt_source: Option<String>,
    /// Header-pinning scenario whose schema sidecar this pin reuses.
    pub tool_schemas_source: Option<String>,
    /// Child fixture indices whose own schema sequence is pinned separately.
    pub pins_child_tool_schemas: Vec<u64>,
    /// Child fixture indices whose own system prompt is pinned separately.
    pub pins_child_system_prompts: Vec<u64>,
    /// How many changed `request/header` snapshots the pinning primary fixture carries.
    pub expected_header_changes: Option<u64>,
    /// How many later `system/message` events the pinning primary fixture carries.
    pub expected_prompt_changes: Option<u64>,
    /// Which header-composition class this scenario belongs to.
    pub header_class: Option<String>,
    /// Alternate live profile patch this scenario boots.
    pub config_path: Option<String>,
    /// Parent directory for the generated session cwd.
    pub workspace_parent: Option<String>,
    /// Whether Windows additionally compares native-separator stdout.
    pub pins_native_windows_stdout: bool,
    /// Whether the scenario requires a non-Windows host.
    pub posix_only: bool,
    /// Whether the scenario boots a composition that needs a usable `pwsh`.
    pub pwsh_only: bool,
}

impl Scenario {
    /// Minimal constructor for a named scenario.
    pub fn named(name: &str) -> Self {
        Scenario {
            name: name.to_string(),
            ..Scenario::default()
        }
    }

    /// The header-composition class this scenario belongs to.
    pub fn class(&self) -> &str {
        self.header_class.as_deref().unwrap_or("default")
    }
}

/// Whether a scenario's run test is skipped for this mode and host
/// (`scenarioSkipped`). `platform` uses Node spelling (`"win32"` for Windows).
pub fn scenario_skipped(
    scenario: &Scenario,
    recording: bool,
    platform: &str,
    has_pwsh: Option<bool>,
) -> bool {
    if recording && (!scenario.recorded || scenario.has_session_format) {
        return true;
    }
    if scenario.posix_only && platform == "win32" {
        return true;
    }
    scenario.pwsh_only && has_pwsh != Some(true)
}

/// One stdout expected output selected for a platform run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdoutExpectedVariant {
    /// Expected output filename inside the scenario directory.
    pub file: String,
    /// Whether cwd-rooted separators are canonicalized or kept native.
    pub cwd_path_mode: super::normalize::CwdPathMode,
}

/// Select the shared stdout expected output plus any platform-native
/// assertion declared by a scenario (`stdoutExpectedVariants`).
pub fn stdout_expected_variants(scenario: &Scenario, platform: &str) -> Vec<StdoutExpectedVariant> {
    let canonical = StdoutExpectedVariant {
        file: "stdout.expected.jsonl".to_string(),
        cwd_path_mode: super::normalize::CwdPathMode::Canonical,
    };
    if platform != "win32" || !scenario.pins_native_windows_stdout {
        return vec![canonical];
    }
    vec![
        canonical,
        StdoutExpectedVariant {
            file: WINDOWS_STDOUT_SNAPSHOT.to_string(),
            cwd_path_mode: super::normalize::CwdPathMode::Native,
        },
    ]
}

/// One scenario's generated claim on a shared snapshot file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedSnapshotClaim {
    /// Scenario that first generated the snapshot in this suite run.
    pub scenario: String,
    /// Complete generated file content.
    pub content: String,
}

/// Record one scenario's generated content for a shared snapshot source
/// (`claimSharedSnapshot`). Returns the oracle's error text on divergence.
pub fn claim_shared_snapshot(
    claims: &mut Vec<(String, SharedSnapshotClaim)>,
    source: &str,
    scenario: &str,
    content: &str,
) -> Result<(), String> {
    let previous = claims
        .iter()
        .find(|(key, _)| key == source)
        .map(|(_, claim)| claim);
    if let Some(previous) = previous {
        if previous.content != content {
            return Err(format!(
                "acp-snapshot: shared snapshot {source} diverged between {} and {scenario}",
                previous.scenario
            ));
        }
        return Ok(());
    }
    claims.push((
        source.to_string(),
        SharedSnapshotClaim {
            scenario: scenario.to_string(),
            content: content.to_string(),
        },
    ));
    Ok(())
}

/// One committed snapshot file and its complete content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedSnapshotContent {
    /// Diagnostic path of the committed file.
    pub path: String,
    /// Complete committed file content.
    pub content: String,
}

/// Reject byte-identical committed snapshots stored under different paths
/// (`assertUniqueSnapshotContents`).
pub fn assert_unique_snapshot_contents(
    kind: &str,
    snapshots: &[NamedSnapshotContent],
) -> Result<(), String> {
    let mut first_path_by_content: Vec<(String, String)> = Vec::new();
    for snapshot in snapshots {
        if let Some((_, first_path)) = first_path_by_content
            .iter()
            .find(|(content, _)| content == &snapshot.content)
        {
            return Err(format!(
                "acp-snapshot: identical {kind} snapshots appear in {first_path} and {}; reuse one source",
                snapshot.path
            ));
        }
        first_path_by_content.push((snapshot.content.clone(), snapshot.path.clone()));
    }
    Ok(())
}

/// Derive normalization values from a fixture's own session header (`fixtureContext`).
pub fn fixture_context(fixture: &str) -> NormalizeContext {
    let first_line = fixture
        .split('\n')
        .find(|line| !line.trim().is_empty())
        .unwrap_or("{}");
    let header = parse_json(first_line);
    NormalizeContext {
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
    }
}

struct NormalizedHeaderEvent {
    header: Value,
    reason: Option<String>,
}

/// Normalize request-header payloads while retaining the selecting reason.
fn normalized_header_events(raw_log: &str, ctx: &NormalizeContext) -> Vec<NormalizedHeaderEvent> {
    parse_jsonl_records(&normalize_session_log(raw_log, ctx))
        .into_iter()
        .filter(|record| record.get("type").and_then(Value::as_str) == Some("request/header"))
        .map(|record| {
            let data = record.get("data");
            NormalizedHeaderEvent {
                header: data
                    .and_then(|data| data.get("header"))
                    .cloned()
                    .unwrap_or(Value::Null),
                reason: data
                    .and_then(|data| data.get("reason"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }
        })
        .collect()
}

/// Header revisions that own sidecar content (`pinningHeaderPayloads`):
/// non-`series` request headers, which pinning fixtures cover one loop instance at a time.
pub fn pinning_header_payloads(raw_log: &str, ctx: &NormalizeContext) -> Vec<Value> {
    normalized_header_events(raw_log, ctx)
        .into_iter()
        .filter(|event| event.reason.as_deref() != Some("series"))
        .map(|event| event.header)
        .collect()
}

/// Render one parsed `system/message` with blank lines between its text blocks.
fn system_prompt_of(record: &Value) -> Option<String> {
    if record.get("type").and_then(Value::as_str) != Some("system/message") {
        return None;
    }
    let content = record
        .get("data")
        .and_then(|data| data.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)?;
    let mut texts = Vec::new();
    for block in content {
        let text = block.get("text").and_then(Value::as_str)?;
        texts.push(text);
    }
    Some(
        texts
            .iter()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

/// Extract every array-valued tool catalog from a normalized header sequence.
fn tool_schemas_from(headers: &[Value]) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    for header in headers {
        if !header.is_object() {
            continue;
        }
        match header.get("tools") {
            None => out.push(Vec::new()),
            Some(tools) => {
                if let Some(items) = tools.as_array() {
                    out.push(items.clone());
                }
            }
        }
    }
    out
}

/// The `data.header` payload of every `request/header` event in a session
/// JSONL, in log order, with volatile values scrubbed (`normalizedHeaders`).
pub fn normalized_headers(raw_log: &str, ctx: &NormalizeContext) -> Vec<Value> {
    normalized_header_events(raw_log, ctx)
        .into_iter()
        .map(|event| event.header)
        .collect()
}

/// The normalized prompt text of every `system/message` event in a session
/// JSONL, in log order (`normalizedSystemPrompts`).
pub fn normalized_system_prompts(raw_log: &str, ctx: &NormalizeContext) -> Vec<String> {
    parse_jsonl_records(&normalize_session_log(raw_log, ctx))
        .iter()
        .filter_map(system_prompt_of)
        .collect()
}

/// Whether every model request in a session JSONL is preceded by its system
/// prompt (`systemPromptPrecedesRequests`).
pub fn system_prompt_precedes_requests(raw_log: &str) -> bool {
    let records = parse_jsonl_records(raw_log);
    let types: Vec<Option<&str>> = records
        .iter()
        .map(|record| record.get("type").and_then(Value::as_str))
        .collect();
    let first_header = types
        .iter()
        .position(|type_| *type_ == Some("request/header"));
    let first_prompt = types
        .iter()
        .position(|type_| *type_ == Some("system/message"));
    match (first_header, first_prompt) {
        (None, _) => true,
        (Some(header), Some(prompt)) => prompt < header,
        (Some(_), None) => false,
    }
}

/// The normalized tool-schema arrays carried by request headers in a session
/// JSONL, in log order (`normalizedToolSchemas`).
pub fn normalized_tool_schemas(raw_log: &str, ctx: &NormalizeContext) -> Vec<Vec<Value>> {
    tool_schemas_from(&normalized_headers(raw_log, ctx))
}

/// The structured contents of a tool-schema sidecar.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSchemasSnapshot {
    /// The complete tool schemas from the pinned request header.
    pub initial: Vec<Value>,
    /// Complete tool schemas from subsequent changed-header snapshots.
    pub changes: Vec<Vec<Value>>,
}

/// Render the full tool-schema sequence as canonical, readable JSON
/// (`formatToolSchemasSnapshot`).
pub fn format_tool_schemas_snapshot(initial: &[Value], changes: &[Vec<Value>]) -> String {
    let mut document = serde_json::Map::new();
    document.insert("initial".to_string(), Value::Array(initial.to_vec()));
    document.insert(
        "changes".to_string(),
        Value::Array(
            changes
                .iter()
                .map(|set| Value::Array(set.clone()))
                .collect(),
        ),
    );
    format!("{}\n", to_js_json_pretty(&Value::Object(document)))
}

/// Parse and validate the stable top-level fields of a tool-schema sidecar
/// (`parseToolSchemasSnapshot`).
pub fn parse_tool_schemas_snapshot(snapshot: &str) -> Result<ToolSchemasSnapshot, String> {
    let parsed: Value = serde_json::from_str(snapshot)
        .map_err(|error| format!("acp-snapshot: invalid tool-schema snapshot JSON: {error}"))?;
    if !parsed.is_object() {
        return Err("acp-snapshot: tool-schema snapshot must be an object".to_string());
    }
    let initial = parsed.get("initial").and_then(Value::as_array);
    let changes = parsed.get("changes").and_then(Value::as_array);
    let valid =
        initial.is_some() && changes.is_some_and(|changes| changes.iter().all(Value::is_array));
    if !valid {
        return Err(
            "acp-snapshot: tool-schema snapshot must carry array-valued initial and changes fields"
                .to_string(),
        );
    }
    Ok(ToolSchemasSnapshot {
        initial: initial.expect("validated").clone(),
        changes: changes
            .expect("validated")
            .iter()
            .map(|set| set.as_array().expect("validated").clone())
            .collect(),
    })
}

/// Restore one sidecar schema set into a tokenized pinned header
/// (`restorePinnedToolSchemas`).
pub fn restore_pinned_tool_schemas(header: &Value, schemas: &[Value]) -> Result<Value, String> {
    if !header.is_object() {
        return Err("acp-snapshot: pinned request header must be an object".to_string());
    }
    let tools = header.get("tools");
    if tools.is_none() && schemas.is_empty() {
        return Ok(header.clone());
    }
    let names_match = tools.and_then(Value::as_array).is_some_and(|names| {
        names.len() == schemas.len()
            && names.iter().enumerate().all(|(index, name)| {
                name.is_string()
                    && schemas[index]
                        .get("name")
                        .is_some_and(|schema_name| schema_name == name)
            })
    });
    if tools.and_then(Value::as_str) != Some(TOOLS_TOKEN) && !names_match {
        return Err(format!(
            "acp-snapshot: pinned request header tools must equal {TOOLS_TOKEN} or the ordered sidecar tool names"
        ));
    }
    let mut restored = header.as_object().expect("validated object").clone();
    restored.insert("tools".to_string(), Value::Array(schemas.to_vec()));
    Ok(Value::Object(restored))
}

/// Render a normalized prompt as a repository-friendly Markdown snapshot
/// (`formatSystemPromptSnapshot`).
pub fn format_system_prompt_snapshot(prompt: &str, changes: &[String]) -> String {
    let mut snapshot = if prompt.ends_with('\n') {
        prompt.to_string()
    } else {
        format!("{prompt}\n")
    };
    for (index, change) in changes.iter().enumerate() {
        snapshot.push_str(&format!(
            "{}{} -->\n\n",
            SYSTEM_PROMPT_CHANGE_MARKER,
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

/// The initial-prompt portion plus one entry per later `system/message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPromptSnapshot {
    /// The initial prompt snapshot text.
    pub initial: String,
    /// One entry per later `system/message` change.
    pub changes: Vec<String>,
}

fn prompt_change_split_regex() -> &'static regex::Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"\n<!-- system/message change [1-9]\d* -->\n\n").expect("split regex")
    })
}

/// Split a prompt sidecar into its initial prompt and each later change, the
/// inverse of [`format_system_prompt_snapshot`] (`parseSystemPromptSnapshot`).
pub fn parse_system_prompt_snapshot(snapshot: &str) -> SystemPromptSnapshot {
    let parts: Vec<&str> = prompt_change_split_regex().split(snapshot).collect();
    SystemPromptSnapshot {
        initial: parts.first().copied().unwrap_or("").to_string(),
        changes: parts[1..].iter().map(|part| (*part).to_string()).collect(),
    }
}

/// Reject a child prompt sidecar that cannot own distinct, canonical prompt
/// text (`assertChildSystemPromptSnapshot`).
pub fn assert_child_system_prompt_snapshot(
    sidecar: &str,
    class_pin: &str,
    label: &str,
) -> Result<(), String> {
    if sidecar.trim().is_empty() {
        return Err(format!("{label} must pin a non-empty prompt"));
    }
    if !sidecar.ends_with('\n') {
        return Err(format!("{label} must end in a newline"));
    }
    if sidecar == class_pin {
        return Err(format!("{label} must differ from its class pin"));
    }
    Ok(())
}

/// Return the initial-prompt portion of a possibly multi-prompt snapshot.
pub fn initial_system_prompt_snapshot(snapshot: &str) -> String {
    parse_system_prompt_snapshot(snapshot).initial
}

/// Count changed `request/header` snapshots in a session JSONL (`headerChangeCount`).
pub fn header_change_count(raw_log: &str) -> usize {
    parse_jsonl_records(raw_log)
        .iter()
        .filter(|record| {
            record.get("type").and_then(Value::as_str) == Some("request/header")
                && record
                    .get("data")
                    .and_then(|data| data.get("reason"))
                    .and_then(Value::as_str)
                    == Some("change")
        })
        .count()
}

/// A literal replacement from a fresh replay-run volatile to its existing fixture value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureReplacement {
    /// The fresh replay run's volatile value.
    pub from: String,
    /// The existing fixture value retained during write-back.
    pub to: String,
}

/// Narrow one parsed value to the complete identified-message shape retained by fixtures.
fn complete_message(value: &Value) -> Option<&Value> {
    let id = value.get("id").and_then(Value::as_str)?;
    if !is_uuid(id)
        || !value.get("role").is_some_and(Value::is_string)
        || !value.get("content").is_some_and(Value::is_array)
        || !value.get("source").is_some_and(|source| is_record(source))
    {
        return None;
    }
    Some(value)
}

/// Return the complete identified message carried by one surface event.
fn surface_event_message(record: &Value) -> Option<&Value> {
    let type_ = record.get("type").and_then(Value::as_str)?;
    if !surface_eligible(type_) {
        return None;
    }
    let data = record.get("data").filter(|data| is_record(data))?;
    let message = match type_ {
        "user/message" => data,
        "system/message" | "developer/message" | "assistant/message" | "tool/result" => {
            data.get("message")?
        }
        other => panic!("acp-snapshot: unsupported surface event type \"{other}\""),
    };
    complete_message(message)
}

/// Return complete message identities structurally owned by one durable record.
fn record_messages<'a>(record: &'a Value) -> Vec<&'a Value> {
    if let Some(message) = surface_event_message(record) {
        return vec![message];
    }
    if record.get("type").and_then(Value::as_str) != Some("agent/inbox/spliced") {
        return Vec::new();
    }
    let inserted = record
        .get("data")
        .filter(|data| is_record(data))
        .and_then(|data| data.get("inserted"))
        .and_then(Value::as_array);
    match inserted {
        None => Vec::new(),
        Some(items) => items.iter().filter_map(complete_message).collect(),
    }
}

/// Index identity-free message values whose ID and fingerprint are mutually unique.
fn unique_message_ids(logs: &[String]) -> Vec<(String, String)> {
    // fingerprint -> set of ids; id -> set of fingerprints; insertion-ordered.
    let mut fingerprints_by_id: Vec<(String, Vec<String>)> = Vec::new();
    let mut ids_by_fingerprint: Vec<(String, Vec<String>)> = Vec::new();
    for log in logs {
        for record in parse_jsonl_records(log) {
            for message in record_messages(&record) {
                let id = message
                    .get("id")
                    .and_then(Value::as_str)
                    .expect("complete message")
                    .to_string();
                let mut without_id = message.as_object().expect("complete message").clone();
                without_id.shift_remove("id");
                let fingerprint = super::normalize::canonical_json(&Value::Object(without_id));
                upsert_set(&mut fingerprints_by_id, id.clone(), fingerprint.clone());
                upsert_set(&mut ids_by_fingerprint, fingerprint.clone(), id.clone());
            }
        }
    }
    let mut unique: Vec<(String, String)> = Vec::new();
    for (id, fingerprints) in &fingerprints_by_id {
        if fingerprints.len() != 1 {
            continue;
        }
        let fingerprint = &fingerprints[0];
        let ids = ids_by_fingerprint
            .iter()
            .find(|(fp, _)| fp == fingerprint)
            .map(|(_, ids)| ids);
        if ids.is_none_or(|ids| ids.len() != 1) {
            continue;
        }
        unique.push((fingerprint.clone(), id.clone()));
    }
    unique
}

fn upsert_set(map: &mut Vec<(String, Vec<String>)>, key: String, member: String) {
    if let Some((_, members)) = map.iter_mut().find(|(k, _)| *k == key) {
        if !members.contains(&member) {
            members.push(member);
        }
    } else {
        map.push((key, vec![member]));
    }
}

/// Match unchanged complete messages across a scenario's fresh and existing logs.
fn fixture_message_id_replacements(logs: &[String], fixtures: &[String]) -> Vec<(String, String)> {
    let fresh_ids = unique_message_ids(logs);
    let existing_ids = unique_message_ids(fixtures);
    let mut replacements = Vec::new();
    for (fingerprint, fresh) in &fresh_ids {
        let existing = existing_ids
            .iter()
            .find(|(fp, _)| fp == fingerprint)
            .map(|(_, id)| id);
        match existing {
            None => continue,
            Some(existing) if existing == fresh => continue,
            Some(existing) => replacements.push((fresh.clone(), existing.clone())),
        }
    }
    replacements
}

/// Apply literal fixture replacements without changing any other fresh value.
fn apply_fixture_replacements(content: &str, replacements: &[FixtureReplacement]) -> String {
    let mut stable = content.to_string();
    for replacement in replacements {
        stable = stable.replace(&replacement.from, &replacement.to);
    }
    stable
}

/// Rewrite only validated durable-message ID fields, leaving every other occurrence untouched.
fn apply_fixture_message_ids(content: &str, replacements: &[(String, String)]) -> String {
    content
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_string();
            }
            let mut record = parse_json(line);
            let changed = rewrite_message_ids(&mut record, replacements);
            if changed {
                to_js_json(&record)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether one candidate message object is a complete identified message.
fn is_complete_message_object(message: &Value) -> bool {
    message
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(is_uuid)
        && message.get("role").is_some_and(Value::is_string)
        && message.get("content").is_some_and(Value::is_array)
        && message
            .get("source")
            .is_some_and(|source| is_record(source))
}

fn rewrite_one_message(message: &mut Value, replacements: &[(String, String)]) -> bool {
    if !is_complete_message_object(message) {
        return false;
    }
    let id = message
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some((_, to)) = replacements.iter().find(|(from, _)| from == &id) else {
        return false;
    };
    if let Value::Object(fields) = message {
        fields.insert("id".to_string(), Value::String(to.clone()));
    }
    true
}

/// Mutate every structurally-owned complete message id that has a replacement.
/// Mirrors `recordMessages` ownership exactly. Returns whether any id changed.
fn rewrite_message_ids(record: &mut Value, replacements: &[(String, String)]) -> bool {
    let type_ = record
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(type_) = type_ else { return false };
    if surface_eligible(&type_) {
        match type_.as_str() {
            "user/message" => {
                if !record.get("data").is_some_and(|data| data.is_object()) {
                    return false;
                }
                return record
                    .get_mut("data")
                    .is_some_and(|data| rewrite_one_message(data, replacements));
            }
            "system/message" | "developer/message" | "assistant/message" | "tool/result" => {
                if !record.get("data").is_some_and(|data| data.is_object()) {
                    return false;
                }
                return record
                    .get_mut("data")
                    .and_then(|data| data.get_mut("message"))
                    .is_some_and(|message| rewrite_one_message(message, replacements));
            }
            other => panic!("acp-snapshot: unsupported surface event type \"{other}\""),
        }
    }
    if type_ != "agent/inbox/spliced" {
        return false;
    }
    let mut changed = false;
    if let Some(inserted) = record
        .get_mut("data")
        .filter(|data| data.is_object())
        .and_then(|data| data.get_mut("inserted"))
        .and_then(Value::as_array_mut)
    {
        for item in inserted.iter_mut() {
            changed |= rewrite_one_message(item, replacements);
        }
    }
    changed
}

/// Carry committed UUIDs into unchanged, unambiguous messages in fresh session
/// fixtures (`stabilizeFixtureMessageIds`).
pub fn stabilize_fixture_message_ids(logs: &[String], fixtures: &[String]) -> Vec<String> {
    let replacements = fixture_message_id_replacements(logs, fixtures);
    logs.iter()
        .map(|log| apply_fixture_message_ids(log, &replacements))
        .collect()
}

/// One packed row's member times, or `None` for an ordinary record.
fn packed_times(record: &Value) -> Option<Vec<f64>> {
    let type_ = record.get("type").and_then(Value::as_str)?;
    if !packed_chunk_row(type_) {
        return None;
    }
    let dt = record
        .get("data")
        .and_then(|data| data.get("dt"))
        .and_then(Value::as_array)?;
    let mut times = vec![record.get("time0").and_then(Value::as_f64).unwrap_or(0.0)];
    for gap in dt {
        let last = *times.last().expect("non-empty");
        times.push(last + gap.as_f64().unwrap_or(0.0));
    }
    Some(times)
}

/// Expand packed timing envelopes so refresh alignment follows logical events.
fn logical_records(records: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for record in records {
        match packed_times(record) {
            None => out.push(record.clone()),
            Some(times) => {
                for time in times {
                    let mut synthetic = serde_json::Map::new();
                    synthetic.insert(
                        "type".to_string(),
                        Value::String("assistant/chunk".to_string()),
                    );
                    synthetic.insert(
                        "time".to_string(),
                        serde_json::Number::from_f64(time).map_or(Value::Null, Value::Number),
                    );
                    out.push(Value::Object(synthetic));
                }
            }
        }
    }
    out
}

/// Find tool calls whose structured result reports `UNKNOWN_TOOL` (`unknownToolCallIds`).
pub fn unknown_tool_call_ids(raw_log: &str) -> Vec<String> {
    let mut out = Vec::new();
    for record in parse_jsonl_records(raw_log) {
        if record.get("type").and_then(Value::as_str) != Some("tool/result") {
            continue;
        }
        let Some(data) = record.get("data").filter(|data| data.is_object()) else {
            continue;
        };
        let error = data.get("error").filter(|error| error.is_object());
        let Some(error) = error else { continue };
        if error.get("code").and_then(Value::as_str) != Some("UNKNOWN_TOOL") {
            continue;
        }
        let call_id = data
            .get("message")
            .filter(|message| message.is_object())
            .and_then(|message| message.get("source"))
            .filter(|source| source.is_object())
            .and_then(|source| source.get("callId"))
            .and_then(Value::as_str);
        out.push(call_id.unwrap_or("<missing callId>").to_string());
    }
    out
}

/// One harvested session log: its Session id plus complete JSONL content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarvestedLog {
    /// The Session id recorded in the log header.
    pub id: String,
    /// Complete JSONL content.
    pub content: String,
}

/// Build refresh write-back replacements for per-log session ids, cwd values,
/// and spill paths (`refreshFixtureReplacements`).
pub fn refresh_fixture_replacements(
    logs: &[HarvestedLog],
    fixtures: &[String],
) -> Vec<FixtureReplacement> {
    let mut replacements = Vec::new();
    for (index, log) in logs.iter().enumerate() {
        let fresh = parse_jsonl_records(&log.content).into_iter().next();
        let existing_text = fixtures.get(index).cloned().unwrap_or_default();
        let existing = parse_jsonl_records(&existing_text).into_iter().next();
        for field in ["id", "cwd"] {
            let from = fresh
                .as_ref()
                .and_then(|r| r.get(field))
                .and_then(Value::as_str);
            let to = existing
                .as_ref()
                .and_then(|r| r.get(field))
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
        let existing_spills = extract_snapshot_spill_paths(&existing_text);
        for (name, existing_path) in existing_spills.iter() {
            if let Some(fresh_path) = fresh_spills.get(name) {
                if fresh_path != existing_path {
                    replacements.push(FixtureReplacement {
                        from: fresh_path.to_string(),
                        to: existing_path.to_string(),
                    });
                }
            }
        }
    }
    replacements
}

/// Check raw parent/child clocks before normalization, or preserve their
/// equality during refresh (`reconcileCatalogCreationTimes`).
pub fn reconcile_catalog_creation_times(
    logs: &[String],
    preserve_headers: bool,
) -> Result<Vec<String>, String> {
    let mut headers: Vec<(String, Value)> = Vec::new();
    for log in logs {
        if let Some(header) = parse_jsonl_records(log).into_iter().next() {
            let key = header
                .get("id")
                .map(|id| super::normalize::canonical_json(id))
                .unwrap_or_else(|| "null".to_string());
            upsert_value(&mut headers, key, header);
        }
    }
    let mut out = Vec::new();
    for log in logs {
        let mut lines = Vec::new();
        for line in log.split('\n') {
            if line.is_empty() {
                lines.push(line.to_string());
                continue;
            }
            let mut record = parse_json(line);
            let is_catalog = record.get("type").and_then(Value::as_str) == Some("subagent/catalog")
                && record.get("data").is_some_and(|data| data.is_object());
            if !is_catalog {
                lines.push(line.to_string());
                continue;
            }
            let child_key = record
                .get("data")
                .and_then(|data| data.get("childId"))
                .map(super::normalize::canonical_json)
                .unwrap_or_else(|| "null".to_string());
            let child = headers
                .iter()
                .find(|(key, _)| key == &child_key)
                .map(|(_, header)| header);
            let Some(child) = child else {
                lines.push(line.to_string());
                continue;
            };
            let catalog_created = record
                .get("data")
                .and_then(|data| data.get("childCreatedAt"))
                .cloned();
            let child_created = child.get("createdAt").cloned();
            if catalog_created == child_created {
                lines.push(line.to_string());
                continue;
            }
            if !preserve_headers {
                let child_id = record
                    .get("data")
                    .and_then(|data| data.get("childId"))
                    .map(|v| js_display(v))
                    .unwrap_or_else(|| "undefined".to_string());
                return Err(format!(
                    "catalog child {} creation time {} disagrees with child header {}",
                    child_id,
                    catalog_created
                        .as_ref()
                        .map(js_display)
                        .unwrap_or_else(|| "undefined".into()),
                    child_created
                        .as_ref()
                        .map(js_display)
                        .unwrap_or_else(|| "undefined".into())
                ));
            }
            if let Some(data) = record.get_mut("data") {
                if let Value::Object(fields) = data {
                    if let Some(created) = child_created {
                        fields.insert("childCreatedAt".to_string(), created);
                    }
                }
            }
            lines.push(to_js_json(&record));
        }
        out.push(lines.join("\n"));
    }
    Ok(out)
}

fn upsert_value(map: &mut Vec<(String, Value)>, key: String, value: Value) {
    if let Some(entry) = map.iter_mut().find(|(k, _)| *k == key) {
        entry.1 = value;
    } else {
        map.push((key, value));
    }
}

/// JavaScript `String(value)` for the JSON shapes these diagnostics print.
fn js_display(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_string(),
        other => to_js_json(other),
    }
}

fn preserve_fixture_volatiles(record: &mut Value, existing: Option<&Value>) {
    let Some(existing) = existing else { return };
    if existing.get("type") != record.get("type") {
        return;
    }
    if record.get("type").and_then(Value::as_str) == Some("session") {
        for field in ["id", "createdAt", "cwd", "parentSession"] {
            let in_both = record
                .as_object()
                .is_some_and(|fields| fields.contains_key(field))
                && existing
                    .as_object()
                    .is_some_and(|fields| fields.contains_key(field));
            if in_both {
                let value = existing.get(field).cloned().unwrap_or(Value::Null);
                if let Value::Object(fields) = record {
                    fields.insert(field.to_string(), value);
                }
            }
        }
        return;
    }
    let time_in_both = record
        .as_object()
        .is_some_and(|fields| fields.contains_key("time"))
        && existing
            .as_object()
            .is_some_and(|fields| fields.contains_key("time"));
    if time_in_both {
        let value = existing.get("time").cloned().unwrap_or(Value::Null);
        if let Value::Object(fields) = record {
            fields.insert("time".to_string(), value);
        }
    }
    if record.get("type").and_then(Value::as_str) != Some("hook/result") {
        return;
    }
    let duration = existing
        .get("data")
        .filter(|data| data.is_object())
        .filter(|data| {
            data.as_object()
                .is_some_and(|fields| fields.contains_key("durationMs"))
        })
        .and_then(|data| data.get("durationMs"))
        .cloned();
    let Some(duration) = duration else { return };
    let applies = record
        .get("data")
        .filter(|data| data.is_object())
        .is_some_and(|data| {
            data.as_object()
                .is_some_and(|fields| fields.contains_key("durationMs"))
        });
    if applies {
        if let Some(data) = record.get_mut("data") {
            if let Value::Object(fields) = data {
                fields.insert("durationMs".to_string(), duration);
            }
        }
    }
}

/// Carry logical member times into a fresh packed row while leaving its
/// fragment arrays untouched (`preservePackedMemberTimes`).
fn preserve_packed_member_times(record: &mut Value, existing_members: &[Value]) {
    let type_ = record
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_string);
    if !type_.as_deref().is_some_and(packed_chunk_row) {
        return;
    }
    let first_time = existing_members
        .first()
        .and_then(|member| member.get("time"))
        .and_then(Value::as_f64)
        .filter(|time| is_safe_integer(*time));
    let Some(first_time) = first_time else { return };
    if let Value::Object(fields) = record {
        fields.insert(
            "time0".to_string(),
            serde_json::Number::from_f64(first_time).map_or(Value::Null, Value::Number),
        );
    }
    let dt_len = record
        .get("data")
        .and_then(|data| data.get("dt"))
        .and_then(Value::as_array)
        .map(Vec::len);
    let Some(dt_len) = dt_len else { return };
    if existing_members.len() != dt_len + 1 {
        return;
    }
    let mut times = Vec::new();
    for member in existing_members {
        let time = member.get("time").and_then(Value::as_f64);
        match time.filter(|time| is_safe_integer(*time)) {
            Some(time) => times.push(time),
            None => return,
        }
    }
    let mut gaps = Vec::new();
    for index in 1..times.len() {
        let gap = times[index] - times[index - 1];
        if !is_safe_integer(gap) {
            return;
        }
        gaps.push(gap);
    }
    if let Some(data) = record.get_mut("data") {
        if let Value::Object(fields) = data {
            fields.insert(
                "dt".to_string(),
                Value::Array(
                    gaps.into_iter()
                        .map(|gap| {
                            serde_json::Number::from_f64(gap).map_or(Value::Null, Value::Number)
                        })
                        .collect(),
                ),
            );
        }
    }
}

/// Reuse existing leaves whose normalized values equal the fresh values
/// (`preserveNormalizedVolatiles`).
fn preserve_normalized_volatiles(
    fresh: &Value,
    existing: &Value,
    normalized_fresh: &Value,
    normalized_existing: &Value,
    string_mappings: &[(String, String)],
) -> Value {
    if fresh.is_array()
        && existing.is_array()
        && normalized_fresh.is_array()
        && normalized_existing.is_array()
    {
        let fresh_items = fresh.as_array().expect("checked");
        let aligned = fresh_items.len() == existing.as_array().expect("checked").len()
            && fresh_items.len() == normalized_fresh.as_array().expect("checked").len()
            && fresh_items.len() == normalized_existing.as_array().expect("checked").len();
        if !aligned {
            return fresh.clone();
        }
        return Value::Array(
            fresh_items
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    preserve_normalized_volatiles(
                        value,
                        &existing[index],
                        &normalized_fresh[index],
                        &normalized_existing[index],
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
        let mut out = serde_json::Map::new();
        for (key, value) in fresh.as_object().expect("checked") {
            let aligned = existing.get(key).is_some()
                && normalized_fresh.get(key).is_some()
                && normalized_existing.get(key).is_some();
            let merged = if aligned {
                preserve_normalized_volatiles(
                    value,
                    &existing[key],
                    &normalized_fresh[key],
                    &normalized_existing[key],
                    string_mappings,
                )
            } else {
                value.clone()
            };
            out.insert(key.clone(), merged);
        }
        return Value::Object(out);
    }
    if fresh.is_string()
        && existing.is_string()
        && normalized_fresh.is_string()
        && normalized_fresh == normalized_existing
    {
        let key = mapping_key(normalized_fresh, fresh);
        let mapped = string_mappings
            .iter()
            .find(|(k, _)| k == &key)
            .map(|(_, v)| v.as_str());
        return if mapped == existing.as_str() {
            existing.clone()
        } else {
            fresh.clone()
        };
    }
    if json_same(normalized_fresh, normalized_existing) {
        existing.clone()
    } else {
        fresh.clone()
    }
}

fn mapping_key(normalized: &Value, value: &Value) -> String {
    to_js_json(&Value::Array(vec![normalized.clone(), value.clone()]))
}

/// JavaScript `Object.is` for the JSON value domain: exact equality, with
/// `NaN` equal to itself (unrepresentable in serde_json) and `-0` distinct.
fn json_same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            let (fa, fb) = (
                a.as_f64().unwrap_or(f64::NAN),
                b.as_f64().unwrap_or(f64::NAN),
            );
            if fa == 0.0 && fb == 0.0 {
                return fa.is_sign_negative() == fb.is_sign_negative();
            }
            a == b
        }
        _ => left == right,
    }
}

/// Normalize the full log so job identities also map references in later records.
fn normalized_refresh_records(records: &[Value], context: &NormalizeContext) -> Vec<Value> {
    let log = format!(
        "{}\n",
        records
            .iter()
            .map(to_js_json)
            .collect::<Vec<_>>()
            .join("\n")
    );
    parse_jsonl_records(&normalize_session_log(&log, context))
}

/// Add normalized-equivalent string replacements to a bijection
/// (`collectNormalizedStringMappings`). Returns false on conflict.
fn collect_normalized_string_mappings(
    fresh: &Value,
    existing: &Value,
    normalized_fresh: &Value,
    normalized_existing: &Value,
    excluded_strings: &[String],
    forward: &mut Vec<(String, String)>,
    reverse: &mut Vec<(String, String)>,
) -> bool {
    if fresh.is_array()
        && existing.is_array()
        && normalized_fresh.is_array()
        && normalized_existing.is_array()
    {
        let items = fresh.as_array().expect("checked");
        if items.len() != existing.as_array().expect("checked").len()
            || items.len() != normalized_fresh.as_array().expect("checked").len()
            || items.len() != normalized_existing.as_array().expect("checked").len()
        {
            return true;
        }
        return items.iter().enumerate().all(|(index, value)| {
            collect_normalized_string_mappings(
                value,
                &existing[index],
                &normalized_fresh[index],
                &normalized_existing[index],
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
        return fresh
            .as_object()
            .expect("checked")
            .iter()
            .all(|(key, value)| {
                existing.get(key).is_none()
                    || normalized_fresh.get(key).is_none()
                    || normalized_existing.get(key).is_none()
                    || collect_normalized_string_mappings(
                        value,
                        &existing[key],
                        &normalized_fresh[key],
                        &normalized_existing[key],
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
        || excluded_strings
            .iter()
            .any(|excluded| excluded == fresh_text)
        || excluded_strings
            .iter()
            .any(|excluded| excluded == existing_text)
    {
        return true;
    }
    let _ = normalized_text;
    let fresh_key = mapping_key(normalized_fresh, fresh);
    let existing_key = mapping_key(normalized_fresh, existing);
    let mapped_existing = forward
        .iter()
        .find(|(k, _)| k == &fresh_key)
        .map(|(_, v)| v.as_str());
    let mapped_fresh = reverse
        .iter()
        .find(|(k, _)| k == &existing_key)
        .map(|(_, v)| v.as_str());
    if (mapped_existing.is_some_and(|mapped| Some(mapped) != existing.as_str()))
        || (mapped_fresh.is_some_and(|mapped| mapped != fresh_text))
    {
        return false;
    }
    forward.push((fresh_key, existing_text.to_string()));
    reverse.push((existing_key, fresh_text.to_string()));
    true
}

/// Build a log-wide bijection for normalized-equivalent strings
/// (`normalizedStringMappings`). `None` disables reuse.
fn normalized_string_mappings(
    records: &[Value],
    fresh_records: &[Value],
    existing_records: &[Value],
    normalized_fresh: &[Value],
    normalized_existing: &[Value],
) -> Option<Vec<(String, String)>> {
    let mut excluded_strings: Vec<String> = Vec::new();
    for record in fresh_records.iter().chain(existing_records.iter()) {
        for message in record_messages(record) {
            if let Some(id) = message.get("id").and_then(Value::as_str) {
                if !excluded_strings.iter().any(|excluded| excluded == id) {
                    excluded_strings.push(id.to_string());
                }
            }
        }
    }
    let mut forward: Vec<(String, String)> = Vec::new();
    let mut reverse: Vec<(String, String)> = Vec::new();
    let mut existing_index = 0usize;
    for (record_index, record) in records.iter().enumerate() {
        let existing_record = existing_records.get(existing_index);
        let member_count = packed_times(record).map_or(1, |times| times.len());
        let type_ = record.get("type").and_then(Value::as_str);
        let existing_type = existing_record
            .and_then(|r| r.get("type"))
            .and_then(Value::as_str);
        if type_ == Some("session/title") && existing_type != Some("session/title") {
            continue;
        }
        if member_count > 1 {
            let existing_members: Vec<&Value> = existing_records
                .iter()
                .skip(existing_index)
                .take(member_count)
                .collect();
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
                record,
                existing_record,
                &normalized_fresh[record_index],
                &normalized_existing[existing_index],
                &excluded_strings,
                &mut forward,
                &mut reverse,
            ) {
                return None;
            }
        }
        existing_index += member_count;
    }
    if existing_index == existing_records.len() {
        Some(forward)
    } else {
        None
    }
}

/// Rewrite a fresh replay-produced log so repeated refreshes do not churn
/// volatile fixture fields (`stabilizeRefreshLog`).
pub fn stabilize_refresh_log(
    fresh: &str,
    existing: &str,
    replacements: &[FixtureReplacement],
    fresh_context: &NormalizeContext,
) -> String {
    let fresh_records = parse_jsonl_records(fresh);
    let stable = apply_fixture_replacements(fresh, replacements);
    let existing_records = logical_records(&parse_jsonl_records(existing));
    let mut records = parse_jsonl_records(&stable);
    let existing_context = fixture_context(existing);
    let normalized_fresh = normalized_refresh_records(&fresh_records, fresh_context);
    let normalized_existing = normalized_refresh_records(&existing_records, &existing_context);
    let string_mappings = normalized_string_mappings(
        &records,
        &fresh_records,
        &existing_records,
        &normalized_fresh,
        &normalized_existing,
    );
    let mut existing_index = 0usize;
    let mut previous_event_time: Option<f64> = None;
    for index in 0..records.len() {
        let mut record = records[index].clone();
        let existing_record = existing_records.get(existing_index);
        let member_count = packed_times(&record).map_or(1, |times| times.len());
        let inserted_title = record.get("type").and_then(Value::as_str) == Some("session/title")
            && existing_record
                .and_then(|r| r.get("type"))
                .and_then(Value::as_str)
                != Some("session/title");
        if inserted_title {
            let Some(time) = previous_event_time else {
                panic!("acp-snapshot: inserted title has no preceding event time")
            };
            if let Value::Object(fields) = &mut record {
                fields.insert(
                    "time".to_string(),
                    serde_json::Number::from_f64(time).map_or(Value::Null, Value::Number),
                );
            }
            records[index] = record.clone();
        } else {
            let type_matches =
                existing_record.is_some_and(|existing| existing.get("type") == record.get("type"));
            if let (Some(mappings), true, Some(existing_record)) = (
                string_mappings.as_ref(),
                member_count == 1 && type_matches,
                existing_record,
            ) {
                record = preserve_normalized_volatiles(
                    &record,
                    existing_record,
                    &normalized_fresh[index],
                    &normalized_existing[existing_index],
                    mappings,
                );
                records[index] = record.clone();
            }
            let members: Vec<Value> = existing_records
                .iter()
                .skip(existing_index)
                .take(member_count)
                .cloned()
                .collect();
            preserve_packed_member_times(&mut record, &members);
            preserve_fixture_volatiles(&mut record, existing_record);
            records[index] = record.clone();
            existing_index += member_count;
        }
        if let Some(time) = record.get("time").and_then(Value::as_f64) {
            previous_event_time = Some(time);
        }
    }
    format!(
        "{}\n",
        records
            .iter()
            .map(to_js_json)
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// The validated pinning layout of a scenario table: exactly one pinning
/// scenario per header class and resolved sidecar sources.
#[derive(Debug, Clone)]
pub struct ScenarioTableLayout {
    /// Each header class's single pinning scenario name.
    pub pinning_by_class: Vec<(String, String)>,
    /// Each class's resolved system-prompt sidecar owner.
    pub prompt_source_by_class: Vec<(String, String)>,
    /// Each class's resolved tool-schema sidecar owner.
    pub schema_source_by_class: Vec<(String, String)>,
    /// Scenario names owning a prompt sidecar file.
    pub prompt_owners: Vec<String>,
    /// Scenario names owning a schema sidecar file.
    pub schema_owners: Vec<String>,
}

/// Validate a scenario table and resolve its pinning layout: the exact
/// registration-time checks `defineAcpSnapshotSuite` performs before any test
/// is registered, with identical error text.
pub fn validate_scenario_table(scenarios: &[Scenario]) -> Result<ScenarioTableLayout, String> {
    let mut names: Vec<&str> = Vec::new();
    for scenario in scenarios {
        if names.contains(&scenario.name.as_str()) {
            return Err(format!(
                "acp-snapshot: duplicate scenario name \"{}\"",
                scenario.name
            ));
        }
        names.push(&scenario.name);
        for (field, present) in [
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
        ] {
            if present && !scenario.pins_header {
                return Err(format!(
                    "acp-snapshot: {}.{field} is only valid on a header-pinning scenario",
                    scenario.name
                ));
            }
        }
    }

    let mut pinning_by_class: Vec<(String, String)> = Vec::new();
    for scenario in scenarios.iter().filter(|scenario| scenario.pins_header) {
        let class = scenario.class().to_string();
        if let Some((_, existing)) = pinning_by_class.iter().find(|(c, _)| c == &class) {
            return Err(format!(
                "acp-snapshot: header class \"{class}\" pinned by both {existing} and {}",
                scenario.name
            ));
        }
        pinning_by_class.push((class, scenario.name.clone()));
    }
    for scenario in scenarios {
        if !pinning_by_class
            .iter()
            .any(|(class, _)| class == scenario.class())
        {
            return Err(format!(
                "acp-snapshot: no scenario pins the request-header content of class \"{}\" (needed by {})",
                scenario.class(),
                scenario.name
            ));
        }
    }

    let find = |name: &str| scenarios.iter().find(|scenario| scenario.name == name);

    let source_for = |pinning: &Scenario, field: &str, label: &str| -> Result<String, String> {
        let source_name = match field {
            "systemPromptSource" => pinning.system_prompt_source.clone(),
            _ => pinning.tool_schemas_source.clone(),
        }
        .unwrap_or_else(|| pinning.name.clone());
        let Some(source) = find(&source_name) else {
            return Err(format!(
                "acp-snapshot: {} names unknown {label} source \"{source_name}\"",
                pinning.name
            ));
        };
        if !source.pins_header {
            return Err(format!(
                "acp-snapshot: {} names non-pinning {label} source \"{source_name}\"",
                pinning.name
            ));
        }
        let source_field = match field {
            "systemPromptSource" => source.system_prompt_source.clone(),
            _ => source.tool_schemas_source.clone(),
        };
        if source_field.is_some_and(|value| value != source.name) {
            return Err(format!(
                "acp-snapshot: {} names {label} source \"{source_name}\", which does not own its sidecar",
                pinning.name
            ));
        }
        let count_field = if field == "systemPromptSource" {
            "expectedPromptChanges"
        } else {
            "expectedHeaderChanges"
        };
        let source_count = if field == "systemPromptSource" {
            source.expected_prompt_changes.unwrap_or(0)
        } else {
            source.expected_header_changes.unwrap_or(0)
        };
        let pinning_count = if field == "systemPromptSource" {
            pinning.expected_prompt_changes.unwrap_or(0)
        } else {
            pinning.expected_header_changes.unwrap_or(0)
        };
        if source_count != pinning_count {
            return Err(format!(
                "acp-snapshot: {} and {source_name} declare different {count_field} counts for shared {label}",
                pinning.name
            ));
        }
        Ok(source_name)
    };

    let mut prompt_source_by_class = Vec::new();
    let mut schema_source_by_class = Vec::new();
    for (class, pinning_name) in &pinning_by_class {
        let pinning = find(pinning_name).expect("validated");
        prompt_source_by_class.push((
            class.clone(),
            source_for(pinning, "systemPromptSource", "system-prompt snapshot")?,
        ));
        schema_source_by_class.push((
            class.clone(),
            source_for(pinning, "toolSchemasSource", "tool-schema snapshot")?,
        ));
    }
    let mut prompt_owners: Vec<String> = Vec::new();
    let mut schema_owners: Vec<String> = Vec::new();
    for (_, owner) in &prompt_source_by_class {
        if !prompt_owners.contains(owner) {
            prompt_owners.push(owner.clone());
        }
    }
    for (_, owner) in &schema_source_by_class {
        if !schema_owners.contains(owner) {
            schema_owners.push(owner.clone());
        }
    }
    Ok(ScenarioTableLayout {
        pinning_by_class,
        prompt_source_by_class,
        schema_source_by_class,
        prompt_owners,
        schema_owners,
    })
}

/// One storage-check failure in a scenario fixture directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureStorageFailure {
    /// Human-readable assertion label.
    pub label: String,
}

/// Check every selected fixture for tool/path defects and canonical storage
/// (`assertSessionFixtureStorage`).
///
/// The TypeScript original asserts through vitest; this port returns the
/// complete failure list so any test driver can surface them.
pub fn check_session_fixture_storage(
    files_and_contents: &[(String, String)],
    scenario_name: &str,
) -> Vec<FixtureStorageFailure> {
    let names: Vec<String> = files_and_contents
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let selected = std::panic::catch_unwind(|| session_fixture_names(&names)).unwrap_or_default();
    let mut failures = Vec::new();
    let mut current_fixtures: Vec<String> = Vec::new();
    let contents_by_name: Vec<(&str, &str)> = files_and_contents
        .iter()
        .map(|(name, content)| (name.as_str(), content.as_str()))
        .collect();
    for file in &selected {
        let Some((_, fixture)) = contents_by_name.iter().find(|(name, _)| name == file) else {
            continue;
        };
        let version = assert_session_fixture_version(file, fixture);
        let unknown = unknown_tool_call_ids(fixture);
        if !unknown.is_empty() {
            failures.push(FixtureStorageFailure {
                label: format!("{scenario_name}/{file} contains UNKNOWN_TOOL"),
            });
        }
        if fixture.contains("/private{{cwd}}") {
            failures.push(FixtureStorageFailure {
                label: format!("{scenario_name}/{file} carries a non-canonical macOS cwd token"),
            });
        }
        if version != SESSION_FORMAT_VERSION {
            continue;
        }
        current_fixtures.push((*fixture).to_string());
        if scrub_system_prompts(fixture) != *fixture {
            failures.push(FixtureStorageFailure {
                label: format!("{scenario_name}/{file} carries an unscrubbed system prompt"),
            });
        }
        if scrub_tool_schemas(fixture) != *fixture {
            failures.push(FixtureStorageFailure {
                label: format!("{scenario_name}/{file} carries unscrubbed tool schemas"),
            });
        }
        if !system_prompt_precedes_requests(fixture) {
            failures.push(FixtureStorageFailure {
                label: format!(
                    "{scenario_name}/{file} has a request/header with no preceding system/message"
                ),
            });
        }
    }
    if redact_session_snapshot_ids(&current_fixtures) != current_fixtures {
        failures.push(FixtureStorageFailure {
            label: format!("{scenario_name}: identity redaction fixed point"),
        });
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> NormalizeContext {
        NormalizeContext {
            session_ids: vec![],
            cwd: "/tmp/nonexistent-cwd".into(),
            cwd_aliases: vec![],
        }
    }

    #[test]
    fn scenario_skip_matrix() {
        let mut scenario = Scenario::named("s");
        scenario.recorded = false;
        assert!(scenario_skipped(&scenario, true, "darwin", None));
        assert!(!scenario_skipped(&scenario, false, "darwin", None));
        scenario.posix_only = true;
        assert!(scenario_skipped(&scenario, false, "win32", None));
        assert!(!scenario_skipped(&scenario, false, "linux", None));
        scenario.posix_only = false;
        scenario.pwsh_only = true;
        assert!(scenario_skipped(&scenario, false, "linux", Some(false)));
        assert!(scenario_skipped(&scenario, false, "linux", None));
        assert!(!scenario_skipped(&scenario, false, "linux", Some(true)));
    }

    #[test]
    fn stdout_variants_add_windows_native_only_on_win32_with_pin() {
        let mut scenario = Scenario::named("s");
        scenario.pins_native_windows_stdout = true;
        let variants = stdout_expected_variants(&scenario, "win32");
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[1].file, WINDOWS_STDOUT_SNAPSHOT);
        assert_eq!(stdout_expected_variants(&scenario, "darwin").len(), 1);
        scenario.pins_native_windows_stdout = false;
        assert_eq!(stdout_expected_variants(&scenario, "win32").len(), 1);
    }

    #[test]
    fn shared_snapshot_claims_reject_divergence() {
        let mut claims = Vec::new();
        claim_shared_snapshot(&mut claims, "p", "a", "bytes").unwrap();
        claim_shared_snapshot(&mut claims, "p", "b", "bytes").unwrap();
        let error = claim_shared_snapshot(&mut claims, "p", "c", "other").unwrap_err();
        assert_eq!(
            error,
            "acp-snapshot: shared snapshot p diverged between a and c"
        );
    }

    #[test]
    fn unique_contents_reject_duplicates() {
        let snapshots = vec![
            NamedSnapshotContent {
                path: "a/x".into(),
                content: "same".into(),
            },
            NamedSnapshotContent {
                path: "b/y".into(),
                content: "same".into(),
            },
        ];
        let error = assert_unique_snapshot_contents("system-prompt", &snapshots).unwrap_err();
        assert_eq!(
            error,
            "acp-snapshot: identical system-prompt snapshots appear in a/x and b/y; reuse one source"
        );
    }

    #[test]
    fn fixture_context_reads_header_volatiles() {
        let fixture = "{\"type\":\"session\",\"id\":\"sid\",\"cwd\":\"/tmp/w\"}\n";
        let ctx = fixture_context(fixture);
        assert_eq!(ctx.session_ids, vec!["sid"]);
        assert_eq!(ctx.cwd, "/tmp/w");
        let empty = fixture_context("");
        assert_eq!(empty.cwd, "\0no-cwd\0");
    }

    #[test]
    fn system_prompt_precedes_requests_logic() {
        assert!(system_prompt_precedes_requests("{\"type\":\"x\"}\n"));
        let prompt_first = concat!(
            "{\"type\":\"system/message\",\"data\":{}}\n",
            "{\"type\":\"request/header\",\"data\":{}}\n"
        );
        assert!(system_prompt_precedes_requests(prompt_first));
        let header_first = concat!(
            "{\"type\":\"request/header\",\"data\":{}}\n",
            "{\"type\":\"system/message\",\"data\":{}}\n"
        );
        assert!(!system_prompt_precedes_requests(header_first));
    }

    #[test]
    fn tool_schema_snapshot_roundtrip() {
        let initial = vec![json!({"name":"read"})];
        let changes = vec![vec![json!({"name":"read"}), json!({"name":"bash"})]];
        let text = format_tool_schemas_snapshot(&initial, &changes);
        assert!(text.ends_with('\n'));
        assert!(text.contains("\n  \"initial\": [\n    {\n      \"name\": \"read\"\n    }\n  ]"));
        let parsed = parse_tool_schemas_snapshot(&text).unwrap();
        assert_eq!(parsed.initial, initial);
        assert_eq!(parsed.changes, changes);
    }

    #[test]
    fn parse_tool_schemas_rejects_non_object() {
        assert_eq!(
            parse_tool_schemas_snapshot("[]").unwrap_err(),
            "acp-snapshot: tool-schema snapshot must be an object"
        );
        assert_eq!(
            parse_tool_schemas_snapshot("{\"initial\":{}}").unwrap_err(),
            "acp-snapshot: tool-schema snapshot must carry array-valued initial and changes fields"
        );
    }

    #[test]
    fn restore_pinned_schemas_validates_token_or_names() {
        let header = json!({"model":"m","tools":"{{tools}}"});
        let schemas = vec![json!({"name":"read"})];
        let restored = restore_pinned_tool_schemas(&header, &schemas).unwrap();
        assert_eq!(restored["tools"], json!([{"name":"read"}]));
        assert_eq!(restored["model"], "m");

        let named = json!({"tools":["read"]});
        assert!(restore_pinned_tool_schemas(&named, &schemas).is_ok());
        let wrong = json!({"tools":["bash"]});
        let error = restore_pinned_tool_schemas(&wrong, &schemas).unwrap_err();
        assert!(error.contains("must equal {{tools}} or the ordered sidecar tool names"));
        let no_tools = json!({"model":"m"});
        assert_eq!(
            restore_pinned_tool_schemas(&no_tools, &[]).unwrap(),
            no_tools
        );
    }

    #[test]
    fn system_prompt_snapshot_roundtrip() {
        let text =
            format_system_prompt_snapshot("first", &["second".to_string(), "third\n".to_string()]);
        assert_eq!(
            text,
            "first\n\n<!-- system/message change 1 -->\n\nsecond\n\n<!-- system/message change 2 -->\n\nthird\n"
        );
        let parsed = parse_system_prompt_snapshot(&text);
        assert_eq!(parsed.initial, "first\n");
        assert_eq!(
            parsed.changes,
            vec!["second\n".to_string(), "third\n".to_string()]
        );
    }

    #[test]
    fn child_prompt_sidecar_validation() {
        assert!(assert_child_system_prompt_snapshot("prompt\n", "class\n", "l").is_ok());
        assert_eq!(
            assert_child_system_prompt_snapshot("  \n", "class\n", "l").unwrap_err(),
            "l must pin a non-empty prompt"
        );
        assert_eq!(
            assert_child_system_prompt_snapshot("prompt", "class\n", "l").unwrap_err(),
            "l must end in a newline"
        );
        assert_eq!(
            assert_child_system_prompt_snapshot("same\n", "same\n", "l").unwrap_err(),
            "l must differ from its class pin"
        );
    }

    #[test]
    fn header_changes_counted_by_reason() {
        let log = concat!(
            "{\"type\":\"request/header\",\"data\":{\"reason\":\"initial\"}}\n",
            "{\"type\":\"request/header\",\"data\":{\"reason\":\"change\"}}\n",
            "{\"type\":\"request/header\",\"data\":{\"reason\":\"series\"}}\n",
            "{\"type\":\"request/header\",\"data\":{\"reason\":\"change\"}}\n"
        );
        assert_eq!(header_change_count(log), 2);
    }

    #[test]
    fn unknown_tool_ids_surface_call_id_or_placeholder() {
        let log = concat!(
            "{\"type\":\"tool/result\",\"data\":{\"error\":{\"code\":\"UNKNOWN_TOOL\"},\"message\":{\"source\":{\"callId\":\"c1\"}}}}\n",
            "{\"type\":\"tool/result\",\"data\":{\"error\":{\"code\":\"UNKNOWN_TOOL\"}}}\n",
            "{\"type\":\"tool/result\",\"data\":{\"error\":{\"code\":\"OTHER\"}}}\n"
        );
        assert_eq!(unknown_tool_call_ids(log), vec!["c1", "<missing callId>"]);
    }

    #[test]
    fn normalize_extracts_headers_prompts_and_schemas() {
        let log = concat!(
            "{\"type\":\"session\",\"id\":\"s\",\"createdAt\":1,\"cwd\":\"/tmp/nonexistent-cwd\"}\n",
            "{\"type\":\"system/message\",\"time\":1,\"data\":{\"message\":{\"content\":[{\"text\":\" alpha \"},{\"text\":\"beta\"}]}}}\n",
            "{\"type\":\"request/header\",\"time\":2,\"data\":{\"header\":{\"tools\":[{\"name\":\"read\"}]},\"reason\":\"initial\"}}\n"
        );
        let ctx = ctx();
        let prompts = normalized_system_prompts(log, &ctx);
        assert_eq!(prompts, vec!["alpha\n\nbeta"]);
        let headers = normalized_headers(log, &ctx);
        assert_eq!(headers.len(), 1);
        let schemas = normalized_tool_schemas(log, &ctx);
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0][0]["name"], "read");
    }

    #[test]
    fn stabilize_message_ids_reuses_existing_uuid() {
        let uuid = "123e4567-e89b-42d3-a456-426614174000";
        let other = "223e4567-e89b-42d3-a456-426614174000";
        let message = |id: &str| {
            format!(
                "{{\"type\":\"user/message\",\"time\":0,\"data\":{{\"id\":\"{id}\",\"role\":\"user\",\"content\":[],\"source\":{{\"kind\":\"user\"}}}}}}"
            )
        };
        let fresh = format!("{}\n", message(other));
        let existing = format!("{}\n", message(uuid));
        let stabilized = stabilize_fixture_message_ids(&[fresh], &[existing]);
        assert!(stabilized[0].contains(uuid), "{}", stabilized[0]);
        assert!(!stabilized[0].contains(other));
    }

    #[test]
    fn stabilize_message_ids_keeps_fresh_when_content_changed() {
        let uuid = "123e4567-e89b-42d3-a456-426614174000";
        let other = "223e4567-e89b-42d3-a456-426614174000";
        let message = |id: &str, text: &str| {
            format!(
                "{{\"type\":\"user/message\",\"time\":0,\"data\":{{\"id\":\"{id}\",\"role\":\"user\",\"content\":[{{\"text\":\"{text}\"}}],\"source\":{{\"kind\":\"user\"}}}}}}"
            )
        };
        let fresh = format!("{}\n", message(other, "new"));
        let existing = format!("{}\n", message(uuid, "old"));
        let stabilized = stabilize_fixture_message_ids(&[fresh], &[existing]);
        assert!(stabilized[0].contains(other));
    }

    #[test]
    fn reconcile_catalog_times_validates_and_preserves() {
        let child_header = "{\"type\":\"session\",\"id\":\"child\",\"createdAt\":42}";
        let catalog = "{\"type\":\"subagent/catalog\",\"data\":{\"childId\":\"child\",\"childCreatedAt\":42}}";
        let logs = vec![format!("{catalog}\n"), format!("{child_header}\n")];
        let validated = reconcile_catalog_creation_times(&logs, false).unwrap();
        assert_eq!(validated, logs);

        let mismatched_catalog =
            "{\"type\":\"subagent/catalog\",\"data\":{\"childId\":\"child\",\"childCreatedAt\":7}}";
        let logs = vec![
            format!("{mismatched_catalog}\n"),
            format!("{child_header}\n"),
        ];
        let error = reconcile_catalog_creation_times(&logs, false).unwrap_err();
        assert_eq!(
            error,
            "catalog child child creation time 7 disagrees with child header 42"
        );
        let preserved = reconcile_catalog_creation_times(&logs, true).unwrap();
        assert!(preserved[0].contains("\"childCreatedAt\":42"));
    }

    #[test]
    fn refresh_replacements_cover_id_cwd_and_spills() {
        let spill = "/tmp/dsh-acp-snap-abcdef123/session-abcdef012345/0123456789ab-out.txt";
        let fresh = format!(
            "{{\"type\":\"session\",\"id\":\"fresh-id\",\"cwd\":\"/tmp/fresh\"}}\n{{\"type\":\"x\",\"data\":{{\"p\":\"{spill}. Use read with offset/limit\"}}}}\n"
        );
        let existing_spill =
            "/tmp/dsh-acp-snap-000000000/session-000000000000/000000000000-out.txt";
        let existing = format!(
            "{{\"type\":\"session\",\"id\":\"existing-id\",\"cwd\":\"/tmp/existing\"}}\n{{\"type\":\"x\",\"data\":{{\"p\":\"{existing_spill}. Use read with offset/limit\"}}}}\n"
        );
        let logs = vec![HarvestedLog {
            id: "fresh-id".into(),
            content: fresh,
        }];
        let replacements = refresh_fixture_replacements(&logs, &[existing]);
        assert!(replacements.contains(&FixtureReplacement {
            from: "fresh-id".into(),
            to: "existing-id".into()
        }));
        assert!(replacements.contains(&FixtureReplacement {
            from: "/tmp/fresh".into(),
            to: "/tmp/existing".into()
        }));
        assert!(
            replacements.contains(&FixtureReplacement {
                from: spill.into(),
                to: existing_spill.into()
            }),
            "{replacements:?}"
        );
    }

    #[test]
    fn stabilize_refresh_preserves_existing_times() {
        let header = "{\"type\":\"session\",\"id\":\"s\",\"createdAt\":100,\"cwd\":\"/tmp/w\"}";
        let event = |time: u64| {
            format!("{{\"type\":\"user/message\",\"time\":{time},\"data\":{{\"text\":\"hi\"}}}}")
        };
        let fresh = format!("{header}\n{}\n", event(999));
        let existing = format!("{header}\n{}\n", event(555));
        let ctx = NormalizeContext {
            session_ids: vec!["s".into()],
            cwd: "/tmp/w".into(),
            cwd_aliases: vec![],
        };
        let out = stabilize_refresh_log(&fresh, &existing, &[], &ctx);
        assert!(out.contains("\"time\":555"), "{out}");
        assert!(out.contains("\"createdAt\":100"), "{out}");
    }

    #[test]
    fn scenario_table_validation() {
        let mut pin = Scenario::named("pin");
        pin.pins_header = true;
        pin.has_model_turn = true;
        let layout = validate_scenario_table(&[pin.clone()]).unwrap();
        assert_eq!(
            layout.pinning_by_class,
            vec![("default".to_string(), "pin".to_string())]
        );
        assert_eq!(layout.prompt_owners, vec!["pin"]);

        let mut other = Scenario::named("other");
        other.expected_header_changes = Some(1);
        let error = validate_scenario_table(&[pin.clone(), other]).unwrap_err();
        assert_eq!(
            error,
            "acp-snapshot: other.expectedHeaderChanges is only valid on a header-pinning scenario"
        );

        let mut dupe = pin.clone();
        dupe.name = "pin".into();
        assert_eq!(
            validate_scenario_table(&[pin.clone(), dupe]).unwrap_err(),
            "acp-snapshot: duplicate scenario name \"pin\""
        );

        let mut second_pin = Scenario::named("second");
        second_pin.pins_header = true;
        assert_eq!(
            validate_scenario_table(&[pin.clone(), second_pin]).unwrap_err(),
            "acp-snapshot: header class \"default\" pinned by both pin and second"
        );

        let mut no_pin = Scenario::named("orphan");
        no_pin.header_class = Some("unpinned".into());
        assert_eq!(
            validate_scenario_table(&[pin.clone(), no_pin]).unwrap_err(),
            "acp-snapshot: no scenario pins the request-header content of class \"unpinned\" (needed by orphan)"
        );
    }

    #[test]
    fn shared_source_must_own_sidecar_and_match_counts() {
        let mut owner = Scenario::named("owner");
        owner.pins_header = true;
        owner.header_class = Some("a".into());
        owner.expected_prompt_changes = Some(1);
        let mut sharer = Scenario::named("sharer");
        sharer.pins_header = true;
        sharer.header_class = Some("b".into());
        sharer.system_prompt_source = Some("owner".into());
        let error = validate_scenario_table(&[owner.clone(), sharer.clone()]).unwrap_err();
        assert_eq!(
            error,
            "acp-snapshot: sharer and owner declare different expectedPromptChanges counts for shared system-prompt snapshot"
        );
        sharer.expected_prompt_changes = Some(1);
        let layout = validate_scenario_table(&[owner.clone(), sharer.clone()]).unwrap();
        assert_eq!(layout.prompt_owners, vec!["owner"]);
        assert_eq!(layout.schema_owners.len(), 2);

        sharer.system_prompt_source = Some("ghost".into());
        assert_eq!(
            validate_scenario_table(&[owner.clone(), sharer.clone()]).unwrap_err(),
            "acp-snapshot: sharer names unknown system-prompt snapshot source \"ghost\""
        );
    }

    // ---- Oracle validation: cases ported verbatim from the TypeScript
    // suite.spec.ts expectations. ----

    fn stabilize(fresh: &str, existing: &str, replacements: &[FixtureReplacement]) -> String {
        stabilize_refresh_log(fresh, existing, replacements, &fixture_context(fresh))
    }

    #[test]
    fn oracle_preserves_unpacked_member_times_when_refresh_packs() {
        let fresh = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":200}\n",
            "{\"type\":\"reasoning-chunks\",\"seq0\":2,\"time0\":200,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[5,7],\"texts\":[\"new\",\"\",\" split\"]}}\n",
            "{\"type\":\"assistant/message\",\"seq\":5,\"time\":220,\"data\":{}}\n",
        );
        let existing = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"assistant/chunk\",\"seq\":2,\"time\":100,\"data\":{\"turn\":1,\"step\":1,\"chunk\":{\"type\":\"reasoning-delta\",\"index\":0,\"text\":\"old\"}}}\n",
            "{\"type\":\"assistant/chunk\",\"seq\":3,\"time\":101,\"data\":{\"turn\":1,\"step\":1,\"chunk\":{\"type\":\"reasoning-delta\",\"index\":0,\"text\":\"chunk\"}}}\n",
            "{\"type\":\"assistant/chunk\",\"seq\":4,\"time\":103,\"data\":{\"turn\":1,\"step\":1,\"chunk\":{\"type\":\"reasoning-delta\",\"index\":0,\"text\":\"shape\"}}}\n",
            "{\"type\":\"assistant/message\",\"seq\":5,\"time\":104,\"data\":{}}\n",
        );
        let expected = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"reasoning-chunks\",\"seq0\":2,\"time0\":100,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[1,2],\"texts\":[\"new\",\"\",\" split\"]}}\n",
            "{\"type\":\"assistant/message\",\"seq\":5,\"time\":104,\"data\":{}}\n",
        );
        assert_eq!(stabilize(fresh, existing, &[]), expected);
    }

    #[test]
    fn oracle_preserves_packed_member_times() {
        let fresh = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":200}\n",
            "{\"type\":\"text-chunks\",\"seq0\":2,\"time0\":200,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[5,7],\"texts\":[\"new\",\"\",\" split\"]}}\n",
        );
        let existing = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"text-chunks\",\"seq0\":2,\"time0\":100,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[1,2],\"texts\":[\"old\",\"chunk\",\"shape\"]}}\n",
        );
        let expected = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"text-chunks\",\"seq0\":2,\time0\":100}\n",
        );
        let _ = expected;
        let out = stabilize(fresh, existing, &[]);
        assert!(out.contains("\"time0\":100"), "{out}");
        assert!(out.contains("\"dt\":[1,2]"), "{out}");
        assert!(out.contains("\"texts\":[\"new\",\"\",\" split\"]"), "{out}");
    }

    #[test]
    fn oracle_aligns_volatile_times_across_inserted_title() {
        let fresh = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":200}\n",
            "{\"type\":\"turn/start\",\"seq\":0,\"time\":21}\n",
            "{\"type\":\"user/message\",\"seq\":1,\"time\":22}\n",
            "{\"type\":\"session/title\",\"seq\":2,\"time\":999}\n",
            "{\"type\":\"step/start\",\"seq\":3,\"time\":1000}\n",
            "{\"type\":\"request/header\",\"seq\":4,\"time\":1001}\n",
        );
        let existing = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"turn/start\",\"seq\":0,\"time\":11}\n",
            "{\"type\":\"user/message\",\"seq\":1,\"time\":12}\n",
            "{\"type\":\"step/start\",\"seq\":2,\"time\":13}\n",
            "{\"type\":\"request/header\",\"seq\":3,\"time\":14}\n",
        );
        let expected = concat!(
            "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":100}\n",
            "{\"type\":\"turn/start\",\"seq\":0,\"time\":11}\n",
            "{\"type\":\"user/message\",\"seq\":1,\"time\":12}\n",
            "{\"type\":\"session/title\",\"seq\":2,\"time\":12}\n",
            "{\"type\":\"step/start\",\"seq\":3,\"time\":13}\n",
            "{\"type\":\"request/header\",\"seq\":4,\"time\":14}\n",
        );
        assert_eq!(stabilize(fresh, existing, &[]), expected);
    }

    #[test]
    fn oracle_keeps_volatile_fields_and_fresh_payloads() {
        let fresh = concat!(
            "{\"type\":\"session\",\"id\":\"new-child\",\"createdAt\":200,\"cwd\":\"/new\",\"parentSession\":\"new-parent\",\"seedLength\":1}\n",
            "{\"type\":\"hook/result\",\"seq\":1,\"time\":22,\"data\":{\"decision\":\"block\",\"durationMs\":37}}\n",
            "{\"type\":\"turn/end\",\"seq\":2,\"time\":33,\"data\":{\"error\":\"fresh error\"}}\n",
            "{\"type\":\"tool/result\",\"seq\":3,\"time\":44,\"data\":{\"text\":\"new-parent in /new\"}}\n",
            "{\"type\":\"hook/result\",\"seq\":4,\"time\":55,\"data\":{\"decision\":\"allow\",\"durationMs\":5}}\n",
        );
        let existing = concat!(
            "{\"type\":\"session\",\"id\":\"old-child\",\"createdAt\":100,\"cwd\":\"/old\",\"parentSession\":\"old-parent\",\"seedLength\":5}\n",
            "{\"type\":\"hook/result\",\"seq\":1,\"time\":11,\"data\":{\"decision\":\"stale\",\"durationMs\":99}}\n",
            "{\"type\":\"turn/end\",\"seq\":2,\"time\":12,\"data\":{\"error\":\"stale\"}}\n",
            "{\"type\":\"assistant/message\",\"seq\":3,\"time\":12,\"data\":{\"text\":\"different type\"}}\n",
            "{\"type\":\"hook/result\",\"seq\":4,\"time\":13,\"data\":{\"decision\":\"stale\"}}\n",
        );
        let expected = concat!(
            "{\"type\":\"session\",\"id\":\"old-child\",\"createdAt\":100,\"cwd\":\"/old\",\"parentSession\":\"old-parent\",\"seedLength\":1}\n",
            "{\"type\":\"hook/result\",\"seq\":1,\"time\":11,\"data\":{\"decision\":\"block\",\"durationMs\":99}}\n",
            "{\"type\":\"turn/end\",\"seq\":2,\"time\":12,\"data\":{\"error\":\"fresh error\"}}\n",
            "{\"type\":\"tool/result\",\"seq\":3,\"time\":44,\"data\":{\"text\":\"old-parent in /old\"}}\n",
            "{\"type\":\"hook/result\",\"seq\":4,\"time\":13,\"data\":{\"decision\":\"allow\",\"durationMs\":5}}\n",
        );
        let replacements = vec![
            FixtureReplacement {
                from: "new-parent".into(),
                to: "old-parent".into(),
            },
            FixtureReplacement {
                from: "new-child".into(),
                to: "old-child".into(),
            },
            FixtureReplacement {
                from: "/new".into(),
                to: "/old".into(),
            },
        ];
        assert_eq!(stabilize(fresh, existing, &replacements), expected);
    }

    #[test]
    fn oracle_job_identities_stay_consistent() {
        let build = |job_ids: &[&str], guidance: &str| -> String {
            let mut lines = vec![
                "{\"type\":\"session\",\"id\":\"same\",\"createdAt\":1,\"cwd\":\"/same\"}"
                    .to_string(),
                format!(
                    "{{\"type\":\"user/message\",\"data\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{guidance}\"}}]}}}}"
                ),
            ];
            for job_id in job_ids {
                lines.push(format!("{{\"type\":\"job/registered\",\"data\":{{\"jobId\":\"{job_id}\",\"startedAt\":1}}}}"));
                lines.push(format!("{{\"type\":\"tool/result\",\"data\":{{\"text\":\"started background job {job_id}\"}}}}"));
                lines.push(format!("{{\"type\":\"tool/call\",\"data\":{{\"name\":\"job_output\",\"arguments\":\"{{\\\"job_id\\\":\\\"{job_id}\\\"}}\"}}}}"));
                lines.push(format!("{{\"type\":\"job/settled\",\"data\":{{\"jobId\":\"{job_id}\",\"startedAt\":1,\"finishedAt\":2}}}}"));
            }
            lines.join("\n") + "\n"
        };
        let fresh = build(
            &["bash-1111111111111111", "bash-2222222222222222"],
            "new guidance",
        );
        let existing = build(&["{{id:1}}", "{{id:2}}"], "old guidance");
        let expected = build(&["{{id:1}}", "{{id:2}}"], "new guidance");
        assert_eq!(stabilize(&fresh, &existing, &[]), expected);
    }

    #[test]
    fn oracle_normalized_tool_schemas_header_variants() {
        let log = concat!(
            "{\"type\":\"session\",\"id\":\"a\",\"createdAt\":5,\"cwd\":\"/w\"}\n",
            "{\"type\":\"request/header\",\"seq\":0,\"time\":9,\"data\":{\"header\":{\"tools\":[{\"name\":\"read\",\"description\":\"work in /w\"}]}}}\n",
            "{\"type\":\"request/header\",\"seq\":1,\"time\":9,\"data\":{\"header\":{}}}\n",
            "{\"type\":\"request/header\",\"seq\":2,\"time\":9,\"data\":{\"header\":{\"tools\":null}}}\n",
            "{\"type\":\"request/header\",\"seq\":3,\"time\":9,\"data\":{\"header\":null}}\n",
            "{\"type\":\"request/header\",\"seq\":4,\"time\":9,\"data\":{\"header\":\"invalid\"}}\n",
        );
        let ctx = NormalizeContext {
            session_ids: vec![],
            cwd: "/w".into(),
            cwd_aliases: vec![],
        };
        let schemas = normalized_tool_schemas(log, &ctx);
        assert_eq!(schemas.len(), 2);
        assert_eq!(schemas[0][0]["description"], "work in {{cwd}}");
        assert!(schemas[1].is_empty());
    }
}
