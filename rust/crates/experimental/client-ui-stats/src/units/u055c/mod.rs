//! Statistics table visual contract migrated from `stats.module.css`.
//!
//! GPUI cannot consume CSS custom properties or descendant selectors directly.
//! This unit preserves the source stylesheet byte-for-byte as the canonical
//! design oracle and exposes the measurements/class names as typed values for
//! the native renderer. The copied stylesheet is owned by this migration unit
//! and must stay in sync with the TypeScript source.

/// Canonical source CSS, preserved byte-for-byte for audit and regeneration.
pub const STATS_MODULE_CSS: &str = include_str!("stats.module.css");

/// Composer height fallback used by `.root` (`calc(var(...) + 8px)`).
pub const COMPOSER_HEIGHT_FALLBACK_PX: f32 = 152.0;
/// Additional root bottom spacing added to the composer height.
pub const ROOT_BOTTOM_COMPOSER_GAP_PX: f32 = 8.0;
/// Horizontal scrollport padding.
pub const SCROLL_HORIZONTAL_PADDING_PX: f32 = 20.0;
/// Bottom scrollport padding.
pub const SCROLL_BOTTOM_PADDING_PX: f32 = 16.0;
/// Margin applied to the first child of the scrollport.
pub const FIRST_CHILD_MARGIN_TOP_PX: f32 = 12.0;
/// Empty-state vertical padding.
pub const EMPTY_VERTICAL_PADDING_PX: f32 = 24.0;
/// Header horizontal/vertical cell padding.
pub const HEADER_PADDING_X_PX: f32 = 8.0;
pub const HEADER_PADDING_Y_PX: f32 = 4.0;
/// Turn cell horizontal/vertical padding.
pub const TURN_PADDING_X_PX: f32 = 8.0;
pub const TURN_PADDING_Y_PX: f32 = 6.0;
/// Step row height.
pub const STEP_ROW_HEIGHT_PX: f32 = 30.0;
/// Step first-column left padding including the inset rule.
pub const STEP_FIRST_COLUMN_PADDING_LEFT_PX: f32 = 22.0;
/// Event/compaction row vertical padding.
pub const SYNTHETIC_ROW_PADDING_Y_PX: f32 = 4.0;
/// Step inset rule width.
pub const STEP_INSET_RULE_PX: f32 = 2.0;
/// Hairline border width used throughout the table.
pub const HAIRLINE_PX: f32 = 0.5;
/// Turn bar height.
pub const TURN_BAR_HEIGHT_PX: f32 = 14.0;
/// Step bar height.
pub const STEP_BAR_HEIGHT_PX: f32 = 6.0;
/// Minimum turn-bar width.
pub const TURN_BAR_MIN_WIDTH_PX: f32 = 40.0;
/// Minimum step-bar width.
pub const STEP_BAR_MIN_WIDTH_PX: f32 = 32.0;
/// Time value minimum width.
pub const TIME_VALUE_MIN_WIDTH_PX: f32 = 58.0;
/// Numeric cell minimum width.
pub const NUMERIC_MIN_WIDTH_PX: f32 = 62.0;
/// Pill/chip height.
pub const PILL_HEIGHT_PX: f32 = 19.0;
/// Tool detail block head height.
pub const DETAIL_HEAD_HEIGHT_PX: f32 = 26.0;
/// Maximum answer body height.
pub const ANSWER_BODY_MAX_HEIGHT_PX: f32 = 420.0;
/// Maximum code block height.
pub const CODE_MAX_HEIGHT_PX: f32 = 320.0;
/// Small image thumbnail size.
pub const IMAGE_THUMB_PX: f32 = 76.0;
/// Single-image preview height.
pub const IMAGE_SINGLE_HEIGHT_PX: f32 = 180.0;
/// Maximum prompt text width.
pub const PROMPT_TEXT_MAX_WIDTH_PX: f32 = 260.0;
/// Maximum did clipping width.
pub const DID_CLIP_MAX_WIDTH_PX: f32 = 380.0;
/// Maximum image preview width.
pub const IMAGE_PREVIEW_MAX_WIDTH_PX: f32 = 284.0;
/// Footer horizontal margin.
pub const TOOLBAR_HORIZONTAL_MARGIN_PX: f32 = 20.0;

/// Fixed proportional column widths in source order. Columns 1-3 are scope,
/// prompt and did; columns 4-10 are the seven metric columns; column 11 is time.
pub const COLUMN_WIDTHS_PERCENT: [f32; 11] =
    [13.0, 15.0, 13.5, 5.5, 5.5, 6.5, 6.0, 6.0, 7.5, 6.0, 15.5];

/// CSS-module class keys referenced by the React implementation. Keeping them
/// typed prevents the GPUI adapter from inventing divergent visual states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatsClass {
    Root,
    Scroll,
    Empty,
    Table,
    ThLeft,
    Th,
    TurnRow,
    TurnCell,
    TurnMetric,
    TurnDid,
    PromptCellTurn,
    StepCount,
    Toggle,
    RowToggle,
    Older,
    OlderStatus,
    TurnClock,
    StepRowClickable,
    StepRowError,
    StepCell,
    StepMetric,
    StepDid,
    PromptCell,
    CompactionRow,
    EventRow,
    CompactionTag,
    RowTagWhen,
    StepWhen,
    StepClock,
    StepGap,
    StateRunning,
    StateWarn,
    StateMuted,
    PartialHint,
    DetailHint,
    PromptText,
    PromptClip,
    TriggerPill,
    ImagePill,
    ImagePreview,
    ImageThumb,
    ImageThumbStatus,
    AnswerPreview,
    DidClip,
    ToolName,
    DidHint,
    DidSep,
    DidStat,
    Added,
    Removed,
    CountBadge,
    FailPill,
    Pills,
    Pill,
    PillMuted,
    Dot,
    Mix,
    MixSegment,
    Tone0,
    Tone1,
    Tone2,
    Tone3,
    Tone4,
    Tone5,
    Tone6,
    Tone7,
    Num,
    NumDelta,
    DeltaUp,
    DeltaDown,
    TimeWrap,
    BarTurn,
    BarStep,
    BarFill,
    BarSegment,
    BarTtft,
    BarDecode,
    BarTool,
    BarRest,
    TimeValue,
    TimeRunning,
    MoreCell,
    MoreText,
    Chip,
    ChipOn,
    DetailCell,
    AnswerSection,
    AnswerBody,
    DetailHead,
    DetailTitle,
    DetailActions,
    Block,
    BlockHead,
    BlockHint,
    BlockMeta,
    BlockSub,
    BlockEmpty,
    Copy,
    Code,
    CodeWrap,
    CodeLine,
    DiffAdd,
    DiffDel,
    Toolbar,
    Summary,
    Controls,
    ControlLabel,
    ContextMode,
    TotalsRow,
    TotalsLabel,
    TotalsMeta,
    Button,
    ButtonOff,
}

impl StatsClass {
    /// CSS-module key in the source stylesheet.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Scroll => "scroll",
            Self::Empty => "empty",
            Self::Table => "table",
            Self::ThLeft => "thLeft",
            Self::Th => "th",
            Self::TurnRow => "turnRow",
            Self::TurnCell => "turnCell",
            Self::TurnMetric => "turnMetric",
            Self::TurnDid => "turnDid",
            Self::PromptCellTurn => "promptCellTurn",
            Self::StepCount => "stepCount",
            Self::Toggle => "toggle",
            Self::RowToggle => "rowToggle",
            Self::Older => "older",
            Self::OlderStatus => "olderStatus",
            Self::TurnClock => "turnClock",
            Self::StepRowClickable => "stepRowClickable",
            Self::StepRowError => "stepRowError",
            Self::StepCell => "stepCell",
            Self::StepMetric => "stepMetric",
            Self::StepDid => "stepDid",
            Self::PromptCell => "promptCell",
            Self::CompactionRow => "compactionRow",
            Self::EventRow => "eventRow",
            Self::CompactionTag => "compactionTag",
            Self::RowTagWhen => "rowTagWhen",
            Self::StepWhen => "stepWhen",
            Self::StepClock => "stepClock",
            Self::StepGap => "stepGap",
            Self::StateRunning => "stateRunning",
            Self::StateWarn => "stateWarn",
            Self::StateMuted => "stateMuted",
            Self::PartialHint => "partialHint",
            Self::DetailHint => "detailHint",
            Self::PromptText => "promptText",
            Self::PromptClip => "promptClip",
            Self::TriggerPill => "triggerPill",
            Self::ImagePill => "imagePill",
            Self::ImagePreview => "imagePreview",
            Self::ImageThumb => "imageThumb",
            Self::ImageThumbStatus => "imageThumbStatus",
            Self::AnswerPreview => "answerPreview",
            Self::DidClip => "didClip",
            Self::ToolName => "toolName",
            Self::DidHint => "didHint",
            Self::DidSep => "didSep",
            Self::DidStat => "didStat",
            Self::Added => "added",
            Self::Removed => "removed",
            Self::CountBadge => "countBadge",
            Self::FailPill => "failPill",
            Self::Pills => "pills",
            Self::Pill => "pill",
            Self::PillMuted => "pillMuted",
            Self::Dot => "dot",
            Self::Mix => "mix",
            Self::MixSegment => "mixSegment",
            Self::Tone0 => "tone0",
            Self::Tone1 => "tone1",
            Self::Tone2 => "tone2",
            Self::Tone3 => "tone3",
            Self::Tone4 => "tone4",
            Self::Tone5 => "tone5",
            Self::Tone6 => "tone6",
            Self::Tone7 => "tone7",
            Self::Num => "num",
            Self::NumDelta => "numDelta",
            Self::DeltaUp => "deltaUp",
            Self::DeltaDown => "deltaDown",
            Self::TimeWrap => "timeWrap",
            Self::BarTurn => "barTurn",
            Self::BarStep => "barStep",
            Self::BarFill => "barFill",
            Self::BarSegment => "barSegment",
            Self::BarTtft => "barTtft",
            Self::BarDecode => "barDecode",
            Self::BarTool => "barTool",
            Self::BarRest => "barRest",
            Self::TimeValue => "timeValue",
            Self::TimeRunning => "timeRunning",
            Self::MoreCell => "moreCell",
            Self::MoreText => "moreText",
            Self::Chip => "chip",
            Self::ChipOn => "chipOn",
            Self::DetailCell => "detailCell",
            Self::AnswerSection => "answerSection",
            Self::AnswerBody => "answerBody",
            Self::DetailHead => "detailHead",
            Self::DetailTitle => "detailTitle",
            Self::DetailActions => "detailActions",
            Self::Block => "block",
            Self::BlockHead => "blockHead",
            Self::BlockHint => "blockHint",
            Self::BlockMeta => "blockMeta",
            Self::BlockSub => "blockSub",
            Self::BlockEmpty => "blockEmpty",
            Self::Copy => "copy",
            Self::Code => "code",
            Self::CodeWrap => "codeWrap",
            Self::CodeLine => "codeLine",
            Self::DiffAdd => "diffAdd",
            Self::DiffDel => "diffDel",
            Self::Toolbar => "toolbar",
            Self::Summary => "summary",
            Self::Controls => "controls",
            Self::ControlLabel => "controlLabel",
            Self::ContextMode => "contextMode",
            Self::TotalsRow => "totalsRow",
            Self::TotalsLabel => "totalsLabel",
            Self::TotalsMeta => "totalsMeta",
            Self::Button => "button",
            Self::ButtonOff => "buttonOff",
        }
    }
}

/// Semantic time-bar segments in source order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeBarSegment {
    Ttft,
    Decode,
    Tool,
    Rest,
}

/// Eight deterministic tool-tone indexes used by `.tone0` through `.tone7`.
pub const TOOL_TONE_COUNT: usize = 8;

/// Deterministic tool tone index, matching the source table's cycling palette.
pub fn tool_tone(index: usize) -> StatsClass {
    match index % TOOL_TONE_COUNT {
        0 => StatsClass::Tone0,
        1 => StatsClass::Tone1,
        2 => StatsClass::Tone2,
        3 => StatsClass::Tone3,
        4 => StatsClass::Tone4,
        5 => StatsClass::Tone5,
        6 => StatsClass::Tone6,
        _ => StatsClass::Tone7,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_source_stylesheet_and_key_geometry() {
        assert!(STATS_MODULE_CSS.contains(".root {"));
        assert!(
            STATS_MODULE_CSS
                .contains("padding-bottom: calc(var(--dsh-composer-height, 152px) + 8px);")
        );
        assert!(STATS_MODULE_CSS.contains(".barTtft"));
        assert_eq!(COLUMN_WIDTHS_PERCENT.iter().sum::<f32>(), 100.0);
        assert_eq!(tool_tone(9), StatsClass::Tone1);
    }
}
