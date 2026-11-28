//! Pure Discover query and display helpers over market search results
//! (`presentation.ts`).

use std::{cmp::Ordering, collections::BTreeMap};

use dsh_ui_prelude::gpui::http_client::Url;

use super::{
    git_source::parse_git_market_index_source,
    model::{
        LocalizedText, MarketCompatibility, MarketDeclaration, MarketIndexMetadata,
        MarketIndexSummary, MarketListingEntry, MarketListingVersion, MarketSort,
        MarketSortKeyDeclaration, SortDirection,
    },
};

/// The Discover query: text, filters, and order, without paging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverQuery {
    pub text: String,
    pub category: Option<String>,
    pub labels: Vec<String>,
    pub sort: MarketSort,
}

/// The query a newly selected index starts with.
pub fn initial_query() -> DiscoverQuery {
    DiscoverQuery {
        text: String::new(),
        category: None,
        labels: Vec::new(),
        sort: MarketSort::Index,
    }
}

/// JavaScript's `String.prototype.trim`: Unicode whitespace at both ends.
pub fn js_trim(text: &str) -> &str {
    text.trim()
}

/**
 * Replace the query text. Index order becomes relevance order when blank text
 * gains words, and returns when the text becomes blank; an order chosen while
 * text is present stays.
 */
pub fn with_text(query: &DiscoverQuery, text: impl Into<String>) -> DiscoverQuery {
    let text = text.into();
    let was = js_trim(&query.text).is_empty();
    let blank = js_trim(&text).is_empty();
    let sort = if was && !blank && query.sort == MarketSort::Index {
        MarketSort::Relevance
    } else if blank && query.sort == MarketSort::Relevance {
        MarketSort::Index
    } else {
        query.sort.clone()
    };
    DiscoverQuery {
        text,
        category: query.category.clone(),
        labels: query.labels.clone(),
        sort,
    }
}

/**
 * Drop filters and the sort key the index no longer declares, so every active
 * choice stays visible in the toolbar. Returns `None` when every id is
 * declared, mirroring the oracle's identity-preserving return.
 */
pub fn declared_query(
    query: &DiscoverQuery,
    metadata: &MarketIndexMetadata,
) -> Option<DiscoverQuery> {
    let category = match &query.category {
        Some(category) if !metadata.categories.contains_key(category) => None,
        other => other.clone(),
    };
    let labels: Vec<String> = query
        .labels
        .iter()
        .filter(|label| metadata.labels.contains_key(*label))
        .cloned()
        .collect();
    let sort = match &query.sort {
        MarketSort::Key { id, .. } if !metadata.sort_keys.contains_key(id) => MarketSort::Index,
        sort => sort.clone(),
    };
    let unchanged =
        category == query.category && labels.len() == query.labels.len() && sort == query.sort;
    if unchanged {
        None
    } else {
        Some(DiscoverQuery {
            text: query.text.clone(),
            category,
            labels,
            sort,
        })
    }
}

/// Declarations with a localized `title`.
pub trait Titled {
    /// The declaration's localized title.
    fn title(&self) -> &LocalizedText;
}

impl Titled for MarketDeclaration {
    fn title(&self) -> &LocalizedText {
        &self.title
    }
}

impl Titled for MarketSortKeyDeclaration {
    fn title(&self) -> &LocalizedText {
        &self.title
    }
}

/// A declaration with its id and its title in the current language.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayDeclaration<T> {
    pub id: String,
    pub title: String,
    pub declaration: T,
}

/**
 * Order declarations by their localized title, then by id code points.
 *
 * `compare` is the locale collation of `Intl.Collator(language)`, supplied by
 * the assembly; ties fall to the id's code-point order as in the oracle.
 */
pub fn display_declarations<T: Titled + Clone>(
    declarations: &BTreeMap<String, T>,
    resolve_text: impl Fn(&LocalizedText) -> String,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Vec<DisplayDeclaration<T>> {
    let mut items: Vec<DisplayDeclaration<T>> = declarations
        .iter()
        .map(|(id, declaration)| DisplayDeclaration {
            id: id.clone(),
            title: resolve_text(declaration.title()),
            declaration: declaration.clone(),
        })
        .collect();
    items.sort_by(|a, b| {
        compare(&a.title, &b.title).then_with(|| {
            if a.id < b.id {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        })
    });
    items
}

/**
 * The version an entry presents and installs by default: its default version,
 * or its highest version when none is compatible. The Host lists at least one
 * version and names a listed default.
 */
pub fn presented_version(entry: &MarketListingEntry) -> &MarketListingVersion {
    entry
        .versions
        .iter()
        .find(|version| Some(&version.version.version) == entry.default_version.as_ref())
        .unwrap_or(&entry.versions[0])
}

/// One fact about where an entry installs from, keyed for its localized label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceFact {
    /// npm package spec `name@version`.
    Package(String),
    /// npm registry URL.
    Registry(String),
    /// Git repository URL.
    Repository(String),
    /// Full commit SHA.
    Commit(String),
    /// Repository-relative package directory.
    Directory(String),
}

impl SourceFact {
    /// The locale key of the fact's label.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Package(_) => "factPackage",
            Self::Registry(_) => "factRegistry",
            Self::Repository(_) => "factRepository",
            Self::Commit(_) => "factCommit",
            Self::Directory(_) => "factDirectory",
        }
    }

    /// The fact value.
    pub fn value(&self) -> &str {
        match self {
            Self::Package(value)
            | Self::Registry(value)
            | Self::Repository(value)
            | Self::Commit(value)
            | Self::Directory(value) => value,
        }
    }
}

/**
 * List where a version installs from, so users can check its origin before
 * installing: the npm package and registry, or the repository, full commit,
 * and package directory.
 */
pub fn source_facts(name: &str, version: &MarketListingVersion) -> Vec<SourceFact> {
    match &version.version.source {
        super::model::MarketSource::Npm { registry } => {
            let mut facts = vec![SourceFact::Package(format!(
                "{}@{}",
                name, version.version.version
            ))];
            if let Some(registry) = registry {
                facts.push(SourceFact::Registry(registry.clone()));
            }
            facts
        }
        super::model::MarketSource::Git { url, commit, path } => {
            let mut facts = vec![
                SourceFact::Repository(url.clone()),
                SourceFact::Commit(commit.clone()),
            ];
            if let Some(path) = path {
                facts.push(SourceFact::Directory(path.clone()));
            }
            facts
        }
    }
}

/// The `host` of a URL as JavaScript reports it, including a non-default port.
fn url_host(url: &Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}

/**
 * Name an index source: its market title once read, otherwise its host. A URL
 * the parser cannot parse is shown as written.
 */
pub fn index_label(
    index: &MarketIndexSummary,
    resolve_text: impl Fn(&LocalizedText) -> String,
) -> String {
    if let Some(title) = &index.title {
        return resolve_text(title);
    }
    match Url::parse(&index.url) {
        Ok(url) => url_host(&url),
        Err(_) => index.url.clone(),
    }
}

struct GitHubIndexName {
    label: String,
    location: String,
}

/// `\/([\w.-]+\/[\w.-]+)\.git$` over a pathname, capturing `owner/repo`.
fn github_git_repository(pathname: &str) -> Option<&str> {
    let path = pathname.strip_prefix('/')?;
    let path = path.strip_suffix(".git")?;
    let mut parts = path.split('/');
    let (owner, repo, None) = (parts.next()?, parts.next()?, parts.next()) else {
        return None;
    };
    let segment = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    if segment(owner) && segment(repo) {
        Some(path)
    } else {
        None
    }
}

/// `^\/[\w.-]+\/[\w.-]+\/(?=[^/]+\/[^/])` — owner/repo slash followed by at
/// least two more segments.
fn github_raw_prefix(pathname: &str) -> Option<&str> {
    let stripped = pathname.strip_prefix('/')?;
    let mut parts = stripped.splitn(4, '/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    let rest = parts.next()?;
    let segment = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    if !segment(owner) || !segment(repo) {
        return None;
    }
    // The lookahead `[^/]+/[^/]` requires at least two further segments.
    let mut rest_parts = rest.split('/');
    let first = rest_parts.next()?;
    let second = rest_parts.next()?;
    if first.is_empty() || second.is_empty() {
        return None;
    }
    let prefix_len = 1 + owner.len() + 1 + repo.len() + 1;
    Some(&pathname[..prefix_len])
}

fn github_index_name(
    index: &MarketIndexSummary,
    resolve_text: &impl Fn(&LocalizedText) -> String,
) -> Option<GitHubIndexName> {
    let url = Url::parse(&index.url).ok()?;
    let host = url.host_str()?;
    let protocol = format!("{}:", url.scheme());
    if host == "github.com" && (protocol == "git+https:" || protocol == "git+ssh:") {
        // The url crate does not know the git+https/git+ssh schemes' default
        // ports, but parsing is scheme-agnostic; host_str applies.
        let repository = github_git_repository(url.path())?;
        let parsed = parse_git_market_index_source(&index.url).ok()?;
        let reference = parsed.git_ref.as_deref().unwrap_or("HEAD");
        return Some(GitHubIndexName {
            label: format!("github:{repository}"),
            location: format!("{}:{}", reference, parsed.path),
        });
    }
    if host == "raw.githubusercontent.com" && (protocol == "https:" || protocol == "http:") {
        let prefix = github_raw_prefix(url.path())?;
        let source = format!("github:{}", &prefix[1..prefix.len() - 1]);
        let label = match &index.title {
            None => source,
            Some(title) => format!("{} · {}", resolve_text(title), source),
        };
        return Some(GitHubIndexName {
            label,
            location: url.path()[prefix.len()..].to_owned(),
        });
    }
    None
}

fn repeated_labels(items: &[String]) -> Vec<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut repeated: Vec<String> = Vec::new();
    for label in items {
        if seen.contains(&label.as_str()) && !repeated.contains(label) {
            repeated.push(label.clone());
        }
        if !seen.contains(&label.as_str()) {
            seen.push(label);
        }
    }
    repeated
}

/// One menu item of the index selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexMenuItem {
    /// The configured source URL.
    pub id: String,
    pub label: String,
}

/**
 * Label the Discover selector and its menu in source order. Titled Raw indexes
 * keep their localized title. Duplicate GitHub labels include the file
 * location, then an ordinal if the location still matches.
 */
pub fn index_menu_items(
    indexes: &[MarketIndexSummary],
    resolve_text: impl Fn(&LocalizedText) -> String,
) -> Vec<IndexMenuItem> {
    struct Item {
        id: String,
        label: String,
        location: Option<String>,
    }
    let items: Vec<Item> = indexes
        .iter()
        .map(|index| {
            let github = github_index_name(index, &resolve_text);
            Item {
                id: index.url.clone(),
                label: github
                    .as_ref()
                    .map(|name| name.label.clone())
                    .unwrap_or_else(|| index_label(index, &resolve_text)),
                location: github.map(|name| name.location),
            }
        })
        .collect();
    let duplicates = repeated_labels(
        &items
            .iter()
            .map(|item| item.label.clone())
            .collect::<Vec<_>>(),
    );
    let named: Vec<Item> = items
        .into_iter()
        .map(
            |item| match (&item.location, duplicates.contains(&item.label)) {
                (Some(location), true) => Item {
                    label: format!("{} · {}", item.label, location),
                    ..item
                },
                _ => item,
            },
        )
        .collect();
    let repeated = repeated_labels(
        &named
            .iter()
            .map(|item| item.label.clone())
            .collect::<Vec<_>>(),
    );
    let mut positions: BTreeMap<String, usize> = BTreeMap::new();
    named
        .into_iter()
        .map(|item| {
            if item.location.is_none() || !repeated.contains(&item.label) {
                return IndexMenuItem {
                    id: item.id,
                    label: item.label,
                };
            }
            let position = positions.get(&item.label).copied().unwrap_or(0) + 1;
            positions.insert(item.label.clone(), position);
            IndexMenuItem {
                id: item.id,
                label: format!("{} ({})", item.label, position),
            }
        })
        .collect()
}

/// Whether a version carries a SemVer prerelease suffix.
pub fn prerelease(version: &str) -> bool {
    version
        .split('+')
        .next()
        .is_some_and(|core| core.contains('-'))
}

/// Whether installation accepts a version: compatible, or covered by an
/// exemption.
pub fn installable(compatibility: &MarketCompatibility) -> bool {
    compatibility.is_compatible() || compatibility.is_exempted()
}

/**
 * The version Update offers for an entry: the presented one when it updates
 * the installed copy, else the newest stable update.
 */
pub fn update_target(entry: &MarketListingEntry) -> Option<&MarketListingVersion> {
    let updates =
        |version: &MarketListingVersion| version.update && installable(&version.compatibility);
    let presented = presented_version(entry);
    if updates(presented) {
        return Some(presented);
    }
    entry
        .versions
        .iter()
        .find(|version| updates(version) && !prerelease(&version.version.version))
}

/// The sort menu id of a sort.
pub fn sort_menu_id(sort: &MarketSort) -> String {
    match sort {
        MarketSort::Key { id, .. } => format!("key:{id}"),
        MarketSort::Index => "index".to_owned(),
        MarketSort::Relevance => "relevance".to_owned(),
        MarketSort::Published { .. } => "published".to_owned(),
    }
}

/// Whether a query selects every plugin of the index.
pub fn unfiltered(query: &DiscoverQuery) -> bool {
    js_trim(&query.text).is_empty() && query.category.is_none() && query.labels.is_empty()
}

/// Resolve an entry's title: its localized title, or its package name.
pub fn entry_title(
    entry: &MarketListingEntry,
    resolve_text: impl Fn(&LocalizedText) -> String,
) -> String {
    match &entry.title {
        None => entry.name.clone(),
        Some(title) => resolve_text(title),
    }
}

/// The sort a direction flip produces, as the toolbar's footer item applies.
pub fn flipped_direction(sort: &MarketSort) -> MarketSort {
    match sort {
        MarketSort::Published { direction } => MarketSort::Published {
            direction: direction.flipped(),
        },
        MarketSort::Key { id, direction } => MarketSort::Key {
            id: id.clone(),
            direction: direction.flipped(),
        },
        other => other.clone(),
    }
}

/// The sort direction label key of the direction menu footer.
pub fn direction_switch_key(sort: &MarketSort) -> &'static str {
    match sort.direction() {
        Some(SortDirection::Asc) => "switchToDescending",
        _ => "switchToAscending",
    }
}
