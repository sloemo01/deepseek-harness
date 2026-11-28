//! PTC-backed workflow engine construction, start validation, limits, and
//! lifecycle event forwarding.

use super::cancellation::CancellationToken;
use super::host::{
    ParentAgent, PtcWorkflowRun, SandboxExecutionPolicy, WorkflowPtcRuntime,
    WorkflowSubagentRuntime, WorkflowWorkingDirectory,
};
use super::meta::validate_meta;
use super::runtime::ExecutionObserver;
use super::types::{
    WorkerInit, WorkerLimits, WorkflowAgentEndInfo, WorkflowAgentInfo, WorkflowError,
    WorkflowErrorCode, WorkflowResult, WorkflowResultInfo, WorkflowRunId, WorkflowRunInfo,
};
use dsh_prelude::serde_json;
use dsh_prelude::tokio;
use dsh_prelude::uuid;
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use uuid::Uuid;

/// Plugin config; omitted fields receive the shipped defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// The subagent provider children run on (default `spawn`).
    pub provider: Option<String>,
    /// Concurrent `agent()` ceiling; zero auto-resolves.
    pub max_concurrent_agents: Option<u64>,
    /// Total `agent()` calls one run may start.
    pub max_total_agents: Option<u64>,
    /// Items accepted by a single combinator call.
    pub max_items_per_call: Option<u64>,
    /// VM timeout for the initial synchronous slice.
    pub sync_timeout_ms: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: None,
            max_concurrent_agents: None,
            max_total_agents: None,
            max_items_per_call: None,
            sync_timeout_ms: None,
        }
    }
}

/// Config after schema/default resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfig {
    pub provider: String,
    pub max_concurrent_agents: u64,
    pub max_total_agents: u64,
    pub max_items_per_call: u64,
    pub sync_timeout_ms: u64,
}

impl Config {
    /// Apply the shipped schema defaults. Minimum violations are loud rather
    /// than silently clamped.
    pub fn resolve(self) -> Result<ResolvedConfig, String> {
        let max_total_agents = self.max_total_agents.unwrap_or(1000);
        if max_total_agents < 1 {
            return Err("maxTotalAgents must be at least 1".to_owned());
        }
        let max_items_per_call = self.max_items_per_call.unwrap_or(4096);
        if max_items_per_call < 1 {
            return Err("maxItemsPerCall must be at least 1".to_owned());
        }
        let sync_timeout_ms = self.sync_timeout_ms.unwrap_or(5000);
        if sync_timeout_ms < 1 {
            return Err("syncTimeoutMs must be at least 1".to_owned());
        }
        Ok(ResolvedConfig {
            provider: self.provider.unwrap_or_else(|| "spawn".to_owned()),
            max_concurrent_agents: self.max_concurrent_agents.unwrap_or(0),
            max_total_agents,
            max_items_per_call,
            sync_timeout_ms,
        })
    }
}

fn is_js_word_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '$')
}

/// Whether the body begins with the rejected Claude Code-style meta statement.
pub fn has_meta_statement(body: &str) -> bool {
    let trimmed = body.trim_start();
    let mut rest = trimmed;
    for keyword in ["export", "const"] {
        if !rest.starts_with(keyword) {
            return false;
        }
        rest = &rest[keyword.len()..];
        let whitespace = rest.len() - rest.trim_start().len();
        if whitespace == 0 {
            return false;
        }
        rest = rest.trim_start();
    }
    if !rest.starts_with("meta") {
        return false;
    }
    rest[4..]
        .chars()
        .next()
        .is_none_or(|character| !is_js_word_character(character))
}

fn node_syntax_error(stderr: &str) -> String {
    for line in stderr.lines() {
        if line.starts_with("SyntaxError:") {
            return line.to_owned();
        }
    }
    stderr.trim().to_owned()
}

const NODE_PARSE_HARNESS: &str = r#"const vm = require("node:vm");
let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => { input += chunk });
process.stdin.on("end", () => {
  const request = JSON.parse(input);
  try {
    new vm.Script(request.body, { filename: request.filename, lineOffset: -1 });
  } catch (error) {
    console.log(String(error));
    process.exit(1);
  }
});
"#;

/// Validate JavaScript syntax by constructing the same parse-only `vm.Script`
/// as the TypeScript host. The one-line parser harness receives JSON on stdin
/// and never executes the workflow body.
pub fn assert_body_parses(body: &str, name: &str) -> Result<(), WorkflowError> {
    if has_meta_statement(body) {
        return Err(WorkflowError::new(
            "workflow meta rides the `meta` request field, not the script: remove the `export const meta = {...}` statement from the body",
            WorkflowErrorCode::ScriptParse,
        ));
    }
    let wrapped = format!("(async () => {{\n{body}\n}})()");
    let parser_input = serde_json::json!({
        "body": wrapped,
        "filename": format!("workflow:{name}"),
    })
    .to_string();
    let mut child = Command::new("node")
        .arg("-e")
        .arg(NODE_PARSE_HARNESS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            WorkflowError::with_cause(
                format!(
                    "workflow script does not parse: unable to launch the Node parser: {error}"
                ),
                WorkflowErrorCode::ScriptParse,
                error.to_string(),
            )
        })?;
    child
        .stdin
        .as_mut()
        .expect("parser stdin was piped")
        .write_all(parser_input.as_bytes())
        .map_err(|error| {
            WorkflowError::with_cause(
                format!("workflow script does not parse: unable to feed the Node parser: {error}"),
                WorkflowErrorCode::ScriptParse,
                error.to_string(),
            )
        })?;
    let output = child.wait_with_output().map_err(|error| {
        WorkflowError::with_cause(
            format!("workflow script does not parse: unable to await the Node parser: {error}"),
            WorkflowErrorCode::ScriptParse,
            error.to_string(),
        )
    })?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = if stdout.trim().is_empty() {
        node_syntax_error(&stderr)
    } else {
        stdout.trim().to_owned()
    };
    Err(WorkflowError::with_cause(
        format!("workflow script does not parse: {detail}"),
        WorkflowErrorCode::ScriptParse,
        detail.clone(),
    ))
}

/// Resolve one run's provider route before publishing work.
pub fn resolve_subagent_provider(
    configured: &str,
    override_provider: Option<&str>,
    has_provider: impl Fn(&str) -> bool,
) -> Result<String, WorkflowError> {
    let provider = override_provider.unwrap_or(configured);
    if provider.is_empty() || provider != provider.trim() {
        return Err(WorkflowError::new(
            "workflow subagentProvider must be a non-empty normalized string",
            WorkflowErrorCode::InvalidArgument,
        ));
    }
    if !has_provider(provider) {
        return Err(WorkflowError::new(
            format!("no subagent provider registered for \"{provider}\""),
            WorkflowErrorCode::AgentStart,
        ));
    }
    Ok(provider.to_owned())
}

/// Resolve one run's total-child cap against the engine deployment ceiling.
pub fn resolve_max_total_agents(
    requested: Option<f64>,
    ceiling: u64,
) -> Result<u64, WorkflowError> {
    let Some(requested) = requested else {
        return Ok(ceiling);
    };
    if !requested.is_finite()
        || requested.fract() != 0.0
        || requested < 1.0
        || requested > 9_007_199_254_740_991.0
    {
        return Err(WorkflowError::new(
            "workflow maxTotalAgents must be a positive safe integer",
            WorkflowErrorCode::InvalidArgument,
        ));
    }
    let requested = requested as u64;
    if requested > ceiling {
        return Err(WorkflowError::new(
            format!("workflow maxTotalAgents {requested} exceeds the engine ceiling {ceiling}"),
            WorkflowErrorCode::InvalidArgument,
        ));
    }
    Ok(requested)
}

/// Start request accepted by the PTC workflow engine.
pub struct WorkflowStartRequest {
    pub script: String,
    /// Raw meta data. It is validated and normalized before publication.
    pub meta: Value,
    pub parent: ParentAgent,
    pub args: Option<Value>,
    pub subagent_provider: Option<String>,
    /// JSON-number compatible because caller input can be fractional/NaN at
    /// a wire boundary even though the accepted domain is positive integers.
    pub max_total_agents: Option<f64>,
    pub signal: Option<CancellationToken>,
}

/// Sandbox policy resolver seam.
pub trait WorkflowSandboxPolicy: Send + Sync {
    fn resolve(&self, parent: &ParentAgent) -> SandboxExecutionPolicy;
}

/// Lifecycle event sink supplied by the workflow service integration.
pub trait WorkflowEventSink: Send + Sync {
    fn start(&self, info: &WorkflowRunInfo);
    fn phase(&self, info: &WorkflowRunInfo, title: &str);
    fn log(&self, info: &WorkflowRunInfo, message: &str);
    fn agent_start(&self, info: &WorkflowRunInfo, agent: &WorkflowAgentInfo);
    fn agent_end(&self, info: &WorkflowRunInfo, agent: &WorkflowAgentEndInfo);
    fn end(&self, info: &WorkflowRunInfo, result: &WorkflowResultInfo);
}

struct EngineObserver {
    info: WorkflowRunInfo,
    events: Arc<dyn WorkflowEventSink>,
}

impl ExecutionObserver for EngineObserver {
    fn phase(&self, title: &str) {
        self.events.phase(&self.info, title);
    }

    fn log(&self, message: &str) {
        self.events.log(&self.info, message);
    }

    fn agent_start(&self, info: &WorkflowAgentInfo) {
        self.events.agent_start(&self.info, info);
    }

    fn agent_end(&self, info: &WorkflowAgentEndInfo) {
        self.events.agent_end(&self.info, info);
    }
}

/// The PTC-backed workflow engine. Invalid requests return errors before a
/// run is published; every later failure resolves through the run result.
pub struct PtcWorkflowEngine {
    config: ResolvedConfig,
    subagents: Arc<dyn WorkflowSubagentRuntime>,
    runtime: Arc<dyn WorkflowPtcRuntime>,
    working_directory: Arc<dyn WorkflowWorkingDirectory>,
    sandbox_policy: Arc<dyn WorkflowSandboxPolicy>,
    events: Arc<dyn WorkflowEventSink>,
}

impl PtcWorkflowEngine {
    /// Service names the TypeScript plugin declares through `static inject`.
    pub const INJECT: [&'static str; 4] = [
        "subagents",
        "ptcRuntime",
        "sandboxPolicy",
        "workingDirectory",
    ];

    pub fn new(
        config: Config,
        subagents: Arc<dyn WorkflowSubagentRuntime>,
        runtime: Arc<dyn WorkflowPtcRuntime>,
        working_directory: Arc<dyn WorkflowWorkingDirectory>,
        sandbox_policy: Arc<dyn WorkflowSandboxPolicy>,
        events: Arc<dyn WorkflowEventSink>,
    ) -> Result<Self, String> {
        if runtime.language() != "typescript" {
            return Err("workflow-ptc requires the Node TypeScript PTC runtime".to_owned());
        }
        Ok(Self {
            config: config.resolve()?,
            subagents,
            runtime,
            working_directory,
            sandbox_policy,
            events,
        })
    }

    /// Validate and execute one workflow script.
    pub fn start(&self, request: WorkflowStartRequest) -> Result<PtcWorkflowRun, WorkflowError> {
        let meta = validate_meta(&request.meta)?;
        assert_body_parses(&request.script, &meta.name)?;
        let provider = resolve_subagent_provider(
            &self.config.provider,
            request.subagent_provider.as_deref(),
            |provider| self.subagents.has_provider(provider),
        )?;
        let max_total_agents =
            resolve_max_total_agents(request.max_total_agents, self.config.max_total_agents)?;
        let id = WorkflowRunId::new(Uuid::new_v4().to_string());
        let info = WorkflowRunInfo {
            id: id.clone(),
            meta: meta.clone(),
        };
        let cores = std::thread::available_parallelism()
            .map(|count| count.get() as u64)
            .unwrap_or(1);
        let auto_concurrency = cores.saturating_sub(2).max(1).min(16);
        let limits = WorkerLimits {
            max_concurrent_agents: if self.config.max_concurrent_agents == 0 {
                auto_concurrency
            } else {
                self.config.max_concurrent_agents
            },
            max_total_agents,
            max_items_per_call: self.config.max_items_per_call,
            sync_timeout_ms: self.config.sync_timeout_ms,
        };
        let init = WorkerInit {
            meta: meta.clone(),
            body: request.script,
            args: request.args,
            limits,
        };
        let observer: Arc<dyn ExecutionObserver> = Arc::new(EngineObserver {
            info: info.clone(),
            events: Arc::clone(&self.events),
        });
        // Constructing the run creates its working-directory and cancellation
        // promises synchronously, while the gate reproduces JavaScript's
        // microtask ordering: `workflow/start` is emitted before the first
        // execution continuation can publish progress.
        let (run, start_gate) = PtcWorkflowRun::new_gated(
            Arc::clone(&self.subagents),
            Arc::clone(&self.runtime),
            Arc::clone(&self.working_directory),
            id,
            meta,
            request.parent.clone(),
            init,
            provider,
            self.sandbox_policy.resolve(&request.parent),
            observer,
            request.signal,
        );
        self.events.start(&info);
        start_gate.open();
        let event_run = run.clone();
        let event_info = info.clone();
        let events = Arc::clone(&self.events);
        tokio::spawn(async move {
            let settled: WorkflowResult = event_run.result().await;
            events.end(&event_info, &WorkflowResultInfo::from(&settled));
        });
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Config, assert_body_parses, has_meta_statement, resolve_max_total_agents,
        resolve_subagent_provider,
    };
    use crate::units::u038c::types::WorkflowErrorCode;

    #[test]
    fn detects_meta_statement_only_at_start() {
        assert!(has_meta_statement("  export const meta = {}"));
        assert!(has_meta_statement("\n\texport  const\tmeta\n= {}"));
        assert!(!has_meta_statement("return 'export const meta'"));
        assert!(!has_meta_statement("export const metadata = {}"));
    }

    #[test]
    fn meta_statement_is_script_parse_error() {
        let error = assert_body_parses("export const meta = {}", "x").expect_err("meta rejects");
        assert_eq!(error.code, WorkflowErrorCode::ScriptParse);
        assert!(
            error
                .message
                .contains("workflow meta rides the `meta` request field")
        );
    }

    #[test]
    fn invalid_javascript_is_script_parse_error() {
        let error = assert_body_parses("return (((", "x").expect_err("syntax rejects");
        assert_eq!(error.code, WorkflowErrorCode::ScriptParse);
        assert!(error.message.contains("workflow script does not parse"));
    }

    #[test]
    fn valid_javascript_parses() {
        assert_body_parses("const value = 1; return value", "x").expect("valid script");
    }

    #[test]
    fn provider_resolution_is_exact() {
        let error = resolve_subagent_provider("spawn", Some("missing"), |_| false)
            .expect_err("missing provider");
        assert_eq!(
            error.message,
            "no subagent provider registered for \"missing\""
        );
        assert_eq!(
            resolve_subagent_provider("spawn", None, |provider| provider == "spawn")
                .expect("provider"),
            "spawn"
        );
    }

    #[test]
    fn total_agent_cap_resolution() {
        assert_eq!(resolve_max_total_agents(None, 2).expect("default"), 2);
        assert_eq!(resolve_max_total_agents(Some(1.0), 2).expect("valid"), 1);
        assert!(
            resolve_max_total_agents(Some(0.0), 2)
                .expect_err("zero")
                .message
                .contains("positive safe integer")
        );
        assert_eq!(
            resolve_max_total_agents(Some(3.0), 2)
                .expect_err("ceiling")
                .message,
            "workflow maxTotalAgents 3 exceeds the engine ceiling 2"
        );
    }

    #[test]
    fn config_defaults_match_source() {
        let config = Config::default().resolve().expect("config");
        assert_eq!(config.provider, "spawn");
        assert_eq!(config.max_concurrent_agents, 0);
        assert_eq!(config.max_total_agents, 1000);
        assert_eq!(config.max_items_per_call, 4096);
        assert_eq!(config.sync_timeout_ms, 5000);
    }
}
