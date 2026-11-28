//! Fetch-once cache of the change summaries the Host serves for announced
//! `workspace/changes` events, ported from `client/changes-summary.ts`.
//!
//! Policy parity with the oracle: a summary or a missing answer is kept until
//! the connection is replaced; failures decode to `missing` and are never
//! retried (`retryable: () => false`), and a malformed body is `missing`
//! rather than an error state. The re-exported store implements exactly that
//! decode and retention.

pub use crate::units::u167a::host::{ChangesSummaryStore, SummaryState};

#[cfg(test)]
mod tests {
    use crate::units::u167a::wire::changes_summary_url;

    #[test]
    fn summary_urls_key_the_cache() {
        // The store keys states by the exact document-relative URL; pinning
        // the shape here guards the cache contract this scope depends on.
        assert_eq!(
            changes_summary_url("s-1", 42),
            "api/changes.summary?sessionId=s-1&seq=42"
        );
    }
}
