//! Durable Chat display preferences (`chat-settings.ts`).
//!
//! These are exact wire values: legacy transcript modes are accepted while
//! reading but are never minted as new user choices.

pub use crate::units::u115a::settings::{
    CHAT_SETTINGS_NAMESPACE, COLLAPSE_TIMING_FIELD, ChatSettings, CollapseTiming,
    FOLDED_REPLIES_FIELD, FoldedReplies, LINK_OPENING_FIELD, LinkOpening, PERFORMANCE_USAGE_FIELD,
    PerformanceUsageMode, TRANSCRIPT_VIEW_FIELD, TranscriptViewMode,
};

/// Preserve completion-time folding when no timing preference is saved.
pub const DEFAULT_COLLAPSE_TIMING: CollapseTiming = CollapseTiming::Completion;
/// Keep every Assistant reply visible when no folded-reply preference is saved.
pub const DEFAULT_FOLDED_REPLIES: FoldedReplies = FoldedReplies::All;
/// Default work details for non-Desktop Web clients.
pub const DEFAULT_TRANSCRIPT_VIEW_MODE: TranscriptViewMode = TranscriptViewMode::Detailed;
/// Preserve detailed accounting for users without an explicit preference.
pub const DEFAULT_PERFORMANCE_USAGE: PerformanceUsageMode = PerformanceUsageMode::Detailed;
/// Preserve the built-in browser/native sidebar for users without an explicit preference.
pub const DEFAULT_LINK_OPENING: LinkOpening = LinkOpening::Sidebar;
/// Saved value from the two-mode generation; read as detailed, never written back.
pub const LEGACY_TRANSCRIPT_VIEW_MODE: &str = "normal";
/// Saved expanded values read as detailed, never written back.
pub const LEGACY_EXPANDED_TRANSCRIPT_VIEW_MODE: &str = "expanded";

/// Current values offered for work details, in user-interface order.
pub const TRANSCRIPT_VIEW_MODES: [TranscriptViewMode; 4] = TranscriptViewMode::ALL;
/// Available completed-Turn collapse timings.
pub const COLLAPSE_TIMINGS: [CollapseTiming; 2] = CollapseTiming::ALL;
/// Replies that may stay visible in a folded Turn.
pub const FOLDED_REPLIES: [FoldedReplies; 2] = FoldedReplies::ALL;
/// Performance and usage detail levels accepted by user settings.
pub const PERFORMANCE_USAGE_MODES: [PerformanceUsageMode; 2] = PerformanceUsageMode::ALL;

/// Validate the durable transcript-view member. Unknown values are absent,
/// matching the loose schemastery union used by the browser scope.
pub fn parse_transcript_view_setting(value: &str) -> Option<TranscriptViewMode> {
    match value {
        "compact" => Some(TranscriptViewMode::Compact),
        "standard" => Some(TranscriptViewMode::Standard),
        "detailed" | LEGACY_TRANSCRIPT_VIEW_MODE | LEGACY_EXPANDED_TRANSCRIPT_VIEW_MODE => {
            Some(TranscriptViewMode::Detailed)
        }
        "verbose" => Some(TranscriptViewMode::Verbose),
        _ => None,
    }
}
