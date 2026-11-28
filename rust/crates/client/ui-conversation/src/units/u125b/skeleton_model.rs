//! Platform-neutral conversation skeleton logic: shell phases, View fallback,
//! todo summaries, Safari detection, and control-row measurement.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Session facts used by `conversationPhase`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionPhaseFacts {
    pub blank: bool,
    pub awaiting_first_turn: bool,
    pub running: bool,
    pub prompt_attempted: bool,
}

/// Conversation facts used by `conversationPhase`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConversationPhaseFacts {
    pub active_targets: usize,
}

/// Shell phase derived from Session lifecycle and registered target activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationPhase {
    Blank,
    Engaging,
    Active,
}

impl ConversationPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::Engaging => "engaging",
            Self::Active => "active",
        }
    }
}

/// Exact oracle rule: target activity, nonblank/non-awaiting history, or a
/// running Session is active; otherwise an attempted prompt is engaging.
pub fn conversation_phase(
    session: SessionPhaseFacts,
    conversation: ConversationPhaseFacts,
) -> ConversationPhase {
    let active = conversation.active_targets > 0
        || (!session.blank && !session.awaiting_first_turn)
        || session.running;
    if active {
        ConversationPhase::Active
    } else if session.prompt_attempted {
        ConversationPhase::Engaging
    } else {
        ConversationPhase::Blank
    }
}

/// Header chrome blankness rule.
pub fn conversation_header_blank(
    session_present: bool,
    conversation_present: bool,
    session: SessionPhaseFacts,
    conversation: ConversationPhaseFacts,
) -> bool {
    !session_present
        || !conversation_present
        || (session.blank && conversation_phase(session, conversation) == ConversationPhase::Blank)
}

/// Open-state vocabulary relevant to hero/docked placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOpenState {
    Cold,
    Loading,
    Open,
    Error,
}

/// Inputs for the resident main panel's phase choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainPanelPhaseInput {
    pub session_present: bool,
    pub shell_phase: ConversationPhase,
    pub open_state: Option<SessionOpenState>,
    pub summary_blank: Option<bool>,
}

/// `data-phase` of the Conversation root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MainPanelPhase {
    Settling,
    Hero,
    Active,
}

impl MainPanelPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Settling => "settling",
            Self::Hero => "hero",
            Self::Active => "active",
        }
    }
}

/// Exact settling/hero decision from `ConversationMainPanel`.
pub fn main_panel_phase(input: MainPanelPhaseInput) -> (MainPanelPhase, bool) {
    let settling = input.session_present
        && input.shell_phase == ConversationPhase::Blank
        && input.open_state == Some(SessionOpenState::Loading)
        && input.summary_blank != Some(true);
    let hero = !input.session_present
        || (input.shell_phase == ConversationPhase::Blank
            && (input.open_state == Some(SessionOpenState::Open)
                || input.summary_blank == Some(true)));
    let phase = if settling {
        MainPanelPhase::Settling
    } else if hero {
        MainPanelPhase::Hero
    } else {
        MainPanelPhase::Active
    };
    (phase, hero)
}

/// Registered view identity used by the fallback rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewTab {
    pub id: String,
}

pub const DEFAULT_VIEW_ID: &str = "chat";

/// Resolve a preferred registered View, then Chat, without choosing another View.
pub fn resolve_active_view(tabs: &[ViewTab], selected_id: Option<&str>) -> Option<usize> {
    selected_id
        .and_then(|id| tabs.iter().position(|view| view.id == id))
        .or_else(|| tabs.iter().position(|view| view.id == DEFAULT_VIEW_ID))
}

/// Todo lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoItemStatus {
    Completed,
    InProgress,
    Pending,
}

/// One plan item projected into the composer dock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub content: String,
    pub status: TodoItemStatus,
}

/// Shared compact status language (`StateDotState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StateDotState {
    Done,
    Ongoing,
    Idle,
    Warning,
    Error,
}

/// Map Todo lifecycle state onto the shared compact status language.
pub fn status_dot_state(status: TodoItemStatus) -> StateDotState {
    match status {
        TodoItemStatus::Completed => StateDotState::Done,
        TodoItemStatus::InProgress => StateDotState::Ongoing,
        TodoItemStatus::Pending => StateDotState::Idle,
    }
}

/// Header summary: en-space/`·`/en-space joined per-status counts, omitting
/// zero-count segments exactly like the oracle.
pub fn progress_label(
    todos: &[TodoItem],
    mut done: impl FnMut(usize) -> String,
    mut active: impl FnMut(usize) -> String,
    mut pending: impl FnMut(usize) -> String,
) -> String {
    let done_count = todos
        .iter()
        .filter(|item| item.status == TodoItemStatus::Completed)
        .count();
    let active_count = todos
        .iter()
        .filter(|item| item.status == TodoItemStatus::InProgress)
        .count();
    let pending_count = todos.len() - done_count - active_count;
    let mut parts = Vec::new();
    if done_count > 0 {
        parts.push(done(done_count));
    }
    if active_count > 0 {
        parts.push(active(active_count));
    }
    if pending_count > 0 {
        parts.push(pending(pending_count));
    }
    parts.join("\u{2002}·\u{2002}")
}

/// Browser identity fields needed to distinguish Safari from other WebKit browsers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserIdentity {
    pub user_agent: String,
    pub vendor: String,
}

fn token_present(user_agent: &str, token: &str) -> bool {
    let mut start = 0usize;
    while let Some(index) = user_agent[start..].find(token) {
        let absolute = start + index;
        let before = absolute == 0
            || !user_agent[..absolute]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let after_index = absolute + token.len();
        let after = after_index == user_agent.len()
            || !user_agent[after_index..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        if before && after {
            return true;
        }
        start = absolute + 1;
    }
    false
}

fn version_token_present(user_agent: &str, name: &str) -> bool {
    let mut search = 0usize;
    while let Some(index) = user_agent[search..].find(name) {
        let start = search + index;
        let before_ok = start == 0
            || !user_agent[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let value_start = start + name.len();
        let value_len = user_agent[value_start..]
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .count();
        if before_ok && value_len > 0 {
            return true;
        }
        search = start + 1;
    }
    false
}

/// Detect Safari's `Version/... Safari/...` form while excluding known
/// alternate iOS browser tokens.
pub fn is_safari_browser(identity: &BrowserIdentity) -> bool {
    if identity.vendor != "Apple Computer, Inc."
        || !version_token_present(&identity.user_agent, "Version/")
        || !version_token_present(&identity.user_agent, "Safari/")
    {
        return false;
    }
    ![
        "CriOS",
        "FxiOS",
        "EdgiOS",
        "OPiOS",
        "OPT",
        "DuckDuckGo",
        "Brave",
    ]
    .iter()
    .any(|token| token_present(&identity.user_agent, token))
}

/// Static measurements used to model Safari's forced-reflow repair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextareaLayoutSnapshot {
    pub scroll_height: f32,
    pub client_height: f32,
    pub scrollport_client_height: Option<f32>,
}

/// Style invalidations performed by `repairSafariTextareaLayout`; every pair
/// is separated by a synchronous layout read in the browser oracle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SafariRepairStep {
    InputHeightPx(f32),
    InputRestore,
    ScrollportHeightPx(f32),
    ScrollportRestore,
}

/// Compute the forced-reflow repair sequence. Native GPUI has no Safari
/// textarea bug, but retaining the exact plan keeps the browser-compatibility
/// behavior testable and documents the platform-specific adapter contract.
pub fn safari_textarea_repair_plan(input: Option<TextareaLayoutSnapshot>) -> Vec<SafariRepairStep> {
    let Some(input) = input else {
        return Vec::new();
    };
    if input.scroll_height <= input.client_height {
        return Vec::new();
    }
    let Some(scrollport_height) = input.scrollport_client_height else {
        return Vec::new();
    };
    vec![
        SafariRepairStep::InputHeightPx(input.client_height + 1.0),
        SafariRepairStep::InputRestore,
        SafariRepairStep::ScrollportHeightPx(scrollport_height + 1.0),
        SafariRepairStep::ScrollportRestore,
    ]
}

/// Geometry facts of the composer control row.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlRowMeasurement {
    pub row_width: f32,
    pub padding_left: f32,
    pub padding_right: f32,
    pub column_gap: f32,
    pub child_widths: Vec<f32>,
}

/// Local exhaustiveness helper mirroring the oracle's closed-union backstop.
pub fn assert_never(value: std::convert::Infallible) -> ! {
    match value {}
}

/// Collapse the model text only when expanded controls cannot share a line.
pub fn control_row_needs_compact(measurement: &ControlRowMeasurement) -> bool {
    let available = measurement.row_width - measurement.padding_left - measurement.padding_right;
    let widths: Vec<f32> = measurement
        .child_widths
        .iter()
        .copied()
        .filter(|width| *width > 0.0)
        .collect();
    let needed: f32 =
        widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * measurement.column_gap;
    needed > available
}

/// Native owner of the control-row observer state. Each resize, mutation, or
/// font-loading notification calls [`ControlRowObserver::measure`]
/// synchronously, matching `observeControlRow`; disposal stops later events.
pub struct ControlRowObserver {
    compact: bool,
    connected: bool,
}

impl ControlRowObserver {
    pub fn observe(initial: &ControlRowMeasurement) -> Self {
        let mut observer = Self {
            compact: false,
            connected: true,
        };
        observer.measure(initial);
        observer
    }

    /// Measure expanded demand. The host must clear its compact presentation
    /// before collecting `child_widths`, exactly as the DOM observer removes
    /// `data-model-compact` before measuring.
    pub fn measure(&mut self, measurement: &ControlRowMeasurement) -> bool {
        if self.connected {
            self.compact = control_row_needs_compact(measurement);
        }
        self.compact
    }

    pub fn compact(&self) -> bool {
        self.compact
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
    }

    pub fn connected(&self) -> bool {
        self.connected
    }
}

/// Install the observer facade. In GPUI the host feeds resize/text/font layout
/// invalidations into the returned object; there is no DOM `ResizeObserver`.
pub fn observe_control_row(initial: &ControlRowMeasurement) -> ControlRowObserver {
    ControlRowObserver::observe(initial)
}

/// Browser-compatible repair entry point. Native GPUI never mounts a Safari
/// textarea, so the exact behavior is represented by its invalidation plan.
pub fn repair_safari_textarea_layout(
    input: Option<TextareaLayoutSnapshot>,
) -> Vec<SafariRepairStep> {
    safari_textarea_repair_plan(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_phase_matches_lifecycle_rule() {
        let blank = SessionPhaseFacts {
            blank: true,
            ..SessionPhaseFacts::default()
        };
        assert_eq!(
            conversation_phase(blank, ConversationPhaseFacts::default()),
            ConversationPhase::Blank
        );
        assert_eq!(
            conversation_phase(
                SessionPhaseFacts {
                    blank: true,
                    prompt_attempted: true,
                    ..SessionPhaseFacts::default()
                },
                ConversationPhaseFacts::default(),
            ),
            ConversationPhase::Engaging
        );
        assert_eq!(
            conversation_phase(
                SessionPhaseFacts {
                    blank: true,
                    running: true,
                    ..SessionPhaseFacts::default()
                },
                ConversationPhaseFacts::default(),
            ),
            ConversationPhase::Active
        );
        assert_eq!(
            conversation_phase(blank, ConversationPhaseFacts { active_targets: 1 },),
            ConversationPhase::Active
        );
    }

    #[test]
    fn settling_hero_active_matrix_matches_oracle() {
        let input = MainPanelPhaseInput {
            session_present: true,
            shell_phase: ConversationPhase::Blank,
            open_state: Some(SessionOpenState::Loading),
            summary_blank: None,
        };
        assert_eq!(main_panel_phase(input), (MainPanelPhase::Settling, false));
        assert_eq!(
            main_panel_phase(MainPanelPhaseInput {
                summary_blank: Some(true),
                ..input
            }),
            (MainPanelPhase::Hero, true)
        );
        assert_eq!(
            main_panel_phase(MainPanelPhaseInput {
                open_state: Some(SessionOpenState::Open),
                summary_blank: None,
                ..input
            }),
            (MainPanelPhase::Hero, true)
        );
        assert_eq!(
            main_panel_phase(MainPanelPhaseInput {
                session_present: false,
                open_state: None,
                summary_blank: None,
                ..input
            }),
            (MainPanelPhase::Hero, true)
        );
    }

    #[test]
    fn view_fallback_only_prefers_chat() {
        let tabs = vec![
            ViewTab {
                id: "trajectory".into(),
            },
            ViewTab { id: "chat".into() },
        ];
        assert_eq!(resolve_active_view(&tabs, Some("trajectory")), Some(0));
        assert_eq!(resolve_active_view(&tabs, Some("missing")), Some(1));
        assert_eq!(resolve_active_view(&tabs, None), Some(1));
        assert_eq!(resolve_active_view(&tabs[..1], None), None);
    }

    #[test]
    fn todo_progress_uses_en_space_separator_and_omits_zeroes() {
        let todos = vec![
            TodoItem {
                content: "a".into(),
                status: TodoItemStatus::Completed,
            },
            TodoItem {
                content: "b".into(),
                status: TodoItemStatus::InProgress,
            },
            TodoItem {
                content: "c".into(),
                status: TodoItemStatus::Pending,
            },
        ];
        assert_eq!(
            progress_label(
                &todos,
                |n| format!("{n} done"),
                |n| format!("{n} active"),
                |n| format!("{n} pending"),
            ),
            "1 done\u{2002}·\u{2002}1 active\u{2002}·\u{2002}1 pending"
        );
        assert_eq!(
            status_dot_state(TodoItemStatus::InProgress),
            StateDotState::Ongoing
        );
    }

    #[test]
    fn safari_detection_matches_oracle_cases() {
        let cases = [
            (
                "Mozilla/5.0 (Macintosh) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.5 Safari/605.1.15",
                true,
            ),
            (
                "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1",
                true,
            ),
            (
                "Mozilla/5.0 (Macintosh) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
                false,
            ),
            (
                "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/140.0.0.0 Mobile/15E148 Safari/604.1",
                false,
            ),
            (
                "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 EdgiOS/140.0 Mobile/15E148 Safari/604.1",
                false,
            ),
            (
                "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 OPiOS/6.0 Mobile/15E148 Safari/604.1",
                false,
            ),
            (
                "Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
                false,
            ),
        ];
        for (user_agent, expected) in cases {
            assert_eq!(
                is_safari_browser(&BrowserIdentity {
                    user_agent: user_agent.into(),
                    vendor: if user_agent.contains("Chrome/") && !user_agent.contains("CriOS") {
                        "Google Inc.".into()
                    } else {
                        "Apple Computer, Inc.".into()
                    },
                }),
                expected,
                "{user_agent}"
            );
        }
    }

    #[test]
    fn safari_repair_plan_restores_both_heights() {
        assert_eq!(
            safari_textarea_repair_plan(Some(TextareaLayoutSnapshot {
                scroll_height: 52.0,
                client_height: 28.0,
                scrollport_client_height: Some(52.0),
            })),
            vec![
                SafariRepairStep::InputHeightPx(29.0),
                SafariRepairStep::InputRestore,
                SafariRepairStep::ScrollportHeightPx(53.0),
                SafariRepairStep::ScrollportRestore,
            ]
        );
        assert!(safari_textarea_repair_plan(None).is_empty());
        assert!(
            safari_textarea_repair_plan(Some(TextareaLayoutSnapshot {
                scroll_height: 28.0,
                client_height: 28.0,
                scrollport_client_height: Some(28.0),
            }))
            .is_empty()
        );
    }

    #[test]
    fn control_row_measurement_matches_width_budget() {
        let mut measurement = ControlRowMeasurement {
            row_width: 400.0,
            padding_left: 8.0,
            padding_right: 8.0,
            column_gap: 12.0,
            child_widths: vec![180.0, 220.0],
        };
        assert!(control_row_needs_compact(&measurement));
        measurement.row_width = 428.0;
        assert!(!control_row_needs_compact(&measurement));
        measurement.row_width = 427.75;
        assert!(control_row_needs_compact(&measurement));
        measurement.child_widths[0] = 0.0;
        assert!(!control_row_needs_compact(&measurement));
    }

    #[test]
    fn control_row_observer_measures_synchronously_and_disconnects() {
        let wide = ControlRowMeasurement {
            row_width: 428.0,
            padding_left: 8.0,
            padding_right: 8.0,
            column_gap: 12.0,
            child_widths: vec![180.0, 220.0],
        };
        let narrow = ControlRowMeasurement {
            row_width: 400.0,
            ..wide.clone()
        };
        let mut observer = observe_control_row(&narrow);
        assert!(observer.compact());
        observer.measure(&wide);
        assert!(!observer.compact());
        observer.disconnect();
        observer.measure(&narrow);
        assert!(!observer.compact());
    }
}
