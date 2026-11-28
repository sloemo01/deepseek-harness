//! Cache of the file comparisons the Host serves for listed changed files,
//! ported from `client/changes-diff.ts`.
//!
//! Policy parity with the oracle: a comparison is read once and again only
//! after a failure; 404 decodes to `missing` (retained, never retried), other
//! transport or shape failures decode to the retryable `error`, and the
//! loading state is published while the request runs. The re-exported store
//! implements exactly that decode and retention, and the diff state type is
//! shared with the diff view.

pub use crate::units::u167a::diff::ChangesDiffState;
pub use crate::units::u167a::host::ChangesDiffStore;

#[cfg(test)]
mod tests {
    use crate::units::u167a::wire::changes_diff_url;

    #[test]
    fn diff_urls_carry_the_file_index() {
        assert_eq!(
            changes_diff_url("s-1", 42, 3),
            "api/changes.diff?sessionId=s-1&seq=42&index=3"
        );
    }
}
