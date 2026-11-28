//! Pure review-list hub behavior: host keys, empty frames, read settlement, and backoff.

use std::collections::HashMap;

use super::types::{
    ForgeFailure, ForgeFailureCode, ForgeReviewHost, ForgeReviewList, ForgeViewerFilter,
    ForgeViewerList, ForgeViewerSource,
};

pub const FILTERS: [ForgeViewerFilter; 3] = [
    ForgeViewerFilter::Authored,
    ForgeViewerFilter::ReviewRequested,
    ForgeViewerFilter::Involved,
];

/// Identity of one host of one provider, serialized exactly like the TypeScript key.
pub fn host_key(forge: &str, host: &str) -> String {
    serde_json::to_string(&[forge, host]).unwrap_or_else(|_| "[]".into())
}

pub fn empty_list() -> ForgeReviewList {
    ForgeReviewList {
        items: None,
        total: 0,
        fetched_at: None,
        failure: None,
    }
}

/// A host with an empty entry for each list its provider offers.
pub fn empty_host(source: &ForgeViewerSource, host: &str) -> ForgeReviewHost {
    let mut lists = HashMap::new();
    for filter in FILTERS {
        if source.filters.contains(&filter) {
            lists.insert(filter, empty_list());
        }
    }
    ForgeReviewHost {
        forge: source.forge.clone(),
        host: host.to_string(),
        viewer: None,
        lists,
    }
}

fn is_host_failure(code: ForgeFailureCode) -> bool {
    matches!(
        code,
        ForgeFailureCode::Unauthenticated
            | ForgeFailureCode::RateLimited
            | ForgeFailureCode::Unavailable
    )
}

/// Whether a host-wide failure should stop reading its remaining filters in one round.
pub fn stops_host_round(failure: &ForgeFailure) -> bool {
    is_host_failure(failure.code)
}

/// Record one read in a host. A failure preserves the prior items/total/time and replaces only failure.
pub fn settle_list(
    source: &ForgeViewerSource,
    host_name: &str,
    hosts: &mut HashMap<String, ForgeReviewHost>,
    filter: ForgeViewerFilter,
    result: &Result<ForgeViewerList, ForgeFailure>,
    now_ms: u64,
) -> bool {
    let key = host_key(&source.forge, host_name);
    let current = hosts
        .get(&key)
        .cloned()
        .unwrap_or_else(|| empty_host(source, host_name));
    let previous = current
        .lists
        .get(&filter)
        .cloned()
        .unwrap_or_else(empty_list);
    let (list, viewer, success) = match result {
        Ok(read) => (
            ForgeReviewList {
                items: Some(read.items.clone()),
                total: read.total,
                fetched_at: Some(now_ms),
                failure: None,
            },
            Some(read.viewer.clone()),
            true,
        ),
        Err(failure) => (
            ForgeReviewList {
                failure: Some(failure.clone()),
                ..previous
            },
            current.viewer.clone(),
            false,
        ),
    };
    let mut lists = current.lists.clone();
    lists.insert(filter, list);
    hosts.insert(
        key,
        ForgeReviewHost {
            forge: current.forge,
            host: current.host,
            viewer,
            lists,
        },
    );
    success
}

/// Poller delay: the interval after success, exponential backoff after consecutive failures bounded by maximum.
pub fn poller_delay(interval_ms: u64, failures: u32, max_backoff_ms: u64) -> u64 {
    if failures == 0 {
        interval_ms
    } else {
        interval_ms
            .saturating_mul(2u64.saturating_pow(failures.min(31)))
            .min(max_backoff_ms)
    }
}

pub fn count_frame(counts: &HashMap<String, u64>) -> Option<u64> {
    if counts.is_empty() {
        None
    } else {
        Some(counts.values().copied().sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delays_exponentially() {
        assert_eq!(poller_delay(1000, 0, 60000), 1000);
        assert_eq!(poller_delay(1000, 3, 60000), 8000);
        assert_eq!(poller_delay(1000, 10, 60000), 60000)
    }
    #[test]
    fn keys_match_json_pair() {
        assert_eq!(
            host_key("github", "github.com"),
            "[\"github\",\"github.com\"]"
        )
    }
}
