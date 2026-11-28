//! Geometry from `JobsSection.module.css` and the terminal-card overrides the
//! panel applies. Lengths are px; the `--dsw-*` aliases resolve through the
//! prelude palette at paint time.

/// `.list` — rows sit inside the panel section body, which supplies inset and scrolling.
pub mod list {
    /// One row line (`min-height: 28px`).
    pub const ROW_HEIGHT: f32 = 28.0;
    /// `padding: 4px 6px` on `.rowLine`.
    pub const ROW_PADDING_Y: f32 = 4.0;
    pub const ROW_PADDING_X: f32 = 6.0;
    /// `gap: 8px` between the row's cells.
    pub const ROW_GAP: f32 = 8.0;
    /// `.glyph` box (`width: 16px; height: 20px`).
    pub const GLYPH_W: f32 = 16.0;
    pub const GLYPH_H: f32 = 20.0;
    /// `.label` (`font-size: 13px; line-height: 20px`).
    pub const LABEL_SIZE: f32 = 13.0;
    pub const LABEL_LINE: f32 = 20.0;
    /// `.duration` (`font-size: 12px`, tabular-nums).
    pub const DURATION_SIZE: f32 = 12.0;
    /// `.chevron` trailing column (`width: 16px; height: 20px`).
    pub const CHEVRON_W: f32 = 16.0;
    pub const CHEVRON_SIZE: f32 = 14.0;
    /// `.sectionHeader` (`min-height: 24px; margin-top: 4px; padding: 0 6px`).
    pub const SECTION_HEIGHT: f32 = 24.0;
    pub const SECTION_MARGIN_TOP: f32 = 4.0;
    /// Section header divider (`border-top: 0.5px`).
    pub const SECTION_BORDER: f32 = 0.5;
    /// Section toggle/copy (`--dsw-font-xxs-12`: 11px/16px in the type scale;
    /// the jobs rows use the same xxs step as `.notice`).
    pub const SECTION_FONT: f32 = 11.0;
    pub const SECTION_LINE: f32 = 16.0;
    /// `gap: 2px` between the section toggle label and its chevron.
    pub const SECTION_GAP: f32 = 2.0;
    /// Chevron rotation (`rotate(-90deg)` folded, none open) over 120 ms.
    pub const CHEVRON_FOLDED_DEG: f32 = -90.0;
    /// Row chevron open rotation (`rotate(180deg)`).
    pub const CHEVRON_OPEN_DEG: f32 = 180.0;
    pub const TRANSITION_MS: u64 = 120;
}

/// `.stop` — the two-press kill affordance.
pub mod stop {
    /// Plain glyph target (`min-width: 24px; height: 24px; margin: -2px -4px`
    /// overhangs the 20px line so a running row keeps its 28px).
    pub const TARGET: f32 = 24.0;
    pub const MARGIN_Y: f32 = -2.0;
    pub const MARGIN_X: f32 = -4.0;
    /// Armed pill (`height: 20px; padding: 0 6px; gap: 4px; margin: 0`).
    pub const ARMED_HEIGHT: f32 = 20.0;
    pub const ARMED_PADDING_X: f32 = 6.0;
    pub const ARMED_GAP: f32 = 4.0;
    /// `.stopLabel` (`font-size: 11px; line-height: 18px`).
    pub const LABEL_SIZE: f32 = 11.0;
    pub const LABEL_LINE: f32 = 18.0;
    /// Stop glyph size (`IconStopFillRegular size={12}`).
    pub const ICON: f32 = 12.0;
    /// Armed pill tint: `color-mix(error-primary 12%, transparent)`.
    pub const ARMED_ALPHA: f32 = 0.12;
}

/// `.panel` — the expanded output panel.
pub mod panel {
    /// `margin: 2px 6px 6px`.
    pub const MARGIN_TOP: f32 = 2.0;
    pub const MARGIN_X: f32 = 6.0;
    pub const MARGIN_BOTTOM: f32 = 6.0;
    /// `--dsl-terminal-output-max-height: 288px` — the output region scrolls
    /// within a fixed height instead of folding its middle lines.
    pub const OUTPUT_MAX_HEIGHT: f32 = 288.0;
    /// `.notice` (`margin: 0 8px 6px; font-size: 11px; line-height: 16px`).
    pub const NOTICE_MARGIN_X: f32 = 8.0;
    pub const NOTICE_MARGIN_BOTTOM: f32 = 6.0;
    pub const NOTICE_SIZE: f32 = 11.0;
    pub const NOTICE_LINE: f32 = 16.0;
    /// `--dsl-terminal-gutter: 12px` — the row carries the state dot, so the
    /// panel reclaims the dot gutter down to an ordinary content inset.
    pub const GUTTER: f32 = 12.0;
    /// Terminal card density (`border: 0.5px solid border-l1`).
    pub const BORDER: f32 = 0.5;
    /// `--dsl-terminal-line-height: 18px`; the font itself is
    /// `--dsw-font-markdown-code-block-small` (the code-font-size setting,
    /// 11px by default) resolved through `theme.typography.code_font_size`.
    pub const FALLBACK_FONT_SIZE: f32 = 11.0;
    pub const LINE_HEIGHT: f32 = 18.0;
}
