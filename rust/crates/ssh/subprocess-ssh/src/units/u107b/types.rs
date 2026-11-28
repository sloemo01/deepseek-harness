use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fmt, io};

use super::signal::AbortSignal;

/// Machine-routable failure at the SSH subprocess boundary.
///
/// `errors` is populated for AggregateError-shaped cleanup failures. `code`
/// preserves the remote operation's stable machine code when the helper sent
/// one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    pub code: Option<String>,
    pub errors: Vec<Error>,
    pub remote_cleanup_unknown: bool,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            errors: Vec::new(),
            remote_cleanup_unknown: false,
        }
    }

    pub fn operation(message: impl Into<String>, code: Option<String>) -> Self {
        Self {
            code,
            ..Self::new(message)
        }
    }

    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(message)
    }

    pub fn cancelled(reason: impl Into<String>) -> Self {
        Self::new(reason)
    }

    pub fn executable_not_found(message: impl Into<String>) -> Self {
        Self::operation(message, Some("SUBPROCESS_EXECUTABLE_NOT_FOUND".to_owned()))
    }

    pub fn aggregate(message: impl Into<String>, errors: Vec<Error>) -> Self {
        Self {
            errors,
            ..Self::new(message)
        }
    }

    pub fn remote_cleanup(allocation: Error, cleanup: Error) -> Self {
        Self {
            remote_cleanup_unknown: true,
            ..Self::aggregate(
                "SSH terminal allocation failed and remote cleanup is unknown",
                vec![allocation, cleanup],
            )
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::protocol(format!("invalid SSH helper response: {error}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubprocessStdinMode {
    Ignore,
    Pipe,
    Data(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessCollect {
    pub max_bytes: u64,
    pub spill_max_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubprocessOutputMode {
    Pipe,
    Inherit,
    Collect(SubprocessCollect),
}

impl SubprocessOutputMode {
    pub fn collect(&self) -> Option<&SubprocessCollect> {
        match self {
            Self::Collect(collect) => Some(collect),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessStdio {
    pub stdin: SubprocessStdinMode,
    pub stdout: SubprocessOutputMode,
    pub stderr: SubprocessOutputMode,
    pub control: bool,
}

#[derive(Debug, Clone)]
pub struct SubprocessSpawnSpec {
    pub argv: Vec<String>,
    pub cwd: String,
    pub stdio: SubprocessStdio,
    pub grace_ms: u64,
    pub signal: Option<AbortSignal>,
    /// `None` values are explicit environment tombstones, encoded as null.
    pub env: Option<BTreeMap<String, Option<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessOutcome {
    pub exit_code: Option<i32>,
    /// Signal spelling as reported by the remote platform (`SIGTERM`, etc.).
    /// The helper schema admits every string; consumers may recognize only
    /// the platform's Node.js signal vocabulary.
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessOutputRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessTerminalEnvironment {
    pub platform: TerminalPlatform,
    pub default_shell: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalPlatform {
    Posix,
    Windows,
}

#[derive(Debug, Clone)]
pub struct SubprocessTerminalSpawnSpec {
    pub argv: Vec<String>,
    pub cwd: String,
    pub env: Option<BTreeMap<String, Option<String>>>,
    pub rows: u32,
    pub cols: u32,
    pub terminal_type: String,
    pub shell_activity: Option<bool>,
    pub grace_ms: u64,
    pub signal: Option<AbortSignal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubprocessTerminalSignal {
    Sigint,
    Sigterm,
    Sigkill,
    Sigtstp,
    Sighup,
}

impl SubprocessTerminalSignal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sigint => "SIGINT",
            Self::Sigterm => "SIGTERM",
            Self::Sigkill => "SIGKILL",
            Self::Sigtstp => "SIGTSTP",
            Self::Sighup => "SIGHUP",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessTerminalForeground {
    pub process_group_id: u32,
    pub input_waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessTerminalActivity {
    pub state: TerminalActivityState,
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalActivityState {
    Idle,
    Busy,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEndpoint {
    pub path: String,
    pub capability: String,
}

impl StreamEndpoint {
    fn validate(self) -> Result<Self> {
        validate_remote_path(&self.path)?;
        if self.capability.len() != 64
            || !self
                .capability
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        {
            return Err(Error::protocol(
                "invalid SSH stream endpoint capability: expected 64 lowercase hex digits",
            ));
        }
        Ok(self)
    }
}

fn parse_stream_endpoint(value: &Value) -> Result<StreamEndpoint> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid SSH stream endpoint: expected an object"))?;
    reject_unknown(object, &["path", "capability"], "SSH stream endpoint")?;
    let path = object
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::protocol("invalid SSH stream endpoint: path must be a string"))?;
    let capability = object
        .get("capability")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error::protocol("invalid SSH stream endpoint: capability must be a string")
        })?;
    StreamEndpoint {
        path: path.to_owned(),
        capability: capability.to_owned(),
    }
    .validate()
}

pub fn validate_remote_path(path: &str) -> Result<()> {
    if path.is_empty() || !path.starts_with('/') || path.contains('\0') {
        return Err(Error::protocol(
            "expected an absolute POSIX path without NUL",
        ));
    }
    Ok(())
}

fn validate_process_id(id: &str) -> Result<()> {
    dsh_prelude::uuid::Uuid::parse_str(id)
        .map(|_| ())
        .map_err(|_| Error::protocol("invalid SSH process id: expected a UUID"))
}

#[derive(Debug, Clone)]
pub struct PreparedProcess {
    pub id: String,
    pub streams: BTreeMap<StreamName, StreamEndpoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamName {
    Stdin,
    Stdout,
    Stderr,
    Control,
    Terminal,
}

impl StreamName {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "stdin" => Ok(Self::Stdin),
            "stdout" => Ok(Self::Stdout),
            "stderr" => Ok(Self::Stderr),
            "control" => Ok(Self::Control),
            "terminal" => Ok(Self::Terminal),
            _ => Err(Error::protocol(format!(
                "invalid SSH process stream name {value:?}"
            ))),
        }
    }
}

pub fn parse_prepared(value: Value) -> Result<PreparedProcess> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid prepared process response: expected an object"))?;
    reject_unknown(object, &["id", "streams"], "prepared process")?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::protocol("invalid prepared process response: id must be a string"))?;
    validate_process_id(id)?;
    let streams_value = object
        .get("streams")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            Error::protocol("invalid prepared process response: streams must be an object")
        })?;
    let mut streams = BTreeMap::new();
    for (name, endpoint) in streams_value {
        let name = StreamName::parse(name)?;
        streams.insert(name, parse_stream_endpoint(endpoint)?);
    }
    Ok(PreparedProcess {
        id: id.to_owned(),
        streams,
    })
}

fn reject_unknown(object: &Map<String, Value>, allowed: &[&str], label: &str) -> Result<()> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(Error::protocol(format!(
                "invalid {label} response: unexpected field {key:?}"
            )));
        }
    }
    Ok(())
}

pub fn parse_null(value: Value, operation: &str) -> Result<()> {
    if value.is_null() {
        Ok(())
    } else {
        Err(Error::protocol(format!(
            "invalid {operation} response: expected null"
        )))
    }
}

pub fn parse_empty_object(value: Value, operation: &str) -> Result<()> {
    let object = value.as_object().ok_or_else(|| {
        Error::protocol(format!("invalid {operation} response: expected an object"))
    })?;
    if object.is_empty() {
        Ok(())
    } else {
        Err(Error::protocol(format!(
            "invalid {operation} response: unexpected fields"
        )))
    }
}

pub fn parse_remote_path(value: Value, operation: &str) -> Result<String> {
    let path = value.as_str().ok_or_else(|| {
        Error::protocol(format!(
            "invalid {operation} response: expected a remote path"
        ))
    })?;
    validate_remote_path(path)?;
    Ok(path.to_owned())
}

#[derive(Debug, Clone)]
pub struct OutputSnapshot {
    pub tail_base64: String,
    pub total_bytes: u64,
}

impl OutputSnapshot {
    pub fn parse(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| Error::protocol("invalid output snapshot: expected an object"))?;
        reject_unknown(object, &["tail", "totalBytes"], "output snapshot")?;
        let tail_base64 = object
            .get("tail")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::protocol("invalid output snapshot: tail must be base64 text"))?
            .to_owned();
        let total_bytes = object
            .get("totalBytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                Error::protocol("invalid output snapshot: totalBytes must be a nonnegative integer")
            })?;
        Ok(Self {
            tail_base64,
            total_bytes,
        })
    }
}

#[derive(Debug, Clone)]
pub struct DoneResult {
    pub outcome: SubprocessOutcome,
    pub spills: BTreeMap<StreamName, String>,
    pub collected: BTreeMap<StreamName, OutputSnapshot>,
}

fn parse_signal(value: Option<&Value>) -> Result<Option<String>> {
    match value {
        None => Err(Error::protocol("invalid process outcome: missing signal")),
        Some(Value::Null) => Ok(None),
        Some(Value::String(signal)) => Ok(Some(signal.clone())),
        Some(_) => Err(Error::protocol(
            "invalid process outcome: signal must be a string or null",
        )),
    }
}

fn parse_outcome(value: &Value) -> Result<SubprocessOutcome> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid process outcome: expected an object"))?;
    reject_unknown(object, &["exitCode", "signal"], "process outcome")?;
    let exit_code = match object.get("exitCode") {
        Some(Value::Null) => None,
        Some(Value::Number(number)) => {
            let code = number.as_i64().ok_or_else(|| {
                Error::protocol("invalid process outcome: exitCode must be an integer or null")
            })?;
            Some(i32::try_from(code).map_err(|_| {
                Error::protocol("invalid process outcome: exitCode is outside the integer range")
            })?)
        }
        _ => {
            return Err(Error::protocol(
                "invalid process outcome: exitCode must be an integer or null",
            ));
        }
    };
    Ok(SubprocessOutcome {
        exit_code,
        signal: parse_signal(object.get("signal"))?,
    })
}

pub fn parse_done(value: Value) -> Result<DoneResult> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid done response: expected an object"))?;
    reject_unknown(object, &["outcome", "spills", "collected"], "done")?;
    let outcome = parse_outcome(
        object
            .get("outcome")
            .ok_or_else(|| Error::protocol("invalid done response: missing outcome"))?,
    )?;
    let spills_object = object
        .get("spills")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::protocol("invalid done response: spills must be an object"))?;
    reject_unknown(spills_object, &["stdout", "stderr"], "done spills")?;
    let mut spills = BTreeMap::new();
    for (key, stream) in [
        ("stdout", StreamName::Stdout),
        ("stderr", StreamName::Stderr),
    ] {
        if let Some(value) = spills_object.get(key) {
            let path = value.as_str().ok_or_else(|| {
                Error::protocol("invalid done response: spill entries must be paths")
            })?;
            validate_remote_path(path)?;
            spills.insert(stream, path.to_owned());
        }
    }
    let collected_object = object
        .get("collected")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::protocol("invalid done response: collected must be an object"))?;
    reject_unknown(
        collected_object,
        &["stdout", "stderr"],
        "done collected output",
    )?;
    let mut collected = BTreeMap::new();
    for (key, stream) in [
        ("stdout", StreamName::Stdout),
        ("stderr", StreamName::Stderr),
    ] {
        if let Some(value) = collected_object.get(key) {
            collected.insert(stream, OutputSnapshot::parse(value)?);
        }
    }
    Ok(DoneResult {
        outcome,
        spills,
        collected,
    })
}

pub fn parse_terminal_environment(value: Value) -> Result<SubprocessTerminalEnvironment> {
    let object = value.as_object().ok_or_else(|| {
        Error::protocol("invalid terminal environment response: expected an object")
    })?;
    reject_unknown(
        object,
        &["platform", "defaultShell"],
        "terminal environment",
    )?;
    let platform = match object.get("platform").and_then(Value::as_str) {
        Some("posix") => TerminalPlatform::Posix,
        Some("windows") => TerminalPlatform::Windows,
        _ => {
            return Err(Error::protocol(
                "invalid terminal environment response: platform must be posix or windows",
            ));
        }
    };
    let default_shell = match object.get("defaultShell") {
        None => None,
        Some(Value::String(shell)) => Some(shell.clone()),
        _ => {
            return Err(Error::protocol(
                "invalid terminal environment response: defaultShell must be a string",
            ));
        }
    };
    Ok(SubprocessTerminalEnvironment {
        platform,
        default_shell,
    })
}

pub fn parse_terminal_start(value: Value) -> Result<u32> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid terminal start response: expected an object"))?;
    reject_unknown(object, &["pid"], "terminal start")?;
    let pid = object.get("pid").and_then(Value::as_u64).ok_or_else(|| {
        Error::protocol("invalid terminal start response: pid must be a positive integer")
    })?;
    u32::try_from(pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| {
            Error::protocol("invalid terminal start response: pid must be a positive integer")
        })
}

pub fn parse_foreground(value: Value) -> Result<Option<SubprocessTerminalForeground>> {
    if value.is_null() {
        return Ok(None);
    }
    let object = value.as_object().ok_or_else(|| {
        Error::protocol("invalid foreground response: expected null or an object")
    })?;
    reject_unknown(object, &["processGroupId", "inputWaiting"], "foreground")?;
    let process_group_id = object
        .get("processGroupId")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            Error::protocol(
                "invalid foreground response: processGroupId must be a positive integer",
            )
        })?;
    let input_waiting = object
        .get("inputWaiting")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            Error::protocol("invalid foreground response: inputWaiting must be boolean")
        })?;
    Ok(Some(SubprocessTerminalForeground {
        process_group_id,
        input_waiting,
    }))
}

pub fn parse_terminal_activity(value: Value) -> Result<SubprocessTerminalActivity> {
    let object = value
        .as_object()
        .ok_or_else(|| Error::protocol("invalid terminal activity response: expected an object"))?;
    reject_unknown(object, &["state", "revision"], "terminal activity")?;
    let state = match object.get("state").and_then(Value::as_str) {
        Some("idle") => TerminalActivityState::Idle,
        Some("busy") => TerminalActivityState::Busy,
        Some("unknown") => TerminalActivityState::Unknown,
        _ => {
            return Err(Error::protocol(
                "invalid terminal activity response: state must be idle, busy, or unknown",
            ));
        }
    };
    let revision = object
        .get("revision")
        .and_then(Value::as_u64)
        .filter(|value| *value <= 9_007_199_254_740_991)
        .ok_or_else(|| {
            Error::protocol(
                "invalid terminal activity response: revision must be a safe nonnegative integer",
            )
        })?;
    Ok(SubprocessTerminalActivity { state, revision })
}

pub fn parse_positive_u32(value: Value, operation: &str) -> Result<u32> {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            Error::protocol(format!(
                "invalid {operation} response: expected a positive integer"
            ))
        })
}

pub fn environment_json(env: &BTreeMap<String, Option<String>>) -> Value {
    Value::Object(
        env.iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    value.as_ref().map_or(Value::Null, |value| json!(value)),
                )
            })
            .collect(),
    )
}

pub fn output_snapshot_frame_limit(max_bytes: u64) -> u64 {
    (64 * 1024 * 1024).min(max_bytes.saturating_mul(2).saturating_add(1024))
}

pub fn ordinary_prepare_payload(spec: &SubprocessSpawnSpec) -> Value {
    let mut stdio = Map::new();
    stdio.insert(
        "stdin".to_owned(),
        match &spec.stdio.stdin {
            SubprocessStdinMode::Ignore => json!("ignore"),
            SubprocessStdinMode::Pipe => json!("pipe"),
            SubprocessStdinMode::Data(data) => json!({"data": data}),
        },
    );
    for (name, mode) in [
        ("stdout", &spec.stdio.stdout),
        ("stderr", &spec.stdio.stderr),
    ] {
        stdio.insert(
            name.to_owned(),
            match mode {
                SubprocessOutputMode::Pipe => json!("pipe"),
                SubprocessOutputMode::Inherit => json!("inherit"),
                SubprocessOutputMode::Collect(collect) => {
                    let mut value = json!({"maxBytes": collect.max_bytes});
                    if let Some(spill) = collect.spill_max_bytes {
                        value["spill"] = json!({"maxBytes": spill});
                    }
                    value
                }
            },
        );
    }
    if spec.stdio.control {
        stdio.insert("control".to_owned(), json!("pipe"));
    }
    let mut payload = json!({
        "argv": spec.argv,
        "cwd": spec.cwd,
        "stdio": Value::Object(stdio),
        "graceMs": spec.grace_ms,
    });
    if let Some(env) = &spec.env {
        payload["env"] = environment_json(env);
    }
    payload
}

pub fn terminal_prepare_payload(spec: &SubprocessTerminalSpawnSpec) -> Value {
    let mut terminal = json!({
        "rows": spec.rows,
        "cols": spec.cols,
        "terminalType": spec.terminal_type,
    });
    if let Some(shell_activity) = spec.shell_activity {
        terminal["shellActivity"] = json!(shell_activity);
    }
    let mut payload = json!({
        "argv": spec.argv,
        "cwd": spec.cwd,
        "graceMs": spec.grace_ms,
        "terminal": terminal,
    });
    if let Some(env) = &spec.env {
        payload["env"] = environment_json(env);
    }
    payload
}
