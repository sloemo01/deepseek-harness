//! Branch-picker search state and status selection.

/// Milliseconds between the last keystroke and the listing it reads.
pub const SEARCH_DELAY_MS: u64 = 150;

#[derive(Clone, Debug, PartialEq)]
pub struct BranchSearchState {
    pub query: String,
    pub attempt: u64,
    pub shown: bool,
    /// Incremented whenever visibility changes, so a read cancelled by hiding can never publish when shown again.
    pub generation: u64,
}

impl Default for BranchSearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            attempt: 0,
            shown: false,
            generation: 0,
        }
    }
}

impl BranchSearchState {
    /// Delay before a read of the current query: immediate for the empty query, debounced otherwise.
    pub fn read_delay_ms(&self) -> u64 {
        if self.query.is_empty() {
            0
        } else {
            SEARCH_DELAY_MS
        }
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    pub fn reset(&mut self) {
        self.query.clear();
    }

    pub fn set_shown(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            self.generation += 1;
        }
    }

    /// Every query/attempt/visibility transition cancels the read before it; integration compares
    /// this token before publishing an async result, exactly as the abort signal does in the browser hook.
    pub fn read_token(&self) -> (String, u64, u64) {
        (self.query.clone(), self.attempt, self.generation)
    }
}

/// Complete branch-picker search state. The async host adapter starts reads with `read_token` and
/// publishes through `finish_read`; superseded results are dropped and the last listing is retained
/// until the next valid one arrives.
#[derive(Clone, Debug, PartialEq)]
pub struct BranchSearch<T, E> {
    pub state: BranchSearchState,
    pub listing: Option<Result<T, E>>,
}

impl<T, E> Default for BranchSearch<T, E> {
    fn default() -> Self {
        Self {
            state: BranchSearchState::default(),
            listing: None,
        }
    }
}

impl<T, E> BranchSearch<T, E> {
    /// Token and debounce for the read the current state needs, or none while hidden.
    pub fn begin_read(&self) -> Option<((String, u64, u64), u64)> {
        self.state
            .shown
            .then(|| (self.state.read_token(), self.state.read_delay_ms()))
    }

    /// Publish a settled read only when its token is still current and the picker remains shown.
    pub fn finish_read(&mut self, token: &(String, u64, u64), result: Result<T, E>) -> bool {
        if !self.state.shown || self.state.read_token() != token.clone() {
            return false;
        }
        self.listing = Some(result);
        true
    }

    pub fn status(&self, empty: bool) -> BranchMenuStatus {
        branch_search_status(self.listing.as_ref(), empty)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchMenuStatus {
    Loading,
    FailedRetry,
    Empty,
    Rows,
}

/// Status a branch menu shows instead of rows.
pub fn branch_search_status<T, E>(listing: Option<&Result<T, E>>, empty: bool) -> BranchMenuStatus {
    match listing {
        None => BranchMenuStatus::Loading,
        Some(Err(_)) => BranchMenuStatus::FailedRetry,
        Some(Ok(_)) if empty => BranchMenuStatus::Empty,
        Some(Ok(_)) => BranchMenuStatus::Rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_or_superseded_reads_never_publish_and_last_listing_is_retained() {
        let mut search = BranchSearch::<Vec<String>, String>::default();
        search.state.set_shown(true);
        let first = search.begin_read().unwrap().0;
        assert!(search.finish_read(&first, Ok(vec!["main".into()])));
        search.state.set_query("ma");
        let second = search.begin_read().unwrap().0;
        assert!(!search.finish_read(&first, Ok(vec!["stale".into()])));
        assert_eq!(
            search.listing.as_ref().unwrap().as_ref().unwrap()[0],
            "main"
        );
        search.state.set_shown(false);
        assert!(!search.finish_read(&second, Ok(vec!["hidden".into()])));
        assert_eq!(search.begin_read(), None);
    }
}
