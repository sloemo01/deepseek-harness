//! Session-search input sanitizing and the Host content-search state machine,
//! ported from `rows/WorkspaceBrowser.tsx`.

use crate::units::u163a::model::{ContentSearchPage, SessionSearchResultItem};
use crate::units::u165c::watermark::SEARCH_QUERY_MAX_CODE_UNITS;

/// Keep the controlled input and the RPC payload inside the session.search
/// wire contract: NUL code units are stripped and the result is capped at
/// [`SEARCH_QUERY_MAX_CODE_UNITS`] UTF-16 code units without splitting a
/// surrogate pair.
///
/// Rust strings are UTF-8, so the cap counts UTF-16 units per scalar value
/// (two for astral planes) and truncates at a scalar boundary — a boundary
/// that cannot split a pair by construction, which is exactly what the
/// TypeScript high-surrogate backup achieves.
pub fn sanitize_search_query(value: &str) -> String {
    let without_nul: String = value.chars().filter(|c| *c != '\0').collect();
    let mut units = 0_usize;
    for (index, c) in without_nul.char_indices() {
        let width = c.len_utf16();
        if units + width > SEARCH_QUERY_MAX_CODE_UNITS {
            return without_nul[..index].to_owned();
        }
        units += width;
    }
    without_nul
}

/// The query that actually drives search behavior: sanitized, then trimmed.
pub fn normalized_query(query: &str) -> String {
    sanitize_search_query(query).trim().to_owned()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RemoteSearchStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

/// In-flight or settled Host content-search page for one query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteSearchState {
    pub query: String,
    pub status: RemoteSearchStatus,
    pub items: Vec<SessionSearchResultItem>,
    pub has_more: bool,
}

impl RemoteSearchState {
    pub fn idle() -> Self {
        Self::default()
    }

    pub fn loading(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            status: RemoteSearchStatus::Loading,
            items: Vec::new(),
            has_more: false,
        }
    }

    /// The projection the results list reads: a stale or foreign query reads
    /// as loading with no rows, exactly as the component derives it.
    pub fn current_for(&self, query: &str) -> RemoteSearchState {
        if self.query == query {
            self.clone()
        } else {
            RemoteSearchState::loading(query)
        }
    }

    pub fn pending(&self) -> bool {
        self.status == RemoteSearchStatus::Loading
    }
}

/// Effect transition the debounce driver performs when the normalized query
/// changes. The caller owns the actual RPC.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteSearchEffect {
    /// Query is empty: reset to idle without issuing a request.
    Reset,
    /// Show loading immediately, then issue the request after the debounce.
    Schedule { query: String },
}

/// Pure reducer for the debounce effect: what should happen when the
/// normalized query commits.
pub fn remote_search_effect(normalized: &str) -> RemoteSearchEffect {
    if normalized.is_empty() {
        RemoteSearchEffect::Reset
    } else {
        RemoteSearchEffect::Schedule {
            query: normalized.to_owned(),
        }
    }
}

/// Apply a settled Host reply for `query`; stale replies are dropped by the
/// caller comparing queries, mirroring the abort-controller guard.
pub fn complete_remote_search(state: &mut RemoteSearchState, query: &str, page: ContentSearchPage) {
    if state.query != query {
        return;
    }
    state.status = RemoteSearchStatus::Ready;
    state.items = page.items;
    state.has_more = page.has_more;
}

/// Apply a failed Host reply; aborted or stale failures never touch state.
pub fn fail_remote_search(state: &mut RemoteSearchState, query: &str) {
    if state.query != query {
        return;
    }
    state.status = RemoteSearchStatus::Error;
    state.items = Vec::new();
    state.has_more = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_nul() {
        assert_eq!(sanitize_search_query("a\0b\0"), "ab");
    }

    #[test]
    fn sanitize_caps_at_utf16_units() {
        let input = "x".repeat(600);
        assert_eq!(sanitize_search_query(&input).len(), 500);
    }

    #[test]
    fn sanitize_never_splits_astral_scalars() {
        // 499 ascii + one astral scalar (2 units) = 501 units: the scalar must go.
        let mut input = "x".repeat(499);
        input.push('🦀');
        let sanitized = sanitize_search_query(&input);
        assert_eq!(sanitized, "x".repeat(499));
        // 498 ascii + astral = 500 exactly: the scalar stays whole.
        let mut input = "x".repeat(498);
        input.push('🦀');
        let sanitized = sanitize_search_query(&input);
        assert_eq!(sanitized.chars().count(), 499);
        assert!(sanitized.ends_with('🦀'));
    }

    #[test]
    fn sanitize_short_input_passes_through() {
        assert_eq!(sanitize_search_query("hello"), "hello");
    }

    #[test]
    fn normalized_trims() {
        assert_eq!(normalized_query("  abc  "), "abc");
        assert_eq!(normalized_query("   "), "");
    }

    #[test]
    fn current_for_masks_stale_queries() {
        let mut state = RemoteSearchState::loading("old");
        state.status = RemoteSearchStatus::Ready;
        let projected = state.current_for("new");
        assert_eq!(projected.status, RemoteSearchStatus::Loading);
        assert!(projected.items.is_empty());
        assert_eq!(projected.query, "new");
        let same = state.current_for("old");
        assert_eq!(same.status, RemoteSearchStatus::Ready);
    }

    #[test]
    fn completion_requires_matching_query() {
        let mut state = RemoteSearchState::loading("q");
        let page = ContentSearchPage {
            items: vec![crate::units::u163a::model::SessionSearchResultItem {
                session_id: "s1".into(),
                snippet: "hit".into(),
            }],
            has_more: true,
        };
        complete_remote_search(&mut state, "other", page.clone());
        assert_eq!(state.status, RemoteSearchStatus::Loading);
        complete_remote_search(&mut state, "q", page);
        assert_eq!(state.status, RemoteSearchStatus::Ready);
        assert_eq!(state.items.len(), 1);
        assert!(state.has_more);
    }

    #[test]
    fn failure_requires_matching_query() {
        let mut state = RemoteSearchState::loading("q");
        fail_remote_search(&mut state, "other");
        assert_eq!(state.status, RemoteSearchStatus::Loading);
        fail_remote_search(&mut state, "q");
        assert_eq!(state.status, RemoteSearchStatus::Error);
    }

    #[test]
    fn effect_reset_on_empty() {
        assert_eq!(remote_search_effect(""), RemoteSearchEffect::Reset);
        assert_eq!(
            remote_search_effect("abc"),
            RemoteSearchEffect::Schedule {
                query: "abc".into()
            }
        );
    }
}
