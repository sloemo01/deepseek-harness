//! Pure presentation rules of the background-jobs section, shared by the GPUI
//! views.
//!
//! The wire shapes mirror `@deepseek-ai/dsh-jobs/view` (`JobView`) and
//! `@deepseek-ai/dsh-api-job-controller/client/model` (`ObservedJob`,
//! `JobsSnapshot`). Those crates have no Rust counterpart yet (their lanes own
//! them); this module defines the narrow facade this unit renders against and
//! the integration layer feeds from the jobs control frames.

use std::collections::HashMap;
use std::time::Duration;

use super::copy::JobsCopy;

/// Rows a group shows before its fold control holds the rest back.
pub const FOLD_LIMIT: usize = 5;

/// How long an armed kill waits for its confirming press before disarming.
pub const KILL_ARM: Duration = Duration::from_millis(3_000);

/// How long a failed kill keeps its hint before the button resets.
pub const KILL_FAILED: Duration = Duration::from_millis(4_000);

/// Bounded per-job render tail, in UTF-16 code units (`RENDER_TAIL_LIMIT`).
/// Kept for the integration layer that ports `ClientJobsModel`.
pub const RENDER_TAIL_LIMIT: usize = 128 * 1024;

/// `JobStatus` — the closed wire union `'running' | 'stopping' | 'completed' | 'killed' | 'failed'`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JobStatus {
    #[default]
    Running,
    Stopping,
    Completed,
    Killed,
    Failed,
}

impl JobStatus {
    /// The wire discriminator.
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Completed => "completed",
            Self::Killed => "killed",
            Self::Failed => "failed",
        }
    }

    /// Parse the wire discriminator.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "stopping" => Some(Self::Stopping),
            "completed" => Some(Self::Completed),
            "killed" => Some(Self::Killed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// The `status.*` copy key.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Running => "status.running",
            Self::Stopping => "status.stopping",
            Self::Completed => "status.completed",
            Self::Killed => "status.killed",
            Self::Failed => "status.failed",
        }
    }
}

/// `JobView` — one roster row as the `job.list` frames deliver it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobView {
    /// The registry-issued id (`<kind>-<short-uuid>`); the row key is `String(job.id)`.
    pub id: String,
    /// The producer kind, carried as an open string.
    pub kind: String,
    /// The producer-supplied one-line label (the command).
    pub label: String,
    /// Owning session; absent for an unowned job.
    pub owner: Option<String>,
    /// Current lifecycle state.
    pub status: JobStatus,
    /// Live progress line; cleared at settlement.
    pub progress: Option<String>,
    /// Terminal reason (`exit code: 3`).
    pub detail: Option<String>,
    /// Exit code of the process the job ran, once settled.
    pub exit_code: Option<i32>,
    /// Epoch ms when the job was registered.
    pub started_at: u64,
    /// Epoch ms when the job settled; absent while live.
    pub finished_at: Option<u64>,
    /// The output ring's absolute coordinates.
    pub output: JobOutputCoords,
}

/// `JobView['output']`: `total` is the offset the next chunk starts at;
/// `earliest` is the oldest retained byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobOutputCoords {
    pub total: u64,
    pub earliest: u64,
    pub spill_paths: Option<Vec<String>>,
}

/// `ObservedJob` — one observed job's live view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObservedJob {
    pub job_id: String,
    /// Accumulated output tail, bounded to the render limit.
    pub text: String,
    /// Bytes before `text` were dropped (eviction, resume gap, or the render bound).
    pub gap_before: bool,
    /// The observation stream is open and the job has not settled.
    pub streaming: bool,
    /// Terminal observation failure.
    pub error: Option<String>,
}

/// `JobsSnapshot` — the rosters and observations this section renders.
#[derive(Clone, Debug, Default)]
pub struct JobsSnapshot {
    /// Jobs per watched session id; absence reads as an empty roster.
    pub rows: HashMap<String, Vec<JobView>>,
    /// Live observation state keyed by job id.
    pub observed: HashMap<String, ObservedJob>,
}

/// `isLive`: running or stopping work converges through control frames.
pub fn is_live(job: &JobView) -> bool {
    matches!(job.status, JobStatus::Running | JobStatus::Stopping)
}

/// `isObservable`: every live job (its output may still arrive) and a settled
/// one that left retained output behind.
pub fn is_observable(job: &JobView) -> bool {
    is_live(job) || job.output.total > 0
}

/// `jobDetail`: live progress while running, the terminal reason once settled.
pub fn job_detail(job: &JobView) -> Option<&str> {
    job.progress.as_deref().or(job.detail.as_deref())
}

/// `StateDotState` of the ui-primitives state dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateDotState {
    Done,
    Warning,
    Ongoing,
    Error,
    Idle,
}

/// `dotState`: `stopping` and `killed` share the attention color (the work
/// ended on request rather than on its own); so does a nonzero exit, while
/// `failed` means the job itself broke.
pub fn dot_state(job: &JobView) -> StateDotState {
    match job.status {
        JobStatus::Running => StateDotState::Ongoing,
        JobStatus::Stopping => StateDotState::Warning,
        JobStatus::Completed => match job.exit_code {
            None | Some(0) => StateDotState::Done,
            _ => StateDotState::Warning,
        },
        JobStatus::Killed => StateDotState::Warning,
        JobStatus::Failed => StateDotState::Error,
    }
}

/// `formatDuration`: elapsed time in at most two adjacent units; hours is the
/// widest unit.
pub fn format_duration(elapsed_ms: u64, copy: &JobsCopy) -> String {
    let total = elapsed_ms / 1_000;
    let seconds = total % 60;
    let minutes = (total / 60) % 60;
    let hours = total / 3_600;
    if hours > 0 {
        return copy
            .t_with(
                "duration.hours",
                &[
                    ("hours", &hours.to_string()),
                    ("minutes", &minutes.to_string()),
                ],
            )
            .to_string();
    }
    if minutes > 0 {
        return copy
            .t_with(
                "duration.minutes",
                &[
                    ("minutes", &minutes.to_string()),
                    ("seconds", &seconds.to_string()),
                ],
            )
            .to_string();
    }
    copy.t_with("duration.seconds", &[("seconds", &seconds.to_string())])
        .to_string()
}

/// `ordered`: live rows first, most recently started first, then settled rows
/// newest-first; ties fall back to start order so the sort never depends on
/// map iteration.
pub fn ordered(jobs: &[JobView]) -> Vec<JobView> {
    let mut rows = jobs.to_vec();
    rows.sort_by(|left, right| {
        let live_left = is_live(left);
        let live_right = is_live(right);
        if live_left != live_right {
            return if live_left {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        if live_left {
            return right.started_at.cmp(&left.started_at);
        }
        let finished = (right.finished_at.unwrap_or(right.started_at))
            .cmp(&(left.finished_at.unwrap_or(left.started_at)));
        if finished != std::cmp::Ordering::Equal {
            finished
        } else {
            left.started_at.cmp(&right.started_at)
        }
    });
    rows
}

/// A group of the section's rows (`JobGroup`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum JobGroup {
    #[default]
    Live,
    Settled,
}

impl JobGroup {
    /// The `<group>.more` copy key.
    pub fn more_key(self) -> &'static str {
        match self {
            Self::Live => "live.more",
            Self::Settled => "settled.more",
        }
    }

    /// The `<group>.foldName` copy key.
    pub fn fold_name_key(self) -> &'static str {
        match self {
            Self::Live => "live.foldName",
            Self::Settled => "settled.foldName",
        }
    }
}

/// Cleared row keys and the folds of one Session (`JobsSectionState`, the
/// per-session exclusive store of `jobs-store.ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobsSectionState {
    /// Keys of the settled rows the user cleared.
    pub cleared: std::collections::HashSet<String>,
    /// Whether the user opened (true) or folded (false) the settled rows;
    /// `None` until the user chooses.
    pub settled_open: Option<bool>,
    /// Whether each group shows every row instead of holding back the rows
    /// past its limit.
    pub unfolded_live: bool,
    pub unfolded_settled: bool,
}

impl JobsSectionState {
    /// `actions.cleared`: hide settled rows; the settled group folds to its
    /// limit again for the rows that settle next.
    pub fn clear(&mut self, keys: &[String]) {
        for key in keys {
            self.cleared.insert(key.clone());
        }
        self.unfolded_settled = false;
    }

    /// `actions.settledOpened`: record the user's choice to open or fold the
    /// settled rows.
    pub fn set_settled_open(&mut self, open: bool) {
        self.settled_open = Some(open);
    }

    /// `actions.unfoldedSet`: record the user's choice for one group.
    pub fn set_unfolded(&mut self, group: JobGroup, unfolded: bool) {
        match group {
            JobGroup::Live => self.unfolded_live = unfolded,
            JobGroup::Settled => self.unfolded_settled = unfolded,
        }
    }

    pub fn unfolded(&self, group: JobGroup) -> bool {
        match group {
            JobGroup::Live => self.unfolded_live,
            JobGroup::Settled => self.unfolded_settled,
        }
    }
}

/// Two-press kill affordance state (`KillState`): `armed` waits for the
/// confirming second press, `pending` covers the in-flight RPC, `failed`
/// shows briefly after a rejected kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillState {
    Idle,
    Armed,
    Pending,
    Failed,
}

/// One live kill affordance: arming a row disarms any other (`killPhase`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KillPhase {
    pub key: String,
    pub state: KillState,
}

/// The rows one group shows: the fold holds back two rows or more, since the
/// fold control takes a row itself.
pub fn foldable(group_len: usize) -> bool {
    group_len > FOLD_LIMIT + 1
}

/// The visible slice of one group and the count its fold control hides.
pub fn folded(rows: &[JobView], unfolded: bool) -> (&[JobView], bool, usize) {
    let is_foldable = foldable(rows.len());
    if is_foldable && !unfolded {
        (
            &rows[..FOLD_LIMIT.min(rows.len())],
            true,
            rows.len() - FOLD_LIMIT,
        )
    } else {
        (rows, is_foldable, rows.len().saturating_sub(FOLD_LIMIT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::locale::Locale;

    fn job(id: &str, status: JobStatus, started: u64, finished: Option<u64>) -> JobView {
        JobView {
            id: id.into(),
            kind: "shell".into(),
            label: format!("cmd {id}"),
            status,
            started_at: started,
            finished_at: finished,
            ..JobView::default()
        }
    }

    #[test]
    fn wire_status_roundtrip() {
        for status in [
            JobStatus::Running,
            JobStatus::Stopping,
            JobStatus::Completed,
            JobStatus::Killed,
            JobStatus::Failed,
        ] {
            assert_eq!(JobStatus::parse(status.as_wire()), Some(status));
        }
        assert_eq!(JobStatus::parse("other"), None);
    }

    #[test]
    fn dot_state_semantics() {
        let mut running = job("a", JobStatus::Running, 0, None);
        assert_eq!(dot_state(&running), StateDotState::Ongoing);
        running.status = JobStatus::Stopping;
        assert_eq!(dot_state(&running), StateDotState::Warning);
        let mut done = job("b", JobStatus::Completed, 0, Some(1));
        assert_eq!(dot_state(&done), StateDotState::Done);
        done.exit_code = Some(3);
        assert_eq!(dot_state(&done), StateDotState::Warning);
        done.exit_code = Some(0);
        assert_eq!(dot_state(&done), StateDotState::Done);
        assert_eq!(
            dot_state(&job("c", JobStatus::Killed, 0, Some(1))),
            StateDotState::Warning
        );
        assert_eq!(
            dot_state(&job("d", JobStatus::Failed, 0, Some(1))),
            StateDotState::Error
        );
    }

    #[test]
    fn duration_format_matches_oracle() {
        let copy = JobsCopy::new(Locale::En);
        assert_eq!(format_duration(0, &copy), "0s");
        assert_eq!(format_duration(59_999, &copy), "59s");
        assert_eq!(format_duration(60_000, &copy), "1m 0s");
        assert_eq!(format_duration(3_599_000, &copy), "59m 59s");
        assert_eq!(format_duration(3_600_000, &copy), "1h 0m");
        assert_eq!(format_duration(90_061_000, &copy), "25h 1m");
    }

    #[test]
    fn ordering_live_first_then_newest() {
        let rows = vec![
            job("settled-old", JobStatus::Completed, 100, Some(200)),
            job("live-old", JobStatus::Running, 50, None),
            job("settled-new", JobStatus::Completed, 100, Some(300)),
            job("live-new", JobStatus::Running, 60, None),
        ];
        let ordered = ordered(&rows);
        let ids: Vec<&str> = ordered.iter().map(|j| j.id.as_str()).collect();
        assert_eq!(ids, ["live-new", "live-old", "settled-new", "settled-old"]);
    }

    #[test]
    fn fold_holds_back_two_rows_or_more() {
        assert!(!foldable(FOLD_LIMIT + 1));
        assert!(foldable(FOLD_LIMIT + 2));
        let rows: Vec<JobView> = (0..8)
            .map(|i| job(&i.to_string(), JobStatus::Running, i, None))
            .collect();
        let (shown, capped, hidden) = folded(&rows, false);
        assert_eq!(shown.len(), FOLD_LIMIT);
        assert!(capped);
        assert_eq!(hidden, 3);
        let (all, _, _) = folded(&rows, true);
        assert_eq!(all.len(), 8);
    }

    #[test]
    fn store_actions_match_oracle() {
        let mut state = JobsSectionState::default();
        assert_eq!(state.settled_open, None);
        state.set_unfolded(JobGroup::Settled, true);
        state.clear(&["a".into(), "b".into()]);
        assert!(state.cleared.contains("a"));
        assert!(!state.unfolded_settled);
        state.set_settled_open(false);
        assert_eq!(state.settled_open, Some(false));
    }

    #[test]
    fn observable_and_detail_rules() {
        let mut live = job("a", JobStatus::Running, 0, None);
        assert!(is_observable(&live));
        live.progress = Some("3/10".into());
        assert_eq!(job_detail(&live), Some("3/10"));
        let mut settled = job("b", JobStatus::Completed, 0, Some(1));
        assert!(!is_observable(&settled));
        settled.output.total = 5;
        assert!(is_observable(&settled));
        settled.detail = Some("exit code: 3".into());
        assert_eq!(job_detail(&settled), Some("exit code: 3"));
    }
}
