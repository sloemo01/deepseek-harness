//! Pure presentation logic of `PluginManagerPage.tsx`, platform-neutral so a
//! future browser UI can reuse it: ordering, status derivation, copy-key
//! selection, and the exact sentences the install dialog composes.
//!
//! Every function here is a verbatim port of the same-named helper in the
//! oracle; the GPUI render adapter in `view.rs` consumes them and owns no
//! derivation of its own.

use std::collections::BTreeMap;

use dsh_util_official_bundles::units::u072b::{EXTENSION_BUNDLES, HIDDEN_BUNDLES, MORE_BUNDLES};

use super::super::u153b::{
    presentation::{Translate, management_text, registry_text},
    protocol::{FailureKind, FailureSite, FiberPhase, InputError, Registry, UpdateKind},
    state::{InstallState, PackageRow, PackageView, VersionCheck, update_candidate},
};

/// How long the list marks a package an install just enabled (`HIGHLIGHT_MS`).
pub const HIGHLIGHT_MS: u64 = 2_400;

/// Rows beyond this count get a filter box above the list (`ROW_FILTER_THRESHOLD`).
pub const ROW_FILTER_THRESHOLD: usize = 10;

/// The size the 36-viewBox plugin artwork renders at inside a card's 48px frame.
pub const CARD_ARTWORK_SIZE: f32 = 36.0;

/// The size the artwork renders at inside a row's 40px frame.
pub const ROW_ARTWORK_SIZE: f32 = 30.0;

/// Output lines an install run's terminal shows before its middle folds: the
/// first and last six of a long pnpm log (`INSTALL_TERMINAL_LINES`).
pub const INSTALL_TERMINAL_LINES: usize = 12;

/// The navigation value of the page's own tab; contributed tabs use their
/// registration ids (`INSTALLED_TAB`).
pub const INSTALLED_TAB: &str = "installed";

/// The artwork of the official plugins that registered their configuration,
/// by registration id (`ITEM_ARTWORK`). Values name the artwork glyph the
/// render adapter resolves.
pub const ITEM_ARTWORK: [(&str, &str); 4] = [
    ("shell", "terminal"),
    ("agent-loop", "loop"),
    ("subagent", "subagent"),
    ("web-search", "search"),
];

/// An official plugin's artwork glyph id; plugins without their own get the default.
pub fn item_artwork(id: &str) -> &'static str {
    ITEM_ARTWORK
        .iter()
        .find(|(key, _)| *key == id)
        .map_or("default", |(_, glyph)| glyph)
}

/// Whether any plugin row this bundle's patch declares is running.
///
/// A default-hidden bundle's rows may run without the profile selecting it,
/// for example through `cordis.patch.yml`; that run state is the effective
/// enablement the lists offer.
pub fn rows_running(pkg: &PackageView) -> bool {
    pkg.rows.iter().any(|row| row.enabled)
}

/// Whether the main list shows an official optional bundle: any bundle
/// outside `MORE_BUNDLES`, and any held-back one the profile enabled.
pub fn pinned_to_main_list(pkg: &PackageView) -> bool {
    !MORE_BUNDLES.contains(&pkg.name.as_str()) || pkg.enabled
}

/// Where an optional bundle sits on both lists: the `EXTENSION_BUNDLES` in
/// their order, then the bundles neither list ranks, then the held-back ones
/// in theirs, so Codex and Claude Code stay last on the More list.
pub fn optional_bundle_rank(name: &str) -> usize {
    if let Some(ranked) = EXTENSION_BUNDLES.iter().position(|entry| *entry == name) {
        return ranked;
    }
    match MORE_BUNDLES.iter().position(|entry| *entry == name) {
        Some(held_back) => EXTENSION_BUNDLES.len() + 1 + held_back,
        None => EXTENSION_BUNDLES.len(),
    }
}

/// Order the official optional bundles as both lists show them, so a bundle
/// the profile picks from the More list keeps its place among the neighbours
/// the main list already holds. Bundles of equal rank keep the order the
/// Host reported (stable sort).
pub fn order_optional_bundles(packages: &[PackageView]) -> Vec<PackageView> {
    let mut ordered = packages.to_vec();
    ordered.sort_by_key(|pkg| optional_bundle_rank(&pkg.name));
    ordered
}

/// How long a toast holds: long enough to read a failure that names what
/// broke. The oracle measures `text.length`, which counts UTF-16 code units.
pub fn toast_hold_ms(text: &str) -> u64 {
    let units = text.encode_utf16().count() as u64;
    (units * 80).clamp(3_000, 8_000)
}

/// The count line over a pack's components: the total, then only the states
/// that occur.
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

/// Copy key naming a root-fiber phase (`PHASE_KEYS`); loading and unloading
/// are live transitions. `Disabled` fibers surface through `!row.enabled`
/// before this lookup in the oracle, so they share the idle key here.
pub fn phase_key(phase: FiberPhase) -> &'static str {
    match phase {
        FiberPhase::Pending => "rowPhasePending",
        FiberPhase::Loading => "rowPhaseLoading",
        FiberPhase::Active => "rowPhaseActive",
        FiberPhase::Failed => "rowPhaseFailed",
        FiberPhase::Unloading => "rowPhaseUnloading",
        FiberPhase::Disabled => "rowStateIdle",
    }
}

/// Status dot naming a root-fiber phase (`PHASE_STATES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotState {
    Idle,
    Ongoing,
    Done,
    Error,
}

pub fn phase_dot(phase: FiberPhase) -> DotState {
    match phase {
        FiberPhase::Pending | FiberPhase::Disabled => DotState::Idle,
        FiberPhase::Loading | FiberPhase::Unloading => DotState::Ongoing,
        FiberPhase::Active => DotState::Done,
        FiberPhase::Failed => DotState::Error,
    }
}

/// What a row's state line says: off, or the phase its fiber is in.
pub fn row_state_text(row: &PackageRow, t: &Translate<'_>) -> String {
    if !row.enabled {
        return t("partOff", &[]);
    }
    match row.phase {
        None => t("rowStateIdle", &[]),
        Some(phase) => t(phase_key(phase), &[]),
    }
}

/// The dot beside a row: its fiber phase, or idle.
pub fn row_dot_state(row: &PackageRow) -> DotState {
    if !row.enabled || row.phase.is_none() {
        return DotState::Idle;
    }
    phase_dot(row.phase.unwrap_or(FiberPhase::Pending))
}

/// The status one card carries: running, off, not running because the Host
/// skipped a selected bundle's layer, or another problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageStatus {
    Running,
    Disabled,
    NotRunning,
    Problem,
}

/// The tag each status shows beside the title on a card and on its page;
/// running and off show none (`STATUS_TAG_KEYS`).
pub fn status_tag_key(status: PackageStatus) -> Option<&'static str> {
    match status {
        PackageStatus::Running | PackageStatus::Disabled => None,
        PackageStatus::NotRunning => Some("statusNotRunning"),
        PackageStatus::Problem => Some("statusProblem"),
    }
}

/// A selected bundle the Host reports an error for is not running when none
/// of its rows has a live entry.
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

/// The registry version a finished version check offers for a package, when
/// it offers one.
pub fn version_update(check: Option<&VersionCheck>) -> Option<&str> {
    match check {
        Some(VersionCheck::Done { list, .. }) => update_candidate(list).map(|v| v.version.as_str()),
        _ => None,
    }
}

/// Tone of the toolbar's updates sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteTone {
    Info,
    Error,
}

/// The list toolbar's sentence about the last update check of every registry
/// package; `None` while any check is missing or still running.
pub fn updates_note(
    packages: &[&PackageView],
    versions: &BTreeMap<String, VersionCheck>,
    t: &Translate<'_>,
) -> Option<(String, Option<NoteTone>)> {
    let checks: Vec<Option<&VersionCheck>> = packages
        .iter()
        .filter(|pkg| pkg.update == Some(UpdateKind::Registry))
        .map(|pkg| versions.get(&pkg.name))
        .collect();
    if checks.is_empty()
        || checks
            .iter()
            .any(|check| check.is_none() || matches!(check, Some(VersionCheck::Checking)))
    {
        return None;
    }
    let available = checks
        .iter()
        .filter(|check| version_update(**check).is_some())
        .count();
    if available > 0 {
        return Some((
            t("updatesAvailable", &[("count", &available.to_string())]),
            Some(NoteTone::Info),
        ));
    }
    let refused = checks.iter().any(|check| {
        matches!(
            check,
            Some(VersionCheck::Done {
                list: super::super::u153b::protocol::VersionList::Refused { .. },
                ..
            })
        )
    });
    if refused {
        return Some((t("updatesFailed", &[]), Some(NoteTone::Error)));
    }
    Some((t("updatesNone", &[]), None))
}

/// Whether the package offers an update to its install target.
///
/// An update removes the installed package first, so a package that cannot
/// be removed offers none.
pub fn update_available(pkg: &PackageView) -> bool {
    let Some(target) = pkg.install_target.as_ref() else {
        return false;
    };
    if !pkg.installed
        || !pkg.removable
        || pkg.availability == super::super::u153b::protocol::Availability::Installation
    {
        return false;
    }
    pkg.version.as_deref() != Some(target.version.as_str())
        || ((target.spec.starts_with("link:")
            || pkg
                .source
                .as_deref()
                .is_some_and(|s| s.starts_with("link:")))
            && pkg.source.as_deref() != Some(target.spec.as_str()))
}

/// The sentence under the field for a spec the check refused
/// (`INPUT_PROBLEM_KEYS`).
pub fn input_problem_key(problem: &str) -> &'static str {
    match problem {
        "invalid-spec" => "installProblemInvalid",
        "already-installed" => "installProblemInstalled",
        "shipped" => "installProblemShipped",
        "not-found" => "installProblemNotFound",
        "not-a-package" => "installProblemNotPackage",
        "not-a-bundle" => "installProblemNotBundle",
        "network" => "installProblemNetwork",
        // The oracle's closed record makes other problems impossible; an
        // unclassified Host problem reads as the unknown sentence.
        _ => "installProblemUnknown",
    }
}

/// A check no registry answered names every registry asked; any other
/// refusal reads by its problem.
pub fn input_problem_sentence(
    problem: &InputError,
    t: &Translate<'_>,
    resolved: Option<&str>,
) -> String {
    let asked = problem.registries.clone().unwrap_or_default();
    if problem.problem == "network" && asked.len() > 1 {
        t(
            "installProblemNetworkAll",
            &[("registries", &registry_list(&asked, t, resolved))],
        )
    } else {
        t(
            input_problem_key(&problem.problem),
            &[("reason", &problem.reason)],
        )
    }
}

/// The registries asked, by name, in the dictionary's list form.
pub fn registry_list(registries: &[Registry], t: &Translate<'_>, resolved: Option<&str>) -> String {
    registries
        .iter()
        .map(|registry| registry_text(registry.as_deref(), resolved, t).0)
        .collect::<Vec<_>>()
        .join(&t("registryListSeparator", &[]))
}

/// The one-line reading of a classified pnpm failure (`FAILURE_KIND_KEYS`).
pub fn failure_kind_key(kind: FailureKind) -> &'static str {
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

/// The failed screen's one line: a pnpm failure by its kind, a refusal by
/// its code, any other failure in the Host's words; the run's output stays
/// behind the details. A run the Host laid at the spec's own host says so;
/// one it laid at a registry names every registry asked when there were
/// several.
pub fn failure_text(
    failure: Option<&super::super::u153b::state::InstallFailure>,
    t: &Translate<'_>,
    install: Option<&InstallState>,
) -> String {
    let Some(failure) = failure else {
        return t("installFailureGeneric", &[]);
    };
    // A compatibility refusal is the package's own answer, whatever pnpm's
    // exit classified the run as.
    use super::super::u153b::protocol::ErrorCode;
    if failure.code == Some(ErrorCode::IncompatibleVersion) {
        // The oracle passes no diagnostic here: the refusal reads by its
        // requirement list, not by pnpm's stderr.
        return management_text(
            ErrorCode::IncompatibleVersion,
            None,
            &failure.incompatible,
            true,
            t,
        );
    }
    // Blocked scripts the Host could not name leave the person to allow them
    // in the profile's pnpm settings by hand.
    if failure.kind == Some(FailureKind::BuildBlocked) && failure.pending_builds.is_empty() {
        return t("installFailureBuildBlockedManual", &[]);
    }
    let host = install
        .and_then(|i| i.subject.as_ref())
        .and_then(|s| s.accepted.host.as_deref());
    if failure.failed_at == Some(FailureSite::SpecHost)
        && let Some(host) = host
    {
        return t("installFailureNetworkHost", &[("host", host)]);
    }
    let asked: &[Registry] = install
        .and_then(|i| i.attempts.as_ref())
        .map_or(&[], |a| a.registries.as_slice());
    if failure.failed_at == Some(FailureSite::Registry)
        && matches!(
            failure.kind,
            Some(FailureKind::Network | FailureKind::Timeout)
        )
        && asked.len() > 1
    {
        let resolved = install
            .and_then(|i| i.registries.as_ref())
            .and_then(|r| r.resolved.as_deref());
        return t(
            "installFailureNetworkAll",
            &[("registries", &registry_list(asked, t, resolved))],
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
    // An enabled install that failed applying the bundle names that step,
    // never the install command it already finished.
    use super::super::u153b::protocol::Stage;
    if failure.stage == Some(Stage::Enable) && failure.enabled == Some(true) {
        t("installFailedEnabling", &[])
    } else {
        t("installFailureGeneric", &[])
    }
}

/// The heading of each screen past the spec (`SCREEN_TITLE_KEYS`).
pub fn screen_title_key(phase: super::super::u153b::state::InstallPhase) -> Option<&'static str> {
    use super::super::u153b::state::InstallPhase as Phase;
    match phase {
        Phase::Idle | Phase::Checking => None,
        Phase::Starting => Some("installStarting"),
        Phase::Running => Some("installingTitle"),
        Phase::Cancelling => Some("installCancelling"),
        Phase::Applying => Some("installApplying"),
        Phase::Unconfirmed => Some("installUnconfirmedTitle"),
        Phase::Unknown => Some("installUnknownTitle"),
        Phase::Done => Some("installedTitle"),
        Phase::Failed => Some("installFailedTitle"),
    }
}

/// What the spec's kind reads as when the package carries no description of
/// its own (`SUBJECT_KIND_KEYS`).
pub fn subject_kind_key(kind: super::super::u153b::protocol::SpecKind) -> Option<&'static str> {
    use super::super::u153b::protocol::SpecKind;
    match kind {
        SpecKind::Registry => None,
        SpecKind::Path => Some("installSubjectPath"),
        SpecKind::Git => Some("installSubjectGit"),
        SpecKind::Tarball => Some("installSubjectTarball"),
    }
}

/// The package an install is about: its name, one-liner, version, and, when
/// `show_spec` is set, its spec (`SubjectLines`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectLines {
    pub spec: String,
    pub title: String,
    pub description: Option<String>,
    pub version: Option<String>,
    /// A confirmed version is named by its tab, so the spec follows as reference text.
    pub show_spec: bool,
}

/// The checked package as the Host read it before installing; a confirmed
/// version keeps its tab's name and version (`SubjectCard`'s derivation).
pub fn subject_card_lines(
    subject: &super::super::u153b::state::InstallSubject,
    confirmed: Option<&super::super::u153b::state::ConfirmedSpec>,
    t: &Translate<'_>,
) -> SubjectLines {
    let kind_key = subject_kind_key(subject.accepted.kind);
    SubjectLines {
        spec: subject.spec.clone(),
        title: confirmed.map_or_else(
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
            .or_else(|| kind_key.map(|key| t(key, &[]))),
        version: subject
            .accepted
            .version
            .clone()
            .or_else(|| confirmed.map(|c| c.version.clone())),
        show_spec: confirmed.is_some(),
    }
}

/// One row of the install guide: a spec form's title, its example, and where
/// the person finds it (`GUIDE_EXAMPLES`).
pub const GUIDE_EXAMPLES: [(&str, &str, &str, &str); 1] = [(
    "id",
    "installGuideIdTitle",
    "installGuideIdExample",
    "installGuideIdHint",
)];

/// The list filter of the main page: bundles hidden by the installation or
/// the Host never reach the lists (`listed` in the oracle page).
pub fn listed_packages<'a>(packages: &'a [PackageView]) -> Vec<&'a PackageView> {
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

/// The display partition of the main list: profile bundles, the pinned
/// official optional bundles, and the full ordered More list.
#[derive(Clone, Debug)]
pub struct ListPartition {
    /// `mine`: installed non-official bundles.
    pub mine: Vec<PackageView>,
    /// `extensions`: official bundles the main list shows.
    pub extensions: Vec<PackageView>,
    /// `more`: every eligible official optional bundle in display order.
    pub more: Vec<PackageView>,
}

/// Both lists read one order over the eligible bundles: the main list holds
/// the always-held ones plus the held-back ones the profile enabled, and the
/// More list holds the eligible ones, so enabling a bundle from the More
/// list pins it to the main list without moving it among its neighbours
/// there.
pub fn partition_listed(listed: &[&PackageView]) -> ListPartition {
    let mine: Vec<PackageView> = listed
        .iter()
        .filter(|pkg| !pkg.official)
        .map(|pkg| (*pkg).clone())
        .collect();
    let official: Vec<PackageView> = listed
        .iter()
        .filter(|pkg| pkg.official)
        .map(|pkg| (*pkg).clone())
        .collect();
    let ordered = order_optional_bundles(&official);
    let extensions = ordered
        .iter()
        .filter(|pkg| pinned_to_main_list(pkg))
        .cloned()
        .collect();
    ListPartition {
        mine,
        extensions,
        more: ordered,
    }
}

#[cfg(test)]
mod tests;
