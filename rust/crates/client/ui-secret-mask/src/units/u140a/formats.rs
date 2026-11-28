//! The credential formats the matcher recognizes, as data: the literal each
//! format begins with, how its candidate is validated, and the ASCII character
//! classes those checks use. [`crate::units::u140a::tables`] derives lookup
//! tables from this list on first use.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/credential-formats.ts`.

// Character classes of one ASCII code unit, as bits.
/// `[A-Za-z0-9_-]`
pub const KEY: u16 = 1;
/// `[A-Za-z0-9]`
pub const ALNUM: u16 = 2;
/// `\w`
pub const WORD: u16 = 4;
/// `[A-Za-z0-9-]`
pub const ALNUM_DASH: u16 = 8;
/// `[A-Z0-9]`
pub const UPPER_ALNUM: u16 = 16;
/// `[A-Z0-9 ]`
pub const LABEL: u16 = 32;
/// `[a-z0-9+.-]`
pub const SCHEME: u16 = 64;
/// `[a-z]`
pub const LOWER: u16 = 128;
/// `[^\s/:@?#]`
pub const USER: u16 = 256;
/// `[^\s/@?#]`
pub const PASSWORD: u16 = 512;

// Literal kinds. Same-start candidates resolve by ascending kind, so a token
// used as an address password is masked completely.
/// A private key block from its `-----BEGIN` line.
pub const KEY_BLOCK: u8 = 0;
/// The password of an address that carries credentials.
pub const ADDRESS: u8 = 1;
/// A provider key or token after its fixed prefix.
pub const PREFIXED: u8 = 2;

// Shapes of a prefixed format's character run after its literal.
/// The whole run, at least `min`.
pub const RUN: u8 = 0;
/// `min` to `max`, then `\b`.
pub const BOUNDED: u8 = 1;
/// At least `min`, with a digit among the first 256.
pub const SK: u8 = 2;
/// Exactly `min`.
pub const GOOGLE: u8 = 3;
/// Three runs joined by `.eyJ` and `.`.
pub const JWT: u8 = 4;

/// One recognized format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CredentialFormat {
    /// ASCII literal the candidate begins with; no literal occurs inside another.
    pub literal: &'static str,
    pub kind: u8,
    /// Prefixed formats only: how the run after the literal is validated.
    pub shape: u8,
    /// Prefixed formats only: the class bit of the run after the literal.
    pub run: u16,
    pub min: usize,
    pub max: usize,
}

const fn prefixed(
    literal: &'static str,
    shape: u8,
    run: u16,
    min: usize,
    max: usize,
) -> CredentialFormat {
    CredentialFormat {
        literal,
        kind: PREFIXED,
        shape,
        run,
        min,
        max,
    }
}

const fn prefixed_run(literal: &'static str, shape: u8, run: u16, min: usize) -> CredentialFormat {
    prefixed(literal, shape, run, min, 0)
}

/// Every prefixed format matches more than the 8 characters a mask leaves readable.
pub const CREDENTIAL_FORMATS: &[CredentialFormat] = &[
    CredentialFormat {
        literal: "-----BEGIN ",
        kind: KEY_BLOCK,
        shape: RUN,
        run: 0,
        min: 0,
        max: 0,
    },
    CredentialFormat {
        literal: "://",
        kind: ADDRESS,
        shape: RUN,
        run: 0,
        min: 0,
        max: 0,
    },
    // Model services: `sk-` keys carry a digit, which hyphenated identifiers rarely do.
    prefixed_run("sk-", SK, KEY, 20),
    prefixed_run("AIza", GOOGLE, KEY, 35),
    // Code hosting and package registries.
    prefixed_run("ghp_", RUN, ALNUM, 36),
    prefixed_run("gho_", RUN, ALNUM, 36),
    prefixed_run("ghu_", RUN, ALNUM, 36),
    prefixed_run("ghs_", RUN, ALNUM, 36),
    prefixed_run("ghr_", RUN, ALNUM, 36),
    prefixed_run("github_pat_", RUN, WORD, 22),
    prefixed_run("glpat-", RUN, KEY, 20),
    prefixed_run("npm_", RUN, ALNUM, 36),
    prefixed_run("hf_", RUN, ALNUM, 30),
    // Cloud access key IDs.
    prefixed("AKIA", BOUNDED, UPPER_ALNUM, 16, 16),
    prefixed("ASIA", BOUNDED, UPPER_ALNUM, 16, 16),
    prefixed("LTAI", BOUNDED, ALNUM, 12, 20),
    prefixed("AKID", BOUNDED, ALNUM, 28, 36),
    // Collaboration and payment services.
    prefixed_run("xoxa-", RUN, ALNUM_DASH, 10),
    prefixed_run("xoxb-", RUN, ALNUM_DASH, 10),
    prefixed_run("xoxp-", RUN, ALNUM_DASH, 10),
    prefixed_run("xoxr-", RUN, ALNUM_DASH, 10),
    prefixed_run("xoxs-", RUN, ALNUM_DASH, 10),
    prefixed_run("sk_live_", RUN, ALNUM, 16),
    prefixed_run("sk_test_", RUN, ALNUM, 16),
    prefixed_run("rk_live_", RUN, ALNUM, 16),
    prefixed_run("rk_test_", RUN, ALNUM, 16),
    prefixed_run("whsec_", RUN, ALNUM, 24),
    prefixed("eyJ", JWT, KEY, 8, 2048),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_literal_is_a_prefix_of_another() {
        for (a, one) in CREDENTIAL_FORMATS.iter().enumerate() {
            for (b, other) in CREDENTIAL_FORMATS.iter().enumerate() {
                if a != b {
                    assert!(
                        !other.literal.starts_with(one.literal),
                        "{:?} prefixes {:?}",
                        one.literal,
                        other.literal
                    );
                }
            }
        }
    }

    #[test]
    fn every_prefixed_format_exceeds_the_visible_prefix() {
        for format in CREDENTIAL_FORMATS {
            if format.kind == PREFIXED {
                assert!(format.literal.len() + format.min > 8, "{}", format.literal);
            }
        }
    }
}
