//! Host-side terminal controller behavior migrated from `packages/api/terminal-controller/src`.
//!
//! The modules in this unit preserve the package boundary without depending on Cordis or Typert integration:
//! wire types and errors, screen projection/emulation, follower queues, shell discovery, retention, terminal
//! process ownership, agent access, and the Session-owned controller core.

pub mod agent;
pub mod controller;
pub mod retention;
pub mod screen;
pub mod shells;
pub mod signal;
pub mod stream;
pub mod terminal;
pub mod types;

pub use agent::{
    AgentTerminal, AgentTerminalError, AgentTerminalErrorCode, AgentTerminalHandle,
    AgentTerminalRequest,
};
pub use controller::{
    TerminalController, TerminalControllerConfig, TerminalControllerError, TerminalHostRuntime,
    TerminalSpawnSpec, terminal_title,
};
pub use retention::{TerminalRetention, TerminalRetentionPolicy};
pub use screen::{
    TerminalBuffer, TerminalBufferKind, TerminalEmulator, TerminalScreenMark, cursor_line_start,
    last_content_row, page_lines, render_lines, tail_within,
};
pub use shells::{TerminalShellRuntime, discover_shells, find_shell, resolve_shell, shell_profile};
pub use signal::{CancelToken, Cancelled};
pub use stream::{TerminalFollower, TerminalFollowerError, encoded_frame_bytes};
pub use terminal::{
    BrowserTerminal, BrowserTerminalProcess, TerminalAttachment, TerminalInputLimits,
};
pub use types::*;
