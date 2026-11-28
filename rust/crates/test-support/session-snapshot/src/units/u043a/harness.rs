//! End-to-end scripted ACP scenario harness.
//!
//! Ported from `packages/test-support/session-snapshot/src/harness.ts`.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use dsh_prelude::anyhow::{Error as AnyhowError, Result, anyhow};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};
use sha2::{Digest, Sha256};

use super::launcher::{
    AcpTestClient, AcpTestLaunchOptions, AgentUnderTest, PermissionHandler, launch_acp_test_agent,
};
use super::workspace::{
    CaptureWorkspaceSnapshotOptions, WorkspaceSnapshotEntry, capture_workspace_snapshot,
};

const DEFAULT_WAIT_TIMEOUT_MS: u64 = 10_000;
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);
const WORKSPACE_IGNORES: [&str; 4] = [
    ".agents",
    ".dsh",
    ".dsh-profile-patches",
    ".dsh-snapshot-stream-ready",
];

/// Credential environment every keyless replay layers under its scenario environment.
pub const REPLAY_CREDENTIAL_ENV: [(&str, &str); 1] = [("DEEPSEEK_API_KEY", "snapshot-replay-key")];

/// Snapshot execution mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SnapshotMode {
    Replay,
    Record,
    Refresh,
}

impl SnapshotMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Replay => "replay",
            Self::Record => "record",
            Self::Refresh => "refresh",
        }
    }
}

/// One step of a scenario's deterministic input script.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum InputStep {
    Initialize,
    NewSession,
    NewSessionExpectError {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        additional_directories: Option<Vec<String>>,
    },
    Prompt {
        text: String,
    },
    PromptContent {
        content: Vec<Value>,
    },
    PromptAndWaitForAgentMessage {
        text: String,
        wait_for_text: String,
    },
    PromptExpectError {
        text: String,
    },
    PromptAndCancel {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_file: Option<WorkspaceFileWait>,
    },
    WaitForFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForTurnStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minimum_turn: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForTurnEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForSubagentTurnEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minimum_turn: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForGoalPhase {
        phase: GoalPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForInboxMessage {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForTitleAfterTurnEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WaitForEventAfterTurnEnd {
        #[serde(rename = "type")]
        event_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    Cancel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_file: Option<WorkspaceFileWait>,
    },
}

/// Optional file-readiness gate nested in prompt-and-cancel/cancel steps.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceFileWait {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// Durable goal phases a wait can target.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum GoalPhase {
    Active,
    Paused,
    Blocked,
    Complete,
}

impl GoalPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
            Self::Complete => "complete",
        }
    }
}

/// A scenario's `input.json`: an ordered list of input steps.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InputScript {
    pub steps: Vec<InputStep>,
    /// Ordered answers for `session/request_permission` round-trips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_answers: Option<Vec<PermissionAnswer>>,
}

/// One scripted permission selection, matched by ACP option kind.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PermissionAnswer {
    pub kind: String,
}

/// One harvested session log plus identifying facts off its header line.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct HarvestedLog {
    pub id: String,
    pub created_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<String>,
    pub content: String,
}

/// Workspace preparation callback run in the generated cwd before boot.
pub type PrepareWorkspace =
    Arc<dyn Fn(PathBuf) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Inputs controlling one end-to-end scenario run.
#[derive(Clone)]
pub struct RunOptions {
    pub agent: AgentUnderTest,
    pub mode: SnapshotMode,
    pub env: HashMap<String, String>,
    pub fixture_file: String,
    pub override_file: Option<String>,
    pub child_files: Option<Vec<String>>,
    pub workspace_dir: Option<String>,
    pub prepare_workspace: Option<PrepareWorkspace>,
    pub workspace_parent: Option<String>,
    pub config_path: Option<String>,
}

/// The captured outputs and durable artifacts of one scenario run.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RunResult {
    pub raw_stdout: String,
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub cwd: String,
    pub cwd_aliases: Vec<String>,
    pub initial_workspace: Vec<WorkspaceSnapshotEntry>,
    pub final_workspace: Vec<WorkspaceSnapshotEntry>,
    pub session_logs: Vec<HarvestedLog>,
}

/// Stable, scenario-specific spill locator root.
pub fn snapshot_spill_root(fixture_file: &str) -> String {
    let scenario = Path::new(fixture_file)
        .parent()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("scenario");
    let digest = Sha256::digest(scenario.as_bytes());
    let hash = digest
        .iter()
        .take(5)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let hash = &hash[..9];
    if cfg!(windows) {
        format!("C:/t/dsh-acp-snap-{hash}")
    } else {
        format!("/tmp/dsh-acp-snap-{hash}")
    }
}

fn temp_dir(parent: Option<&str>, prefix: &str) -> Result<PathBuf> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    let temp = if let Some(parent) = parent {
        builder.tempdir_in(parent)?
    } else {
        builder.tempdir()?
    };
    Ok(temp.keep())
}

fn copy_recursive(source: &Path, target: &Path) -> Result<()> {
    let metadata = std::fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        let link = std::fs::read_link(source)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(link, target)?;
        return Ok(());
    }
    if metadata.is_dir() {
        std::fs::create_dir_all(target)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(source, target)?;
    }
    Ok(())
}

fn parse_persisted_name(name: &str) -> Option<(u64, bool)> {
    let (stem, zstd) = if let Some(stem) = name.strip_suffix(".zstd") {
        (stem, true)
    } else {
        (name, false)
    };
    let base = stem.strip_suffix(".jsonl")?;
    if base == "session" {
        return Some((0, zstd));
    }
    let version = base.strip_prefix("session.v")?.parse::<u64>().ok()?;
    (version > 0).then_some((version, zstd))
}

fn recursive_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn visit(path: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, out)
            } else {
                out.push(path)
            }
        }
    }
    visit(root, &mut out);
    out
}

fn latest_persisted_session_paths(root: &Path) -> Vec<PathBuf> {
    let mut selected = HashMap::<PathBuf, (u64, PathBuf)>::new();
    for path in recursive_files(root) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((version, zstd)) = parse_persisted_name(name) else {
            continue;
        };
        if zstd {
            continue;
        }
        let directory = path.parent().unwrap_or(root).to_path_buf();
        if selected
            .get(&directory)
            .is_none_or(|(old, _)| version > *old)
        {
            selected.insert(directory, (version, path));
        }
    }
    let mut paths = selected
        .into_values()
        .map(|(_, path)| path)
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

/// Harvest every latest-generation raw JSONL session under a sessions root.
pub fn harvest_session_logs(root: impl AsRef<Path>) -> Result<Vec<HarvestedLog>> {
    let root = root.as_ref();
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut logs = Vec::new();
    for path in latest_persisted_session_paths(root) {
        let content = std::fs::read_to_string(&path)?;
        let first = content
            .lines()
            .find(|line| !line.trim().is_empty())
            .ok_or_else(|| anyhow!("{}: session fixture is empty", path.display()))?;
        let header: Value = serde_json::from_str(first)?;
        logs.push(HarvestedLog {
            id: header
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            created_at: header
                .get("createdAt")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            parent_session: header
                .get("parentSession")
                .and_then(Value::as_str)
                .map(str::to_string),
            content,
        });
    }
    logs.sort_by(|a, b| {
        u8::from(a.parent_session.is_some())
            .cmp(&u8::from(b.parent_session.is_some()))
            .then_with(|| a.created_at.total_cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(logs)
}

fn timeout_ms(value: Option<u64>) -> u64 {
    value.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
}

async fn wait_until<F>(timeout: u64, message: String, mut condition: F) -> Result<()>
where
    F: FnMut() -> Result<bool> + Send,
{
    let deadline = Instant::now() + Duration::from_millis(timeout);
    loop {
        if condition()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(anyhow!(message));
        }
        dsh_prelude::tokio::time::sleep(WAIT_POLL_INTERVAL).await;
    }
}

fn complete_content(content: &str) -> &str {
    match content.rfind('\n') {
        Some(index) => &content[..=index],
        None => "",
    }
}

fn latest_turn_is_closed(content: &str) -> bool {
    let complete = complete_content(content);
    complete.rfind("\n{\"type\":\"turn/end\",") > complete.rfind("\n{\"type\":\"turn/start\",")
}

fn latest_title_follows_turn_end(content: &str) -> bool {
    let complete = complete_content(content);
    complete
        .rfind("\n{\"type\":\"turn/end\",")
        .is_some_and(|end| {
            complete
                .rfind("\n{\"type\":\"session/title\",")
                .is_some_and(|title| title > end)
        })
}

fn latest_event_follows_turn_end(content: &str, event_type: &str) -> bool {
    let complete = complete_content(content);
    let marker = format!("\n{{\"type\":\"{event_type}\",");
    complete
        .rfind("\n{\"type\":\"turn/end\",")
        .is_some_and(|end| {
            complete
                .rfind(&marker)
                .is_some_and(|position| position > end)
        })
}

fn latest_open_turn(content: &str) -> Result<Option<u64>> {
    let complete = complete_content(content);
    let Some(start) = complete.rfind("\n{\"type\":\"turn/start\",") else {
        return Ok(None);
    };
    if complete
        .rfind("\n{\"type\":\"turn/end\",")
        .is_some_and(|end| start <= end)
    {
        return Ok(None);
    }
    let rest = &complete[start + 1..];
    let end = rest.find('\n').unwrap_or(rest.len());
    let record: Value = serde_json::from_str(&rest[..end])?;
    let turn = record
        .pointer("/data/turn")
        .and_then(Value::as_u64)
        .filter(|turn| *turn >= 1);
    turn.map(Some)
        .ok_or_else(|| anyhow!("snapshot-harness: invalid persisted turn/start record"))
}

fn has_closed_turn(content: &str, turn: u64) -> bool {
    content.lines().filter(|line| !line.is_empty()).any(|line| {
        serde_json::from_str::<Value>(line)
            .ok()
            .is_some_and(|record| {
                record.get("type").and_then(Value::as_str) == Some("turn/end")
                    && record.pointer("/data/turn").and_then(Value::as_u64) == Some(turn)
            })
    })
}

fn has_request_header_after_descriptor(content: &str) -> bool {
    let events = complete_content(content)
        .lines()
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect::<Vec<_>>();
    let Some(descriptor) = events.iter().rposition(|event| {
        event.get("type").and_then(Value::as_str) == Some("subagent/descriptor")
    }) else {
        return false;
    };
    events[descriptor + 1..]
        .iter()
        .any(|event| event.get("type").and_then(Value::as_str) == Some("request/header"))
}

fn find_log(root: &Path, session_id: &str) -> Result<Option<HarvestedLog>> {
    Ok(harvest_session_logs(root)?
        .into_iter()
        .find(|log| log.id == session_id))
}

async fn wait_for_workspace_file(cwd: &Path, path: &str, timeout: Option<u64>) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let target = cwd.join(path);
    wait_until(
        timeout,
        format!("snapshot-harness: workspace file {path:?} did not appear within {timeout}ms"),
        || Ok(target.exists()),
    )
    .await
}

async fn wait_for_persisted_turn_start(
    root: &Path,
    session_id: &str,
    timeout: Option<u64>,
    minimum_turn: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let detail = minimum_turn.map_or("turn/start".to_string(), |turn| {
        format!("turn/start at or beyond turn {turn}")
    });
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist {detail} within {timeout}ms"
    );
    wait_until(timeout, message, || {
        let Some(log) = find_log(root, session_id)? else {
            return Ok(false);
        };
        let Some(open) = latest_open_turn(&log.content)? else {
            return Ok(false);
        };
        Ok(minimum_turn.is_none_or(|minimum| open >= minimum))
    })
    .await
}

async fn wait_for_persisted_turn_end(
    root: &Path,
    session_id: &str,
    timeout: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist turn/end within {timeout}ms"
    );
    wait_until(timeout, message, || {
        Ok(find_log(root, session_id)?.is_some_and(|log| latest_turn_is_closed(&log.content)))
    })
    .await
}

async fn wait_for_persisted_child_turn_end(
    root: &Path,
    child: usize,
    timeout: Option<u64>,
    minimum_turn: u64,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let message = format!(
        "snapshot-harness: subagent child #{child} did not persist closed turn {minimum_turn} within {timeout}ms"
    );
    wait_until(timeout, message, || {
        let logs = harvest_session_logs(root)?;
        let Some(log) = logs.get(child) else {
            return Ok(false);
        };
        Ok(latest_turn_is_closed(&log.content)
            && has_request_header_after_descriptor(&log.content)
            && has_closed_turn(&log.content, minimum_turn))
    })
    .await
}

async fn wait_for_persisted_goal_phase(
    root: &Path,
    session_id: &str,
    phase: GoalPhase,
    timeout: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let phase_text = phase.as_str();
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist goal phase {phase_text:?} within {timeout}ms"
    );
    wait_until(timeout, message, || {
        let Some(log) = find_log(root, session_id)? else {
            return Ok(false);
        };
        Ok(log
            .content
            .lines()
            .filter(|line| !line.is_empty())
            .any(|line| {
                serde_json::from_str::<Value>(line)
                    .ok()
                    .is_some_and(|event| {
                        event.get("type").and_then(Value::as_str) == Some("goal/change")
                            && event.pointer("/data/goal/phase").and_then(Value::as_str)
                                == Some(phase_text)
                    })
            }))
    })
    .await
}

async fn wait_for_persisted_inbox_message(
    root: &Path,
    session_id: &str,
    text: &str,
    timeout: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist expected inbox message within {timeout}ms"
    );
    wait_until(timeout, message, || {
        let Some(log) = find_log(root, session_id)? else {
            return Ok(false);
        };
        Ok(log.content.lines().any(|line| {
            if line.is_empty() {
                return false;
            }
            serde_json::from_str::<Value>(line)
                .ok()
                .is_some_and(|record| {
                    record.get("type").and_then(Value::as_str) == Some("agent/inbox/spliced")
                        && record
                            .pointer("/data/inserted")
                            .and_then(Value::as_array)
                            .is_some_and(|messages| {
                                messages.iter().any(|message| {
                                    message
                                        .get("content")
                                        .and_then(Value::as_array)
                                        .is_some_and(|blocks| {
                                            blocks.iter().any(|block| {
                                                block.get("type").and_then(Value::as_str)
                                                    == Some("text")
                                                    && block
                                                        .get("text")
                                                        .and_then(Value::as_str)
                                                        .is_some_and(|value| value.contains(text))
                                            })
                                        })
                                })
                            })
                })
        }))
    })
    .await
}

async fn wait_for_persisted_title_after_turn_end(
    root: &Path,
    session_id: &str,
    timeout: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist session/title after turn/end within {timeout}ms"
    );
    wait_until(timeout, message, || {
        Ok(find_log(root, session_id)?
            .is_some_and(|log| latest_title_follows_turn_end(&log.content)))
    })
    .await
}

async fn wait_for_persisted_event_after_turn_end(
    root: &Path,
    session_id: &str,
    event_type: &str,
    timeout: Option<u64>,
) -> Result<()> {
    let timeout = timeout_ms(timeout);
    let message = format!(
        "snapshot-harness: session {session_id:?} did not persist {event_type} after turn/end within {timeout}ms"
    );
    wait_until(timeout, message, || {
        Ok(find_log(root, session_id)?
            .is_some_and(|log| latest_event_follows_turn_end(&log.content, event_type)))
    })
    .await
}

fn prompt_blocks(text: &str) -> Value {
    json!([{ "type": "text", "text": text }])
}

fn require_session(session_id: Option<&str>, op: &str) -> Result<String> {
    session_id
        .map(str::to_string)
        .ok_or_else(|| anyhow!("snapshot-harness: {op} before newSession"))
}

#[allow(clippy::too_many_arguments)]
async fn run_step(
    client: &AcpTestClient,
    step: &InputStep,
    cwd: &Path,
    wait_update: &AcpTestClient,
    session_id: &mut Option<String>,
    root: &Path,
) -> Result<()> {
    match step {
        InputStep::Initialize => {
            client
                .initialize(json!({"protocolVersion":1,"clientCapabilities":{}}))
                .await?;
        }
        InputStep::NewSession => {
            let result = client
                .new_session(json!({"cwd":cwd,"mcpServers":[]}))
                .await?;
            let id = result
                .get("sessionId")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("snapshot-harness: session/new response lacks sessionId"))?;
            *session_id = Some(id.to_string());
        }
        InputStep::NewSessionExpectError {
            additional_directories,
        } => {
            let mut params = json!({"cwd":cwd,"mcpServers":[]});
            if let Some(directories) = additional_directories {
                params["additionalDirectories"] = json!(directories);
            }
            if client.new_session(params).await.is_ok() {
                return Err(anyhow!(
                    "snapshot-harness: expected session/new to be rejected but it succeeded"
                ));
            }
        }
        InputStep::Prompt { text } => {
            let id = require_session(session_id.as_deref(), "prompt")?;
            client
                .prompt(json!({"sessionId":id,"prompt":prompt_blocks(text)}))
                .await?;
        }
        InputStep::PromptContent { content } => {
            let id = require_session(session_id.as_deref(), "promptContent")?;
            client
                .prompt(json!({"sessionId":id,"prompt":content}))
                .await?;
        }
        InputStep::PromptAndWaitForAgentMessage {
            text,
            wait_for_text,
        } => {
            let id = require_session(session_id.as_deref(), "promptAndWaitForAgentMessage")?;
            let expected = wait_for_text.clone();
            let waiter_client = wait_update.clone();
            let update_done = dsh_prelude::tokio::spawn(async move {
                waiter_client
                    .wait_for_update(move |update| {
                        update.get("sessionUpdate").and_then(Value::as_str)
                            == Some("agent_message_chunk")
                            && update.pointer("/content/type").and_then(Value::as_str)
                                == Some("text")
                            && update.pointer("/content/text").and_then(Value::as_str)
                                == Some(expected.as_str())
                    })
                    .await
            });
            client
                .prompt(json!({"sessionId":id,"prompt":prompt_blocks(text)}))
                .await?;
            update_done.await??;
        }
        InputStep::PromptExpectError { text } => {
            let id = require_session(session_id.as_deref(), "promptExpectError")?;
            if client
                .prompt(json!({"sessionId":id,"prompt":prompt_blocks(text)}))
                .await
                .is_ok()
            {
                return Err(anyhow!(
                    "snapshot-harness: expected the prompt to fail but it succeeded"
                ));
            }
        }
        InputStep::PromptAndCancel {
            text,
            wait_for_file,
        } => {
            let id = require_session(session_id.as_deref(), "promptAndCancel")?;
            // The request must remain in flight while cancellation is sent.
            let client_prompt = client.clone();
            let params = json!({"sessionId":id.clone(),"prompt":prompt_blocks(text)});
            let prompt_task =
                dsh_prelude::tokio::spawn(async move { client_prompt.prompt(params).await });
            if let Some(file) = wait_for_file {
                wait_for_workspace_file(cwd, &file.path, file.timeout_ms).await?;
            } else {
                wait_for_persisted_turn_start(root, &id, None, None).await?;
            }
            client.cancel(json!({"sessionId":id})).await?;
            prompt_task.await??;
        }
        InputStep::WaitForFile {
            path,
            timeout_ms: timeout,
        } => {
            wait_for_workspace_file(cwd, path, *timeout).await?;
        }
        InputStep::WaitForTurnEnd {
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForTurnEnd")?;
            wait_for_persisted_turn_end(root, &id, *timeout).await?;
        }
        InputStep::WaitForSubagentTurnEnd {
            child,
            timeout_ms: timeout,
            minimum_turn,
        } => {
            wait_for_persisted_child_turn_end(
                root,
                child.unwrap_or(1),
                *timeout,
                minimum_turn.unwrap_or(1),
            )
            .await?;
        }
        InputStep::WaitForGoalPhase {
            phase,
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForGoalPhase")?;
            wait_for_persisted_goal_phase(root, &id, *phase, *timeout).await?;
        }
        InputStep::WaitForInboxMessage {
            text,
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForInboxMessage")?;
            wait_for_persisted_inbox_message(root, &id, text, *timeout).await?;
        }
        InputStep::WaitForTitleAfterTurnEnd {
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForTitleAfterTurnEnd")?;
            wait_for_persisted_title_after_turn_end(root, &id, *timeout).await?;
        }
        InputStep::WaitForEventAfterTurnEnd {
            event_type,
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForEventAfterTurnEnd")?;
            wait_for_persisted_event_after_turn_end(root, &id, event_type, *timeout).await?;
        }
        InputStep::WaitForTurnStart {
            minimum_turn,
            timeout_ms: timeout,
        } => {
            let id = require_session(session_id.as_deref(), "waitForTurnStart")?;
            wait_for_persisted_turn_start(root, &id, *timeout, *minimum_turn).await?;
        }
        InputStep::Cancel { wait_for_file } => {
            let id = require_session(session_id.as_deref(), "cancel")?;
            if let Some(file) = wait_for_file {
                wait_for_workspace_file(cwd, &file.path, file.timeout_ms).await?;
            }
            client.cancel(json!({"sessionId":id})).await?;
        }
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<()> {
    if path.exists() {
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

/// Run a scenario end-to-end against a freshly spawned subprocess.
pub async fn run_scenario(input: InputScript, opts: RunOptions) -> Result<RunResult> {
    let cwd = temp_dir(opts.workspace_parent.as_deref(), "acp-snap-cwd-")?;
    let canonical = cwd.canonicalize().unwrap_or_else(|_| cwd.clone());
    let cwd_aliases = {
        let mut aliases = vec![canonical.to_string_lossy().into_owned()];
        let plain = cwd.to_string_lossy().into_owned();
        if !aliases.contains(&plain) {
            aliases.push(plain)
        }
        aliases
    };
    let sessions_root = temp_dir(None, "acp-snap-sessions-")?;
    let spill_root = temp_dir(None, "acp-snap-spill-")?;
    let mut cleanup_error: Option<AnyhowError> = None;

    let outcome = async {
        if let Some(workspace) = &opts.workspace_dir {
            let workspace = PathBuf::from(workspace);
            if workspace.exists() {
                for entry in std::fs::read_dir(&workspace)? {
                    let entry = entry?;
                    copy_recursive(&entry.path(), &cwd.join(entry.file_name()))?;
                }
            }
        }
        if let Some(prepare) = &opts.prepare_workspace {
            prepare(cwd.clone()).await?;
        }
        let initial_workspace = capture_workspace_snapshot(&cwd, CaptureWorkspaceSnapshotOptions { ignored_root_entries: WORKSPACE_IGNORES.iter().map(|entry| entry.to_string()).collect() }).await?;
        let mut env = HashMap::new();
        if opts.mode == SnapshotMode::Replay {
            for (key, value) in REPLAY_CREDENTIAL_ENV { env.insert(key.to_string(), value.to_string()); }
        }
        env.extend(opts.env.clone());
        env.insert("DSH_SNAPSHOT".to_string(), opts.mode.as_str().to_string());
        env.insert("DSH_SNAPSHOT_FILE".to_string(), opts.fixture_file.clone());
        env.insert("DSH_SNAPSHOT_SESSIONS_ROOT".to_string(), sessions_root.to_string_lossy().into_owned());
        env.insert("DSH_SNAPSHOT_SPILL_ROOT".to_string(), spill_root.to_string_lossy().into_owned());
        env.insert("DSH_SNAPSHOT_SPILL_LOCATOR_ROOT".to_string(), snapshot_spill_root(&opts.fixture_file));
        env.insert("DSH_HOME".to_string(), cwd.join(".dsh").to_string_lossy().into_owned());
        env.insert("DSH_AGENTS_HOME".to_string(), cwd.join(".agents").to_string_lossy().into_owned());
        if let Some(override_file) = &opts.override_file {
            env.insert("DSH_SNAPSHOT_OVERRIDE".to_string(), override_file.clone());
        }
        if let Some(children) = &opts.child_files {
            if !children.is_empty() {
                env.insert("DSH_SNAPSHOT_CHILD_FILES".to_string(), children.join(if cfg!(windows) { ";" } else { ":" }));
            }
        }

        let script_error = Arc::new(StdMutex::new(None::<String>));
        let script_error_handler = script_error.clone();
        let queue = Arc::new(StdMutex::new(input.permission_answers.clone().unwrap_or_default()));
        let permission: PermissionHandler = Arc::new(move |params| {
            let queue = queue.clone();
            let script_error_handler = script_error_handler.clone();
            Box::pin(async move {
                let answer = {
                    let mut answers = queue.lock().unwrap();
                    if answers.is_empty() { None } else { Some(answers.remove(0)) }
                };
                let Some(answer) = answer else {
                    return Ok(json!({"outcome":{"outcome":"cancelled"}}));
                };
                let options = params.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
                let selected = options.iter().find(|option| option.get("kind").and_then(Value::as_str) == Some(answer.kind.as_str()));
                let Some(selected) = selected else {
                    let kinds = options.iter().filter_map(|option| option.get("kind").and_then(Value::as_str)).collect::<Vec<_>>().join(", ");
                    *script_error_handler.lock().unwrap() = Some(format!(
                        "snapshot-harness: scripted permission answer {} not among the offered options [{kinds}]",
                        answer.kind,
                    ));
                    return Ok(json!({"outcome":{"outcome":"cancelled"}}));
                };
                Ok(json!({"outcome":{"outcome":"selected","optionId":selected.get("optionId").cloned().unwrap_or(Value::Null)}}))
            })
        });
        let launched = launch_acp_test_agent(AcpTestLaunchOptions {
            agent: opts.agent.clone(),
            cwd: cwd.clone(),
            config_path: opts.config_path.clone(),
            env,
            request_permission: Some(permission),
        }).await?;
        let client = launched.client.clone();
        let mut session_id = None::<String>;
        for step in &input.steps {
            run_step(&client, step, &cwd, &client, &mut session_id, &sessions_root).await?;
            if let Some(error) = script_error.lock().unwrap().take() {
                return Err(anyhow!(error));
            }
        }
        launched.close(false).await?;
        let session_logs = harvest_session_logs(&sessions_root)?;
        let final_workspace = capture_workspace_snapshot(&cwd, CaptureWorkspaceSnapshotOptions { ignored_root_entries: WORKSPACE_IGNORES.iter().map(|entry| entry.to_string()).collect() }).await?;
        Ok(RunResult {
            raw_stdout: launched.raw_stdout().await,
            stderr: launched.stderr().await,
            session_id,
            cwd: cwd.to_string_lossy().into_owned(),
            cwd_aliases,
            initial_workspace,
            final_workspace,
            session_logs,
        })
    }.await;

    for path in [&cwd, &sessions_root, &spill_root] {
        if let Err(error) = remove_if_exists(path) {
            if cleanup_error.is_none() {
                cleanup_error = Some(error);
            }
        }
    }
    match (outcome, cleanup_error) {
        (Ok(value), None) => Ok(value),
        (Err(error), cleanup) => {
            if let Some(cleanup) = cleanup {
                Err(error.context(format!("snapshot cleanup also failed: {cleanup}")))
            } else {
                Err(error)
            }
        }
        (Ok(_), Some(cleanup)) => Err(anyhow!("snapshot cleanup failed: {cleanup}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spill_root_hashes_scenario_name() {
        assert!(snapshot_spill_root("/x/basic/session.jsonl").starts_with("/tmp/dsh-acp-snap-"));
    }

    #[test]
    fn turn_boundary_helpers_validate_complete_lines() {
        let content = "\n{\"type\":\"turn/start\",\"data\":{\"turn\":1}}\n{\"type\":\"turn/end\",\"data\":{\"turn\":1}}\n";
        assert!(latest_turn_is_closed(content));
        assert_eq!(latest_open_turn(content).unwrap(), None);
    }

    #[test]
    fn input_steps_use_the_typescript_camel_case_wire_shape() {
        let step: InputStep =
            serde_json::from_str(r#"{"op":"waitForTurnStart","minimumTurn":2,"timeoutMs":30}"#)
                .unwrap();
        assert!(matches!(
            step,
            InputStep::WaitForTurnStart {
                minimum_turn: Some(2),
                timeout_ms: Some(30)
            }
        ));
    }
}
