//! Chat display preferences and their presentation consequences.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub const CHAT_SETTINGS_NAMESPACE: &str = "ui-chat";
pub const TRANSCRIPT_VIEW_FIELD: &str = "transcriptView";
pub const COLLAPSE_TIMING_FIELD: &str = "collapseTiming";
pub const FOLDED_REPLIES_FIELD: &str = "foldedReplies";
pub const PERFORMANCE_USAGE_FIELD: &str = "performanceUsage";
pub const LINK_OPENING_FIELD: &str = "linkOpening";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CollapseTiming {
    #[default]
    Completion,
    #[serde(rename = "next-input")]
    NextInput,
}

impl CollapseTiming {
    pub const ALL: [Self; 2] = [Self::Completion, Self::NextInput];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::NextInput => "next-input",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "completion" => Some(Self::Completion),
            "next-input" => Some(Self::NextInput),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FoldedReplies {
    #[default]
    All,
    Final,
}

impl FoldedReplies {
    pub const ALL: [Self; 2] = [Self::All, Self::Final];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Final => "final",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "final" => Some(Self::Final),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptViewMode {
    Compact,
    Standard,
    Detailed,
    Verbose,
}

impl Default for TranscriptViewMode {
    fn default() -> Self {
        Self::Detailed
    }
}

impl TranscriptViewMode {
    pub const ALL: [Self; 4] = [Self::Compact, Self::Standard, Self::Detailed, Self::Verbose];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Detailed => "detailed",
            Self::Verbose => "verbose",
        }
    }

    /// Missing and unrecognized modes defer to the client default. The two
    /// removed persisted values (`normal`, `expanded`) read as Detailed but are
    /// never offered or written back.
    pub fn parse_saved(value: Option<&str>, default: Self) -> Self {
        match value {
            Some("compact") => Self::Compact,
            Some("standard") => Self::Standard,
            Some("detailed" | "normal" | "expanded") => Self::Detailed,
            Some("verbose") => Self::Verbose,
            _ => default,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PerformanceUsageMode {
    Compact,
    #[default]
    Detailed,
}

impl PerformanceUsageMode {
    pub const ALL: [Self; 2] = [Self::Compact, Self::Detailed];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Detailed => "detailed",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "compact" => Some(Self::Compact),
            "detailed" => Some(Self::Detailed),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkOpening {
    #[default]
    Sidebar,
    #[serde(rename = "new-tab")]
    NewTab,
}

impl LinkOpening {
    pub const ALL: [Self; 2] = [Self::Sidebar, Self::NewTab];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar",
            Self::NewTab => "new-tab",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sidebar" => Some(Self::Sidebar),
            "new-tab" => Some(Self::NewTab),
            _ => None,
        }
    }
}

/// Durable Chat settings section shared by the Host schema and native scope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatSettings {
    pub transcript_view: Option<String>,
    pub collapse_timing: Option<CollapseTiming>,
    pub folded_replies: Option<FoldedReplies>,
    pub performance_usage: PerformanceUsageMode,
    pub link_opening: LinkOpening,
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            transcript_view: None,
            collapse_timing: None,
            folded_replies: None,
            performance_usage: PerformanceUsageMode::Detailed,
            link_opening: LinkOpening::Sidebar,
        }
    }
}

impl ChatSettings {
    /// Parse a Host/JSON section with the same loose acceptance as the web
    /// settings schema: known legacy values survive, unknown enum values are absent.
    pub fn from_value(value: &Value) -> Self {
        let mut result = Self::default();
        result.transcript_view = value
            .get(TRANSCRIPT_VIEW_FIELD)
            .and_then(Value::as_str)
            .filter(|v| {
                matches!(
                    *v,
                    "compact" | "standard" | "detailed" | "verbose" | "normal" | "expanded"
                )
            })
            .map(str::to_owned);
        result.collapse_timing = value
            .get(COLLAPSE_TIMING_FIELD)
            .and_then(Value::as_str)
            .and_then(CollapseTiming::parse);
        result.folded_replies = value
            .get(FOLDED_REPLIES_FIELD)
            .and_then(Value::as_str)
            .and_then(FoldedReplies::parse);
        result.performance_usage = value
            .get(PERFORMANCE_USAGE_FIELD)
            .and_then(Value::as_str)
            .and_then(PerformanceUsageMode::parse)
            .unwrap_or_default();
        result.link_opening = value
            .get(LINK_OPENING_FIELD)
            .and_then(Value::as_str)
            .and_then(LinkOpening::parse)
            .unwrap_or_default();
        result
    }

    pub fn transcript_mode(&self, default: TranscriptViewMode) -> TranscriptViewMode {
        TranscriptViewMode::parse_saved(self.transcript_view.as_deref(), default)
    }
}

/// Presentation capabilities that one work-details mode enables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatPresentationPolicy {
    pub mode: TranscriptViewMode,
    pub collapse_timing: CollapseTiming,
    pub folded_replies: FoldedReplies,
    pub fold_completed_turns: bool,
    pub step_grouping: StepGrouping,
    pub live_process_detail: bool,
    pub settled_reasoning_preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepGrouping {
    Collapsed,
    History,
    None,
}

/// Resolve a stable policy for one detail mode, collapse timing, and folded-reply choice.
pub fn presentation_policy_for(
    mode: TranscriptViewMode,
    collapse_timing: CollapseTiming,
    folded_replies: FoldedReplies,
) -> ChatPresentationPolicy {
    match mode {
        TranscriptViewMode::Compact => ChatPresentationPolicy {
            mode,
            collapse_timing,
            folded_replies,
            fold_completed_turns: true,
            step_grouping: StepGrouping::Collapsed,
            live_process_detail: false,
            settled_reasoning_preview: false,
        },
        TranscriptViewMode::Standard => ChatPresentationPolicy {
            mode,
            collapse_timing,
            folded_replies,
            fold_completed_turns: true,
            step_grouping: StepGrouping::Collapsed,
            live_process_detail: true,
            settled_reasoning_preview: true,
        },
        TranscriptViewMode::Detailed => ChatPresentationPolicy {
            mode,
            collapse_timing,
            folded_replies,
            fold_completed_turns: true,
            step_grouping: StepGrouping::History,
            live_process_detail: true,
            settled_reasoning_preview: true,
        },
        TranscriptViewMode::Verbose => ChatPresentationPolicy {
            mode,
            collapse_timing,
            folded_replies,
            fold_completed_turns: false,
            step_grouping: StepGrouping::None,
            live_process_detail: false,
            settled_reasoning_preview: true,
        },
    }
}

/// Host configuration facade required by the native settings policy.
/// Implementations are owned by the settings-controller integration lane.
pub trait ChatSettingsHost {
    fn section(&self) -> Option<ChatSettings>;
    fn set(&mut self, field: &'static str, value: &'static str);
}

/// Live work-details preference consumed by Chat and its Settings rows.
pub struct TranscriptViewPolicy<H> {
    host: H,
    default_mode: TranscriptViewMode,
    mode: TranscriptViewMode,
    collapse_timing: CollapseTiming,
    folded_replies: FoldedReplies,
}

impl<H: ChatSettingsHost> TranscriptViewPolicy<H> {
    pub fn new(host: H, default_mode: TranscriptViewMode) -> Self {
        let mut policy = Self {
            host,
            default_mode,
            mode: default_mode,
            collapse_timing: CollapseTiming::Completion,
            folded_replies: FoldedReplies::All,
        };
        policy.adopt();
        policy
    }

    pub fn mode(&self) -> TranscriptViewMode {
        self.mode
    }
    pub fn collapse_timing(&self) -> CollapseTiming {
        self.collapse_timing
    }
    pub fn folded_replies(&self) -> FoldedReplies {
        self.folded_replies
    }

    /// Publish and persist one explicit user choice.
    pub fn set_mode(&mut self, mode: TranscriptViewMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.host.set(TRANSCRIPT_VIEW_FIELD, mode.as_str());
    }

    pub fn set_collapse_timing(&mut self, timing: CollapseTiming) {
        if self.collapse_timing == timing {
            return;
        }
        self.collapse_timing = timing;
        self.host.set(COLLAPSE_TIMING_FIELD, timing.as_str());
    }

    pub fn set_folded_replies(&mut self, replies: FoldedReplies) {
        if self.folded_replies == replies {
            return;
        }
        self.folded_replies = replies;
        self.host.set(FOLDED_REPLIES_FIELD, replies.as_str());
    }

    /// Adopt the latest accepted Host section without writing it back.
    pub fn adopt(&mut self) {
        let Some(section) = self.host.section() else {
            return;
        };
        self.mode = section.transcript_mode(self.default_mode);
        self.collapse_timing = section.collapse_timing.unwrap_or_default();
        self.folded_replies = section.folded_replies.unwrap_or_default();
    }

    pub fn presentation_policy(&self) -> ChatPresentationPolicy {
        presentation_policy_for(self.mode, self.collapse_timing, self.folded_replies)
    }
}

/// Live performance/usage preference, reconciled with accepted Host settings.
pub struct PerformanceUsagePolicy<H> {
    host: H,
    mode: PerformanceUsageMode,
}

impl<H: ChatSettingsHost> PerformanceUsagePolicy<H> {
    pub fn new(host: H) -> Self {
        let mut policy = Self {
            host,
            mode: PerformanceUsageMode::default(),
        };
        policy.adopt();
        policy
    }

    pub fn mode(&self) -> PerformanceUsageMode {
        self.mode
    }

    /// Publish a choice immediately and queue its Host write.
    pub fn set_mode(&mut self, mode: PerformanceUsageMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.host.set(PERFORMANCE_USAGE_FIELD, mode.as_str());
    }

    pub fn adopt(&mut self) {
        if let Some(section) = self.host.section() {
            self.mode = section.performance_usage;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::collections::HashMap;

    #[derive(Default)]
    struct MemoryHost {
        section: Option<ChatSettings>,
        writes: HashMap<&'static str, &'static str>,
    }
    impl ChatSettingsHost for MemoryHost {
        fn section(&self) -> Option<ChatSettings> {
            self.section.clone()
        }
        fn set(&mut self, field: &'static str, value: &'static str) {
            self.writes.insert(field, value);
        }
    }

    #[test]
    fn legacy_transcript_values_read_as_detailed_but_are_not_written() {
        let settings = ChatSettings::from_value(&json!({"transcriptView":"expanded"}));
        assert_eq!(
            settings.transcript_mode(TranscriptViewMode::Standard),
            TranscriptViewMode::Detailed
        );
        let host = MemoryHost {
            section: Some(settings),
            writes: HashMap::new(),
        };
        let mut policy = TranscriptViewPolicy::new(host, TranscriptViewMode::Standard);
        assert_eq!(policy.mode(), TranscriptViewMode::Detailed);
        policy.set_mode(TranscriptViewMode::Compact);
        assert_eq!(
            policy.host.writes.get(TRANSCRIPT_VIEW_FIELD),
            Some(&"compact")
        );
    }

    #[test]
    fn mode_policy_matrix_matches_source() {
        let standard = presentation_policy_for(
            TranscriptViewMode::Standard,
            CollapseTiming::Completion,
            FoldedReplies::All,
        );
        assert!(standard.fold_completed_turns);
        assert_eq!(standard.step_grouping, StepGrouping::Collapsed);
        assert!(standard.live_process_detail);
        let verbose = presentation_policy_for(
            TranscriptViewMode::Verbose,
            CollapseTiming::NextInput,
            FoldedReplies::Final,
        );
        assert!(!verbose.fold_completed_turns);
        assert_eq!(verbose.step_grouping, StepGrouping::None);
        assert!(!verbose.live_process_detail);
    }
}
