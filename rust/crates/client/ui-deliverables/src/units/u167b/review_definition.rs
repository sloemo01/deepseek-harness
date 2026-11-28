//! The `changes-review` tab type definition, ported from
//! `client/review-definition.ts`.
//!
//! The type claims the `dsh-resource://changes-review/session/…` addresses
//! the changed-files card mints; the Session and the event sequence in the
//! address identify the content, and the turn they carry names the tab. The
//! sidebar registry seam is a cross-lane dependency, so registration lives in
//! the composition adapter while the definition facts are unit-owned here.

use crate::units::u167a::foundation::Locale;
use crate::units::u167a::wire::{self, CHANGES_REVIEW_ID, CHANGES_REVIEW_KIND};

pub use crate::units::u167a::registration::ChangesReviewDefinition;
pub use crate::units::u167a::review::changes_review_title;

/// The tab kind this package owns.
pub const KIND: &str = CHANGES_REVIEW_KIND;
/// This implementation's identity in the tab system.
pub const ID: &str = CHANGES_REVIEW_ID;
/// The claimed address pattern, verbatim from the oracle.
pub const PATTERN: &str = "dsh-resource://changes-review/**";
/// The oracle's registry priority for the type.
pub const PRIORITY: &str = "builtin";

/// `canOpen`: the address parses as a changes-review coordinate triple.
pub fn can_open(address: &str) -> bool {
    wire::parse_changes_review_address(address).is_some()
}

/// `title`: the localized `review.title` carrying the turn, or the raw
/// address when it does not parse — read fresh on every call, so a locale
/// change renames open tabs exactly like the oracle's closure over `t`.
pub fn title(locale: Locale, address: &str) -> String {
    changes_review_title(locale, address)
}

/// The file a review opens on: the original index in the summary's files
/// array, when the navigation carried one.
pub use crate::units::u167a::review::navigated_index;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definition_facts_match_the_oracle() {
        assert_eq!(KIND, "changes-review");
        assert_eq!(ID, "@deepseek-ai/dsh-client-ui-deliverables");
        assert!(can_open("dsh-resource://changes-review/session/s-1/42/3"));
        assert!(!can_open("dsh-resource://other/session/s-1/42/3"));
        assert!(!can_open("not a resource"));
    }
}
