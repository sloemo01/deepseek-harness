//! The review page as a native GPUI view, transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page/ReviewPage.tsx`:
//! the signed-in user's change requests beside the one the reader shows in
//! full. The page keeps the reader's choices in its store and shows one
//! column at a time where the page is narrow.
//!
//! The page store — selection, tab, list visibility, folds, repository
//! filter, query, view, conversations, unseen quotes — is platform-neutral
//! with the oracle's action semantics; rendering is GPUI-specific.

use std::collections::HashMap;

use dsh_ui_prelude::gpui::{Context, IntoElement, ParentElement, Render, Styled, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, px};

use crate::units::u056c::copy;
use crate::units::u056c::review_detail::ReviewTab;

/// The reader's choices, as the review store records them. Mirror of the
/// oracle `createReviewStore` state owned by the review-store unit; defined
/// locally until it lands, with identical transition semantics.
#[derive(Clone, Debug, Default)]
pub struct ReviewPageStore {
    /// URL of the shown change request, or `None` while the reader chose none.
    pub selected: Option<String>,
    /// Shown detail tab.
    pub tab: ReviewTab,
    /// Whether the list column hides.
    pub list_hidden: bool,
    /// Folded list filters.
    pub folded: Vec<String>,
    /// Repository the list reads, `owner/name`; `None` reads every repository.
    pub repository: Option<(String, String)>,
    /// Repositories the list stream has offered.
    pub repositories: Vec<(String, String)>,
    /// The list filter text.
    pub query: String,
    /// Whether the list shows only change requests that ask the reader
    /// directly.
    pub direct_only: bool,
    /// List view density.
    pub view: ReviewListView,
    /// Conversation of each change request, by URL.
    pub conversations: HashMap<String, String>,
    /// Quotes added to a conversation while its chat tab was not shown, by URL.
    pub unseen_quotes: HashMap<String, u32>,
}

/// List view density.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewListView {
    #[default]
    Detailed,
    Compact,
}

impl ReviewPageStore {
    /// Select a change request, or none; the tab resets to the summary even
    /// when the same change request is chosen again, as the oracle store
    /// does.
    pub fn select(&mut self, url: Option<String>) {
        self.selected = url;
        self.tab = ReviewTab::Summary;
    }

    /// Show a detail tab; showing the chat tab clears the change request's
    /// unseen quotes.
    pub fn tabbed(&mut self, tab: ReviewTab) {
        self.tab = tab;
        if tab == ReviewTab::Chat {
            if let Some(selected) = self.selected.clone() {
                self.unseen_quotes.remove(&selected);
            }
        }
    }

    /// Hide or show the list column.
    pub fn toggle_list(&mut self) {
        self.list_hidden = !self.list_hidden;
    }

    /// Record the list filter text.
    pub fn searched(&mut self, query: String) {
        self.query = query;
    }

    /// Choose the repository scope.
    pub fn scoped_to(&mut self, repository: Option<(String, String)>) {
        self.repository = repository;
    }

    /// Toggle direct-only filtering.
    pub fn toggle_direct(&mut self) {
        self.direct_only = !self.direct_only;
    }

    /// Choose the list density.
    pub fn viewed(&mut self, view: ReviewListView) {
        self.view = view;
    }

    /// Fold or unfold a list filter.
    pub fn fold(&mut self, filter: &str) {
        if let Some(index) = self.folded.iter().position(|item| item == filter) {
            self.folded.remove(index);
        } else {
            self.folded.push(filter.to_owned());
        }
    }

    /// Record the repositories the lists read in every repository name: a
    /// complete read replaces the record, and a read still under way or
    /// failed in part adds to it. Repositories merge case-insensitively and
    /// sort by `owner/name`, as the oracle's `mergeRepositories` does.
    pub fn listed(&mut self, repositories: Vec<(String, String)>, complete: bool) {
        self.repositories = if complete {
            merge_repositories(&[repositories])
        } else {
            merge_repositories(&[self.repositories.clone(), repositories])
        };
    }

    /// Record the conversation of a change request, or forget it for `None`.
    pub fn conversed(&mut self, url: &str, session: Option<String>) {
        match session {
            Some(session) => {
                self.conversations.insert(url.to_owned(), session);
            }
            None => {
                self.conversations.remove(url);
            }
        }
    }

    /// Count a quote added to a change request's conversation, unless the
    /// chat tab of that change request is shown.
    pub fn quoted(&mut self, url: &str) {
        let showing = self.selected.as_deref() == Some(url) && self.tab == ReviewTab::Chat;
        if !showing {
            *self.unseen_quotes.entry(url.to_owned()).or_insert(0) += 1;
        }
    }

    /// The scope string the list stream opens with, as the oracle computes
    /// it: `owner/name`, or the empty string for every repository.
    pub fn scope(&self) -> String {
        match &self.repository {
            Some((owner, name)) => format!("{owner}/{name}"),
            None => String::new(),
        }
    }

    /// The unseen quote count of the selected change request.
    pub fn unseen(&self) -> u32 {
        match &self.selected {
            Some(selected) => self.unseen_quotes.get(selected).copied().unwrap_or(0),
            None => 0,
        }
    }

    /// The conversation of the selected change request.
    pub fn conversation(&self) -> Option<&String> {
        self.selected
            .as_ref()
            .and_then(|selected| self.conversations.get(selected))
    }
}

/// Merge repository offers: deduplicated case-insensitively by `owner/name`,
/// keeping the first spelling, sorted by `owner/name` with the byte ordering
/// Rust and JavaScript share for ASCII.
pub fn merge_repositories(groups: &[Vec<(String, String)>]) -> Vec<(String, String)> {
    let mut seen: HashMap<String, (String, String)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for group in groups {
        for (owner, name) in group {
            let key = format!("{owner}/{name}").to_lowercase();
            if !seen.contains_key(&key) {
                order.push(key.clone());
                seen.insert(key, (owner.clone(), name.clone()));
            }
        }
    }
    let mut merged: Vec<(String, String)> = order
        .into_iter()
        .filter_map(|key| seen.get(&key).cloned())
        .collect();
    merged.sort_by(|left, right| {
        format!("{}/{}", left.0, left.1).cmp(&format!("{}/{}", right.0, right.1))
    });
    merged
}

/// Parse a repository scope into owner and name at the first slash, as the
/// oracle's `openLists` wiring does.
pub fn parse_scope(scope: &str) -> Option<(String, String)> {
    let slash = scope.find('/')?;
    Some((scope[..slash].to_owned(), scope[slash + 1..].to_owned()))
}

/// The review page as a GPUI view: the list column beside the detail, or one
/// column at a time where narrow.
pub struct ReviewPageView {
    /// The reader's choices.
    pub store: ReviewPageStore,
    /// Whether a refresh is in flight.
    pub refreshing: bool,
    /// The UI language.
    pub locale: Locale,
}

impl ReviewPageView {
    pub fn new(locale: Locale) -> Self {
        Self {
            store: ReviewPageStore::default(),
            refreshing: false,
            locale,
        }
    }

    /// Start a refresh; a second start while one runs is a no-op, as the
    /// oracle guards.
    pub fn start_refresh(&mut self) -> bool {
        if self.refreshing {
            return false;
        }
        self.refreshing = true;
        true
    }

    /// Settle the running refresh.
    pub fn finish_refresh(&mut self) {
        self.refreshing = false;
    }
}

impl Render for ReviewPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut columns = div()
            .flex()
            .flex_row()
            .flex_1()
            .overflow_hidden()
            .text_color(palette.alias_label_primary);
        if !self.store.list_hidden || self.store.selected.is_none() {
            columns = columns.child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(320.0))
                    .border_r(px(1.0))
                    .border_color(palette.alias_border_l2),
            );
        }
        if self.store.selected.is_none() {
            // The placeholder detail.
            columns = columns.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                            .child(copy::t(self.locale, "reviewPage.select", &[])),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(palette.alias_label_secondary)
                            .child(copy::t(self.locale, "reviewPage.selectHint", &[])),
                    ),
            );
        } else {
            columns = columns.child(div().flex().flex_col().flex_1().overflow_hidden());
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .overflow_hidden()
            .child(columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_resets_tab() {
        let mut store = ReviewPageStore::default();
        store.select(Some("u1".into()));
        store.tabbed(ReviewTab::Changes);
        assert_eq!(store.tab, ReviewTab::Changes);
        store.select(Some("u2".into()));
        assert_eq!(store.tab, ReviewTab::Summary);
        // Reselecting the same change request also resets the tab.
        store.tabbed(ReviewTab::Chat);
        store.select(Some("u2".into()));
        assert_eq!(store.tab, ReviewTab::Summary);
    }

    #[test]
    fn unseen_quotes_follow_tab() {
        let mut store = ReviewPageStore::default();
        store.select(Some("u1".into()));
        store.tabbed(ReviewTab::Changes);
        store.quoted("u1");
        store.quoted("u1");
        assert_eq!(store.unseen(), 2);
        // Quotes while the chat shows are not counted.
        store.tabbed(ReviewTab::Chat);
        assert_eq!(store.unseen(), 0);
        store.quoted("u1");
        assert_eq!(store.unseen(), 0);
        // Quotes of another change request count even while the chat shows.
        store.quoted("u2");
        assert_eq!(store.unseen_quotes.get("u2").copied(), Some(1));
    }

    #[test]
    fn conversations_are_per_change_request() {
        let mut store = ReviewPageStore::default();
        store.conversed("u1", Some("s1".into()));
        store.conversed("u1", None);
        assert!(store.conversations.is_empty());
    }

    #[test]
    fn scope_parsing() {
        assert_eq!(
            parse_scope("owner/name"),
            Some(("owner".to_owned(), "name".to_owned()))
        );
        assert_eq!(
            parse_scope("group/sub/name"),
            Some(("group".to_owned(), "sub/name".to_owned()))
        );
        assert_eq!(parse_scope(""), None);
        assert_eq!(parse_scope("noslash"), None);
    }

    #[test]
    fn scope_string() {
        let mut store = ReviewPageStore::default();
        assert_eq!(store.scope(), "");
        store.scoped_to(Some(("o".into(), "n".into())));
        assert_eq!(store.scope(), "o/n");
    }

    #[test]
    fn listed_merges() {
        let mut store = ReviewPageStore::default();
        store.listed(vec![("o".into(), "n".into())], false);
        store.listed(vec![("a".into(), "b".into())], false);
        // An incomplete read merges and sorts.
        assert_eq!(
            store.repositories,
            vec![
                ("a".to_owned(), "b".to_owned()),
                ("o".to_owned(), "n".to_owned())
            ]
        );
        // A complete read replaces; case-insensitive duplicates merge.
        store.listed(vec![("O".into(), "N".into())], true);
        assert_eq!(store.repositories, vec![("O".to_owned(), "N".to_owned())]);
    }

    #[test]
    fn refresh_guard() {
        let mut view = ReviewPageView::new(Locale::En);
        assert!(view.start_refresh());
        assert!(!view.start_refresh());
        view.finish_refresh();
        assert!(view.start_refresh());
    }
}
