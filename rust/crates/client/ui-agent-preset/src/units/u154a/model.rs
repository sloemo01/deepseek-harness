//! Pure presentation rules of the agent-preset surfaces, shared by the GPUI views.
//!
//! The roster/seat/section controllers (`settings-store.ts`, `seat-store.ts`,
//! `section-store.ts`) belong to another unit; this module defines the snapshot
//! shapes those controllers publish and every decision the TSX components make
//! over them.

use std::time::Duration;

use super::copy::AgentPresetCopy;

/// One selectable preset (`AgentPresetOption`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetOption {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

/// One declared preset as the settings section reads it (`AgentPresetRow`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetRow {
    pub id: String,
    pub is_default: bool,
    pub name: Option<String>,
    pub description: Option<String>,
    /// Why this preset cannot compose a session.
    pub broken: Option<String>,
}

impl AgentPresetRow {
    pub fn option(&self) -> AgentPresetOption {
        AgentPresetOption {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
        }
    }
}

/// Roster load status (`AgentPresetSettingsState['status']` / section status).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RosterStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
    Unavailable,
}

/// Shared roster snapshot read by the header label and the Add plugin item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetSettingsState {
    pub status: RosterStatus,
    pub options: Vec<AgentPresetOption>,
    pub error: Option<String>,
}

/// The chip's error: a plain message, or an explicit selection refusal shown as a Toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeatError {
    Message(String),
    Refused {
        preset: AgentPresetOption,
        reason: String,
    },
}

/// Hero-chip snapshot (`AgentPresetSeatState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetSeatState {
    pub options: Vec<AgentPresetOption>,
    /// Staged choice; empty until the roster loads.
    pub current: String,
    pub error: Option<SeatError>,
    pub busy: bool,
    /// One-shot introduce cue, cleared through `introduced()`.
    pub introduce: bool,
}

/// The read-only composition viewer (`PresetView`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetView {
    pub id: String,
    pub title: String,
    /// Declared child plugin list as YAML, `!!js` included.
    pub content: String,
}

/// Settings section snapshot (`AgentPresetSectionState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetSectionState {
    pub status: RosterStatus,
    pub error: Option<String>,
    pub saving: bool,
    pub rows: Vec<AgentPresetRow>,
    pub view: Option<PresetView>,
}

/// Resolved display copy (`PresetDisplayText`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetDisplayText {
    pub name: String,
    pub description: Option<String>,
}

fn built_in_keys(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "standard" => Some(("presetStandardName", "presetStandardDescription")),
        "ptc" => Some(("presetPtcName", "presetPtcDescription")),
        "minimal" => Some(("presetMinimalName", "presetMinimalDescription")),
        "cordis" => Some(("presetCordisName", "presetCordisDescription")),
        _ => None,
    }
}

/// `isBuiltInPreset`: a shipped id that publishes no name of its own.
pub fn is_built_in_preset(id: &str, name: Option<&str>) -> bool {
    name.is_none() && built_in_keys(id).is_some()
}

/// `presetDisplayText`: localized copy for shipped presets; user metadata is never translated.
pub fn preset_display_text(
    id: &str,
    name: Option<&str>,
    description: Option<&str>,
    copy: &AgentPresetCopy,
) -> PresetDisplayText {
    if name.is_none() {
        if let Some((n, d)) = built_in_keys(id) {
            return PresetDisplayText {
                name: copy.t(n).to_string(),
                description: Some(copy.t(d).to_string()),
            };
        }
    }
    PresetDisplayText {
        name: name.unwrap_or(id).to_string(),
        description: description.map(str::to_string),
    }
}

/// `requiresCodingTools`: only the built-in PTC and Minimal presets.
pub fn requires_coding_tools(id: &str, name: Option<&str>) -> bool {
    is_built_in_preset(id, name) && (id == "ptc" || id == "minimal")
}

/// `analytics.ts` preset category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalyticsMode {
    Creator,
    Ptc,
    Minimal,
    Standard,
    Other,
}

impl AnalyticsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Creator => "creator",
            Self::Ptc => "ptc",
            Self::Minimal => "minimal",
            Self::Standard => "standard",
            Self::Other => "other",
        }
    }
}

/// `analyticsMode`: an empty id is unknown, never a default.
pub fn analytics_mode(id: &str) -> Option<AnalyticsMode> {
    Some(match id {
        "" => return None,
        "cordis" => AnalyticsMode::Creator,
        "ptc" => AnalyticsMode::Ptc,
        "minimal" => AnalyticsMode::Minimal,
        "standard" => AnalyticsMode::Standard,
        _ => AnalyticsMode::Other,
    })
}

/// Outcome of one seat selection (`AgentPresetApplyOutcome`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPresetApplyOutcome {
    Applied,
    Staged,
    Unchanged,
    Refused(String),
}

/// `agent_preset_switch` payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPresetSwitch {
    pub switch_from: AnalyticsMode,
    pub switch_to: AnalyticsMode,
    pub code_work_view_enabled: bool,
}

/// Whether one chip selection reports `agent_preset_switch` (the injected `select` in `index.ts`).
pub fn preset_switch_event(
    from_id: &str,
    to_id: &str,
    coding_tools: Option<bool>,
    outcome: &AgentPresetApplyOutcome,
    bound: bool,
) -> Option<AgentPresetSwitch> {
    let accepted = matches!(outcome, AgentPresetApplyOutcome::Applied)
        || (matches!(outcome, AgentPresetApplyOutcome::Staged) && !bound);
    let (from, to, enabled) = (
        analytics_mode(from_id)?,
        analytics_mode(to_id)?,
        coding_tools?,
    );
    (accepted && to != AnalyticsMode::Other && from != to).then_some(AgentPresetSwitch {
        switch_from: from,
        switch_to: to,
        code_work_view_enabled: enabled,
    })
}

/// `AgentPresetLabel`: the header text and its hover title, or `None` when the session records no preset.
pub fn header_label(
    preset: Option<&str>,
    options: &[AgentPresetOption],
    copy: &AgentPresetCopy,
) -> Option<(String, String)> {
    let preset = preset?;
    let text = options
        .iter()
        .find(|o| o.id == preset)
        .map(|o| preset_display_text(&o.id, o.name.as_deref(), o.description.as_deref(), copy));
    let title = text
        .as_ref()
        .and_then(|t| t.description.clone())
        .unwrap_or_else(|| copy.t("headerHint").to_string());
    Some((text.map_or_else(|| preset.to_string(), |t| t.name), title))
}

/// `CreatePluginMenuItem` enablement and its explanation line.
pub fn create_plugin_item(
    state: &AgentPresetSettingsState,
    copy: &AgentPresetCopy,
) -> (bool, String) {
    let enabled =
        state.status == RosterStatus::Ready && state.options.iter().any(|o| o.id == "cordis");
    let key = match state.status {
        RosterStatus::Idle | RosterStatus::Loading => "createPluginChecking",
        RosterStatus::Error | RosterStatus::Unavailable => "createPluginUnavailable",
        _ if !enabled => "createPluginMissing",
        _ => "createPluginDescription",
    };
    (enabled, copy.t(key).to_string())
}

/// Hero menu choices: every option unless Coding Tools are off (then PTC/Minimal are hidden).
pub fn seat_options(state: &AgentPresetSeatState, developer_tools: bool) -> Vec<AgentPresetOption> {
    state
        .options
        .iter()
        .filter(|o| developer_tools || !requires_coding_tools(&o.id, o.name.as_deref()))
        .cloned()
        .collect()
}

/// Chip label: the chosen preset's display name, else the raw staged id.
pub fn seat_label(state: &AgentPresetSeatState, copy: &AgentPresetCopy) -> String {
    state
        .options
        .iter()
        .find(|o| o.id == state.current)
        .map_or_else(
            || state.current.clone(),
            |o| preset_display_text(&o.id, o.name.as_deref(), o.description.as_deref(), copy).name,
        )
}

/// Chip `title`: the error reason/message, else the seat hint.
pub fn seat_title(state: &AgentPresetSeatState, copy: &AgentPresetCopy) -> String {
    match &state.error {
        Some(SeatError::Message(m)) => m.clone(),
        Some(SeatError::Refused { reason, .. }) => reason.clone(),
        None => copy.t("seatHint").to_string(),
    }
}

/// The chip renders once the roster is loaded and a choice is staged.
pub fn seat_ready(state: &AgentPresetSeatState) -> bool {
    !state.options.is_empty() && !state.current.is_empty()
}

/// Introduce timeline (`AgentPresetSeat.tsx`).
pub mod intro {
    use super::Duration;
    pub const TEXT_DELAY_MS: u64 = 150;
    pub const CHAR_STAGGER_MS: f32 = 40.0;
    pub const TEXT_REVEAL_MS: f32 = 200.0;
    pub const CHAR_FADE_MS: u64 = 400;
    /// `seat-icon-in`: 0.15s `cubic-bezier(0.16, 1, 0.3, 1)`, scale 0.5 → 1.
    pub const ICON_EASE: (f32, f32, f32, f32) = (0.16, 1.0, 0.3, 1.0);
    /// `seat-char-in` rises from 4px below.
    pub const CHAR_RISE_PX: f32 = 4.0;
    /// Refusal Toast hold.
    pub const REFUSAL_HOLD: Duration = Duration::from_millis(8000);

    /// `introStaggerMs`.
    pub fn stagger_ms(count: usize) -> f32 {
        if count <= 1 {
            return 0.0;
        }
        CHAR_STAGGER_MS.min(TEXT_REVEAL_MS / (count - 1) as f32)
    }

    /// When the cue is acknowledged after the last character settles.
    pub fn total(count: usize) -> Duration {
        let ms = TEXT_DELAY_MS as f32
            + count.saturating_sub(1) as f32 * stagger_ms(count)
            + CHAR_FADE_MS as f32;
        Duration::from_secs_f32(ms / 1000.0)
    }

    /// Start offset of character `index` in ms.
    pub fn char_delay_ms(index: usize, count: usize) -> f32 {
        TEXT_DELAY_MS as f32 + index as f32 * stagger_ms(count)
    }
}

/// One rendered roster group in the settings section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetGroup {
    pub built_in: bool,
    pub rows: Vec<AgentPresetRow>,
    /// The custom group keeps the Creator entry on screen even while empty.
    pub creator_entry: bool,
}

/// Creator is offered when a conversation flow exists and `cordis` is on the roster.
pub fn creator_available(state: &AgentPresetSectionState, has_flow: bool) -> bool {
    has_flow && state.rows.iter().any(|r| r.id == "cordis")
}

/// Built-in then custom groups; an empty group is omitted unless it carries the Creator entry.
pub fn section_groups(
    state: &AgentPresetSectionState,
    developer_tools: bool,
    creator: bool,
) -> Vec<PresetGroup> {
    [true, false]
        .into_iter()
        .filter_map(|built_in| {
            let rows: Vec<_> = state
                .rows
                .iter()
                .filter(|r| {
                    is_built_in_preset(&r.id, r.name.as_deref()) == built_in
                        && (developer_tools || !requires_coding_tools(&r.id, r.name.as_deref()))
                })
                .cloned()
                .collect();
            let creator_entry = !built_in && creator;
            (!rows.is_empty() || creator_entry).then_some(PresetGroup {
                built_in,
                rows,
                creator_entry,
            })
        })
        .collect()
}

/// Card body action copy: broken badge, default, or "Set as new task default".
pub fn selection_action(row: &AgentPresetRow, copy: &AgentPresetCopy) -> String {
    let key = if row.broken.is_some() {
        "brokenBadge"
    } else if row.is_default {
        "inUse"
    } else {
        "setDefault"
    };
    copy.t(key).to_string()
}

/// Card body `disabled`: the default card, or any healthy card while saving.
pub fn card_disabled(row: &AgentPresetRow, saving: bool) -> bool {
    row.is_default || (row.broken.is_none() && saving)
}

/// Viewer title: `View configuration · <name>`.
pub fn viewer_title(state: &AgentPresetSectionState, copy: &AgentPresetCopy) -> String {
    let Some(view) = &state.view else {
        return String::new();
    };
    let title = state.rows.iter().find(|r| r.id == view.id).map_or_else(
        || view.title.clone(),
        |r| preset_display_text(&r.id, r.name.as_deref(), r.description.as_deref(), copy).name,
    );
    format!("{} · {}", copy.t("view"), title)
}

/// Guide pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresetGuidePage {
    #[default]
    Explanation,
    Usage,
}

/// Locale keys for one shipped preset's guide (`PresetGuide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetGuide {
    pub name: &'static str,
    pub intro: &'static str,
    pub explanation: &'static str,
    pub usage: &'static str,
}

/// `presetGuide`: help only for shipped presets from the system roster.
pub fn preset_guide(id: &str, trust: &str) -> Option<PresetGuide> {
    if trust != "system" {
        return None;
    }
    let g = |name, intro, explanation, usage| PresetGuide {
        name,
        intro,
        explanation,
        usage,
    };
    Some(match id {
        "standard" => g(
            "presetStandardName",
            "guideStandardIntro",
            "guideStandardExplanation",
            "guideStandardUsage",
        ),
        "ptc" => g(
            "presetPtcName",
            "guidePtcIntro",
            "guidePtcExplanation",
            "guidePtcUsage",
        ),
        "minimal" => g(
            "presetMinimalName",
            "guideMinimalIntro",
            "guideMinimalExplanation",
            "guideMinimalUsage",
        ),
        "cordis" => g(
            "presetCordisName",
            "guideCordisIntro",
            "guideCordisExplanation",
            "guideCordisUsage",
        ),
        _ => return None,
    })
}

/// One usage example: the `### ` heading and its Markdown body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuideExample {
    pub title: String,
    pub body: String,
}

/// `GuideUsage`: split on lines starting with `### `.
pub fn guide_examples(text: &str) -> Vec<GuideExample> {
    let mut starts: Vec<usize> = text
        .match_indices("### ")
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || text.as_bytes()[i - 1] == b'\n')
        .collect();
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, &start)| {
            let section = &text[start..starts.get(n + 1).copied().unwrap_or(text.len())];
            let end = section.find('\n').unwrap_or(section.len());
            GuideExample {
                title: section.get(4..end).unwrap_or("").to_string(),
                body: section.get(end + 1..).unwrap_or("").to_string(),
            }
        })
        .collect()
}

/// `trapPresetReaderTab`: the index to focus instead, or `None` to let Tab proceed.
pub fn trap_tab(focused: Option<usize>, count: usize, shift: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match (shift, focused) {
        (true, Some(0)) => Some(count - 1),
        (false, Some(i)) if i + 1 == count => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::locale::Locale;

    fn row(id: &str) -> AgentPresetRow {
        AgentPresetRow {
            id: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn display_fold_and_coding_tools() {
        let copy = AgentPresetCopy::new(Locale::En);
        assert_eq!(
            preset_display_text("standard", None, None, &copy).name,
            "Standard mode"
        );
        assert_eq!(
            preset_display_text("ptc", Some("Mine"), None, &copy).name,
            "Mine"
        );
        assert_eq!(
            preset_display_text("x", None, Some("d"), &copy)
                .description
                .as_deref(),
            Some("d")
        );
        assert!(requires_coding_tools("minimal", None));
        assert!(!requires_coding_tools("minimal", Some("Named")));
        assert_eq!(analytics_mode("cordis"), Some(AnalyticsMode::Creator));
        assert_eq!(analytics_mode(""), None);
    }

    #[test]
    fn switch_event_rules() {
        let applied = AgentPresetApplyOutcome::Applied;
        let staged = AgentPresetApplyOutcome::Staged;
        assert!(preset_switch_event("standard", "ptc", Some(true), &applied, true).is_some());
        assert!(preset_switch_event("standard", "ptc", Some(true), &staged, true).is_none());
        assert!(preset_switch_event("standard", "ptc", Some(true), &staged, false).is_some());
        assert!(preset_switch_event("standard", "custom", Some(true), &applied, true).is_none());
        assert!(preset_switch_event("standard", "standard", Some(true), &applied, true).is_none());
        assert!(preset_switch_event("", "ptc", Some(true), &applied, true).is_none());
        assert!(preset_switch_event("standard", "ptc", None, &applied, true).is_none());
    }

    #[test]
    fn create_plugin_states() {
        let copy = AgentPresetCopy::new(Locale::En);
        let mut s = AgentPresetSettingsState::default();
        assert_eq!(
            create_plugin_item(&s, &copy).1,
            "Checking whether Creator mode is available"
        );
        s.status = RosterStatus::Ready;
        assert_eq!(
            create_plugin_item(&s, &copy),
            (
                false,
                "Creator mode is not included in this configuration".into()
            )
        );
        s.options.push(AgentPresetOption {
            id: "cordis".into(),
            ..Default::default()
        });
        assert!(create_plugin_item(&s, &copy).0);
        s.status = RosterStatus::Error;
        assert!(!create_plugin_item(&s, &copy).0);
    }

    #[test]
    fn groups_keep_creator_entry() {
        let mut state = AgentPresetSectionState {
            rows: vec![row("standard"), row("ptc"), row("cordis")],
            ..Default::default()
        };
        let g = section_groups(&state, false, true);
        assert_eq!(g.len(), 2);
        assert_eq!(
            g[0].rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["standard", "cordis"]
        );
        assert!(g[1].rows.is_empty() && g[1].creator_entry);
        assert_eq!(section_groups(&state, true, false).len(), 1);
        state.rows.push(AgentPresetRow {
            id: "mine".into(),
            name: Some("Mine".into()),
            ..Default::default()
        });
        assert_eq!(section_groups(&state, true, false)[1].rows.len(), 1);
    }

    #[test]
    fn intro_timeline() {
        assert_eq!(intro::stagger_ms(1), 0.0);
        assert_eq!(intro::stagger_ms(3), 40.0);
        assert_eq!(intro::stagger_ms(11), 20.0);
        assert_eq!(intro::total(11), Duration::from_millis(750));
    }

    #[test]
    fn guide_usage_split_and_tab_trap() {
        let ex = guide_examples("### A\n\n> one\n### B\nbody");
        assert_eq!(
            ex[0],
            GuideExample {
                title: "A".into(),
                body: "\n> one\n".into()
            }
        );
        assert_eq!(ex[1].title, "B");
        assert!(preset_guide("standard", "user").is_none());
        assert_eq!(trap_tab(Some(0), 3, true), Some(2));
        assert_eq!(trap_tab(Some(2), 3, false), Some(0));
        assert_eq!(trap_tab(Some(1), 3, false), None);
        let copy = AgentPresetCopy::new(Locale::En);
        for id in ["standard", "ptc", "minimal", "cordis"] {
            let g = preset_guide(id, "system").unwrap();
            assert!(
                guide_examples(&copy.t(g.usage))
                    .iter()
                    .all(|e| !e.title.is_empty())
            );
        }
    }
}
