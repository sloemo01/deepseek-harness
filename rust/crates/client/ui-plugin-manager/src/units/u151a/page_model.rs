//! Platform-neutral behavior transcribed from `PluginManagerPage.tsx`.
//!
//! The GPUI adapter consumes these derivations; they deliberately carry no
//! element or framework type so the same rules can drive another native shell.

use std::collections::{BTreeMap, HashSet};

use unicode_normalization::UnicodeNormalization;

use crate::units::u153b::{
    manager::Manager,
    model::PluginManagerModel,
    navigation::{Origin, View},
    presentation::{Translate, management_text, package_text, registry_text, row_text},
    protocol::{
        Availability, ErrorCode, FailureKind, FailureSite, FiberPhase, LocalizedText, Registry,
        UpdateKind,
    },
    state::{
        InstallFailure, InstallPhase, InstallState, PackageRow, PackageView, Snapshot,
        VersionCheck, update_candidate,
    },
};

/// Official built-in application and profile bundles never represented in cards or details.
pub const HIDDEN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-base",
    "@deepseek-ai/dsh-web-app",
    "@deepseek-ai/dsh-headless",
    "@deepseek-ai/dsh-sdk-app",
    "@deepseek-ai/dsh-acp-app",
    "@deepseek-ai/dsh-sdk-minimal",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-cua-mcp",
];

/// Optional bundles ranked first, in exactly the Web page's order.
pub const EXTENSION_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
];

/// Optional bundles held back from the main list until enabled; ranked last on More.
pub const MORE_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-deepseek-chat-import",
    "@deepseek-ai/dsh-subagent-codex",
    "@deepseek-ai/dsh-subagent-claude-code",
];

/// Navigation value of the page's own tab; contributed tabs use registration ids.
pub const INSTALLED_TAB: &str = "installed";
/// How long a newly enabled package remains highlighted.
pub const HIGHLIGHT_MS: u64 = 2_400;
/// More than this many rows shows the parts filter.
pub const ROW_FILTER_THRESHOLD: usize = 10;
/// Artwork inside a 48px card frame.
pub const CARD_ARTWORK_SIZE: f32 = 36.0;
/// Artwork inside a 40px row frame.
pub const ROW_ARTWORK_SIZE: f32 = 30.0;
/// Output lines before the terminal folds a long pnpm log.
pub const INSTALL_TERMINAL_LINES: usize = 12;

fn rank_in(list: &[&str], name: &str) -> Option<usize> {
    list.iter().position(|candidate| *candidate == name)
}

/// Whether any patch row declared by this bundle is live and enabled.
pub fn rows_running(pkg: &PackageView) -> bool {
    pkg.rows.iter().any(|row| row.enabled)
}

/// Whether an official optional bundle is pinned to the main list.
pub fn pinned_to_main_list(pkg: &PackageView) -> bool {
    rank_in(MORE_BUNDLES, &pkg.name).is_none() || pkg.enabled
}

/// Rank shared by the main list and the More list.
pub fn optional_bundle_rank(name: &str) -> usize {
    if let Some(rank) = rank_in(EXTENSION_BUNDLES, name) {
        return rank;
    }
    match rank_in(MORE_BUNDLES, name) {
        Some(held_back) => EXTENSION_BUNDLES.len() + 1 + held_back,
        None => EXTENSION_BUNDLES.len(),
    }
}

/// Sort optional official bundles without otherwise reordering equal ranks.
pub fn order_optional_bundles(packages: &[PackageView]) -> Vec<PackageView> {
    let mut ordered = packages.to_vec();
    ordered.sort_by_key(|pkg| optional_bundle_rank(&pkg.name));
    ordered
}

/// How long a toast holds: at least 3s, at most 8s, 80ms per character between.
pub fn toast_hold_ms(text: &str) -> u64 {
    (text.chars().count() as u64 * 80).clamp(3_000, 8_000)
}

/// State-dot categories exposed by the source page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotState {
    Idle,
    Ongoing,
    Done,
    Error,
}

/// Locale key for a live root-fiber phase.
pub fn phase_key(phase: FiberPhase) -> &'static str {
    match phase {
        FiberPhase::Pending | FiberPhase::Disabled => "rowPhasePending",
        FiberPhase::Loading => "rowPhaseLoading",
        FiberPhase::Active => "rowPhaseActive",
        FiberPhase::Failed => "rowPhaseFailed",
        FiberPhase::Unloading => "rowPhaseUnloading",
    }
}

/// Dot state for a live root-fiber phase.
pub fn phase_dot(phase: FiberPhase) -> DotState {
    match phase {
        FiberPhase::Pending | FiberPhase::Disabled => DotState::Idle,
        FiberPhase::Loading | FiberPhase::Unloading => DotState::Ongoing,
        FiberPhase::Active => DotState::Done,
        FiberPhase::Failed => DotState::Error,
    }
}

/// What a row's state line says: off, or the phase its fiber is in.
pub fn row_state_key(row: &PackageRow) -> &'static str {
    if !row.enabled {
        "partOff"
    } else {
        row.phase.map_or("rowStateIdle", phase_key)
    }
}

/// Dot beside a row: its fiber phase, or idle.
pub fn row_dot_state(row: &PackageRow) -> DotState {
    if !row.enabled {
        return DotState::Idle;
    }
    row.phase.map_or(DotState::Idle, phase_dot)
}

/// Counts line over a pack's components: total, then only states that occur.
pub fn parts_summary(rows: &[PackageRow], t: &Translate<'_>) -> String {
    let failed = rows
        .iter()
        .filter(|row| row.phase == Some(FiberPhase::Failed))
        .count();
    let off = rows.iter().filter(|row| !row.enabled).count();
    let running = rows
        .iter()
        .filter(|row| row.enabled && row.phase == Some(FiberPhase::Active))
        .count();
    let mut parts = vec![t("partsCountTotal", &[("count", &rows.len().to_string())])];
    if running > 0 {
        parts.push(t("partsCountRunning", &[("count", &running.to_string())]));
    }
    if off > 0 {
        parts.push(t("partsCountOff", &[("count", &off.to_string())]));
    }
    if failed > 0 {
        parts.push(t("partsCountFailed", &[("count", &failed.to_string())]));
    }
    parts.join(" · ")
}

/// Display status of one package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageStatus {
    Running,
    Disabled,
    NotRunning,
    Problem,
}

impl PackageStatus {
    /// Tag key for statuses that carry one.
    pub fn tag_key(self) -> Option<&'static str> {
        match self {
            Self::Running | Self::Disabled => None,
            Self::NotRunning => Some("statusNotRunning"),
            Self::Problem => Some("statusProblem"),
        }
    }

    /// Stable `data-plugin-status` discriminator.
    pub fn as_data(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Disabled => "disabled",
            Self::NotRunning => "not-running",
            Self::Problem => "problem",
        }
    }
}

/// A selected bundle the Host reports an error for is not running when none of its rows is live.
pub fn package_status(pkg: &PackageView) -> PackageStatus {
    if pkg.enabled
        && pkg.error.is_some()
        && pkg.rows.iter().all(|row| row.declared.entry_id.is_none())
    {
        return PackageStatus::NotRunning;
    }
    if pkg.error.is_some()
        || (pkg.enabled
            && pkg
                .rows
                .iter()
                .any(|row| row.phase == Some(FiberPhase::Failed)))
    {
        return PackageStatus::Problem;
    }
    if pkg.enabled {
        PackageStatus::Running
    } else {
        PackageStatus::Disabled
    }
}

/// Registry version a finished version check offers.
pub fn version_update(check: Option<&VersionCheck>) -> Option<&str> {
    match check {
        Some(VersionCheck::Done { list, .. }) => update_candidate(list).map(|v| v.version.as_str()),
        _ => None,
    }
}

/// Whether the locally installed target already differs from the registry/catalog target.
pub fn update_available(pkg: &PackageView) -> bool {
    let Some(target) = &pkg.install_target else {
        return false;
    };
    if !pkg.installed || !pkg.removable || pkg.availability == Availability::Installation {
        return false;
    }
    pkg.version.as_deref() != Some(target.version.as_str())
        || ((target.spec.starts_with("link:")
            || pkg
                .source
                .as_deref()
                .is_some_and(|source| source.starts_with("link:")))
            && pkg.source.as_deref() != Some(target.spec.as_str()))
}

/// Tone of the toolbar update sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateNoteTone {
    Info,
    Error,
}

/// Sentence about the completed registry-version checks; none while any check is absent/running.
pub fn updates_note(
    packages: &[PackageView],
    versions: &BTreeMap<String, VersionCheck>,
    t: &Translate<'_>,
) -> Option<(String, Option<UpdateNoteTone>)> {
    let checks: Vec<Option<&VersionCheck>> = packages
        .iter()
        .filter(|pkg| pkg.update == Some(UpdateKind::Registry))
        .map(|pkg| versions.get(&pkg.name))
        .collect();
    if checks.is_empty()
        || checks
            .iter()
            .any(|check| matches!(check, None | Some(VersionCheck::Checking)))
    {
        return None;
    }
    let available = checks
        .iter()
        .filter(|check| {
            check
                .and_then(|check| version_update(Some(check)))
                .is_some()
        })
        .count();
    if available > 0 {
        return Some((
            t("updatesAvailable", &[("count", &available.to_string())]),
            Some(UpdateNoteTone::Info),
        ));
    }
    if checks.iter().any(|check| {
        matches!(
            check,
            Some(VersionCheck::Done {
                list: crate::units::u153b::protocol::VersionList::Refused { .. },
                ..
            })
        )
    }) {
        return Some((t("updatesFailed", &[]), Some(UpdateNoteTone::Error)));
    }
    Some((t("updatesNone", &[]), None))
}

/// Reference shape published to detail slots for one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRowRef {
    pub row_id: String,
    pub module_name: String,
    pub enabled: bool,
}

/// Reference shape published to detail slots for one bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPackageRef {
    pub name: String,
    pub version: Option<String>,
    pub installed: bool,
    pub availability: Availability,
    pub official: bool,
    pub enabled: bool,
    pub rows: Vec<PluginRowRef>,
}

/// One row as detail slots see it.
pub fn row_ref(row: &PackageRow) -> PluginRowRef {
    PluginRowRef {
        row_id: row.declared.row_id.clone(),
        module_name: row.declared.module_name.clone(),
        enabled: row.enabled,
    }
}

/// One bundle as detail slots see it.
pub fn package_ref(pkg: &PackageView) -> PluginPackageRef {
    PluginPackageRef {
        name: pkg.name.clone(),
        version: pkg.version.clone(),
        installed: pkg.installed,
        availability: pkg.availability,
        official: pkg.official,
        enabled: pkg.enabled,
        rows: pkg.rows.iter().map(row_ref).collect(),
    }
}

fn strip_text(value: &str) -> String {
    if value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return value.to_owned();
    }
    value
        .nfkd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .nfkc()
        .map(|c| match c {
            'ø' => 'o',
            'Ø' => 'O',
            'ł' => 'l',
            'Ł' => 'L',
            'đ' | 'ð' => 'd',
            'Đ' | 'Ð' => 'D',
            'ı' => 'i',
            'ħ' => 'h',
            'Ħ' => 'H',
            'ŧ' => 't',
            'Ŧ' => 'T',
            c => c,
        })
        .collect()
}

fn fold_text(value: &str) -> String {
    strip_text(value).to_lowercase()
}

fn unspaced(c: char) -> bool {
    matches!(
        c,
        '\u{1100}'..='\u{11ff}'
            | '\u{2e80}'..='\u{a4cf}'
            | '\u{a960}'..='\u{a97f}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{fe30}'..='\u{fe4f}'
            | '\u{ff00}'..='\u{ffef}'
    )
}

fn word_start(_text: &str, byte_index: usize, c: char, previous: Option<char>) -> bool {
    byte_index == 0
        || previous.is_some_and(|p| !p.is_alphanumeric())
        || unspaced(c)
        || (c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase()))
}

fn in_order(term: &str, text: &str) -> bool {
    let mut rest = text;
    for c in term.chars() {
        let Some(at) = rest.find(c) else { return false };
        rest = &rest[at + c.len_utf8()..];
    }
    true
}

/// Best fuzzysort score over tails beginning at source word starts.
fn fuzzy_word_start_score(
    folded_term: &str,
    stripped_term: &str,
    stripped_text: &str,
) -> Option<f64> {
    if !in_order(folded_term, &stripped_text.to_lowercase()) {
        return None;
    }
    let first = stripped_term.chars().next()?.to_lowercase().next()?;
    let chars: Vec<char> = stripped_text.chars().collect();
    let mut starts = Vec::new();
    let mut previous = None;
    let mut byte_index = 0;
    for (char_index, c) in chars.iter().copied().enumerate() {
        if word_start(stripped_text, byte_index, c, previous) {
            starts.push((char_index, byte_index, c));
        }
        byte_index += c.len_utf8();
        previous = Some(c);
    }
    let mut best = None::<f64>;
    for (char_index, byte_index, c) in starts {
        if c.to_lowercase().next() != Some(first) {
            continue;
        }
        let tail = &stripped_text[byte_index..];
        let Some((score, indexes)) = super::text_search::fuzzysort_single(stripped_term, tail)
        else {
            continue;
        };
        // Text-search accepts an alignment only when its first matched character is itself
        // a word start in the complete key, not merely inside the attempted tail.
        let first_match_char = char_index + indexes.first().copied().unwrap_or(0);
        let mut match_byte = 0;
        let mut match_previous = None;
        for (index, ch) in chars.iter().copied().enumerate().take(first_match_char + 1) {
            if index == first_match_char
                && !word_start(stripped_text, match_byte, ch, match_previous)
            {
                break;
            }
            if index == first_match_char {
                best = Some(best.map_or(score, |best: f64| best.max(score)));
                break;
            }
            match_byte += ch.len_utf8();
            match_previous = Some(ch);
        }
    }
    best
}

fn localized_values(text: Option<&LocalizedText>) -> Vec<&str> {
    match text {
        None | Some(LocalizedText::Literal(_)) => text
            .and_then(|text| match text {
                LocalizedText::Literal(value) => Some(vec![value.as_str()]),
                _ => None,
            })
            .unwrap_or_default(),
        Some(LocalizedText::Translations { english, values }) => {
            let mut all = vec![english.as_str()];
            all.extend(values.values().map(String::as_str));
            all
        }
    }
}

/// Search the package rows using the source page's key partitioning and ranking tiers.
pub fn filter_rows<'a>(rows: &'a [PackageRow], query: &str) -> Vec<&'a PackageRow> {
    let terms: Vec<(String, String)> = query
        .split_whitespace()
        .map(strip_text)
        .map(|stripped| (fold_text(&stripped), stripped))
        .filter(|(folded, _)| !folded.is_empty())
        .collect();
    if terms.is_empty() {
        return rows.iter().collect();
    }
    let mut ranked = Vec::new();
    'rows: for (index, row) in rows.iter().enumerate() {
        let mut fuzzy = vec![
            row.declared.row_id.as_str(),
            row.declared.module_name.as_str(),
        ];
        if let Some(meta) = &row.declared.meta {
            fuzzy.extend(localized_values(meta.title.as_ref()));
        }
        let substring = row
            .declared
            .meta
            .as_ref()
            .map(|meta| localized_values(meta.description.as_ref()))
            .unwrap_or_default();
        let fuzzy_keys: Vec<(String, String)> = fuzzy
            .into_iter()
            .filter(|v| !v.is_empty())
            .map(|v| (fold_text(v), strip_text(v)))
            .collect();
        let substring_keys: Vec<String> = substring
            .into_iter()
            .filter(|v| !v.is_empty())
            .map(fold_text)
            .collect();
        let mut total = 0.0f32;
        for (term, stripped_term) in &terms {
            let mut best = None::<f32>;
            for (folded, stripped) in &fuzzy_keys {
                if folded.starts_with(term) {
                    best = Some(best.unwrap_or(0.0).max(4.0));
                } else if folded.contains(term) {
                    best = Some(best.unwrap_or(0.0).max(3.0));
                } else if let Some(score) = fuzzy_word_start_score(term, stripped_term, stripped) {
                    best = Some(best.unwrap_or(0.0).max(2.0 + score.min(0.99) as f32));
                }
            }
            if substring_keys.iter().any(|text| text.contains(term)) {
                best = Some(best.unwrap_or(0.0).max(1.0));
            }
            let Some(score) = best else { continue 'rows };
            total += score;
        }
        ranked.push((total, index, row));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.into_iter().map(|(_, _, row)| row).collect()
}

/// Rows visibility and filtering state used by the components section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowsVisibility {
    pub show_filter: bool,
    pub empty: bool,
    pub filter_empty: bool,
}

pub fn rows_visibility(row_count: usize, shown_count: usize) -> RowsVisibility {
    RowsVisibility {
        show_filter: row_count > ROW_FILTER_THRESHOLD,
        empty: row_count == 0,
        filter_empty: row_count > 0 && shown_count == 0,
    }
}

/// Which bundles the page lists, before splitting them into groups.
pub fn listed_packages(packages: &[PackageView]) -> Vec<&PackageView> {
    packages
        .iter()
        .filter(|pkg| {
            !HIDDEN_BUNDLES.contains(&pkg.name.as_str())
                && (pkg.listed_by_default != Some(false)
                    || pkg.enabled
                    || pkg.installed
                    || rows_running(pkg))
                && (pkg.installed || pkg.official || pkg.error.is_some())
        })
        .collect()
}

/// Main-list derivation transcribed from the render body. References remain in Host order.
pub struct ListDerivation<'a> {
    pub listed: Vec<&'a PackageView>,
    pub mine: Vec<&'a PackageView>,
    pub official: Vec<&'a PackageView>,
    pub ordered: Vec<&'a PackageView>,
    pub pinned: HashSet<&'a str>,
    pub extensions: Vec<&'a PackageView>,
    pub more: Vec<&'a PackageView>,
}

pub fn derive_lists(packages: &[PackageView]) -> ListDerivation<'_> {
    let listed = listed_packages(packages);
    let mine = listed.iter().copied().filter(|pkg| !pkg.official).collect();
    let official: Vec<&PackageView> = listed.iter().copied().filter(|pkg| pkg.official).collect();
    let mut ordered = official.clone();
    ordered.sort_by_key(|pkg| optional_bundle_rank(&pkg.name));
    let pinned = official
        .iter()
        .copied()
        .filter(|pkg| pinned_to_main_list(pkg))
        .map(|pkg| pkg.name.as_str())
        .collect::<HashSet<_>>();
    let extensions = ordered
        .iter()
        .copied()
        .filter(|pkg| pinned.contains(pkg.name.as_str()))
        .collect();
    let more = ordered.clone();
    ListDerivation {
        listed,
        mine,
        official,
        ordered,
        pinned,
        extensions,
        more,
    }
}

fn view_package_name(view: &View) -> Option<&str> {
    match view {
        View::Package { name, .. } | View::Row { name, .. } => Some(name),
        _ => None,
    }
}

fn view_origin(view: &View) -> Option<&Origin> {
    match view {
        View::Package { origin, .. } | View::Row { origin, .. } => Some(origin),
        _ => None,
    }
}

/// The view derivation at the top of `PluginManagerPage`.
pub struct PageDerivation<'a> {
    pub open_package: Option<&'a PackageView>,
    pub open_row: Option<&'a PackageRow>,
    pub on_installed: bool,
    pub shows_cards: bool,
    pub detail_from_more: bool,
    pub shows_more_list: bool,
    pub shows_main_list: bool,
    pub installed_cards: bool,
    pub open_package_in_more: bool,
    pub return_tab: Option<String>,
    pub back_to_more: bool,
    pub loaded: bool,
    pub refreshing: bool,
}

pub fn derive_page<'a>(
    snapshot: &'a Snapshot,
    lists: &ListDerivation<'a>,
    view: &View,
    selected_tab: &str,
    contributed_tab_exists: bool,
) -> PageDerivation<'a> {
    let tab = if contributed_tab_exists || selected_tab == INSTALLED_TAB {
        selected_tab
    } else {
        INSTALLED_TAB
    };
    let open_package = view_package_name(view)
        .and_then(|name| lists.listed.iter().copied().find(|pkg| pkg.name == name));
    let open_row = match (view, open_package) {
        (View::Row { row_id, .. }, Some(pkg)) => {
            pkg.rows.iter().find(|row| row.declared.row_id == *row_id)
        }
        _ => None,
    };
    let on_installed = tab == INSTALLED_TAB;
    let open_item_matches = matches!(view, View::Item { .. });
    let shows_cards = !on_installed || (open_package.is_none() && !open_item_matches);
    let detail_from_more = matches!(view, View::Package { .. } | View::Row { .. })
        && (view_origin(view).is_some_and(|origin| origin.from_more)
            || open_package.is_some_and(|pkg| {
                rank_in(MORE_BUNDLES, &pkg.name).is_some()
                    && !lists.pinned.contains(pkg.name.as_str())
            }));
    let shows_more_list =
        on_installed && shows_cards && (matches!(view, View::More) || detail_from_more);
    let shows_main_list = shows_cards && !shows_more_list;
    let installed_cards = on_installed && shows_cards;
    let return_tab = view_origin(view).and_then(|origin| origin.return_tab.clone());
    let open_package_in_more = open_package.is_some_and(|pkg| pkg.official) && detail_from_more;
    let back_to_more = open_package_in_more && return_tab.is_none();
    PageDerivation {
        open_package,
        open_row,
        on_installed,
        shows_cards,
        detail_from_more,
        shows_more_list,
        shows_main_list,
        installed_cards,
        open_package_in_more,
        return_tab,
        back_to_more,
        loaded: matches!(
            snapshot.status,
            crate::units::u153b::state::Status::Ready | crate::units::u153b::state::Status::Error
        ),
        refreshing: snapshot.refresh_status
            == crate::units::u153b::state::RefreshStatus::Refreshing,
    }
}

/// Whether a row switch is locked by the Host or by absence of a live entry.
pub fn row_locked(row: &PackageRow) -> bool {
    row.read_only_reason.is_some() || row.declared.entry_id.is_none()
}

/// Whether a bundle switch is enabled by the source page.
pub fn bundle_switch_disabled(pkg: &PackageView, busy: bool) -> bool {
    busy || pkg.read_only_reason.is_some()
        || (!pkg.enabled
            && pkg.error.as_ref().is_some_and(|error| {
                error.code == ErrorCode::UnsupportedPlatform
                    || !(pkg.availability == Availability::Missing && pkg.install_target.is_some())
            }))
}

/// Sentence under the spec field when inspection refuses the input.
pub fn input_problem_key(problem: &str) -> Option<&'static str> {
    Some(match problem {
        "invalid-spec" => "installProblemInvalid",
        "already-installed" => "installProblemInstalled",
        "shipped" => "installProblemShipped",
        "not-found" => "installProblemNotFound",
        "not-a-package" => "installProblemNotPackage",
        "not-a-bundle" => "installProblemNotBundle",
        "network" => "installProblemNetwork",
        "unknown" => "installProblemUnknown",
        _ => return None,
    })
}

/// The registries asked, by display name, in the dictionary's list form.
pub fn registry_list(registries: &[Registry], resolved: Option<&str>, t: &Translate<'_>) -> String {
    registries
        .iter()
        .map(|registry| registry_text(registry.as_deref(), resolved, t).0)
        .collect::<Vec<_>>()
        .join(&t("registryListSeparator", &[]))
}

/// A network refusal answered by no registry names every registry asked.
pub fn input_problem_sentence(
    problem: &str,
    reason: &str,
    registries: Option<&[Registry]>,
    resolved: Option<&str>,
    t: &Translate<'_>,
) -> String {
    let asked = registries.unwrap_or(&[]);
    if problem == "network" && asked.len() > 1 {
        t(
            "installProblemNetworkAll",
            &[("registries", &registry_list(asked, resolved, t))],
        )
    } else {
        t(
            input_problem_key(problem).unwrap_or("installProblemUnknown"),
            &[("reason", reason)],
        )
    }
}

fn failure_kind_key(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::PnpmMissing => "installFailurePnpmMissing",
        FailureKind::Timeout => "installFailureTimeout",
        FailureKind::NotFound => "installFailureNotFound",
        FailureKind::NoMatchingVersion => "installFailureNoMatchingVersion",
        FailureKind::Network => "installFailureNetwork",
        FailureKind::DiskFull => "installFailureDiskFull",
        FailureKind::Permission => "installFailurePermission",
        FailureKind::BuildBlocked => "installFailureBuildBlocked",
        FailureKind::Integrity => "installFailureIntegrity",
        FailureKind::Unknown => "installFailureGeneric",
    }
}

/// The failed install screen's single explanatory sentence.
pub fn failure_text(
    failure: Option<&InstallFailure>,
    install: &InstallState,
    t: &Translate<'_>,
) -> String {
    let Some(failure) = failure else {
        return t("installFailureGeneric", &[]);
    };
    if failure.code == Some(ErrorCode::IncompatibleVersion) {
        return management_text(
            ErrorCode::IncompatibleVersion,
            None,
            &failure.incompatible,
            true,
            t,
        );
    }
    if failure.kind == Some(FailureKind::BuildBlocked) && failure.pending_builds.is_empty() {
        return t("installFailureBuildBlockedManual", &[]);
    }
    if failure.failed_at == Some(FailureSite::SpecHost) {
        if let Some(host) = install
            .subject
            .as_ref()
            .and_then(|s| s.accepted.host.as_deref())
        {
            return t("installFailureNetworkHost", &[("host", host)]);
        }
    }
    let asked = install
        .attempts
        .as_ref()
        .map_or(&[][..], |a| a.registries.as_slice());
    if failure.failed_at == Some(FailureSite::Registry)
        && matches!(
            failure.kind,
            Some(FailureKind::Network | FailureKind::Timeout)
        )
        && asked.len() > 1
    {
        let resolved = install
            .registries
            .as_ref()
            .and_then(|r| r.resolved.as_deref());
        return t(
            "installFailureNetworkAll",
            &[("registries", &registry_list(asked, resolved, t))],
        );
    }
    if let Some(kind) = failure.kind {
        return t(failure_kind_key(kind), &[]);
    }
    if let Some(code) = failure.code {
        return management_text(code, Some(&failure.reason), &failure.incompatible, false, t);
    }
    if !failure.reason.is_empty() {
        return failure.reason.clone();
    }
    if failure.stage == Some(crate::units::u153b::protocol::Stage::Enable)
        && failure.enabled == Some(true)
    {
        t("installFailedEnabling", &[])
    } else {
        t("installFailureGeneric", &[])
    }
}

/// Lines shown in the install subject card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectLines {
    pub spec: String,
    pub title: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub show_spec: bool,
}

fn subject_kind_key(kind: crate::units::u153b::protocol::SpecKind) -> Option<&'static str> {
    match kind {
        crate::units::u153b::protocol::SpecKind::Registry => None,
        crate::units::u153b::protocol::SpecKind::Path => Some("installSubjectPath"),
        crate::units::u153b::protocol::SpecKind::Git => Some("installSubjectGit"),
        crate::units::u153b::protocol::SpecKind::Tarball => Some("installSubjectTarball"),
    }
}

/// The checked package as the Host read it before installing.
pub fn subject_lines(install: &InstallState, t: &Translate<'_>) -> Option<SubjectLines> {
    let subject = install.subject.as_ref()?;
    let version = if install.phase == InstallPhase::Done {
        install
            .installed_version
            .clone()
            .or_else(|| subject.accepted.version.clone())
    } else {
        subject.accepted.version.clone()
    };
    Some(SubjectLines {
        spec: subject.spec.clone(),
        title: install.confirmed.as_ref().map_or_else(
            || {
                subject
                    .accepted
                    .name
                    .clone()
                    .unwrap_or_else(|| subject.spec.clone())
            },
            |c| c.title.clone(),
        ),
        description: subject
            .accepted
            .description
            .clone()
            .or_else(|| subject_kind_key(subject.accepted.kind).map(|key| t(key, &[]))),
        version: version.or_else(|| install.confirmed.as_ref().map(|c| c.version.clone())),
        show_spec: install.confirmed.is_some(),
    })
}

/// Heading key of each install screen past the spec.
pub fn install_screen_title_key(phase: InstallPhase) -> Option<&'static str> {
    match phase {
        InstallPhase::Idle | InstallPhase::Checking => None,
        InstallPhase::Starting => Some("installStarting"),
        InstallPhase::Running => Some("installingTitle"),
        InstallPhase::Cancelling => Some("installCancelling"),
        InstallPhase::Applying => Some("installApplying"),
        InstallPhase::Unconfirmed => Some("installUnconfirmedTitle"),
        InstallPhase::Unknown => Some("installUnknownTitle"),
        InstallPhase::Done => Some("installedTitle"),
        InstallPhase::Failed => Some("installFailedTitle"),
    }
}

/// Modal-control facts derived before rendering the install screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallScreenFacts {
    pub pending: bool,
    pub settled_details: bool,
    pub cancellable: bool,
    pub stoppable: bool,
    pub approvable: bool,
    pub changeable_registry: bool,
    pub heading_key: String,
}

pub fn install_screen_facts(install: &InstallState) -> InstallScreenFacts {
    let pending = install.phase.pending();
    let settled_details = matches!(
        install.phase,
        InstallPhase::Failed | InstallPhase::Done | InstallPhase::Unknown
    );
    let cancellable = matches!(
        install.phase,
        InstallPhase::Starting | InstallPhase::Running | InstallPhase::Unconfirmed
    );
    let stoppable =
        cancellable || matches!(install.phase, InstallPhase::Failed | InstallPhase::Unknown);
    let approvable = install.phase == InstallPhase::Failed
        && install
            .failure
            .as_ref()
            .is_some_and(|f| !f.pending_builds.is_empty());
    let changeable_registry = install.phase == InstallPhase::Failed
        && !approvable
        && install.failure.as_ref().and_then(|f| f.failed_at) == Some(FailureSite::Registry)
        && install.confirmed.is_none();
    let bundled_done = install.phase == InstallPhase::Done
        && install
            .subject
            .as_ref()
            .is_some_and(|subject| subject.bundled);
    InstallScreenFacts {
        pending,
        settled_details,
        cancellable,
        stoppable,
        approvable,
        changeable_registry,
        heading_key: if bundled_done {
            "installBundledTitle".into()
        } else {
            install_screen_title_key(install.phase)
                .unwrap_or("installTitle")
                .into()
        },
    }
}

/// Registry progress line shown while a multi-registry run is pending.
pub fn install_attempt_line(install: &InstallState, t: &Translate<'_>) -> Option<String> {
    if !install.phase.pending() {
        return None;
    }
    let asked = install
        .attempts
        .as_ref()
        .filter(|a| a.registries.len() > 1)?;
    let current = asked.registries.last()?;
    let previous = asked
        .registries
        .get(asked.registries.len().checked_sub(2)?)?;
    let resolved = install
        .registries
        .as_ref()
        .and_then(|r| r.resolved.as_deref());
    Some(t(
        "installAttempt",
        &[
            (
                "previous",
                &registry_text(previous.as_deref(), resolved, t).0,
            ),
            (
                "registry",
                &registry_text(current.as_deref(), resolved, t).0,
            ),
            ("index", &asked.registries.len().to_string()),
            ("total", &asked.total.to_string()),
        ],
    ))
}

/// Resolve localized metadata through the caller's resolver and derive card text.
pub fn display_package(
    pkg: &PackageView,
    resolve: impl Fn(&LocalizedText) -> String,
) -> (String, Option<String>, bool) {
    let (text, beta) = package_text(pkg, resolve);
    (text.title, text.description, beta)
}

/// Resolve localized row metadata through the caller's resolver.
pub fn display_row(
    row: &PackageRow,
    resolve: impl Fn(&LocalizedText) -> String,
) -> (String, Option<String>) {
    let text = row_text(row, resolve);
    (text.title, text.description)
}

/// Convenience access to the manager's exact synchronous reducer, kept behind this unit's API.
pub fn manager_snapshot(model: &PluginManagerModel) -> &Snapshot {
    model.snapshot()
}

/// The reducer type exported as the page's state-machine owner.
pub type PageManager = Manager;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u153b::protocol::{Availability, Bundle, BundleRow, EntryId};

    fn row(id: &str, enabled: bool) -> PackageRow {
        PackageRow {
            declared: BundleRow {
                entry_id: enabled.then(|| EntryId(id.into())),
                row_id: id.into(),
                module_name: format!("module/{id}"),
                meta: None,
            },
            enabled,
            phase: enabled.then_some(FiberPhase::Active),
            diagnostic: None,
            read_only_reason: None,
        }
    }

    fn pkg(name: &str, official: bool, enabled: bool) -> PackageView {
        Bundle {
            name: name.into(),
            official,
            availability: Availability::Profile,
            install_target: None,
            version: None,
            description: None,
            meta: None,
            installed: true,
            listed_by_default: None,
            source: None,
            optional: official,
            removable: true,
            update: None,
            enabled,
            read_only_reason: None,
            error: None,
            rows: vec![row("row", enabled)],
        }
    }

    #[test]
    fn optional_order_matches_source_contract() {
        assert!(optional_bundle_rank(EXTENSION_BUNDLES[0]) < optional_bundle_rank("other"));
        assert!(optional_bundle_rank("other") < optional_bundle_rank(MORE_BUNDLES[0]));
        assert!(optional_bundle_rank(MORE_BUNDLES[0]) < optional_bundle_rank(MORE_BUNDLES[1]));
    }

    #[test]
    fn listing_preserves_hidden_enabled_state_but_excludes_card() {
        let hidden = pkg(HIDDEN_BUNDLES[0], true, true);
        assert!(listed_packages(&[hidden]).is_empty());
    }

    #[test]
    fn more_bundle_is_unpinned_until_enabled() {
        let mut p = pkg(MORE_BUNDLES[0], true, false);
        assert!(!pinned_to_main_list(&p));
        p.enabled = true;
        assert!(pinned_to_main_list(&p));
    }

    #[test]
    fn toast_hold_is_clamped() {
        assert_eq!(toast_hold_ms("x"), 3_000);
        assert_eq!(toast_hold_ms(&"x".repeat(200)), 8_000);
        assert_eq!(toast_hold_ms(&"x".repeat(50)), 4_000);
    }

    #[test]
    fn search_matches_prefix_substring_and_word_start_subsequence() {
        let mut compact = row("compact", true);
        compact.declared.module_name = "compact".into();
        let mut refactor = row("refactor-build", true);
        refactor.declared.module_name = "refactor-build".into();
        let rows = vec![compact, refactor];
        assert_eq!(filter_rows(&rows, "cpt")[0].declared.row_id, "compact");
        assert!(filter_rows(&rows, "fab").is_empty());
        assert_eq!(
            filter_rows(&rows, "build")[0].declared.row_id,
            "refactor-build"
        );
    }
}
