//! What the review page's list column shows from the host's list frames: one
//! section per list with its items and the text they are searched by, the hint
//! each item carries, the repositories the lists name, and the failure each
//! section reports.

use crate::units::u044::types::{
    ChangeRequestSummary, ForgeFailure, ForgeReviewFrame, ForgeViewerFilter, ReviewVerdict,
    ViewerRepository,
};

use super::status::{ChangeRequestTone, ToneFacts, tone_of};
use crate::units::u044::types::{ChangeRequestState, Mergeability};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewSectionFailure {
    pub host: String,
    pub forge: String,
    pub failure: ForgeFailure,
}

/// Build the list sections from one frame: one section per list some host
/// offers, in page order, each with every item most recently updated first.
/// `direct_only` leaves requests made only of one of the user's teams out of
/// the review-requested list.
pub fn review_sections(frame: Option<&ForgeReviewFrame>, direct_only: bool) -> Vec<ReviewSection> {
    let Some(frame) = frame else { return vec![] };
    let mut sections = Vec::new();
    for filter in REVIEW_FILTERS {
        let lists: Vec<(
            &crate::units::u044::types::ForgeReviewHost,
            &crate::units::u044::types::ForgeReviewList,
        )> = frame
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
        let mut failure = None;
        for (host, list) in lists {
            if list.failure.is_some() && failure.is_none() {
                failure = Some(ReviewSectionFailure {
                    host: host.host.clone(),
                    forge: host.forge.clone(),
                    failure: list.failure.clone().expect("checked"),
                });
            }
            let Some(listed) = &list.items else {
                continue;
            };
            total += list.total;
            truncated |= list.total > listed.len() as u64;
            let items = items.get_or_insert_with(Vec::new);
            for summary in listed {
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
                parse_date(&right.summary.updated_at).cmp(&parse_date(&left.summary.updated_at))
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

/// Milliseconds of an RFC 3339 time, as `Date.parse` reads it; invalid times
/// sort as the epoch, matching NaN comparisons ordering equally.
fn parse_date(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|time| time.timestamp_millis())
        .unwrap_or(0)
}

/// The text a listed change request is searched by under the client search
/// rule: its title, number, repository, and author each match as a substring or
/// a word-start fuzzy subsequence.
pub fn review_search_keys(item: &ReviewItem) -> Vec<Option<String>> {
    let repository = &item.summary.r#ref.repository;
    vec![
        Some(item.summary.title.clone()),
        Some(format!("#{}", item.summary.r#ref.number)),
        Some(format!("{}/{}", repository.owner, repository.name)),
        item.summary
            .author
            .as_ref()
            .map(|author| author.login.clone()),
    ]
}

/// List the repositories the lists name, by owner then name.
pub fn review_repositories(frame: Option<&ForgeReviewFrame>) -> Vec<ViewerRepository> {
    let groups: Vec<Vec<ViewerRepository>> = match frame {
        None => vec![],
        Some(frame) => frame
            .hosts
            .iter()
            .flat_map(|host| {
                host.lists.values().flat_map(|list| {
                    list.items
                        .as_ref()
                        .map(|items| {
                            items
                                .iter()
                                .map(|item| item.r#ref.repository.clone().into_viewer())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                })
            })
            .collect(),
    };
    merge_repositories(&groups)
}

trait IntoViewer {
    fn into_viewer(self) -> ViewerRepository;
}

impl IntoViewer for crate::units::u044::types::ForgeRepository {
    fn into_viewer(self) -> ViewerRepository {
        ViewerRepository {
            owner: self.owner,
            name: self.name,
        }
    }
}

/// Whether a frame holds every list of every host from a settled read, so the
/// repositories it names are all the lists name.
pub fn review_lists_complete(frame: Option<&ForgeReviewFrame>) -> bool {
    let Some(frame) = frame else { return false };
    !frame.reading
        && frame.hosts.iter().all(|host| {
            host.lists
                .values()
                .all(|list| list.items.is_some() && list.failure.is_none())
        })
}

/// Merge repositories into one list without duplicates, by owner then name.
/// Later occurrences replace the casing of earlier ones, as the oracle's map
/// assignment does, while the first occurrence fixes the sort position.
pub fn merge_repositories(groups: &[Vec<ViewerRepository>]) -> Vec<ViewerRepository> {
    let mut order: Vec<String> = Vec::new();
    let mut seen: std::collections::HashMap<String, ViewerRepository> =
        std::collections::HashMap::new();
    for repository in groups.iter().flatten() {
        let key = format!("{}/{}", repository.owner, repository.name).to_lowercase();
        if !seen.contains_key(&key) {
            order.push(key.clone());
        }
        seen.insert(key, repository.clone());
    }
    let mut merged: Vec<ViewerRepository> = order
        .into_iter()
        .filter_map(|key| seen.get(&key).cloned())
        .collect();
    merged.sort_by(|left, right| {
        let left_key = format!("{}/{}", left.owner, left.name);
        let right_key = format!("{}/{}", right.owner, right.name);
        // `localeCompare` of the oracle sorts alphabetically at primary strength.
        left_key
            .to_lowercase()
            .cmp(&right_key.to_lowercase())
            .then(left_key.cmp(&right_key))
    });
    merged
}

/// The hint an item carries: a dictionary key and its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewHint {
    /// Dictionary key of the hint text.
    pub key: &'static str,
    /// Values interpolated into the text.
    pub params: Vec<(String, String)>,
    /// `error` for a hint that asks for the user's action, `success` for an
    /// approval, otherwise none.
    pub tone: Option<ReviewHintTone>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewHintTone {
    Error,
    Success,
}

/// Pick the one hint an item shows, most urgent first: the user requested
/// changes and a review is asked again, a review asked of one of the user's
/// teams, the user approved the latest commit, a draft, and on the user's own
/// change requests the review decision.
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
            params: vec![],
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
    if viewer_review.as_ref().is_some_and(|review| {
        review.verdict == ReviewVerdict::Approved
            && review.reviewed_sha.as_deref() == Some(summary.head_sha.as_str())
    }) {
        return Some(ReviewHint {
            key: "reviewPage.hint.approvedByYou",
            params: vec![],
            tone: Some(ReviewHintTone::Success),
        });
    }
    if summary.draft {
        return Some(ReviewHint {
            key: "change.state.draft",
            params: vec![],
            tone: None,
        });
    }
    if filter != ForgeViewerFilter::Authored {
        return None;
    }
    use crate::units::u044::types::ReviewDecision;
    if summary.review_decision == ReviewDecision::ChangesRequested {
        return Some(ReviewHint {
            key: "reviewPage.hint.changesRequested",
            params: vec![],
            tone: Some(ReviewHintTone::Error),
        });
    }
    if summary.review_decision == ReviewDecision::Approved {
        return Some(ReviewHint {
            key: "reviewPage.hint.approved",
            params: vec![],
            tone: Some(ReviewHintTone::Success),
        });
    }
    None
}

/// The tone of a listed change request, which is open, as its glyph draws it.
pub fn summary_tone(summary: &ChangeRequestSummary) -> ChangeRequestTone {
    tone_of(Some(&ToneFacts {
        state: ChangeRequestState::Open,
        draft: summary.draft,
        checks_rollup: summary.checks_rollup,
        review_decision: summary.review_decision,
        mergeability: Mergeability::Unknown,
    }))
}

/// Read the search text as a change request URL to open directly, or None when
/// the text is not one absolute HTTP(S) URL. Normalizes as the URL standard
/// does: lowercase scheme and host, default port dropped, empty path as `/`.
pub fn pasted_url(query: &str) -> Option<String> {
    let text = query.trim();
    let lower = text.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    // The oracle's `/^https?:\/\/\S+$/i`: one absolute URL and nothing else.
    if text.contains(char::is_whitespace) {
        return None;
    }
    normalize_url(text)
}

/// Minimal WHATWG-style normalization of an absolute HTTP(S) URL: lowercase
/// scheme and host, drop the default port, empty path becomes `/`. Returns None
/// for text the standard parser refuses.
fn normalize_url(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    let scheme = scheme.to_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.is_empty() {
        return None;
    }
    let end_of_authority = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end_of_authority];
    let suffix = &rest[end_of_authority..];
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once('@') {
        Some((_, hostport)) => split_host_port(hostport),
        None => split_host_port(authority),
    };
    if host.is_empty() {
        return None;
    }
    // IPv6 or invalid bracketing is refused.
    if host.contains('[') != host.contains(']') {
        return None;
    }
    let host = host.to_lowercase();
    let default_port = if scheme == "http" { "80" } else { "443" };
    let port_text = match port {
        None => String::new(),
        Some(port) if port == default_port => String::new(),
        Some(port) => {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            format!(":{}", port.trim_start_matches('0'))
        }
    };
    let path = if suffix.is_empty() { "/" } else { suffix };
    Some(format!("{scheme}://{host}{port_text}{path}"))
}

fn split_host_port(authority: &str) -> (&str, Option<&str>) {
    if authority.starts_with('[') {
        match authority.find(']') {
            Some(end) => {
                let rest = &authority[end + 1..];
                if let Some(port) = rest.strip_prefix(':') {
                    (&authority[..=end], Some(port))
                } else {
                    (&authority[..=end], None)
                }
            }
            None => (authority, None),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    }
}

/// Prepare a change request description for Markdown rendering: an HTML image
/// becomes a Markdown image, which the renderer shows while it drops other
/// HTML, and each attachment address the host signed is replaced by its signed URL.
pub fn description_markdown(
    body: &str,
    images: &std::collections::HashMap<String, String>,
) -> String {
    let markdown = replace_html_images(body);
    let mut replaced = markdown;
    for (address, signed) in images {
        replaced = replaced.replace(address.as_str(), signed.as_str());
    }
    replaced
}

/// Replace every `<img>` tag carrying a quoted `src` with a Markdown image of
/// its `alt` text, mirroring the oracle's `<img\b[^>]*?\bsrc\s*=\s*(["'])([\s\S]*?)\1[^>]*>`
/// with case-insensitive matching. Brackets in the alternative text strip, so
/// they cannot end the Markdown label.
fn replace_html_images(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        if bytes[at] == b'<' && starts_with_img(body, at) {
            if let Some((end, replacement)) = convert_image_tag(body, at) {
                out.push_str(&replacement);
                at = end;
                continue;
            }
        }
        // Copy one char at a time to stay UTF-8 correct.
        let ch_len = utf8_len(bytes[at]);
        out.push_str(&body[at..at + ch_len]);
        at += ch_len;
    }
    out
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first < 0xE0 {
        2
    } else if first < 0xF0 {
        3
    } else {
        4
    }
}

/// Whether the text at `at` starts `<img` at a word boundary, case-insensitively.
fn starts_with_img(body: &str, at: usize) -> bool {
    let rest = &body[at..];
    if rest.len() < 4 || !rest[..4].eq_ignore_ascii_case("<img") {
        return false;
    }
    match rest[4..].chars().next() {
        None => false,
        // `\b` after `img`: the next character must not be a word character.
        Some(c) => !(c.is_ascii_alphanumeric() || c == '_'),
    }
}

/// Convert the tag starting at `at` when it carries a quoted `src` attribute
/// before its closing `>`. Returns the end offset past `>` and the Markdown.
fn convert_image_tag(body: &str, at: usize) -> Option<(usize, String)> {
    let rest = &body[at..];
    // The lazy `[^>]*?` before `src` cannot cross the tag end, so scan the tag
    // text up to the first `>`; the whole match also ends there.
    let tag_end = rest.find('>')?;
    let tag = &rest[..tag_end];
    let (src, _) = find_attribute(tag, "src")?;
    let alt = find_attribute(tag, "alt")
        .map(|(value, _)| value)
        .unwrap_or_default();
    let text: String = alt.chars().filter(|c| *c != '[' && *c != ']').collect();
    Some((at + tag_end + 1, format!("![{text}]({src})")))
}

/// Find `name\s*=\s*` followed by a double- or single-quoted value in `tag`,
/// case-insensitively and at a word boundary, as the oracle's attribute regex reads it.
fn find_attribute(tag: &str, name: &str) -> Option<(String, usize)> {
    let lower = tag.to_lowercase();
    let mut search = 0usize;
    while let Some(found) = lower[search..].find(name) {
        let index = search + found;
        // `\b` before the name: preceded by a non-word character.
        let before = index == 0 || {
            let c = lower[..index].chars().last().expect("nonempty");
            !(c.is_ascii_alphanumeric() || c == '_')
        };
        // The name must end at a word boundary too, or be followed by whitespace/equals.
        let after_index = index + name.len();
        if before && after_index <= lower.len() {
            let rest = &lower[after_index..];
            let trimmed = rest.trim_start();
            if let Some(eq) = trimmed.strip_prefix('=') {
                let value_text = eq.trim_start();
                let quote = value_text.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &value_text[quote.len_utf8()..];
                    let close = inner.find(quote)?;
                    let value = inner[..close].to_string();
                    return Some((value, index));
                }
            }
        }
        search = index + name.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_url_reads_one_absolute_url() {
        assert_eq!(
            pasted_url("  https://github.com/octo/demo/pull/7 "),
            Some("https://github.com/octo/demo/pull/7".to_string())
        );
        assert_eq!(
            pasted_url("HTTP://GitHub.com/octo"),
            Some("http://github.com/octo".to_string())
        );
        assert_eq!(pasted_url("github.com/octo/demo/pull/7"), None);
        assert_eq!(
            pasted_url("https://github.com/a https://github.com/b"),
            None
        );
        assert_eq!(pasted_url("http://[not-a-host"), None);
    }

    #[test]
    fn html_images_become_markdown_and_signed_urls_replace() {
        let body = [
            "Before <img width=\"200\" alt=\"Screen [shot]\" src=\"https://github.com/user-attachments/assets/1\"> after",
            "<IMG src='https://example.test/b.png' alt='Diagram'/>",
            "<img src=\"https://example.test/c.png\">",
            "![kept](https://github.com/user-attachments/assets/1)",
        ]
        .join("\n");
        let images: std::collections::HashMap<String, String> = [(
            "https://github.com/user-attachments/assets/1".to_string(),
            "https://signed.test/1?jwt=x".to_string(),
        )]
        .into_iter()
        .collect();
        let expected = [
            "Before ![Screen shot](https://signed.test/1?jwt=x) after",
            "![Diagram](https://example.test/b.png)",
            "![](https://example.test/c.png)",
            "![kept](https://signed.test/1?jwt=x)",
        ]
        .join("\n");
        assert_eq!(description_markdown(&body, &images), expected);
        assert_eq!(
            description_markdown("Plain <b>text</b>", &std::collections::HashMap::new()),
            "Plain <b>text</b>"
        );
    }

    #[test]
    fn merge_repositories_dedupes_case_insensitively() {
        let a = vec![
            ViewerRepository {
                owner: "octo".into(),
                name: "demo".into(),
            },
            ViewerRepository {
                owner: "acme".into(),
                name: "widgets".into(),
            },
        ];
        let b = vec![ViewerRepository {
            owner: "Octo".into(),
            name: "Demo".into(),
        }];
        let c = vec![ViewerRepository {
            owner: "acme".into(),
            name: "gears".into(),
        }];
        let merged = merge_repositories(&[a, b, c]);
        assert_eq!(
            merged,
            vec![
                ViewerRepository {
                    owner: "acme".into(),
                    name: "gears".into()
                },
                ViewerRepository {
                    owner: "acme".into(),
                    name: "widgets".into()
                },
                ViewerRepository {
                    owner: "Octo".into(),
                    name: "Demo".into()
                },
            ]
        );
    }

    #[test]
    fn hints_pick_most_urgent() {
        use crate::units::u044::types::*;
        fn summary_with(
            viewer_review: Option<ChangeRequestViewerReview>,
            viewer_request: Option<ViewerRequest>,
            review_decision: ReviewDecision,
            draft: bool,
        ) -> ChangeRequestSummary {
            ChangeRequestSummary {
                r#ref: ChangeRequestRef {
                    repository: ForgeRepository {
                        forge: "github".into(),
                        host: "github.com".into(),
                        owner: "octo".into(),
                        name: "demo".into(),
                    },
                    number: 7,
                },
                url: "u".into(),
                title: "t".into(),
                draft,
                author: None,
                head_sha: "a".repeat(40),
                checks_rollup: ChecksRollup::Success,
                review_decision,
                viewer_review,
                viewer_request,
                closing_issues: vec![],
                closing_issues_truncated: false,
                updated_at: "2026-10-01T00:00:00Z".into(),
            }
        }
        let requested = review_hint(
            &summary_with(
                Some(ChangeRequestViewerReview {
                    verdict: ReviewVerdict::ChangesRequested,
                    reviewed_sha: None,
                }),
                Some(ViewerRequest { team: None }),
                ReviewDecision::None,
                false,
            ),
            ForgeViewerFilter::Involved,
        );
        assert_eq!(requested.expect("hint").key, "reviewPage.hint.rerequested");
        let team = review_hint(
            &summary_with(
                None,
                Some(ViewerRequest {
                    team: Some("octo/core".into()),
                }),
                ReviewDecision::None,
                false,
            ),
            ForgeViewerFilter::ReviewRequested,
        );
        let team = team.expect("hint");
        assert_eq!(team.key, "reviewPage.hint.team");
        assert_eq!(
            team.params,
            vec![("team".to_string(), "octo/core".to_string())]
        );
        let approved = review_hint(
            &summary_with(
                Some(ChangeRequestViewerReview {
                    verdict: ReviewVerdict::Approved,
                    reviewed_sha: Some("a".repeat(40)),
                }),
                Some(ViewerRequest { team: None }),
                ReviewDecision::None,
                false,
            ),
            ForgeViewerFilter::Involved,
        );
        assert_eq!(approved.expect("hint").key, "reviewPage.hint.approvedByYou");
        let own = review_hint(
            &summary_with(None, None, ReviewDecision::Approved, false),
            ForgeViewerFilter::Authored,
        );
        assert_eq!(own.expect("hint").key, "reviewPage.hint.approved");
        let outside = review_hint(
            &summary_with(None, None, ReviewDecision::Approved, false),
            ForgeViewerFilter::Involved,
        );
        assert!(outside.is_none());
    }
}
