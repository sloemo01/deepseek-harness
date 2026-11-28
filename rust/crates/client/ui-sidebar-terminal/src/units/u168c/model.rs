//! Terminal sidebar state model and shell-launch menu behavior.

use super::theme::TerminalTheme;
use dsh_api_terminal_controller::units::u004b::types::TerminalStyledScreen;
use dsh_ui_prelude::serde::{Deserialize, Serialize};

pub const TERMINAL_KIND: &str = "terminal";
pub const TERMINAL_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-terminal";
pub const TYPED_INPUT_WINDOW_MS: u64 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalPhase {
    Idle,
    Loading,
    Creating,
    Connecting,
    Connected,
    Disconnected,
    Closing,
    Closed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalIssue {
    MissingTerminal,
    InputFull,
    AttachmentEnded,
    InvalidOutput,
    TerminalLimit,
}

impl TerminalIssue {
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::MissingTerminal => "missingTerminal",
            Self::InputFull => "inputFull",
            Self::AttachmentEnded => "attachmentEnded",
            Self::InvalidOutput => "invalidOutput",
            Self::TerminalLimit => "terminalLimit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalProcessState {
    Running,
    Exited,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// Observable terminal state consumed by the native screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalViewState {
    pub phase: TerminalPhase,
    pub process_state: Option<TerminalProcessState>,
    pub exit_code: Option<i32>,
    pub title: Option<String>,
    pub writable: bool,
    pub error: Option<String>,
    pub issue: Option<TerminalIssue>,
    pub agent_controlled: bool,
    pub sandbox_mode: Option<SandboxMode>,
    pub screen_text: String,
    /// ANSI/SGR encoded screen capture including retained scrollback.
    pub encoded_output: String,
    /// Styled physical rows in scrollback-then-viewport order.
    pub styled_screen: TerminalStyledScreen,
    /// OSC palette state attached to this render generation.
    pub theme: TerminalTheme,
    pub render_revision: u64,
    pub acknowledged_revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub max_cols: u16,
    pub max_rows: u16,
}

impl Default for TerminalViewState {
    fn default() -> Self {
        Self {
            phase: TerminalPhase::Idle,
            process_state: None,
            exit_code: None,
            title: None,
            writable: false,
            error: None,
            issue: None,
            agent_controlled: false,
            sandbox_mode: None,
            screen_text: String::new(),
            encoded_output: String::new(),
            styled_screen: TerminalStyledScreen::default(),
            theme: TerminalTheme::default(),
            render_revision: 0,
            acknowledged_revision: 0,
            cols: 80,
            rows: 24,
            max_cols: 500,
            max_rows: 200,
        }
    }
}

/// Status discriminator shown above the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalStatus {
    Loading,
    Creating,
    Connecting,
    Disconnected,
    Exited(Option<i32>),
    Unavailable,
    Closed,
}

pub fn terminal_status(state: &TerminalViewState) -> Option<TerminalStatus> {
    match state.phase {
        TerminalPhase::Idle | TerminalPhase::Loading => Some(TerminalStatus::Loading),
        TerminalPhase::Creating => Some(TerminalStatus::Creating),
        TerminalPhase::Connecting => Some(TerminalStatus::Connecting),
        TerminalPhase::Disconnected => Some(TerminalStatus::Disconnected),
        TerminalPhase::Closed => Some(TerminalStatus::Closed),
        _ if state.process_state == Some(TerminalProcessState::Exited) => {
            Some(TerminalStatus::Exited(state.exit_code))
        }
        _ if state.process_state == Some(TerminalProcessState::Failed) => {
            Some(TerminalStatus::Unavailable)
        }
        _ => None,
    }
}

pub fn status_locale_key(status: &TerminalStatus) -> &'static str {
    match status {
        TerminalStatus::Loading => "loading",
        TerminalStatus::Creating => "creating",
        TerminalStatus::Connecting => "connecting",
        TerminalStatus::Disconnected => "disconnected",
        TerminalStatus::Exited(_) => "exited",
        TerminalStatus::Unavailable => "unavailable",
        TerminalStatus::Closed => "closed",
    }
}

/// Input classification: xterm-compatible focus reports never count as typed;
/// scrolling is filtered before this point, and data within a real input
/// gesture's 250ms window takes control from the agent.
pub fn is_typed_input(data: &str, milliseconds_since_gesture: u64) -> bool {
    milliseconds_since_gesture < TYPED_INPUT_WINDOW_MS && data != "\x1b[I" && data != "\x1b[O"
}

/// Fit the terminal grid into measured room while respecting host maxima.
pub fn fit_grid(
    width: f32,
    height: f32,
    cell_width: f32,
    cell_height: f32,
    max_cols: u16,
    max_rows: u16,
) -> Option<(u16, u16)> {
    if width <= 0.0 || height <= 0.0 || cell_width <= 0.0 || cell_height <= 0.0 {
        return None;
    }
    let cols = ((width / cell_width).floor() as u16).min(max_cols);
    let rows = ((height / cell_height).floor() as u16).min(max_rows);
    (cols >= 2 && rows >= 1).then_some((cols, rows))
}

/// One Host-discovered shell in the guide menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchShell {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalLaunchShells {
    pub shells: Vec<LaunchShell>,
    pub selected_shell: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellMenuState {
    Loading,
    Ready(TerminalLaunchShells),
    Failed(String),
}

/// Menu rows exactly as the oracle composes them, including retry-on-error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellMenuItem {
    pub id: String,
    pub label_key_or_text: String,
    pub disabled: bool,
    pub selected: bool,
    pub retry: bool,
}

pub fn shell_menu_items(state: &ShellMenuState) -> Vec<ShellMenuItem> {
    match state {
        ShellMenuState::Loading => vec![ShellMenuItem {
            id: "loading".into(),
            label_key_or_text: "shellLoading".into(),
            disabled: true,
            selected: false,
            retry: false,
        }],
        ShellMenuState::Failed(message) => vec![
            ShellMenuItem {
                id: "error".into(),
                label_key_or_text: message.clone(),
                disabled: true,
                selected: false,
                retry: false,
            },
            ShellMenuItem {
                id: "retry".into(),
                label_key_or_text: "retry".into(),
                disabled: false,
                selected: false,
                retry: true,
            },
        ],
        ShellMenuState::Ready(choices) if choices.shells.is_empty() => vec![ShellMenuItem {
            id: "empty".into(),
            label_key_or_text: "shellEmpty".into(),
            disabled: true,
            selected: false,
            retry: false,
        }],
        ShellMenuState::Ready(choices) => choices
            .shells
            .iter()
            .map(|shell| ShellMenuItem {
                id: shell.path.clone(),
                label_key_or_text: shell.name.clone(),
                disabled: false,
                selected: choices.selected_shell.as_deref() == Some(shell.path.as_str()),
                retry: false,
            })
            .collect(),
    }
}

/// Bottom-follow state for true scrollback. Reader movement away from the bottom pins the viewport;
/// returning within one row rearms output following.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalScrollFollow {
    pub following: bool,
}

impl Default for TerminalScrollFollow {
    fn default() -> Self {
        Self { following: true }
    }
}

impl TerminalScrollFollow {
    pub fn observe(&mut self, top: f32, bottom: f32) {
        self.following = bottom - top <= 18.0;
    }

    pub fn target_top(&self, current_top: f32, bottom: f32) -> f32 {
        if self.following {
            bottom.max(0.0)
        } else {
            current_top.clamp(0.0, bottom.max(0.0))
        }
    }
}

/// Rename editor semantics: Enter commits, Escape cancels, blank/unchanged is ignored.
pub fn rename_commit(input: &str, current: &str) -> Option<String> {
    let next = input.trim();
    if next.is_empty() || next == current {
        None
    } else {
        Some(next.chars().take(120).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_and_rename_rules_match_oracle() {
        assert!(is_typed_input("x", 249));
        assert!(!is_typed_input("x", 250));
        assert!(!is_typed_input("\x1b[I", 0));
        assert_eq!(rename_commit("  zsh  ", "term"), Some("zsh".into()));
        assert_eq!(rename_commit(" same ", "same"), None);
        assert_eq!(rename_commit("   ", "same"), None);
    }

    #[test]
    fn fit_enforces_minimum_and_maxima() {
        assert_eq!(fit_grid(100.0, 40.0, 8.0, 16.0, 10, 10), Some((10, 2)));
        assert_eq!(fit_grid(8.0, 40.0, 8.0, 16.0, 10, 10), None);
    }

    #[test]
    fn scrollback_follow_pins_reader_and_rearms_at_bottom() {
        let mut follow = TerminalScrollFollow::default();
        assert_eq!(follow.target_top(100.0, 140.0), 140.0);
        follow.observe(40.0, 140.0);
        assert!(!follow.following);
        assert_eq!(follow.target_top(40.0, 180.0), 40.0);
        follow.observe(164.0, 180.0);
        assert!(follow.following);
        assert_eq!(follow.target_top(164.0, 220.0), 220.0);
    }
}
