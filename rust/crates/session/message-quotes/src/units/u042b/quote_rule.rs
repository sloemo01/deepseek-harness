//! Markdown blockquotes produce atomic quote nodes and inline separator replacements.
//!
//! Port of `packages/session/message-quotes/src/client/quote-rule.ts`. The
//! oracle returns rule matches in UTF-16 offsets over the immutable message
//! text; this port uses byte offsets (see [`crate::units::u042b::quote_text`]).

use super::quote_text::{message_quote_ranges, quote_text_of};

/// UserText rule id (`quoteRule.id`).
pub const RULE_ID: &str = "quote";

/// Rule ordering relative to other UserText rules (`quoteRule.order`).
pub const RULE_ORDER: i32 = -10;

/// One match produced by [`quote_rule_match`], mirroring the oracle's two
/// node shapes: the atomic `quote` node and the plain `text` node whose
/// `\n\n` separator displays as one inline space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuoteRuleMatch {
    /// `id: 'quote'` — the blockquote span; `text` is its decoded excerpt.
    Quote {
        start: usize,
        end: usize,
        text: String,
    },
    /// `id: 'text'` — a `\n\n` adjacent to a quote, displayed as a single space.
    Separator { start: usize, end: usize },
}

impl QuoteRuleMatch {
    pub fn start(&self) -> usize {
        match self {
            Self::Quote { start, .. } | Self::Separator { start, .. } => *start,
        }
    }

    pub fn end(&self) -> usize {
        match self {
            Self::Quote { end, .. } | Self::Separator { end, .. } => *end,
        }
    }
}

/// The display replacement carried by a separator match (`data.display`).
pub const SEPARATOR_DISPLAY: &str = " ";

/// The original text carried by a separator match (`data.text`).
pub const SEPARATOR_TEXT: &str = "\n\n";

/// Recognize blockquote lines and display adjacent paragraph separators as
/// inline spaces.
///
/// Port of `quoteRule.match(text, from)`: probe, in order, each range's
/// preceding separator position, the range start, and the range end; return
/// the first probe at or after `from` that hits. As in the oracle, a negative
/// preceding-separator probe can never satisfy `start >= from` for the
/// non-negative `from` values the matcher is called with.
pub fn quote_rule_match(text: &str, from: usize) -> Option<QuoteRuleMatch> {
    for range in message_quote_ranges(text) {
        let preceding = range.start.checked_sub(2);
        let probes = [preceding, Some(range.start), Some(range.end)];
        for probe in probes.into_iter().flatten() {
            if probe < from {
                continue;
            }
            if probe == range.start {
                return Some(QuoteRuleMatch::Quote {
                    start: probe,
                    end: range.end,
                    text: quote_text_of(&text[probe..range.end]),
                });
            }
            if text.get(probe..probe + 2) == Some("\n\n") {
                return Some(QuoteRuleMatch::Separator {
                    start: probe,
                    end: probe + 2,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_node_carries_decoded_text() {
        let text = "intro\n\n> quoted line\n\noutro";
        let first = quote_rule_match(text, 0).expect("a match");
        // The first probe hit is the `\n\n` separator before the quote.
        assert_eq!(first, QuoteRuleMatch::Separator { start: 5, end: 7 });
        let second = quote_rule_match(text, first.end()).expect("the quote");
        let QuoteRuleMatch::Quote { start, end, text } = second else {
            panic!("expected a quote node");
        };
        assert_eq!((start, end), (7, 20));
        assert_eq!(text, "quoted line");
        let third = quote_rule_match("intro\n\n> quoted line\n\noutro", end);
        assert_eq!(
            third,
            Some(QuoteRuleMatch::Separator { start: 20, end: 22 })
        );
        assert_eq!(
            quote_rule_match("intro\n\n> quoted line\n\noutro", 22),
            None
        );
    }

    #[test]
    fn quote_at_text_start_has_no_preceding_separator_probe() {
        let text = "> only";
        assert_eq!(
            quote_rule_match(text, 0),
            Some(QuoteRuleMatch::Quote {
                start: 0,
                end: 6,
                text: "only".into(),
            })
        );
    }

    #[test]
    fn probes_before_from_are_skipped() {
        let text = "a\n\n> b";
        // `from` past the separator still reaches the quote node.
        assert_eq!(
            quote_rule_match(text, 3),
            Some(QuoteRuleMatch::Quote {
                start: 3,
                end: 6,
                text: "b".into(),
            })
        );
        // `from` past the quote start skips to the end probe, which is not a separator.
        assert_eq!(quote_rule_match(text, 4), None);
    }

    #[test]
    fn plain_text_has_no_match() {
        assert_eq!(quote_rule_match("nothing quoted here", 0), None);
        assert_eq!(quote_rule_match("a\n\nb", 0), None);
    }

    #[test]
    fn separator_between_two_quotes_is_reported_once_per_scan_direction() {
        let text = "> a\n\n> b";
        // Scanning forward, the first range's end probe hits the separator
        // before the second range is even considered.
        assert_eq!(
            quote_rule_match(text, 0),
            Some(QuoteRuleMatch::Quote {
                start: 0,
                end: 3,
                text: "a".into(),
            })
        );
        assert_eq!(
            quote_rule_match(text, 3),
            Some(QuoteRuleMatch::Separator { start: 3, end: 5 })
        );
        assert_eq!(
            quote_rule_match(text, 5),
            Some(QuoteRuleMatch::Quote {
                start: 5,
                end: 8,
                text: "b".into(),
            })
        );
    }
}
