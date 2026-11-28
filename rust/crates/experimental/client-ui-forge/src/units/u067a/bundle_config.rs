//! The browser-bundle configuration of the oracle package
//! (`packages/experimental/client-ui-forge/tsdown.config.ts`), preserved as
//! data. The native product has no TypeScript bundling step; the
//! configuration's externally visible content is which entries the browser
//! bundle exposed and that the bundle included the host phase.

/// Entries the oracle browser bundle exposed: `clientBundle(import.meta.dirname, entries, { hostPhase: true })`.
pub const CLIENT_BUNDLE_ENTRIES: &[&str] = &["lib/types/index.js"];

/// Whether the oracle browser bundle included the host phase.
pub const CLIENT_BUNDLE_HOST_PHASE: bool = true;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_match_the_oracle() {
        assert_eq!(CLIENT_BUNDLE_ENTRIES, &["lib/types/index.js"]);
        assert!(CLIENT_BUNDLE_HOST_PHASE);
    }
}
