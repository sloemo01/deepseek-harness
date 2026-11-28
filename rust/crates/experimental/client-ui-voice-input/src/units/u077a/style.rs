//! Structured form of every rule in `VoiceInput.module.css`.
//!
//! GPUI does not evaluate CSS; these ordered rules are the authoritative style
//! contract consumed by native render adapters. Property values are preserved
//! verbatim, including semantic theme-token references and media conditions.

/// One stylesheet rule with an optional enclosing media query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceCssRule {
    pub selector: &'static str,
    pub media: Option<&'static str>,
    pub properties: &'static [(&'static str, &'static str)],
}

/// Complete ordered stylesheet, preserving cascade order from the oracle.
pub static VOICE_INPUT_CSS: &[VoiceCssRule] = &[
    VoiceCssRule {
        selector: ".trigger",
        media: None,
        properties: &[("width", "28px"), ("padding", "0"), ("flex", "none")],
    },
    VoiceCssRule {
        selector: ".triggerAnchor",
        media: None,
        properties: &[("display", "inline-flex"), ("flex", "none")],
    },
    VoiceCssRule {
        selector: ".captureRow",
        media: None,
        properties: &[
            ("display", "flex"),
            ("align-items", "center"),
            ("gap", "12px"),
            ("width", "100%"),
            ("min-width", "0"),
            ("min-height", "34px"),
        ],
    },
    VoiceCssRule {
        selector: ".roundButton",
        media: None,
        properties: &[
            ("width", "32px"),
            ("height", "32px"),
            ("padding", "0"),
            ("border-radius", "50%"),
            ("corner-shape", "round"),
            ("flex", "none"),
            ("background", "var(--dsw-specific-selector)"),
        ],
    },
    VoiceCssRule {
        selector: ".roundButton:hover:not(:disabled)",
        media: Some("(hover: hover)"),
        properties: &[("background", "var(--dsw-alias-interactive-bg-hover-solid)")],
    },
    VoiceCssRule {
        selector: ".waveform",
        media: None,
        properties: &[
            ("display", "block"),
            ("flex", "1"),
            ("width", "0"),
            ("height", "24px"),
            ("min-width", "24px"),
            ("color", "var(--dsw-alias-label-secondary)"),
        ],
    },
    VoiceCssRule {
        selector: ".activityMessage",
        media: None,
        properties: &[
            ("display", "flex"),
            ("align-items", "center"),
            ("gap", "8px"),
            ("flex", "1"),
            ("min-width", "0"),
            ("font-size", "12px"),
            ("color", "var(--dsw-alias-label-secondary)"),
            ("overflow", "hidden"),
            ("white-space", "nowrap"),
            ("text-overflow", "ellipsis"),
        ],
    },
    VoiceCssRule {
        selector: ".inlineAction",
        media: None,
        properties: &[("flex", "none")],
    },
    VoiceCssRule {
        selector: ".preparation",
        media: None,
        properties: &[
            ("display", "flex"),
            ("flex-direction", "column"),
            ("gap", "10px"),
            ("padding", "14px"),
            ("margin", "12px 0"),
            ("border", "0.5px solid var(--dsw-alias-border-l1)"),
            ("border-radius", "10px"),
            ("font-size", "13px"),
        ],
    },
    VoiceCssRule {
        selector: ".preparation p",
        media: None,
        properties: &[("margin", "0")],
    },
    VoiceCssRule {
        selector: ".preparationActions",
        media: None,
        properties: &[("display", "flex"), ("gap", "8px")],
    },
    VoiceCssRule {
        selector: ".preparationActions:empty",
        media: None,
        properties: &[("display", "none")],
    },
    VoiceCssRule {
        selector: ".preparationError",
        media: None,
        properties: &[
            ("color", "var(--dsw-alias-state-error-primary)"),
            ("overflow-wrap", "anywhere"),
            ("font-size", "12px"),
        ],
    },
    VoiceCssRule {
        selector: ".downloadFailure",
        media: None,
        properties: &[
            ("display", "grid"),
            ("gap", "6px"),
            ("overflow-wrap", "anywhere"),
        ],
    },
    VoiceCssRule {
        selector: ".summaryRow",
        media: None,
        properties: &[
            ("min-height", "28px"),
            ("height", "auto"),
            ("flex-wrap", "wrap"),
            ("gap", "4px"),
        ],
    },
    VoiceCssRule {
        selector: ".summaryTitle",
        media: None,
        properties: &[("flex", "1"), ("min-width", "0")],
    },
    VoiceCssRule {
        selector: ".metric",
        media: None,
        properties: &[
            ("font-size", "12px"),
            ("color", "var(--dsw-alias-label-tertiary)"),
        ],
    },
    VoiceCssRule {
        selector: ".progress",
        media: None,
        properties: &[
            ("width", "100%"),
            ("height", "6px"),
            ("accent-color", "var(--dsw-alias-state-business-primary)"),
        ],
    },
    VoiceCssRule {
        selector: ".steps",
        media: None,
        properties: &[
            ("list-style", "none"),
            ("display", "flex"),
            ("flex-direction", "column"),
            ("gap", "14px"),
            ("padding", "16px 0 2px"),
            ("margin", "0"),
        ],
    },
    VoiceCssRule {
        selector: ".steps li",
        media: None,
        properties: &[
            ("display", "flex"),
            ("align-items", "flex-start"),
            ("gap", "10px"),
            ("line-height", "18px"),
        ],
    },
    VoiceCssRule {
        selector: ".steps li > :first-child",
        media: None,
        properties: &[("margin-top", "1px")],
    },
    VoiceCssRule {
        selector: ".steps li[data-step-state='pending']",
        media: None,
        properties: &[("color", "var(--dsw-alias-label-tertiary)")],
    },
    VoiceCssRule {
        selector: ".stepBody",
        media: None,
        properties: &[("flex", "1"), ("min-width", "0")],
    },
    VoiceCssRule {
        selector: ".stepProgress",
        media: None,
        properties: &[
            ("display", "flex"),
            ("flex-direction", "column"),
            ("gap", "6px"),
            ("margin-top", "6px"),
        ],
    },
    VoiceCssRule {
        selector: ".stepProgress small",
        media: None,
        properties: &[
            ("font-size", "11px"),
            ("color", "var(--dsw-alias-label-tertiary)"),
            ("overflow-wrap", "anywhere"),
        ],
    },
    VoiceCssRule {
        selector: ".preferences",
        media: None,
        properties: &[
            ("display", "grid"),
            ("gap", "12px"),
            ("font-size", "13px"),
            ("margin", "18px 0"),
        ],
    },
    VoiceCssRule {
        selector: ".deviceRow, .preferences label, .sourceChoice label",
        media: None,
        properties: &[
            ("display", "grid"),
            ("grid-template-columns", "100px minmax(120px, 280px)"),
            ("align-items", "center"),
            ("gap", "12px"),
        ],
    },
    VoiceCssRule {
        selector: ".preferences select, .sourceChoice select",
        media: None,
        properties: &[
            ("border", "0.5px solid var(--dsw-alias-border-l1)"),
            ("border-radius", "6px"),
            ("padding", "6px 10px"),
            ("background", "transparent"),
            ("color", "inherit"),
            ("font", "inherit"),
        ],
    },
    VoiceCssRule {
        selector: ".sourceChoice",
        media: None,
        properties: &[("display", "grid"), ("gap", "6px")],
    },
    VoiceCssRule {
        selector: ".preferences p",
        media: None,
        properties: &[("margin", "0")],
    },
    VoiceCssRule {
        selector: ".settingsCard",
        media: None,
        properties: &[
            ("list-style", "none"),
            ("padding", "16px"),
            ("border", "0.5px solid var(--dsw-alias-border-l1)"),
            ("border-radius", "10px"),
        ],
    },
    VoiceCssRule {
        selector: ".settingsCard > p",
        media: None,
        properties: &[
            ("font-size", "13px"),
            ("color", "var(--dsw-alias-label-secondary)"),
            ("margin", "8px 0 0"),
        ],
    },
    VoiceCssRule {
        selector: ".setupEstimate",
        media: None,
        properties: &[
            ("display", "grid"),
            ("gap", "10px"),
            ("padding", "12px"),
            ("border-radius", "8px"),
            ("background", "var(--dsw-alias-interactive-bg-hover)"),
            ("color", "var(--dsw-alias-label-secondary)"),
            ("line-height", "1.6"),
        ],
    },
    VoiceCssRule {
        selector: ".setupEstimate dl",
        media: None,
        properties: &[("display", "grid"), ("gap", "6px"), ("margin", "0")],
    },
    VoiceCssRule {
        selector: ".setupEstimate dl > div",
        media: None,
        properties: &[
            ("display", "grid"),
            ("grid-template-columns", "72px minmax(0, 1fr)"),
            ("gap", "10px"),
        ],
    },
    VoiceCssRule {
        selector: ".setupEstimate dt",
        media: None,
        properties: &[("color", "var(--dsw-alias-label-tertiary)")],
    },
    VoiceCssRule {
        selector: ".setupEstimate dd",
        media: None,
        properties: &[("margin", "0")],
    },
    VoiceCssRule {
        selector: ".setupEstimate small",
        media: None,
        properties: &[
            ("color", "var(--dsw-alias-label-tertiary)"),
            ("font-size", "12px"),
        ],
    },
    VoiceCssRule {
        selector: ".deviceField",
        media: None,
        properties: &[
            ("position", "relative"),
            ("display", "block"),
            ("min-width", "0"),
        ],
    },
    VoiceCssRule {
        selector: ".deviceField select",
        media: None,
        properties: &[("width", "100%")],
    },
    VoiceCssRule {
        selector: ".deviceField select.deviceSelectMeter",
        media: None,
        properties: &[("padding-right", "72px")],
    },
    VoiceCssRule {
        selector: ".deviceMeter",
        media: None,
        properties: &[
            ("position", "absolute"),
            ("top", "50%"),
            ("right", "24px"),
            ("display", "inline-flex"),
            ("transform", "translateY(-50%)"),
            ("pointer-events", "none"),
        ],
    },
    VoiceCssRule {
        selector: ".deviceError",
        media: None,
        properties: &[
            ("grid-column", "2"),
            ("min-width", "0"),
            ("color", "var(--dsw-alias-state-error-primary)"),
            ("overflow-wrap", "anywhere"),
            ("font-size", "12px"),
        ],
    },
    VoiceCssRule {
        selector: ".inputLevel",
        media: None,
        properties: &[
            ("display", "inline-flex"),
            ("align-items", "center"),
            ("gap", "3px"),
            ("flex", "none"),
        ],
    },
    VoiceCssRule {
        selector: ".inputLevel > span",
        media: None,
        properties: &[
            ("width", "3px"),
            ("height", "12px"),
            ("border-radius", "1px"),
            ("background", "var(--dsw-alias-border-l1)"),
        ],
    },
    VoiceCssRule {
        selector: ".inputLevel > span[data-active='true']",
        media: None,
        properties: &[("background", "var(--dsw-alias-state-success-primary)")],
    },
    VoiceCssRule {
        selector: ".deviceRow, .preferences label, .sourceChoice label",
        media: Some("(max-width: 480px)"),
        properties: &[("grid-template-columns", "minmax(0, 1fr)"), ("gap", "6px")],
    },
    VoiceCssRule {
        selector: ".deviceError",
        media: Some("(max-width: 480px)"),
        properties: &[("grid-column", "1")],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_is_complete_and_preserves_cascade_order() {
        assert_eq!(VOICE_INPUT_CSS.len(), 48);
        assert_eq!(VOICE_INPUT_CSS[0].selector, ".trigger");
        assert_eq!(VOICE_INPUT_CSS[4].media, Some("(hover: hover)"));
        assert!(
            VOICE_INPUT_CSS
                .iter()
                .any(|rule| rule.selector == ".deviceMeter")
        );
        assert_eq!(
            VOICE_INPUT_CSS.last().unwrap().properties,
            &[("grid-column", "1")]
        );
    }
}
