//! Wire-compatible terminal identities, metadata, control input, and screen-stream frames.
//!
//! The TypeScript package brands terminal and session identities. Rust keeps them as owned strings at this
//! package boundary; construction and remote ingress validation enforce the same `\w|-` identity contract.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};

/// A terminal identity scoped to one Session and one Host lifetime.
pub type WebTerminalId = String;
/// Opaque session identity used by the owning Session.
pub type SessionId = String;

/// Carrier capacity for complete encoded uplink frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RemoteUplinkWindow {
    pub max_bytes: usize,
    pub frame_overhead_bytes: usize,
}

/// Acknowledges one physical window hold without taking screen or input control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type")]
pub enum TerminalRetentionFrame {
    #[serde(rename = "retained")]
    Retained,
}

/// An executable shell verified in the subprocess provider's execution environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct TerminalShell {
    pub path: String,
    pub args: Vec<String>,
    pub name: String,
}

/// Current Session directory and terminal limits; retained terminals keep their own process directories.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalEnvironment {
    /// Logged current directory, read without filesystem validation.
    pub cwd: String,
    pub max_input_bytes: usize,
    /// Maximum complete encoded Client input bytes retained until acknowledgement.
    pub max_buffered_bytes: usize,
    pub max_cols: usize,
    pub max_rows: usize,
    pub scrollback: usize,
}

/// The party that created a terminal or controls its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum TerminalParty {
    User,
    Agent,
}

/// Sandbox mode of an agent terminal; member-identical to the sandbox package's wire vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum TerminalSandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// Resolved execution policy supplied by the sandbox-policy owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SandboxExecutionPolicy {
    pub mode: TerminalSandboxMode,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

/// Host-owned terminal state; process exit never creates a replacement shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WebTerminalInfo {
    pub id: WebTerminalId,
    pub title: String,
    pub shell: TerminalShell,
    /// Initial working directory; shell directory changes do not update this field.
    pub cwd: String,
    pub cols: usize,
    pub rows: usize,
    pub state: TerminalProcessState,
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Party that created the terminal.
    pub origin: TerminalParty,
    /// Input owner; an agent terminal passes to the user on first typed input and never returns.
    pub control: TerminalParty,
    /// Sandbox mode an agent terminal started under; user terminals omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<TerminalSandboxMode>,
}

/// Lifecycle state published by the terminal owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum TerminalProcessState {
    Running,
    Exited,
    Failed,
}

/// A newest-relative page of rendered screen lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalScreenRequest {
    /// Lines to skip back from the newest line.
    pub offset: usize,
    /// Maximum lines to return.
    pub count: usize,
    /// Maximum UTF-8 bytes of the returned text; the newest bytes are kept.
    pub max_bytes: usize,
}

/// Rendered screen text: wrapped rows are joined and control sequences are already applied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalScreenPage {
    pub text: String,
    /// Logical lines currently retained, including scrollback.
    pub total_lines: usize,
    /// Inclusive newest-relative offset of the page.
    pub line_begin: usize,
    /// Exclusive newest-relative offset after the returned lines.
    pub line_end: usize,
    /// Whether the byte bound dropped lines or cut a line inside the requested range.
    pub truncated: bool,
}

/// Lines rendered from a screen mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalScreenMarkLines {
    pub lines: Vec<String>,
    pub truncated: bool,
}

/// Create is idempotent for an open identity; closed identities cannot be recreated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalCreateRequest {
    /// A path returned by shell discovery; absent selects the execution default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_path: Option<String>,
    pub id: WebTerminalId,
    pub cols: usize,
    pub rows: usize,
}

/// Commands are numbered consecutively from one within each attachment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum TerminalInput {
    /// Write text; `typed` marks person-produced keyboard, paste, IME or pointer input.
    #[serde(rename = "write")]
    Write {
        sequence: u64,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        typed: Option<bool>,
    },
    #[serde(rename = "resize")]
    Resize {
        sequence: u64,
        cols: usize,
        rows: usize,
    },
}

impl TerminalInput {
    pub fn sequence(&self) -> u64 {
        match self {
            Self::Write { sequence, .. } | Self::Resize { sequence, .. } => *sequence,
        }
    }
}

/// Reason input or resize was refused without invalidating output attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum TerminalControlRefusal {
    ReadOnly,
    NotRunning,
}

/// Terminal color carried by the styled presentation contract.
///
/// Indexed colors intentionally remain indices until presentation so OSC palette overrides and product themes
/// are applied at the render boundary rather than baked into retained process output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum TerminalCellColor {
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "indexed")]
    Indexed { index: u8 },
    #[serde(rename = "rgb")]
    Rgb { red: u8, green: u8, blue: u8 },
}

impl Default for TerminalCellColor {
    fn default() -> Self {
        Self::Default
    }
}

/// SGR attributes for one terminal cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalCellStyle {
    #[serde(default)]
    pub foreground: TerminalCellColor,
    #[serde(default)]
    pub background: TerminalCellColor,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub dim: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub inverse: bool,
}

/// One terminal grid cell. Wide-character continuations have empty text and `continuation` set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalCell {
    pub text: String,
    #[serde(default)]
    pub width: usize,
    #[serde(default)]
    pub continuation: bool,
    #[serde(default)]
    pub style: TerminalCellStyle,
}

/// One physical terminal row. Scrollback rows precede viewport rows and wrapped rows retain their physical join.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalRow {
    pub cells: Vec<TerminalCell>,
    #[serde(default)]
    pub wrapped: bool,
}

/// Complete styled screen state at one output generation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalStyledScreen {
    pub rows: Vec<TerminalRow>,
    /// Number of leading rows that belong to normal-buffer scrollback.
    #[serde(default)]
    pub scrollback_len: usize,
    /// Absolute row within `rows` containing the cursor.
    #[serde(default)]
    pub cursor_row: usize,
    #[serde(default)]
    pub cursor_col: usize,
    #[serde(default)]
    pub cursor_hidden: bool,
}

/// Every attachment begins with a complete bounded screen, then ordered output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum TerminalFrame {
    #[serde(rename = "snapshot")]
    Snapshot {
        sequence: u64,
        screen: String,
        info: WebTerminalInfo,
        writable: bool,
        /// ANSI/SGR-encoded full screen capture. Consumers may replay it incrementally or use `styled_screen`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        encoded_screen: Option<String>,
        /// Native styled-cell projection used by renderers that do not embed a terminal emulator.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        styled_screen: Option<TerminalStyledScreen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_window: Option<RemoteUplinkWindow>,
    },
    #[serde(rename = "output")]
    Output { sequence: u64, data: String },
    #[serde(rename = "state")]
    State {
        info: WebTerminalInfo,
        writable: bool,
    },
    #[serde(rename = "ack")]
    Ack {
        sequence: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refusal: Option<TerminalControlRefusal>,
    },
}

/// Signals supported by the terminal-process primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum SubprocessTerminalSignal {
    SIGINT,
    SIGTERM,
    SIGKILL,
    SIGTSTP,
    SIGHUP,
}

/// Shell-selection facts from the subprocess provider's execution environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubprocessTerminalEnvironment {
    pub platform: SubprocessPlatform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_shell: Option<String>,
}

/// Operating-system family that interprets executable paths and shell arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SubprocessPlatform {
    Posix,
    Windows,
}

/// Current foreground process-group facts for one terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubprocessTerminalForeground {
    pub process_group_id: u32,
    pub input_waiting: bool,
}

/// Provider observation of shell lifecycle and surviving owned jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubprocessTerminalActivity {
    pub state: SubprocessTerminalActivityState,
    pub revision: u64,
}

/// Positive shell-lifecycle observation state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SubprocessTerminalActivityState {
    Idle,
    Busy,
    Unknown,
}

/// Terminal process outcome awaited after output drainage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubprocessOutcome {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
}

/// Structured typed-remote failure used at the package boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    pub details: dsh_prelude::serde_json::Value,
}

impl RemoteError {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        details: dsh_prelude::serde_json::Value,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn terminal_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            "terminal/unavailable",
            message,
            dsh_prelude::serde_json::json!({}),
        )
    }

    pub fn terminal_control_unavailable(reason: TerminalControlRefusal) -> Self {
        let message = match reason {
            TerminalControlRefusal::ReadOnly => {
                "Terminal input is controlled by another attachment"
            }
            TerminalControlRefusal::NotRunning => "Terminal is not running",
        };
        Self::new(
            "terminal/control-unavailable",
            message,
            dsh_prelude::serde_json::json!({ "reason": reason }),
        )
    }

    pub fn terminal_limit_reached(limit: usize) -> Self {
        Self::new(
            "terminal/limit-reached",
            "Session terminal limit reached",
            dsh_prelude::serde_json::json!({ "limit": limit }),
        )
    }
}

impl Display for RemoteError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for RemoteError {}

/// General result used by operations that can surface typed remote failures.
pub type TerminalResult<T> = Result<T, RemoteError>;

/// Remote result envelope mirrored by the generated client namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum RemoteResult<T> {
    Ok { ok: bool, value: T },
    Err { ok: bool, error: RemoteErrorWire },
}

impl<T> RemoteResult<T> {
    pub fn ok(value: T) -> Self {
        Self::Ok { ok: true, value }
    }

    pub fn err(error: RemoteErrorWire) -> Self {
        Self::Err { ok: false, error }
    }
}

/// Serializable remote error shape. The wire preserves code, message and details.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct RemoteErrorWire {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: dsh_prelude::serde_json::Value,
}

/// Environment key/value pairs exactly as transmitted to process launch.
pub type TerminalEnvironmentVariables = BTreeMap<String, String>;

/// Validate the Host terminal identity contract applied at remote ingress.
pub fn valid_terminal_identity(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.chars().all(|character| {
            character == '_' || character == '-' || character.is_ascii_alphanumeric()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_matches_remote_ingress_contract() {
        assert!(valid_terminal_identity("abc_DEF-123"));
        assert!(!valid_terminal_identity(""));
        assert!(!valid_terminal_identity("with space"));
        assert!(!valid_terminal_identity(&"x".repeat(129)));
    }

    #[test]
    fn input_uses_type_discriminant_wire_shape() {
        let input = TerminalInput::Write {
            sequence: 1,
            data: "x".into(),
            typed: Some(true),
        };
        let json = dsh_prelude::serde_json::to_value(&input).unwrap();
        assert_eq!(json["type"], "write");
        assert_eq!(json["typed"], true);
    }
}
