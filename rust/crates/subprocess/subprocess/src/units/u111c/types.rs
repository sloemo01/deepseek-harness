//! Vocabulary of the subprocess service definition.
//!
//! This is the Rust port of `packages/subprocess/subprocess/src/types.ts`.
//! Byte-stream plumbing is represented by Tokio stream trait objects, while
//! the data facts keep the oracle's camelCase serialization names.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use dsh_prelude::{anyhow, async_trait};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

use super::control::ControlDuplex;

/// Error returned when constructing a harness environment key outside the `DSH_` namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidDshEnvironmentKey {
    key: String,
}

impl InvalidDshEnvironmentKey {
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl fmt::Display for InvalidDshEnvironmentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "environment key {:?} is outside the DSH_ namespace",
            self.key
        )
    }
}

impl Error for InvalidDshEnvironmentKey {}

/// One environment key inside the managed `DSH_` namespace.
///
/// TypeScript expresses this constraint as the template literal
/// `` `DSH_${string}` ``; Rust represents it as a validated newtype.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DshEnvironmentKey(String);

impl DshEnvironmentKey {
    pub fn new(key: impl Into<String>) -> Result<Self, InvalidDshEnvironmentKey> {
        let key = key.into();
        if is_dsh_environment_key(&key) {
            Ok(Self(key))
        } else {
            Err(InvalidDshEnvironmentKey { key })
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DshEnvironmentKey {
    type Error = InvalidDshEnvironmentKey;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        Self::new(key)
    }
}

impl fmt::Display for DshEnvironmentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for DshEnvironmentKey {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Serialize for DshEnvironmentKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for DshEnvironmentKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

/// Trusted DeepSeek Harness variables for one child-process execution.
pub type DshEnvironment = BTreeMap<DshEnvironmentKey, String>;

/// Whether a key belongs to the reserved harness child-environment namespace.
pub fn is_dsh_environment_key(key: &str) -> bool {
    key.starts_with(super::DSH_ENV_PREFIX)
}

/// One captured stream: the (possibly truncated) text plus recovery info.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectedOutput {
    /// Collected text — the TAIL of the stream when truncated.
    pub text: String,
    /// True when bytes were dropped from `text`.
    pub truncated: bool,
    /// Path to a file holding the COMPLETE stream, when truncated and available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

/// Full-stream spill file policy for one collected stream.
///
/// This is the named Rust representation of the oracle's inline
/// `spill?: { maxBytes: number }` object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessSpill {
    /// Whole-stream byte cap; a larger stream discards its now-incomplete spill.
    pub max_bytes: f64,
}

/// Bounded in-memory collection for one output stream.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessCollect {
    /// In-memory cap in bytes; overflow keeps the TAIL.
    pub max_bytes: f64,
    /// Full-stream spill file; absent disables spilling entirely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spill: Option<SubprocessSpill>,
}

/// stdin disposition: ignored, exposed as a pipe, or written then closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubprocessStdinMode {
    Ignore,
    Pipe,
    Data(String),
}

impl Serialize for SubprocessStdinMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Ignore => serializer.serialize_str("ignore"),
            Self::Pipe => serializer.serialize_str("pipe"),
            Self::Data(data) => {
                use serde::ser::SerializeMap;
                let mut object = serializer.serialize_map(Some(1))?;
                object.serialize_entry("data", data)?;
                object.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for SubprocessStdinMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Value::deserialize(deserializer)? {
            Value::String(value) if value == "ignore" => Ok(Self::Ignore),
            Value::String(value) if value == "pipe" => Ok(Self::Pipe),
            Value::Object(mut object) if object.len() == 1 => {
                let Some(Value::String(data)) = object.remove("data") else {
                    return Err(de::Error::custom("expected object { data: string }"));
                };
                Ok(Self::Data(data))
            }
            _ => Err(de::Error::custom(
                "expected 'ignore', 'pipe', or object { data: string }",
            )),
        }
    }
}

/// stdout/stderr disposition.
#[derive(Clone, Debug, PartialEq)]
pub enum SubprocessOutputMode {
    Pipe,
    Inherit,
    Collect(SubprocessCollect),
}

impl Serialize for SubprocessOutputMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Pipe => serializer.serialize_str("pipe"),
            Self::Inherit => serializer.serialize_str("inherit"),
            Self::Collect(collect) => collect.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SubprocessOutputMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Value::deserialize(deserializer)? {
            Value::String(value) if value == "pipe" => Ok(Self::Pipe),
            Value::String(value) if value == "inherit" => Ok(Self::Inherit),
            value @ Value::Object(_) => SubprocessCollect::deserialize(value)
                .map(Self::Collect)
                .map_err(de::Error::custom),
            _ => Err(de::Error::custom(
                "expected 'pipe', 'inherit', or a collect object",
            )),
        }
    }
}

/// The only optional control-channel request spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubprocessControlMode {
    Pipe,
}

impl Serialize for SubprocessControlMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str("pipe")
    }
}

impl<'de> Deserialize<'de> for SubprocessControlMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        if value == "pipe" {
            Ok(Self::Pipe)
        } else {
            Err(de::Error::custom("expected 'pipe'"))
        }
    }
}

/// Per-stream stdio dispositions, all explicit — this seam applies no defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessStdio {
    pub stdin: SubprocessStdinMode,
    pub stdout: SubprocessOutputMode,
    pub stderr: SubprocessOutputMode,
    /// Request a separate byte-mode duplex channel; omission creates none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<SubprocessControlMode>,
}

/// A fully-specified spawn request. This seam applies no defaults.
#[derive(Clone, Debug)]
pub struct SubprocessSpawnSpec {
    /// Executable and arguments; `argv[0]` is the program. Never shell-interpreted here.
    pub argv: Vec<String>,
    /// Working directory for the child.
    pub cwd: String,
    /// Per-stream stdio dispositions.
    pub stdio: SubprocessStdio,
    /// Positive finite grace period in milliseconds, no greater than the platform timer cap.
    pub grace_ms: f64,
    /// Cancellation that starts provider termination escalation when it fires.
    pub signal: Option<CancellationToken>,
    /// Explicit environment entries over the scrubbed parent base; `None` is a tombstone.
    pub env: Option<BTreeMap<String, Option<String>>>,
}

/// Exit facts of one closed process — Node's `close`-event vocabulary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessOutcome {
    /// Exit code; null when the process died from a signal.
    pub exit_code: Option<f64>,
    /// Terminating signal name; null on normal exit.
    pub signal: Option<String>,
}

/// One incremental output read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessOutputRead {
    /// Stream text from the requested offset (the whole retained tail when lossy).
    pub text: String,
    /// Whole-stream offset to resume from on the next read.
    pub next_offset: f64,
    /// True when the requested offset slid out of the in-memory tail window.
    pub lossy: bool,
    /// Path to the full-stream spill file, when one was created and remains intact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

/// Cursor-free incremental access to one collected output stream.
pub trait SubprocessOutputReader: Send + Sync {
    /// Read everything captured since `from_byte`.
    fn read_from(&self, from_byte: f64) -> SubprocessOutputRead;
}

/// Offset-based readers for the streams spawned in collect mode.
#[derive(Clone, Default)]
pub struct SubprocessCollectedOutputs {
    /// Present iff stdout is a collect mode.
    pub stdout: Option<Arc<dyn SubprocessOutputReader>>,
    /// Present iff stderr is a collect mode.
    pub stderr: Option<Arc<dyn SubprocessOutputReader>>,
}

/// Async writable byte stream handed to the caller.
pub type SubprocessWritable = Box<dyn AsyncWrite + Unpin + Send>;
/// Async readable byte stream handed to the caller.
pub type SubprocessReadable = Box<dyn AsyncRead + Unpin + Send>;

/// Shared result type for fallible provider operations.
pub type SubprocessResult<T> = Result<T, anyhow::Error>;

/// A live subprocess and its provider-managed process range.
#[async_trait]
pub trait SubprocessHandle: Send + Sync {
    /// Take the child's stdin, present iff spawned with `stdin: 'pipe'`.
    ///
    /// Node stream properties are shared references. Rust instead transfers
    /// the caller-owned endpoint exactly once; later calls return `None`.
    fn take_stdin(&self) -> Option<SubprocessWritable>;
    /// Take the child's raw stdout, present iff spawned with `stdout: 'pipe'`.
    /// Ownership transfers exactly once, as in [`Self::take_stdin`].
    fn take_stdout(&self) -> Option<SubprocessReadable>;
    /// Take the child's raw stderr, present iff spawned with `stderr: 'pipe'`.
    /// Ownership transfers exactly once, as in [`Self::take_stdin`].
    fn take_stderr(&self) -> Option<SubprocessReadable>;
    /// Take the separate caller-owned byte channel when requested.
    /// Ownership transfers exactly once, as in [`Self::take_stdin`].
    fn take_control(&self) -> Option<ControlDuplex>;
    /// Offset-based readers for collect-mode streams (also readable after exit).
    fn collected(&self) -> SubprocessCollectedOutputs;
    /// Resolves with spawned-command exit facts; fails for spawn or provider failures.
    async fn done(&self) -> SubprocessResult<SubprocessOutcome>;
    /// Begin the provider's termination procedure on the managed range. Idempotent.
    fn terminate(&self);
    /// Wait until the same managed range is empty, or until `signal` fires first.
    async fn wait_for_exit(&self, signal: Option<CancellationToken>) -> SubprocessResult<bool>;
}

/// Signals supported by the terminal-process primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubprocessTerminalSignal {
    #[serde(rename = "SIGINT")]
    Sigint,
    #[serde(rename = "SIGTERM")]
    Sigterm,
    #[serde(rename = "SIGKILL")]
    Sigkill,
    #[serde(rename = "SIGTSTP")]
    Sigtstp,
    #[serde(rename = "SIGHUP")]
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

/// Operating-system family that interprets executable paths and shell arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubprocessTerminalPlatform {
    #[serde(rename = "posix")]
    Posix,
    #[serde(rename = "windows")]
    Windows,
}

/// Shell-selection facts from the subprocess provider's execution environment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessTerminalEnvironment {
    pub platform: SubprocessTerminalPlatform,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_shell: Option<String>,
}

/// A fully specified terminal-process spawn.
#[derive(Clone, Debug)]
pub struct SubprocessTerminalSpawnSpec {
    /// Executable and arguments; `argv[0]` is the program.
    pub argv: Vec<String>,
    /// Working directory in this subprocess provider's execution world.
    pub cwd: String,
    /// Explicit environment layered after the provider's ambient scrub.
    pub env: Option<BTreeMap<String, String>>,
    /// Initial terminal row count.
    pub rows: f64,
    /// Initial terminal column count.
    pub cols: f64,
    /// Terminal emulation advertised to the child through TERM.
    pub terminal_type: String,
    /// Request supported interactive-shell lifecycle observation.
    pub shell_activity: Option<bool>,
    /// TERM-to-KILL cleanup grace for the complete terminal session.
    pub grace_ms: f64,
    /// Cancellation of terminal allocation; a published handle owns its later lifetime.
    pub signal: Option<CancellationToken>,
}

/// Current foreground process-group facts for one terminal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessTerminalForeground {
    /// Foreground process-group id published by the terminal driver.
    pub process_group_id: f64,
    /// Whether the provider can currently prove that group is waiting on terminal input.
    pub input_waiting: bool,
}

/// Provider observation of shell lifecycle and surviving owned jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubprocessTerminalActivityState {
    #[serde(rename = "idle")]
    Idle,
    #[serde(rename = "busy")]
    Busy,
    #[serde(rename = "unknown")]
    Unknown,
}

/// Provider observation of shell lifecycle and surviving owned jobs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubprocessTerminalActivity {
    pub state: SubprocessTerminalActivityState,
    /// Changes with input, shell transitions, and changed process observations.
    pub revision: f64,
}

/// One live terminal process and its owned OS session.
#[async_trait]
pub trait SubprocessTerminalHandle: Send + Sync {
    /// Top-level terminal process id.
    fn pid(&self) -> f64;
    /// Take the UTF-8 terminal output byte stream in delivery order.
    ///
    /// Ownership transfers exactly once, matching the ownership adaptation of
    /// ordinary piped subprocess streams.
    fn take_output(&self) -> SubprocessReadable;
    /// Resolves when the top-level process exits.
    async fn done(&self) -> SubprocessResult<SubprocessOutcome>;
    /// Write text to the terminal input without implicit newline conversion.
    async fn write(&self, data: &str) -> SubprocessResult<()>;
    /// Change terminal dimensions and notify the foreground application.
    async fn resize(&self, cols: f64, rows: f64) -> SubprocessResult<()>;
    /// Inspect the current foreground process group.
    async fn inspect_foreground(&self) -> SubprocessResult<Option<SubprocessTerminalForeground>>;
    /// Observe command activity without interpreting output.
    async fn inspect_activity(&self) -> SubprocessResult<SubprocessTerminalActivity>;
    /// Deliver a signal to the current foreground process group.
    async fn signal_foreground(&self, signal: SubprocessTerminalSignal) -> SubprocessResult<f64>;
    /// Idempotently terminate every observable terminal-session member and await quiescence.
    async fn terminate(&self) -> SubprocessResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_unions_use_the_exact_typescript_json_spellings() {
        assert_eq!(
            serde_json::to_value(SubprocessStdinMode::Ignore).unwrap(),
            Value::String("ignore".into())
        );
        assert_eq!(
            serde_json::to_value(SubprocessStdinMode::Data("abc".into())).unwrap(),
            serde_json::json!({ "data": "abc" })
        );
        assert_eq!(
            serde_json::to_value(SubprocessOutputMode::Pipe).unwrap(),
            Value::String("pipe".into())
        );
        let collect = SubprocessOutputMode::Collect(SubprocessCollect {
            max_bytes: 10.0,
            spill: Some(SubprocessSpill { max_bytes: 20.0 }),
        });
        let encoded = serde_json::to_value(&collect).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({ "maxBytes": 10.0, "spill": { "maxBytes": 20.0 } })
        );
        assert_eq!(
            serde_json::from_value::<SubprocessOutputMode>(encoded).unwrap(),
            collect
        );
    }

    #[test]
    fn dsh_environment_keys_are_validated_and_serialize_as_plain_strings() {
        let key = DshEnvironmentKey::new("DSH_TOOL").unwrap();
        assert_eq!(key.as_str(), "DSH_TOOL");
        assert_eq!(
            serde_json::to_value(&key).unwrap(),
            Value::String("DSH_TOOL".into())
        );
        assert!(DshEnvironmentKey::new("PATH").is_err());
        assert!(serde_json::from_value::<DshEnvironmentKey>(Value::String("PATH".into())).is_err());
    }

    #[test]
    fn terminal_wire_facts_use_camel_case_and_exact_signal_names() {
        assert_eq!(
            serde_json::to_value(SubprocessTerminalSignal::Sigtstp).unwrap(),
            Value::String("SIGTSTP".into())
        );
        let foreground = SubprocessTerminalForeground {
            process_group_id: 42.0,
            input_waiting: true,
        };
        assert_eq!(
            serde_json::to_value(foreground).unwrap(),
            serde_json::json!({ "processGroupId": 42.0, "inputWaiting": true })
        );
    }
}
