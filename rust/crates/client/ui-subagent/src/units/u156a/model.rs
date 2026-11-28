//! Pure catalog, progress, ordering, and formatting behavior from
//! `SubagentCatalog.tsx` and `SubagentsSection.tsx`.
//!
//! The session-controller, session-status, token-meter, and subagent projection
//! crates are separate migration lanes. The structs here are the narrow client
//! facade those providers feed once integrated; field names mirror the wire and
//! projection contracts, while Rust uses snake_case at the native boundary.

use std::collections::{BTreeMap, BTreeSet};

use super::copy::SubagentCopy;

/// Opaque Session identity. Kept as a string facade until the session crate's
/// branded identity lands in the native client object layer.
pub type SessionId = String;

/// Catalogs keyed by parent Session (`Catalogs`).
pub type Catalogs = BTreeMap<SessionId, SubagentCatalogSnapshot>;
/// Session-list rows keyed by Session (`state.byId`).
pub type Summaries = BTreeMap<SessionId, SessionSummary>;
/// Live UI statuses keyed by Session (`SessionStatusSnapshot`).
pub type Statuses = BTreeMap<SessionId, SessionStatus>;

/// Mode durable in the parent's subagent catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubagentMode {
    OneShot,
    External,
    Continuable,
    Unknown,
}

impl SubagentMode {
    pub const fn is_external(self) -> bool {
        matches!(self, Self::External)
    }
}

/// Address used for catalog-addressed navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentAddress {
    pub parent_session_id: SessionId,
    pub child_session_id: SessionId,
    pub mode: SubagentMode,
}

/// One direct-child row materialized by the parent catalog projection.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogEntry {
    pub id: SessionId,
    pub created_at: i64,
    pub mode: SubagentMode,
    pub label: Option<String>,
    pub name: Option<String>,
}

/// Catalog row after live activity is folded in.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogRow {
    pub id: SessionId,
    pub created_at: i64,
    pub mode: SubagentMode,
    pub label: Option<String>,
    pub name: Option<String>,
    pub activity: Activity,
}

impl CatalogRow {
    fn from_entry(entry: &CatalogEntry, activity: Activity) -> Self {
        Self {
            id: entry.id.clone(),
            created_at: entry.created_at,
            mode: entry.mode,
            label: entry.label.clone(),
            name: entry.name.clone(),
            activity,
        }
    }
}

/// Live activity shown by one row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Activity {
    Running,
    #[default]
    Inactive,
}

/// Explicit catalog-read lifecycle (`SessionProjectionSnapshot.state`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectionState {
    #[default]
    Idle,
    Loading,
    Ready,
    MigrationRequired,
    Error,
}

/// Projection keys read by this feature.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectionValues {
    pub subagent_catalog: Option<Vec<CatalogEntry>>,
}

/// Client-side snapshot of one Session's explicit projection read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectionSnapshot {
    pub state: ProjectionState,
    pub error: Option<String>,
    pub values: ProjectionValues,
}

/// One Session's direct subagents with live activity (`SubagentCatalogSnapshot`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentCatalogSnapshot {
    pub state: ProjectionState,
    pub error: Option<String>,
    pub entries: Vec<CatalogRow>,
}

/// Durable cumulative provider usage (`tokenUsage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

/// Bounds of the currently open turn (`subagentTiming.active`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveTurnTiming {
    pub since: i64,
    pub through: i64,
}

/// Active-turn duration and latest completion (`subagentTiming`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubagentTiming {
    pub settled_ms: i64,
    pub active: Option<ActiveTurnTiming>,
    pub last_turn_completed: Option<bool>,
}

/// Projection values copied onto a Session-list row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SummaryProjections {
    pub token_usage: Option<TokenUsage>,
    pub subagent_timing: Option<SubagentTiming>,
}

/// Persistence-format state of a listed Session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatStatus {
    Current,
    MigrationRequired,
}

/// Known Session-list origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOrigin {
    Subagent,
}

/// The narrow Session-list row facade this UI reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub title: Option<String>,
    pub updated_at: i64,
    pub running: bool,
    pub format_status: Option<FormatStatus>,
    pub parent_id: Option<SessionId>,
    pub origin: Option<SessionOrigin>,
    pub projection_values: SummaryProjections,
}

/// Independent UI status facts read by catalog derivation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStatus {
    pub running: Option<bool>,
}

/// Build every held Session's catalog from projections, list rows, and live status.
pub fn derive_catalogs(
    projections: &BTreeMap<SessionId, ProjectionSnapshot>,
    summaries: &Summaries,
    statuses: &Statuses,
) -> Catalogs {
    projections
        .iter()
        .map(|(id, snapshot)| {
            let projected = snapshot.values.subagent_catalog.as_ref();
            let state = match snapshot.state {
                ProjectionState::Idle if projected.is_none() => ProjectionState::Idle,
                ProjectionState::Idle => ProjectionState::Ready,
                ProjectionState::MigrationRequired if projected.is_some() => ProjectionState::Ready,
                state => state,
            };
            let entries = projected
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| {
                            let running = statuses
                                .get(&entry.id)
                                .and_then(|status| status.running)
                                .or_else(|| summaries.get(&entry.id).map(|summary| summary.running))
                                .unwrap_or(false);
                            CatalogRow::from_entry(
                                entry,
                                if running {
                                    Activity::Running
                                } else {
                                    Activity::Inactive
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (
                id.clone(),
                SubagentCatalogSnapshot {
                    state,
                    error: snapshot.error.clone(),
                    entries,
                },
            )
        })
        .collect()
}

/// The agent name unique among siblings, or the Session ID without one.
pub fn entry_name(entry: &CatalogRow) -> String {
    if matches!(
        entry.mode,
        SubagentMode::Continuable | SubagentMode::External
    ) {
        entry.name.clone().unwrap_or_else(|| entry.id.clone())
    } else {
        entry.id.clone()
    }
}

/// Only a local child's last closed, normally completed turn is completed.
pub fn completed_entry(entry: &CatalogRow, summary: Option<&SessionSummary>) -> bool {
    !entry.mode.is_external()
        && entry.activity == Activity::Inactive
        && summary
            .and_then(|summary| summary.projection_values.subagent_timing)
            .and_then(|timing| timing.last_turn_completed)
            == Some(true)
}

/// Expansion is exposed only by confirmed child membership.
pub fn can_expand_catalog(entry: &CatalogRow, catalogs: &Catalogs, summaries: &Summaries) -> bool {
    if entry.mode.is_external() {
        return false;
    }
    let Some(child_catalog) = catalogs.get(&entry.id) else {
        return false;
    };
    !child_catalog.entries.is_empty()
        && summaries
            .get(&entry.id)
            .and_then(|summary| summary.format_status)
            != Some(FormatStatus::MigrationRequired)
        && child_catalog.state != ProjectionState::MigrationRequired
}

/// Sum the four disjoint durable provider-usage buckets.
pub fn token_total(usage: Option<TokenUsage>) -> Option<u64> {
    usage.map(|usage| {
        usage
            .uncached_input_tokens
            .saturating_add(usage.output_tokens)
            .saturating_add(usage.cache_read_tokens)
            .saturating_add(usage.cache_write_tokens)
    })
}

/// Exact whole-millisecond active-turn duration for one catalog row.
pub fn activity_duration(
    summary: Option<&SessionSummary>,
    activity: Activity,
    now: i64,
) -> Option<i64> {
    let timing = summary?.projection_values.subagent_timing?;
    let Some(active) = timing.active else {
        return Some(timing.settled_ms);
    };
    let end = if activity == Activity::Running {
        now
    } else {
        active.through
    };
    Some(timing.settled_ms + 0.max(end - active.since))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DurationParts {
    pub seconds: u64,
    pub minutes: u64,
    pub hours: u64,
    pub days: u64,
    pub total_minutes: u64,
    pub total_hours: u64,
}

pub fn split_duration(ms: i64) -> DurationParts {
    let total_seconds = (ms.max(0) as u64) / 1_000;
    let total_minutes = total_seconds / 60;
    let total_hours = total_minutes / 60;
    DurationParts {
        seconds: total_seconds % 60,
        minutes: total_minutes % 60,
        hours: total_hours % 24,
        days: total_hours / 24,
        total_minutes,
        total_hours,
    }
}

fn compact_scaled(value: f64) -> String {
    let rounded = if value >= 100.0 {
        value.round()
    } else {
        (value * 10.0).round() / 10.0
    };
    if rounded.fract() == 0.0 {
        format!("{}", rounded as u64)
    } else {
        format!("{rounded:.1}")
    }
}

/// Compact token count shared in shape with the conversation stats strip.
pub fn format_tokens(value: u64, copy: SubagentCopy) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let (key, scaled) = if value < 1_000_000 {
        ("tokens.thousand", compact_scaled(value as f64 / 1_000.0))
    } else {
        ("tokens.million", compact_scaled(value as f64 / 1_000_000.0))
    };
    copy.text(key, &[("value", scaled)])
}

fn params<const N: usize>(values: [(&str, String); N]) -> [(&str, String); N] {
    values
}

/// Format a duration with decreasing visual precision at larger scales.
pub fn format_duration(ms: i64, copy: SubagentCopy) -> String {
    let parts = split_duration(ms);
    if parts.days >= 365 {
        let years = parts.days / 365;
        let months = (parts.days % 365) / 30;
        return if months == 0 {
            copy.text("duration.years", &params([("years", years.to_string())]))
        } else {
            copy.text(
                "duration.yearsMonths",
                &params([("years", years.to_string()), ("months", months.to_string())]),
            )
        };
    }
    if parts.days >= 30 {
        let months = parts.days / 30;
        let remaining_days = parts.days % 30;
        return if remaining_days == 0 {
            copy.text("duration.months", &params([("months", months.to_string())]))
        } else {
            copy.text(
                "duration.monthsDays",
                &params([
                    ("months", months.to_string()),
                    ("days", remaining_days.to_string()),
                ]),
            )
        };
    }
    if parts.days > 0 {
        return if parts.hours == 0 {
            copy.text("duration.days", &params([("days", parts.days.to_string())]))
        } else {
            copy.text(
                "duration.daysHours",
                &params([
                    ("days", parts.days.to_string()),
                    ("hours", parts.hours.to_string()),
                ]),
            )
        };
    }
    if parts.total_hours > 0 {
        return copy.text(
            "duration.hours",
            &params([
                ("hours", parts.total_hours.to_string()),
                ("minutes", format!("{:02}", parts.minutes)),
                ("seconds", format!("{:02}", parts.seconds)),
            ]),
        );
    }
    if parts.total_minutes > 0 {
        return copy.text(
            "duration.minutes",
            &params([
                ("minutes", parts.total_minutes.to_string()),
                ("seconds", format!("{:02}", parts.seconds)),
            ]),
        );
    }
    copy.text(
        "duration.seconds",
        &params([("seconds", parts.seconds.to_string())]),
    )
}

/// Preserve exact whole seconds for hover and accessible naming.
pub fn format_exact_duration(ms: i64, copy: SubagentCopy) -> String {
    let parts = split_duration(ms);
    if parts.days == 0 {
        return format_duration(ms, copy);
    }
    copy.text(
        "duration.exactDays",
        &params([
            ("days", parts.days.to_string()),
            ("hours", format!("{:02}", parts.hours)),
            ("minutes", format!("{:02}", parts.minutes)),
            ("seconds", format!("{:02}", parts.seconds)),
        ]),
    )
}

/// Count direct members without treating external or other inactive entries as completed.
pub fn catalog_progress(
    entries: &[CatalogRow],
    summaries: &Summaries,
    copy: SubagentCopy,
) -> String {
    let mut completed = 0usize;
    let mut active = 0usize;
    let mut inactive = 0usize;
    let mut external = 0usize;
    for entry in entries {
        if entry.mode.is_external() {
            external += 1;
        } else if entry.activity == Activity::Running {
            active += 1;
        } else if completed_entry(entry, summaries.get(&entry.id)) {
            completed += 1;
        } else {
            inactive += 1;
        }
    }
    let count = |value: usize| value.to_string();
    [
        (completed, "progress.completed"),
        (active, "progress.active"),
        (inactive, "progress.inactive"),
        (external, "progress.external"),
    ]
    .into_iter()
    .filter(|(value, _)| *value > 0)
    .map(|(value, key)| copy.text(key, &params([("count", count(value))])))
    .collect::<Vec<_>>()
    .join("\u{2002}·\u{2002}")
}

/// Progress phrase for a catalog; empty without entries.
pub fn progress_of(
    catalog: &SubagentCatalogSnapshot,
    summaries: &Summaries,
    copy: SubagentCopy,
) -> String {
    catalog_progress(&catalog.entries, summaries, copy)
}

/// Rows the list shows before its fold control holds the rest back.
pub const FOLD_LIMIT: usize = 5;

/// Running first by latest start, then others by latest activity; ties keep catalog order.
pub fn section_order(entries: &[CatalogRow], summaries: &Summaries) -> Vec<CatalogRow> {
    let mut rows: Vec<(usize, bool, i64, CatalogRow)> = entries
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, entry)| {
            let summary = summaries.get(&entry.id);
            let running = entry.activity == Activity::Running;
            let at = if running {
                summary
                    .and_then(|summary| summary.projection_values.subagent_timing)
                    .and_then(|timing| timing.active)
                    .map(|active| active.since)
                    .unwrap_or(entry.created_at)
            } else {
                summary
                    .map_or(0, |summary| summary.updated_at)
                    .max(entry.created_at)
            };
            (index, running, at, entry)
        })
        .collect();
    rows.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| right.2.cmp(&left.2))
            .then_with(|| left.0.cmp(&right.0))
    });
    rows.into_iter().map(|(_, _, _, entry)| entry).collect()
}

/// Why a catalog-addressed conversation cannot accept human input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnlyReason {
    OneShot,
    Unknown,
}

/// Composer selector (`selectReadOnlySubagent`).
pub fn select_read_only_subagent(mode: Option<SubagentMode>) -> Option<ReadOnlyReason> {
    match mode {
        Some(SubagentMode::Unknown) => Some(ReadOnlyReason::Unknown),
        Some(SubagentMode::OneShot) => Some(ReadOnlyReason::OneShot),
        _ => None,
    }
}

/// Resolve the direct parent used by the header lineage breadcrumb.
pub fn lineage_parent(
    lineage_session_id: &str,
    address: Option<&SubagentAddress>,
    projections: &BTreeMap<SessionId, ProjectionSnapshot>,
    summaries: &Summaries,
) -> Option<SessionId> {
    if let Some(address) = address
        && address.child_session_id == lineage_session_id
    {
        return Some(address.parent_session_id.clone());
    }
    for (parent_id, snapshot) in projections {
        if snapshot
            .values
            .subagent_catalog
            .as_ref()
            .is_some_and(|entries| entries.iter().any(|entry| entry.id == lineage_session_id))
        {
            return Some(parent_id.clone());
        }
    }
    let summary = summaries.get(lineage_session_id)?;
    (summary.origin == Some(SessionOrigin::Subagent))
        .then(|| summary.parent_id.clone())
        .flatten()
}

/// Collect an expanded branch and all expanded descendants that closing removes.
pub fn closing_branch(
    root: &str,
    expanded: &BTreeSet<SessionId>,
    catalogs: &Catalogs,
) -> BTreeSet<SessionId> {
    fn visit(
        parent: &str,
        expanded: &BTreeSet<SessionId>,
        catalogs: &Catalogs,
        closing: &mut BTreeSet<SessionId>,
    ) {
        if closing.contains(parent) || !expanded.contains(parent) {
            return;
        }
        closing.insert(parent.to_owned());
        if let Some(catalog) = catalogs.get(parent) {
            for entry in &catalog.entries {
                visit(&entry.id, expanded, catalogs, closing);
            }
        }
    }
    let mut closing = BTreeSet::new();
    visit(root, expanded, catalogs, &mut closing);
    closing
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::Locale;

    fn copy() -> SubagentCopy {
        SubagentCopy::new(Locale::En)
    }

    fn row(id: &str, mode: SubagentMode, activity: Activity, created_at: i64) -> CatalogRow {
        CatalogRow {
            id: id.into(),
            created_at,
            mode,
            label: None,
            name: None,
            activity,
        }
    }

    #[test]
    fn duration_format_matches_web_ladder() {
        let copy = copy();
        assert_eq!(format_duration(999, copy), "0s");
        assert_eq!(format_duration(61_000, copy), "1m 01s");
        assert_eq!(format_duration(3_723_000, copy), "1h 02m 03s");
        assert_eq!(format_duration(2 * 86_400_000, copy), "2d");
        assert_eq!(format_duration(32 * 86_400_000, copy), "~1mo 2d");
        assert_eq!(format_exact_duration(90_061_000, copy), "1d 01h 01m 01s");
    }

    #[test]
    fn progress_omits_zero_counts_and_uses_wide_separator() {
        let entries = vec![
            row("run", SubagentMode::Continuable, Activity::Running, 1),
            row("ext", SubagentMode::External, Activity::Inactive, 1),
            row("idle", SubagentMode::OneShot, Activity::Inactive, 1),
        ];
        assert_eq!(
            catalog_progress(&entries, &Summaries::new(), copy()),
            "1 in progress\u{2002}·\u{2002}1 not running\u{2002}·\u{2002}1 external"
        );
    }

    #[test]
    fn ordering_is_stable_and_prioritizes_running() {
        let entries = vec![
            row("old-idle", SubagentMode::Continuable, Activity::Inactive, 1),
            row("old-run", SubagentMode::Continuable, Activity::Running, 1),
            row("new-run", SubagentMode::Continuable, Activity::Running, 2),
            row("new-idle", SubagentMode::Continuable, Activity::Inactive, 3),
        ];
        let ordered = section_order(&entries, &Summaries::new());
        let ids: Vec<_> = ordered.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["new-run", "old-run", "new-idle", "old-idle"]);
    }
}
