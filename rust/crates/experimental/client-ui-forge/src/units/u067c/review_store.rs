//! Durable viewing choices of the review page.

use std::collections::HashMap;

use crate::units::u044::types::{ForgeViewerFilter, SessionId};
use crate::units::u048a::changes_store::ChangesState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewTab {
    #[default]
    Summary,
    Changes,
    Chat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewView {
    #[default]
    Detailed,
    Compact,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ReviewRepository {
    pub owner: String,
    pub name: String,
}

/// Merge repositories without duplicates, sorted by `owner/name` ordinal Unicode order like
/// `localeCompare` for the ASCII identifiers repository owners use.
pub fn merge_repositories(groups: &[&[ReviewRepository]]) -> Vec<ReviewRepository> {
    let mut seen: HashMap<String, ReviewRepository> = HashMap::new();
    for group in groups {
        for repository in *group {
            seen.insert(
                format!("{}/{}", repository.owner, repository.name).to_lowercase(),
                repository.clone(),
            );
        }
    }
    let mut out: Vec<_> = seen.into_values().collect();
    out.sort_by(|left, right| {
        format!("{}/{}", left.owner, left.name).cmp(&format!("{}/{}", right.owner, right.name))
    });
    out
}

/// The review page's choices, and those of its changes view by change request URL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReviewPageState {
    pub changes: ChangesState,
    pub selected: Option<String>,
    pub tab: ReviewTab,
    pub list_hidden: bool,
    pub folded: HashMap<ForgeViewerFilter, bool>,
    pub repository: Option<ReviewRepository>,
    pub repositories: Vec<ReviewRepository>,
    pub query: String,
    pub direct_only: bool,
    pub conversations: HashMap<String, SessionId>,
    pub view: ReviewView,
    pub unseen_quotes: HashMap<String, u64>,
}

/// Initial value declared by `createReviewStore`; native store registration owns retention/disposal.
pub fn create_review_store() -> ReviewPageState {
    ReviewPageState::default()
}

impl ReviewPageState {
    pub fn select(&mut self, url: Option<String>) {
        self.selected = url;
        self.tab = ReviewTab::Summary;
    }

    pub fn tabbed(&mut self, tab: ReviewTab) {
        self.tab = tab;
        if tab == ReviewTab::Chat {
            if let Some(selected) = self.selected.clone() {
                self.unseen_quotes.insert(selected, 0);
            }
        }
    }

    pub fn viewed(&mut self, view: ReviewView) {
        self.view = view;
    }

    pub fn quoted(&mut self, url: &str) {
        if self.selected.as_deref() == Some(url) && self.tab == ReviewTab::Chat {
            return;
        }
        *self.unseen_quotes.entry(url.to_string()).or_insert(0) += 1;
    }

    pub fn toggled_list(&mut self) {
        self.list_hidden = !self.list_hidden;
    }

    pub fn folded(&mut self, filter: ForgeViewerFilter) {
        let next = self.folded.get(&filter) != Some(&true);
        self.folded.insert(filter, next);
    }

    pub fn scoped_to(&mut self, repository: Option<ReviewRepository>) {
        self.repository = repository;
    }

    /// Record repositories named by complete and partial list reads.
    pub fn listed(&mut self, repositories: &[ReviewRepository], complete: bool) {
        let next = if complete {
            merge_repositories(&[repositories])
        } else {
            merge_repositories(&[&self.repositories, repositories])
        };
        let names = |list: &[ReviewRepository]| {
            list.iter()
                .map(|item| format!("{}/{}", item.owner, item.name))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if names(&next) != names(&self.repositories) {
            self.repositories = next;
        }
    }

    pub fn searched(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub fn toggled_direct(&mut self) {
        self.direct_only = !self.direct_only;
    }

    pub fn conversed(&mut self, url: &str, session: Option<SessionId>) {
        match session {
            Some(session) => {
                self.conversations.insert(url.to_string(), session);
            }
            None => {
                self.conversations.remove(url);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_selection_marks_quotes_seen_and_other_urls_accumulate() {
        let mut state = ReviewPageState::default();
        state.select(Some("u".into()));
        state.quoted("u");
        assert_eq!(state.unseen_quotes.get("u"), Some(&1));
        state.tabbed(ReviewTab::Chat);
        assert_eq!(state.unseen_quotes.get("u"), Some(&0));
        state.quoted("u");
        assert_eq!(state.unseen_quotes.get("u"), Some(&0));
    }

    #[test]
    fn incomplete_repository_reads_merge() {
        let mut state = ReviewPageState::default();
        state.listed(
            &[ReviewRepository {
                owner: "o".into(),
                name: "a".into(),
            }],
            true,
        );
        state.listed(
            &[ReviewRepository {
                owner: "o".into(),
                name: "b".into(),
            }],
            false,
        );
        assert_eq!(state.repositories.len(), 2);
    }
}
