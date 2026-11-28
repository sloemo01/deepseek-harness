//! What the review page's list column shows from the Host's list frames.
//!
//! Port of `packages/experimental/client-ui-forge/src/client/review-page/review-lists.ts`:
//! one section per list with its items and the text they are searched by, the hint
//! each item carries, the repositories the lists name, and the failure each section
//! reports. Platform-neutral; the GPUI column renders from these values.

use crate::units::u044::types::{
    ChangeRequestSummary, ChecksRollup, ForgeFailure, ForgeReviewFrame, ForgeViewerFilter,
    Mergeability, ReviewDecision, ReviewVerdict,
};
use crate::units::u048a::status::ChangeRequestTone;

/// The lists in the order the page shows them.
pub const REVIEW_FILTERS: [ForgeViewerFilter; 3] = [
    ForgeViewerFilter::ReviewRequested,
    ForgeViewerFilter::Authored,
    ForgeViewerFilter::Involved,
];

/// One listed change request with the host it was listed on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewItem {
    /// The change request.
    pub summary: ChangeRequestSummary,
    /// Forge family of the provider that listed it.
    pub forge: String,
    /// Host it was listed on.
    pub host: String,
}

/// The first failure of the latest read on any host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewSectionFailure {
    pub host: String,
    pub forge: String,
    pub failure: ForgeFailure,
}

/// One list section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewSection {
    /// The list.
    pub filter: ForgeViewerFilter,
    /// Items most recently updated first; None before any host read the list.
    pub items: Option<Vec<ReviewItem>>,
    /// Size of the whole list summed over the hosts read.
    pub total: u64,
    /// Whether some host listed fewer change requests than its total.
    pub truncated: bool,
    /// The first failure of the latest read on any host, or None.
    pub failure: Option<ReviewSectionFailure>,
}

/// A repository the lists name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReviewRepository {
    /// Owner or namespace.
    pub owner: String,
    /// Repository name.
    pub name: String,
}

impl ReviewRepository {
    pub fn qualified(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// Parse an ISO-8601 update time for ordering; unparseable values sort oldest.
fn parse_updated(summary: &ChangeRequestSummary) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&summary.updated_at)
        .map(|at| at.timestamp_millis())
        .unwrap_or(i64::MIN)
}

/**
 * Build the list sections from one frame: one section per list some host
 * offers, in page order, each with every item most recently updated first.
 */
pub fn review_sections(frame: Option<&ForgeReviewFrame>, direct_only: bool) -> Vec<ReviewSection> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    let mut sections = Vec::new();
    for filter in REVIEW_FILTERS {
        let lists: Vec<(_, _)> = frame
            .hosts
            .iter()
            .filter_map(|host| host.lists.get(&filter).map(|list| (host, list)))
            .collect();
        if lists.is_empty() {
            continue;
        }
        let mut items: Option<Vec<ReviewItem>> = None;
        let mut total = 0u64;
        let mut truncated = false;
        let mut failure: Option<ReviewSectionFailure> = None;
        for (host, list) in lists {
            if let Some(failed) = &list.failure {
                if failure.is_none() {
                    failure = Some(ReviewSectionFailure {
                        host: host.host.clone(),
                        forge: host.forge.clone(),
                        failure: failed.clone(),
                    });
                }
            }
            let Some(listed) = &list.items else { continue };
            total += list.total;
            truncated |= list.total > listed.len() as u64;
            let items = items.get_or_insert_with(Vec::new);
            for summary in listed {
                // A direct-only view leaves out requests made only of one of the user's teams.
                if filter == ForgeViewerFilter::ReviewRequested
                    && direct_only
                    && summary
                        .viewer_request
                        .as_ref()
                        .is_some_and(|request| request.team.is_some())
                {
                    continue;
                }
                items.push(ReviewItem {
                    summary: summary.clone(),
                    forge: host.forge.clone(),
                    host: host.host.clone(),
                });
            }
        }
        if let Some(items) = &mut items {
            items.sort_by(|left, right| {
                parse_updated(&right.summary).cmp(&parse_updated(&left.summary))
            });
        }
        sections.push(ReviewSection {
            filter,
            items,
            total,
            truncated,
            failure,
        });
    }
    sections
}

/**
 * The text a listed change request is searched by under the client search
 * rule: its title, number, repository, and author each match as a substring
 * or a word-start fuzzy subsequence.
 */
pub fn review_search_keys(item: &ReviewItem) -> Vec<String> {
    let summary = &item.summary;
    let repository = &summary.r#ref.repository;
    let mut keys = vec![
        summary.title.clone(),
        format!("#{}", summary.r#ref.number),
        format!("{}/{}", repository.owner, repository.name),
    ];
    if let Some(author) = &summary.author {
        keys.push(author.login.clone());
    }
    keys
}

/// Case-insensitive substring match, as the client search rule's primary match.
fn matches_substring(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Word-start fuzzy subsequence match: every character of `needle` appears in
/// order, each at the start of a word or continuing a matched run.
fn matches_fuzzy(haystack: &str, needle: &str) -> bool {
    let needle = needle.to_lowercase();
    let haystack = haystack.to_lowercase();
    let mut chars = needle.chars().peekable();
    let mut at_word_start = true;
    for c in haystack.chars() {
        let Some(&want) = chars.peek() else {
            return true;
        };
        if c == want && at_word_start {
            chars.next();
            at_word_start = false;
            continue;
        }
        at_word_start = !c.is_alphanumeric();
    }
    chars.peek().is_none()
}

/**
 * Search one section's items with the client search rule. A blank search
 * returns the list as built.
 */
pub fn search_items<'a>(items: &'a [ReviewItem], query: &str) -> Vec<&'a ReviewItem> {
    let query = query.trim();
    if query.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|item| {
            review_search_keys(item)
                .iter()
                .any(|key| matches_substring(key, query) || matches_fuzzy(key, query))
        })
        .collect()
}

/**
 * Merge repositories into one list without duplicates, by owner then name.
 */
pub fn merge_repositories(groups: &[&[ReviewRepository]]) -> Vec<ReviewRepository> {
    let mut seen: Vec<(String, ReviewRepository)> = Vec::new();
    for repository in groups.iter().flat_map(|group| group.iter()) {
        let key = format!("{}/{}", repository.owner, repository.name).to_lowercase();
        if !seen.iter().any(|(existing, _)| existing == &key) {
            seen.push((key, repository.clone()));
        }
    }
    let mut merged: Vec<ReviewRepository> =
        seen.into_iter().map(|(_, repository)| repository).collect();
    merged.sort_by(|left, right| left.qualified().cmp(&right.qualified()));
    merged
}

/**
 * List the repositories the lists name, by owner then name.
 */
pub fn review_repositories(frame: Option<&ForgeReviewFrame>) -> Vec<ReviewRepository> {
    let mut all: Vec<ReviewRepository> = Vec::new();
    if let Some(frame) = frame {
        for host in &frame.hosts {
            for list in host.lists.values() {
                for item in list.items.iter().flatten() {
                    let repository = &item.r#ref.repository;
                    all.push(ReviewRepository {
                        owner: repository.owner.clone(),
                        name: repository.name.clone(),
                    });
                }
            }
        }
    }
    merge_repositories(&[&all])
}

/**
 * Whether a frame holds every list of every host from a settled read, so the
 * repositories it names are all the lists name.
 */
pub fn review_lists_complete(frame: Option<&ForgeReviewFrame>) -> bool {
    let Some(frame) = frame else { return false };
    !frame.reading
        && frame.hosts.iter().all(|host| {
            host.lists
                .values()
                .all(|list| list.items.is_some() && list.failure.is_none())
        })
}

/// The hint an item carries: a dictionary key and its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewHint {
    /// Dictionary key of the hint text.
    pub key: &'static str,
    /// Values interpolated into the text.
    pub params: Vec<(String, String)>,
    /// `error` for a hint that asks for the user's action, `success` for an approval.
    pub tone: Option<ReviewHintTone>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewHintTone {
    Error,
    Success,
}

/**
 * Pick the one hint an item shows, most urgent first: the user requested
 * changes and a review is asked again, a review asked of one of the user's
 * teams, the user approved the latest commit, a draft, and on the user's own
 * change requests the review decision.
 */
pub fn review_hint(
    summary: &ChangeRequestSummary,
    filter: ForgeViewerFilter,
) -> Option<ReviewHint> {
    let viewer_review = &summary.viewer_review;
    let viewer_request = &summary.viewer_request;
    if viewer_review
        .as_ref()
        .is_some_and(|review| review.verdict == ReviewVerdict::ChangesRequested)
        && viewer_request.is_some()
    {
        return Some(ReviewHint {
            key: "reviewPage.hint.rerequested",
            params: Vec::new(),
            tone: Some(ReviewHintTone::Error),
        });
    }
    if let Some(request) = viewer_request {
        if let Some(team) = &request.team {
            return Some(ReviewHint {
                key: "reviewPage.hint.team",
                params: vec![("team".to_string(), team.clone())],
                tone: None,
            });
        }
    }
    if let Some(review) = viewer_review {
        if review.verdict == ReviewVerdict::Approved
            && review.reviewed_sha.as_deref() == Some(summary.head_sha.as_str())
        {
            return Some(ReviewHint {
                key: "reviewPage.hint.approvedByYou",
                params: Vec::new(),
                tone: Some(ReviewHintTone::Success),
            });
        }
    }
    if summary.draft {
        return Some(ReviewHint {
            key: "change.state.draft",
            params: Vec::new(),
            tone: None,
        });
    }
    if filter != ForgeViewerFilter::Authored {
        return None;
    }
    if summary.review_decision == ReviewDecision::ChangesRequested {
        return Some(ReviewHint {
            key: "reviewPage.hint.changesRequested",
            params: Vec::new(),
            tone: Some(ReviewHintTone::Error),
        });
    }
    if summary.review_decision == ReviewDecision::Approved {
        return Some(ReviewHint {
            key: "reviewPage.hint.approved",
            params: Vec::new(),
            tone: Some(ReviewHintTone::Success),
        });
    }
    None
}

/**
 * The tone of a listed change request, which is open, as its glyph draws it.
 */
pub fn summary_tone(summary: &ChangeRequestSummary) -> ChangeRequestTone {
    if summary.draft {
        return ChangeRequestTone::Draft;
    }
    if summary.checks_rollup == ChecksRollup::Failure
        || summary.review_decision == ReviewDecision::ChangesRequested
    {
        return ChangeRequestTone::Blocked;
    }
    let _ = Mergeability::Unknown;
    ChangeRequestTone::Open
}

/**
 * Read the search text as a change request URL to open directly, or None when
 * the text is not one absolute HTTP(S) URL.
 */
pub fn pasted_url(query: &str) -> Option<String> {
    let text = query.trim();
    let lower = text.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://"))
        || text.chars().any(char::is_whitespace)
    {
        return None;
    }
    // One absolute URL: a scheme, then an authority with no whitespace.
    let rest = &text[text.find("://")? + 3..];
    if rest.is_empty() || rest.starts_with('/') {
        return None;
    }
    Some(text.to_string())
}

/**
 * Prepare a change request description for Markdown rendering: an HTML image
 * becomes a Markdown image, which the renderer shows while it drops other
 * HTML, and each attachment address the host signed is replaced by its signed
 * URL.
 */
pub fn description_markdown(body: &str, images: &[(String, String)]) -> String {
    let image =
        regex::Regex::new(r#"(?i)<img\b[^>]*?\bsrc\s*=\s*(["'])([\s\S]*?)\1[^>]*>"#).unwrap();
    let alt = regex::Regex::new(r#"(?i)\balt\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap();
    let markdown = image.replace_all(body, |captures: &regex::Captures| {
        let tag = &captures[0];
        let source = &captures[2];
        let text = alt
            .captures(tag)
            .and_then(|found| {
                found
                    .get(1)
                    .or_else(|| found.get(2))
                    .map(|m| m.as_str().to_string())
            })
            .unwrap_or_default()
            .replace(['[', ']'], "");
        format!("![{text}]({source})")
    });
    let mut replaced = markdown.into_owned();
    for (address, signed) in images {
        replaced = replaced.replace(address.as_str(), signed);
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        ChangeRequestRef, ChangeRequestViewerReview, ForgeRepository, ForgeReviewHost,
        ForgeReviewList, ViewerRequest,
    };
    use std::collections::HashMap;

    fn summary(url: &str, updated: &str) -> ChangeRequestSummary {
        ChangeRequestSummary {
            r#ref: ChangeRequestRef {
                repository: ForgeRepository {
                    forge: "github".into(),
                    host: "github.com".into(),
                    owner: "o".into(),
                    name: "r".into(),
                },
                number: 1,
            },
            url: url.to_string(),
            title: format!("title {url}"),
            draft: false,
            author: None,
            head_sha: "h".into(),
            checks_rollup: ChecksRollup::None,
            review_decision: ReviewDecision::None,
            viewer_review: None,
            viewer_request: None,
            closing_issues: Vec::new(),
            closing_issues_truncated: false,
            updated_at: updated.to_string(),
        }
    }

    fn frame_with(
        filter: ForgeViewerFilter,
        items: Vec<ChangeRequestSummary>,
        total: u64,
    ) -> ForgeReviewFrame {
        let mut lists = HashMap::new();
        lists.insert(
            filter,
            ForgeReviewList {
                items: Some(items),
                total,
                fetched_at: Some(1),
                failure: None,
            },
        );
        ForgeReviewFrame {
            hosts: vec![ForgeReviewHost {
                forge: "github".into(),
                host: "github.com".into(),
                viewer: Some("me".into()),
                lists,
            }],
            reading: false,
        }
    }

    #[test]
    fn sections_sort_most_recently_updated_first() {
        let frame = frame_with(
            ForgeViewerFilter::Authored,
            vec![
                summary("u-old", "2024-01-01T00:00:00Z"),
                summary("u-new", "2024-06-01T00:00:00Z"),
            ],
            2,
        );
        let sections = review_sections(Some(&frame), false);
        assert_eq!(sections.len(), 1);
        let items = sections[0].items.as_ref().unwrap();
        assert_eq!(items[0].summary.url, "u-new");
        assert_eq!(items[1].summary.url, "u-old");
        assert_eq!(sections[0].total, 2);
        assert!(!sections[0].truncated);
    }

    #[test]
    fn direct_only_drops_team_requests() {
        let mut team = summary("u-team", "2024-01-01T00:00:00Z");
        team.viewer_request = Some(ViewerRequest {
            team: Some("core".into()),
        });
        let mut direct = summary("u-direct", "2024-01-02T00:00:00Z");
        direct.viewer_request = Some(ViewerRequest { team: None });
        let frame = frame_with(ForgeViewerFilter::ReviewRequested, vec![team, direct], 2);
        let items = review_sections(Some(&frame), true)[0]
            .items
            .clone()
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].summary.url, "u-direct");
        let items = review_sections(Some(&frame), false)[0]
            .items
            .clone()
            .unwrap();
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn sections_empty_without_frame_or_lists() {
        assert!(review_sections(None, false).is_empty());
        let frame = ForgeReviewFrame {
            hosts: Vec::new(),
            reading: false,
        };
        assert!(review_sections(Some(&frame), false).is_empty());
    }

    #[test]
    fn truncation_tracks_total() {
        let frame = frame_with(
            ForgeViewerFilter::Involved,
            vec![summary("u", "2024-01-01T00:00:00Z")],
            5,
        );
        assert!(review_sections(Some(&frame), false)[0].truncated);
    }

    #[test]
    fn hints_pick_most_urgent() {
        let mut item = summary("u", "2024-01-01T00:00:00Z");
        assert!(review_hint(&item, ForgeViewerFilter::Authored).is_none());
        item.draft = true;
        assert_eq!(
            review_hint(&item, ForgeViewerFilter::Authored).unwrap().key,
            "change.state.draft"
        );
        item.draft = false;
        item.review_decision = ReviewDecision::ChangesRequested;
        let hint = review_hint(&item, ForgeViewerFilter::Authored).unwrap();
        assert_eq!(hint.key, "reviewPage.hint.changesRequested");
        assert_eq!(hint.tone, Some(ReviewHintTone::Error));
        assert!(review_hint(&item, ForgeViewerFilter::Involved).is_none());
        item.review_decision = ReviewDecision::None;
        item.viewer_request = Some(ViewerRequest {
            team: Some("core".into()),
        });
        let hint = review_hint(&item, ForgeViewerFilter::ReviewRequested).unwrap();
        assert_eq!(hint.key, "reviewPage.hint.team");
        assert_eq!(hint.params, vec![("team".to_string(), "core".to_string())]);
        item.viewer_review = Some(ChangeRequestViewerReview {
            verdict: ReviewVerdict::ChangesRequested,
            reviewed_sha: None,
        });
        assert_eq!(
            review_hint(&item, ForgeViewerFilter::ReviewRequested)
                .unwrap()
                .key,
            "reviewPage.hint.rerequested"
        );
    }

    #[test]
    fn approved_hint_requires_latest_commit() {
        let mut item = summary("u", "2024-01-01T00:00:00Z");
        item.viewer_review = Some(ChangeRequestViewerReview {
            verdict: ReviewVerdict::Approved,
            reviewed_sha: Some("h".into()),
        });
        assert_eq!(
            review_hint(&item, ForgeViewerFilter::Involved).unwrap().key,
            "reviewPage.hint.approvedByYou"
        );
        item.head_sha = "other".into();
        assert!(review_hint(&item, ForgeViewerFilter::Involved).is_none());
    }

    #[test]
    fn pasted_url_rules() {
        assert_eq!(
            pasted_url(" https://github.com/o/r/pull/1 "),
            Some("https://github.com/o/r/pull/1".into())
        );
        assert_eq!(pasted_url("http://x"), Some("http://x".into()));
        assert_eq!(pasted_url("not a url"), None);
        assert_eq!(pasted_url("ftp://x"), None);
        assert_eq!(pasted_url("https://"), None);
        assert_eq!(pasted_url("https://a b"), None);
    }

    #[test]
    fn repositories_merge_case_insensitively() {
        let a = ReviewRepository {
            owner: "O".into(),
            name: "R".into(),
        };
        let b = ReviewRepository {
            owner: "o".into(),
            name: "r".into(),
        };
        let c = ReviewRepository {
            owner: "a".into(),
            name: "z".into(),
        };
        let merged = merge_repositories(&[&[a.clone(), b], &[c.clone()]]);
        assert_eq!(merged, vec![c, a]);
    }

    #[test]
    fn description_markdown_rewrites_images() {
        let body = r#"text <img src="att-1" alt="a [b]"> more"#;
        let out = description_markdown(body, &[("att-1".into(), "https://signed".into())]);
        assert_eq!(out, "text ![a b](https://signed) more");
    }

    #[test]
    fn search_matches_substring_and_blank_returns_all() {
        let item = ReviewItem {
            summary: summary("u", "2024-01-01T00:00:00Z"),
            forge: "github".into(),
            host: "github.com".into(),
        };
        let items = vec![item];
        assert_eq!(search_items(&items, "").len(), 1);
        assert_eq!(search_items(&items, "  ").len(), 1);
        assert_eq!(search_items(&items, "title").len(), 1);
        assert_eq!(search_items(&items, "o/r").len(), 1);
        assert_eq!(search_items(&items, "#1").len(), 1);
        assert_eq!(search_items(&items, "zzz").len(), 0);
    }
}
