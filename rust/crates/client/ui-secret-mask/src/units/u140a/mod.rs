//! Masked presentation for recognized credential ranges.
//!
//! Native port of `packages/client/ui-secret-mask`: the credential format
//! tables ([`formats`], [`tables`]), the prefix-pruned scanner ([`scanner`]),
//! the display masks ([`masks`]), the `secret` user-text rule surface
//! [`formats`], the `secretMask` locale dictionaries ([`locales`]), and the
//! GPUI renderer with its per-value reveal control ([`view`]).
//!
//! Integration surface (the plugin `apply` contract from the source package):
//!
//! * registers the `secretMask` dictionaries under [`locales::NS`],
//! * registers the `secret` user-text rule at order 0 ([`rule::create_secret_rule`]),
//! * registers the keyed node renderer at slot `conversation.user.text.node`
//!   with key `secret` and priority 100 ([`RULE`], [`SLOT`], [`PRIORITY`]).
//!
//! The user-text registry, slot registry, and locale runtime those
//! registrations target belong to other crates and do not exist in the Rust
//! tree yet; see README.md for the exact missing hooks.

pub mod formats;
pub mod locales;
pub mod masks;
pub mod rule;
pub mod scanner;
pub mod tables;
pub mod view;

pub use masks::{MASK, VISIBLE_PREFIX, masked};
pub use rule::{SecretRule, UserTextRule, create_secret_rule};
pub use scanner::{CredentialScanner, SecretNode};
pub use view::{MaskSegment, RevealValue, SecretText, split_masked};

use formats::{ADDRESS, KEY_BLOCK, PREFIXED};

/// Node id and slot key contributed by this plugin.
pub const RULE: &str = "secret";
/// Slot the keyed node renderer registers into.
pub const SLOT: &str = "conversation.user.text.node";
/// Priority of the keyed node renderer registration.
pub const PRIORITY: i32 = 100;
/// Services the browser half of the plugin injects: the copy, the node
/// renderer registry, and the user-text rule registry.
pub const INJECT: &[&str] = &["locale", "slots", "uiConversation"];

/// Masking form of a credential range — the literal kinds of the earliest
/// candidate. Kept from the first implementation of this unit; the scanner
/// uses the [`formats`] constants directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Prefixed,
    AddressPassword,
    KeyBlock,
}

impl Format {
    fn kind(self) -> u8 {
        match self {
            Self::Prefixed => PREFIXED,
            Self::AddressPassword => ADDRESS,
            Self::KeyBlock => KEY_BLOCK,
        }
    }
}

/// The display mask of one already-classified credential range `raw`,
/// preserving permitted boundary text and line breaks. Convenience wrapper
/// over [`masks::masked`] for a range that is the whole string.
pub fn mask(raw: &str, format: Format) -> String {
    masked(raw, format.kind(), false, 0, raw.len())
}

/// Per-occurrence reveal state keyed by revision: the conversation adapter
/// supplies a fresh revision when a node's original value changes and keeps
/// one `Reveal` state per occurrence. No raw credential is stored by the
/// reveal state. (The renderer's own state machine, which keys on the value
/// itself like the TypeScript component, is [`view::RevealValue`].)
#[derive(Default)]
pub struct Reveal {
    revision: Option<u64>,
}

impl Reveal {
    pub fn is_revealed(&self, revision: u64, interactive: bool) -> bool {
        interactive && self.revision == Some(revision)
    }

    pub fn toggle(&mut self, revision: u64, interactive: bool) {
        if interactive {
            self.revision = (self.revision != Some(revision)).then_some(revision);
        }
    }

    pub fn display<'a>(
        &self,
        revision: u64,
        interactive: bool,
        raw: &'a str,
        masked: &'a str,
    ) -> &'a str {
        if self.is_revealed(revision, interactive) {
            raw
        } else {
            masked
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_preserve_prefix_or_key_block_boundaries_and_line_breaks() {
        assert_eq!(mask("prefix00aaaa", Format::Prefixed), "prefix00****");
        assert_eq!(mask("a🐋\r\nb", Format::AddressPassword), "**\r\n*");
        assert_eq!(
            mask(
                "-----BEGIN EXAMPLE-----\r\nbody\r\n-----END EXAMPLE-----",
                Format::KeyBlock
            ),
            "-----BEGIN EXAMPLE-----\r\n****\r\n-----END EXAMPLE-----"
        );
        assert_eq!(mask("ABCDE", Format::KeyBlock), "*****");
    }

    #[test]
    fn key_block_mask_matches_the_scanner_semantics() {
        // The backward END scan requires the newline inside the body: a block
        // written on one line, or one whose END line directly follows the
        // BEGIN line break, masks the END line as part of the body.
        let one_line = "-----BEGIN PRIVATE KEY-----abcd-----END PRIVATE KEY-----";
        assert_eq!(mask(one_line, Format::KeyBlock), "*".repeat(one_line.len()));
    }

    #[test]
    fn reveal_is_scoped_to_interactive_rendering_and_the_current_value_revision() {
        let mut reveal = Reveal::default();
        assert_eq!(reveal.display(0, true, "value", "*****"), "*****");
        reveal.toggle(0, true);
        assert_eq!(reveal.display(0, true, "value", "*****"), "value");
        assert_eq!(reveal.display(0, false, "value", "*****"), "*****");
        assert_eq!(reveal.display(1, true, "other", "*****"), "*****");
    }
}
