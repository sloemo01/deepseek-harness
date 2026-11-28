//! Review-page list hub state and read rounds.
//!
//! Polling ownership is runtime-specific in Rust (GPUI executor versus host
//! service runtime), so this unit implements the exact round semantics and
//! exposes state transitions to the integration layer rather than hiding a
//! second runtime inside the crate.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;

use crate::units::u044::types::{
    ForgeFailure, ForgeFailureCode, ForgeReviewCountFrame, ForgeReviewFrame, ForgeReviewHost,
    ForgeReviewList, ForgeViewerFilter, ForgeViewerList, ForgeViewerQuery, ForgeViewerSource,
    ViewerRepository,
};

/// The lists in the order the page reads and shows them.
pub const FILTERS: [ForgeViewerFilter; 3] = [
    ForgeViewerFilter::ReviewRequested,
    ForgeViewerFilter::Authored,
    ForgeViewerFilter::Involved,
];

/// One repository to list in, or `None` for every repository.
pub type ViewerScope = Option<ViewerRepository>;

/// Cadence and size of the reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerListTiming {
    pub list_interval_ms: u64,
    pub count_interval_ms: u64,
    pub max_backoff_ms: u64,
    pub page_size: u32,
}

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

/// Whether a host-wide failure stops reading its remaining filters in one round.
pub fn stops_host_round(failure: &ForgeFailure) -> bool {
    is_host_failure(failure.code)
}

/// The mutable lists of one repository scope.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScopeState {
    pub hosts: HashMap<String, ForgeReviewHost>,
    pub reading: bool,
}

impl ScopeState {
    /// Complete frame in provider order; absent hosts receive their empty frame.
    pub fn frame(&self, order: &[ForgeViewerSource]) -> ForgeReviewFrame {
        let mut hosts = Vec::new();
        for source in order {
            for host in &source.hosts {
                hosts.push(
                    self.hosts
                        .get(&host_key(&source.forge, host))
                        .cloned()
                        .unwrap_or_else(|| empty_host(source, host)),
                );
            }
        }
        ForgeReviewFrame {
            hosts,
            reading: self.reading,
        }
    }
}

/// Record one read. Failure preserves prior items/total/time and replaces only failure.
pub fn settle_list(
    scope: &mut ScopeState,
    source: &ForgeViewerSource,
    host_name: &str,
    filter: ForgeViewerFilter,
    result: Result<&ForgeViewerList, &ForgeFailure>,
    now_ms: u64,
) -> bool {
    let key = host_key(&source.forge, host_name);
    let current = scope
        .hosts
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
    scope.hosts.insert(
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

/// Poller delay: interval after success, exponential backoff after consecutive failures bounded by maximum.
pub fn poller_delay(interval_ms: u64, failures: u32, max_backoff_ms: u64) -> u64 {
    if failures == 0 {
        interval_ms
    } else {
        interval_ms
            .saturating_mul(2u64.saturating_pow(failures.min(31)))
            .min(max_backoff_ms)
    }
}

/// Navigation count frame: absent until the first host count exists.
pub fn count_frame(counts: &HashMap<String, u64>) -> ForgeReviewCountFrame {
    ForgeReviewCountFrame {
        review_requested: (!counts.is_empty()).then(|| counts.values().copied().sum()),
    }
}

/// Narrow async registry boundary used by read rounds.
#[async_trait]
pub trait ViewerListBackend: Send + Sync {
    fn sources(&self) -> Vec<ForgeViewerSource>;
    async fn list(
        &self,
        forge: &str,
        query: ForgeViewerQuery,
    ) -> Result<ForgeViewerList, ForgeFailure>;
    async fn count(
        &self,
        forge: &str,
        host: &str,
    ) -> Result<HashMap<ForgeViewerFilter, u64>, ForgeFailure>;
    fn report(&self, error: String);
}

/// One settled list read produced by a host round.
#[derive(Clone, Debug)]
pub struct HostSettlement {
    pub source: ForgeViewerSource,
    pub host: String,
    pub filter: ForgeViewerFilter,
    pub result: Result<ForgeViewerList, ForgeFailure>,
}

/// Read one host's offered lists sequentially. A host-wide failure is reused
/// for the remaining filters without issuing reads that would meet it again.
pub async fn read_host_once(
    backend: &impl ViewerListBackend,
    source: ForgeViewerSource,
    host: String,
    repository: ViewerScope,
    page_size: u32,
) -> (Vec<HostSettlement>, bool) {
    let mut settlements = Vec::new();
    let mut succeeded = true;
    let mut host_failure: Option<ForgeFailure> = None;
    for filter in FILTERS {
        if !source.filters.contains(&filter) {
            continue;
        }
        let result = if let Some(failure) = &host_failure {
            Err(failure.clone())
        } else {
            let query = ForgeViewerQuery {
                host: host.clone(),
                filter,
                repository: repository.clone(),
                limit: source.max_items.min(page_size),
            };
            backend.list(&source.forge, query).await
        };
        if let Err(failure) = &result
            && is_host_failure(failure.code)
        {
            host_failure = Some(failure.clone());
        }
        succeeded &= result.is_ok();
        settlements.push(HostSettlement {
            source: source.clone(),
            host: host.clone(),
            filter,
            result,
        });
    }
    (settlements, succeeded)
}

/// Read every host in parallel while each host reads its own lists sequentially.
pub async fn read_scope_round(
    backend: &impl ViewerListBackend,
    scope: &mut ScopeState,
    counts: &mut HashMap<String, u64>,
    repository: ViewerScope,
    page_size: u32,
    now_ms: u64,
) -> bool {
    let order = backend.sources();
    scope.reading = true;
    let tasks = order.iter().flat_map(|source| {
        source.hosts.iter().map(|host| {
            let source = source.clone();
            let host = host.clone();
            let repository = repository.clone();
            async move { read_host_once(backend, source, host, repository, page_size).await }
        })
    });
    let results = futures::future::join_all(tasks).await;
    let mut all_succeeded = true;
    for (settlements, host_succeeded) in results {
        all_succeeded &= host_succeeded;
        for settlement in settlements {
            let success = settle_list(
                scope,
                &settlement.source,
                &settlement.host,
                settlement.filter,
                settlement.result.as_ref().map_err(|failure| failure),
                now_ms,
            );
            all_succeeded &= success;
            if repository.is_none()
                && settlement.filter == ForgeViewerFilter::ReviewRequested
                && let Ok(read) = &settlement.result
            {
                counts.insert(
                    host_key(&settlement.source.forge, &settlement.host),
                    read.total,
                );
            }
        }
    }
    scope.reading = false;
    all_succeeded
}

/// Read the review-requested count of every host once.
pub async fn read_count_round(
    backend: &impl ViewerListBackend,
    counts: &mut HashMap<String, u64>,
) -> bool {
    let sources = backend.sources();
    let tasks = sources.iter().flat_map(|source| {
        source.hosts.iter().map(|host| {
            let source = source.clone();
            let host = host.clone();
            async move {
                if !source.filters.contains(&ForgeViewerFilter::ReviewRequested) {
                    return (host_key(&source.forge, &host), None, true);
                }
                match backend.count(&source.forge, &host).await {
                    Ok(read) => (
                        host_key(&source.forge, &host),
                        Some(
                            read.get(&ForgeViewerFilter::ReviewRequested)
                                .copied()
                                .unwrap_or(0),
                        ),
                        true,
                    ),
                    Err(_) => (host_key(&source.forge, &host), None, false),
                }
            }
        })
    });
    let results = futures::future::join_all(tasks).await;
    let mut succeeded = true;
    for (key, value, ok) in results {
        if let Some(value) = value {
            counts.insert(key, value);
        }
        succeeded &= ok;
    }
    succeeded
}

/// Forget hosts no longer offered by any provider.
pub fn prune_sources(
    scope: &mut ScopeState,
    counts: &mut HashMap<String, u64>,
    sources: &[ForgeViewerSource],
) {
    let current: HashSet<String> = sources
        .iter()
        .flat_map(|source| {
            source
                .hosts
                .iter()
                .map(|host| host_key(&source.forge, host))
        })
        .collect();
    scope.hosts.retain(|key, _| current.contains(key));
    counts.retain(|key, _| current.contains(key));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> ForgeViewerSource {
        ForgeViewerSource {
            forge: "github".into(),
            hosts: vec!["github.com".into()],
            filters: HashSet::from([
                ForgeViewerFilter::ReviewRequested,
                ForgeViewerFilter::Authored,
                ForgeViewerFilter::Involved,
            ]),
            max_items: 50,
        }
    }

    #[test]
    fn keys_match_json_pair() {
        assert_eq!(
            host_key("github", "github.com"),
            "[\"github\",\"github.com\"]"
        );
    }

    #[test]
    fn empty_host_contains_offered_filters_in_read_order() {
        let host = empty_host(&source(), "github.com");
        assert_eq!(host.lists.len(), 3);
        assert!(host.lists.contains_key(&ForgeViewerFilter::ReviewRequested));
    }

    #[test]
    fn delays_exponentially() {
        assert_eq!(poller_delay(1000, 0, 60000), 1000);
        assert_eq!(poller_delay(1000, 3, 60000), 8000);
        assert_eq!(poller_delay(1000, 10, 60000), 60000);
    }

    #[test]
    fn failure_preserves_prior_items() {
        let mut scope = ScopeState::default();
        let source = source();
        let list = ForgeViewerList {
            viewer: "me".into(),
            items: Vec::new(),
            total: 2,
        };
        assert!(settle_list(
            &mut scope,
            &source,
            "github.com",
            ForgeViewerFilter::Authored,
            Ok(&list),
            12,
        ));
        let failure = ForgeFailure {
            code: ForgeFailureCode::Unavailable,
            message: "down".into(),
        };
        assert!(!settle_list(
            &mut scope,
            &source,
            "github.com",
            ForgeViewerFilter::Authored,
            Err(&failure),
            13,
        ));
        let settled =
            &scope.hosts[&host_key("github", "github.com")].lists[&ForgeViewerFilter::Authored];
        assert_eq!(settled.total, 2);
        assert_eq!(settled.fetched_at, Some(12));
        assert_eq!(settled.failure, Some(failure));
    }
}
