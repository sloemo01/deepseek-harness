//! The `deliverables` locale namespace, ported from `client/locales.ts`.
//!
//! The dictionaries — zh, en, ja, es, fr, de, ru, pt — are verbatim copy and
//! must not diverge between consumers, so this unit boundary re-exports the
//! sibling unit's single native catalog rather than forking 500 lines of
//! translations. The lookup helpers implement the oracle's `{arg}`
//! interpolation exactly.

pub use crate::units::u167a::locales::{KEYS, NS, lookup, message, tr};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u167a::foundation::Locale;

    #[test]
    fn the_namespace_is_deliverables() {
        assert_eq!(NS, "deliverables");
    }

    #[test]
    fn interpolation_replaces_named_args() {
        let text = tr(Locale::En, "review.title", &[("turn", "7".to_owned())]);
        assert!(text.contains('7'), "title interpolates the turn: {text}");
        assert!(!text.contains("{turn}"));
    }

    #[test]
    fn every_key_resolves_in_english() {
        for &key in KEYS {
            assert!(
                lookup(Locale::En, key).is_some(),
                "missing english copy for {key}"
            );
        }
    }
}
