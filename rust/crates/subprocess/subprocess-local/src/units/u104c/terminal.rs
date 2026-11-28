//! Local terminal-process decision logic, ported from `terminal.ts`:
//! descendant adoption with start-identity fencing, the activity-state
//! decision tree with its revision counter, foreground signalling guards,
//! and exact teardown failure text. PTY I/O, process inspection, and timing
//! bind through the crate's runtime adapter; this module owns the decisions.

use std::collections::BTreeSet;

use crate::units::u104a::process_inspector::ProcessIdentity;

/// Union process identities in order, deduplicated by `pid:started`.
pub fn union_members(groups: &[&[ProcessIdentity]]) -> Vec<ProcessIdentity> {
    let mut members = Vec::new();
    let mut seen = BTreeSet::new();
    for group in groups {
        for member in *group {
            let key = (member.pid, member.started.clone());
            if seen.insert(key) {
                members.push(member.clone());
            }
        }
    }
    members
}

/// Adopt newly scanned members only while the numeric root pid provably still
/// carries the spawned shell's start identity: after the shell dies, a
/// recycled pid's tree and session must not donate an unrelated process's
/// children to this session's signalling. Already-adopted members keep their
/// own start identities, which every signal rechecks. The shell itself is
/// never a descendant, and dead members drop out.
pub fn descendants_adoption(
    tracked: &[ProcessIdentity],
    tree: &[ProcessIdentity],
    session: &[ProcessIdentity],
    root_identity: Option<&ProcessIdentity>,
    shell_pid: u32,
    alive: impl Fn(&ProcessIdentity) -> bool,
) -> Vec<ProcessIdentity> {
    let root = tree.iter().find(|member| member.pid == shell_pid);
    let root_verified = matches!(
        (root_identity, root),
        (Some(identity), Some(root)) if root.started == identity.started
    );
    let mut groups: Vec<&[ProcessIdentity]> = vec![tracked];
    if root_verified {
        groups.push(tree);
        groups.push(session);
    }
    union_members(&groups)
        .into_iter()
        .filter(|member| member.pid != shell_pid)
        .filter(|member| alive(member))
        .collect()
}

/// Terminal activity states published through the seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityState {
    Idle,
    Busy,
    Unknown,
}

impl ActivityState {
    pub fn as_str(self) -> &'static str {
        match self {
            ActivityState::Idle => "idle",
            ActivityState::Busy => "busy",
            ActivityState::Unknown => "unknown",
        }
    }
}

/// One snapshot of the facts the activity decision tree reads.
#[derive(Debug, Clone)]
pub struct ActivityInput {
    /// Shell-integration state and revision (`unknown`/`0` without integration).
    pub shell_state: ActivityState,
    pub shell_revision: u64,
    /// Whether the process-table scan or shell inspection failed this round.
    pub observation_failed: bool,
    /// node-pty has published the top-level exit event.
    pub exited: bool,
    /// The managed range is observed empty.
    pub managed_range_empty: bool,
    /// A native managed-range owner is bound.
    pub has_managed_owner: bool,
    pub platform_linux: bool,
    /// Currently tracked live descendants.
    pub descendant_count: usize,
    /// The process-table scan omitted no unreadable rows.
    pub observed_complete: bool,
    /// The tree still contains the root pid at all.
    pub root_present: bool,
    /// The root pid still carries the spawned shell's start identity.
    pub root_started_matches: bool,
    /// Any member of the shell's POSIX session is still alive.
    pub session_has_live_member: bool,
    /// Foreground process group of the shell's tty, when resolvable.
    pub foreground_pgid: Option<u32>,
    pub shell_pid: u32,
    /// Managed-owner task count (`None` when the owner cannot inspect tasks).
    pub task_count: Option<usize>,
}

/// Tracks the activity key so the published revision increments exactly when
/// the `shellRevision:state` pair changes, ported from `inspectActivity`.
#[derive(Debug, Default)]
pub struct TerminalActivityTracker {
    activity_revision: u64,
    activity_key: String,
    quiescent: bool,
}

impl TerminalActivityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Terminate() settlement pins the session idle.
    pub fn mark_quiescent(&mut self) {
        self.quiescent = true;
    }

    pub fn quiescent(&self) -> bool {
        self.quiescent
    }

    /// Decide the activity state for one inspection round.
    pub fn decide_state(&self, input: &ActivityInput) -> ActivityState {
        if self.quiescent {
            return ActivityState::Idle;
        }
        if input.observation_failed {
            return ActivityState::Unknown;
        }
        if input.exited && input.managed_range_empty {
            return ActivityState::Idle;
        }
        if input.descendant_count > 0 {
            return ActivityState::Busy;
        }
        if input.exited
            && !input.has_managed_owner
            && input.platform_linux
            && input.observed_complete
            && !input.root_present
        {
            return if input.session_has_live_member {
                ActivityState::Busy
            } else {
                ActivityState::Idle
            };
        }
        if input.observed_complete && input.root_started_matches && input.root_present {
            let mut state = match input.foreground_pgid {
                None => ActivityState::Unknown,
                Some(foreground) if foreground == input.shell_pid => input.shell_state,
                Some(_) => ActivityState::Busy,
            };
            if state == ActivityState::Idle && input.has_managed_owner {
                state = match input.task_count {
                    None => ActivityState::Unknown,
                    Some(tasks) if tasks < 1 => ActivityState::Unknown,
                    Some(1) => ActivityState::Idle,
                    Some(_) => ActivityState::Busy,
                };
            }
            return state;
        }
        ActivityState::Unknown
    }

    /// Inspect one round: decide the state and advance the published revision
    /// exactly when the `revision:state` key changes.
    pub fn inspect(&mut self, input: &ActivityInput) -> (ActivityState, u64) {
        let state = self.decide_state(input);
        let key = format!("{}:{}", input.shell_revision, state.as_str());
        if key != self.activity_key {
            self.activity_key = key;
            self.activity_revision += 1;
        }
        (state, self.activity_revision)
    }
}

/// Foreground-signal decision failures with their exact seam text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalForegroundError {
    /// `cannot resolve foreground process group for terminal {pid}`.
    Unresolvable(String),
    /// `refusing to SIGKILL the terminal shell; terminate the terminal session instead`.
    RefusedShellKill(String),
    /// `signal {signal} is unsupported on Windows; only SIGINT, SIGTERM, and SIGKILL are available`.
    UnsupportedOnWindows(String),
}

impl std::fmt::Display for SignalForegroundError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignalForegroundError::Unresolvable(message)
            | SignalForegroundError::RefusedShellKill(message)
            | SignalForegroundError::UnsupportedOnWindows(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for SignalForegroundError {}

/// How one foreground signal must be delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalDelivery {
    /// Write `\x03` to the terminal input (Windows SIGINT): the console host
    /// turns it into a console-wide CTRL_C event for attached processes.
    ControlCInputWrite,
    /// Signal the foreground process group through the inspector.
    GroupSignal,
}

/// Validate and classify one foreground signal request, ported from
/// `signalForeground`.
pub fn plan_signal_foreground(
    shell_pid: u32,
    foreground_pgid: Option<u32>,
    signal: &str,
    windows: bool,
) -> Result<(u32, SignalDelivery), SignalForegroundError> {
    let Some(process_group_id) = foreground_pgid else {
        return Err(SignalForegroundError::Unresolvable(format!(
            "cannot resolve foreground process group for terminal {shell_pid}"
        )));
    };
    if signal == "SIGKILL" && process_group_id == shell_pid {
        return Err(SignalForegroundError::RefusedShellKill(
            "refusing to SIGKILL the terminal shell; terminate the terminal session instead"
                .to_string(),
        ));
    }
    if windows {
        if signal == "SIGINT" {
            return Ok((process_group_id, SignalDelivery::ControlCInputWrite));
        }
        if matches!(signal, "SIGTSTP" | "SIGHUP") {
            return Err(SignalForegroundError::UnsupportedOnWindows(format!(
                "signal {signal} is unsupported on Windows; only SIGINT, SIGTERM, and SIGKILL are available"
            )));
        }
    }
    Ok((process_group_id, SignalDelivery::GroupSignal))
}

/// Exact teardown failure text of `closeOnce`/`stopShell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalCleanupDecision {
    /// `terminal cleanup failed; surviving pid: {pid}` — the shell itself survived.
    SurvivingShell(String),
    /// `terminal cleanup failed; surviving pids: {pids}` — descendants survived.
    SurvivingDescendants(String),
}

impl TerminalCleanupDecision {
    pub fn surviving_shell(shell_pid: u32) -> Self {
        TerminalCleanupDecision::SurvivingShell(format!(
            "terminal cleanup failed; surviving pid: {shell_pid}"
        ))
    }

    pub fn surviving_descendants(survivors: &[ProcessIdentity]) -> Self {
        let pids = survivors
            .iter()
            .map(|member| member.pid.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        TerminalCleanupDecision::SurvivingDescendants(format!(
            "terminal cleanup failed; surviving pids: {pids}"
        ))
    }

    pub fn message(&self) -> &str {
        match self {
            TerminalCleanupDecision::SurvivingShell(message)
            | TerminalCleanupDecision::SurvivingDescendants(message) => message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(pid: u32) -> ProcessIdentity {
        ProcessIdentity {
            pid,
            started: format!("s{pid}"),
        }
    }

    fn base_input() -> ActivityInput {
        ActivityInput {
            shell_state: ActivityState::Unknown,
            shell_revision: 0,
            observation_failed: false,
            exited: false,
            managed_range_empty: false,
            has_managed_owner: false,
            platform_linux: true,
            descendant_count: 0,
            observed_complete: true,
            root_present: true,
            root_started_matches: true,
            session_has_live_member: false,
            foreground_pgid: Some(100),
            shell_pid: 100,
            task_count: None,
        }
    }

    #[test]
    fn union_members_dedupes_by_identity_preserving_order() {
        let first = vec![identity(1), identity(2)];
        let second = vec![identity(2), identity(3)];
        let mut stale = identity(1);
        stale.started = "stale".to_string();
        let _third = vec![stale.clone()];
        let union = union_members(&[&first, &second, &[stale]]);
        assert_eq!(
            union,
            vec![
                identity(1),
                identity(2),
                identity(3),
                ProcessIdentity {
                    pid: 1,
                    started: "stale".into()
                },
            ]
        );
    }

    #[test]
    fn descendants_adopt_only_while_root_identity_is_verified() {
        let root = identity(100);
        let tree = vec![identity(200), root.clone()];
        let session = vec![identity(300)];
        let alive = |_: &ProcessIdentity| true;
        // Verified root adopts tree and session members, minus the shell itself.
        let adopted = descendants_adoption(&[], &tree, &session, Some(&root), 100, alive);
        assert_eq!(adopted, vec![identity(200), identity(300)]);

        // A recycled pid carrying a different start identity donates nothing.
        let mut recycled = identity(100);
        recycled.started = "recycled".to_string();
        let tree = vec![identity(200), recycled.clone()];
        let tracked = vec![identity(400)];
        let adopted = descendants_adoption(&tracked, &tree, &session, Some(&root), 100, alive);
        assert_eq!(adopted, vec![identity(400)]);

        // Dead members drop out of tracking.
        let tracked = vec![identity(400)];
        let alive_except_400 = |member: &ProcessIdentity| member.pid != 400;
        let adopted = descendants_adoption(
            &tracked,
            &tree,
            &session,
            Some(&root),
            100,
            alive_except_400,
        );
        assert!(adopted.is_empty());
    }

    #[test]
    fn activity_decision_tree_matches_terminal_contract() {
        let tracker = TerminalActivityTracker::new();
        // Foreground at the shell publishes the shell-integration state.
        let mut input = base_input();
        input.shell_state = ActivityState::Idle;
        assert_eq!(tracker.decide_state(&input), ActivityState::Idle);
        // A foreign foreground process group is busy regardless of integration.
        input.foreground_pgid = Some(200);
        assert_eq!(tracker.decide_state(&input), ActivityState::Busy);
        // Unresolvable foreground is unknown.
        input.foreground_pgid = None;
        assert_eq!(tracker.decide_state(&input), ActivityState::Unknown);
        // Descendants dominate the tree decision.
        let mut input = base_input();
        input.descendant_count = 2;
        assert_eq!(tracker.decide_state(&input), ActivityState::Busy);
        // Exited shell with an empty managed range is idle.
        let mut input = base_input();
        input.exited = true;
        input.managed_range_empty = true;
        assert_eq!(tracker.decide_state(&input), ActivityState::Idle);
        // Exited shell without a managed owner on Linux falls back to session liveness.
        let mut input = base_input();
        input.exited = true;
        input.root_present = false;
        input.root_started_matches = false;
        input.session_has_live_member = true;
        assert_eq!(tracker.decide_state(&input), ActivityState::Busy);
        input.session_has_live_member = false;
        assert_eq!(tracker.decide_state(&input), ActivityState::Idle);
        // An incomplete scan never decides from root or session evidence.
        let mut input = base_input();
        input.observed_complete = false;
        assert_eq!(tracker.decide_state(&input), ActivityState::Unknown);
        // Observation failure is unknown.
        let mut input = base_input();
        input.observation_failed = true;
        assert_eq!(tracker.decide_state(&input), ActivityState::Unknown);
    }

    #[test]
    fn managed_owner_task_count_refines_idle() {
        let tracker = TerminalActivityTracker::new();
        let mut input = base_input();
        input.shell_state = ActivityState::Idle;
        input.has_managed_owner = true;
        input.task_count = Some(1);
        assert_eq!(tracker.decide_state(&input), ActivityState::Idle);
        input.task_count = Some(2);
        assert_eq!(tracker.decide_state(&input), ActivityState::Busy);
        input.task_count = Some(0);
        assert_eq!(tracker.decide_state(&input), ActivityState::Unknown);
        input.task_count = None;
        assert_eq!(tracker.decide_state(&input), ActivityState::Unknown);
    }

    #[test]
    fn activity_revision_increments_only_on_key_change() {
        let mut tracker = TerminalActivityTracker::new();
        let mut input = base_input();
        input.shell_state = ActivityState::Idle;
        let (state, revision) = tracker.inspect(&input);
        assert_eq!((state, revision), (ActivityState::Idle, 1));
        // Same key: no bump.
        let (_, revision) = tracker.inspect(&input);
        assert_eq!(revision, 1);
        // Changed state bumps.
        input.descendant_count = 1;
        let (state, revision) = tracker.inspect(&input);
        assert_eq!((state, revision), (ActivityState::Busy, 2));
        // Changed shell revision bumps even with the same state.
        input.descendant_count = 0;
        input.shell_revision = 7;
        let (_, revision) = tracker.inspect(&input);
        assert_eq!(revision, 3);
        // Quiescence pins idle and still tracks key changes.
        tracker.mark_quiescent();
        let (state, _) = tracker.inspect(&input);
        assert_eq!(state, ActivityState::Idle);
    }

    #[test]
    fn foreground_signal_planning_matches_terminal_contract() {
        assert_eq!(
            plan_signal_foreground(100, Some(200), "SIGTERM", false),
            Ok((200, SignalDelivery::GroupSignal))
        );
        // Windows SIGINT is a \x03 input write.
        assert_eq!(
            plan_signal_foreground(100, Some(200), "SIGINT", true),
            Ok((200, SignalDelivery::ControlCInputWrite))
        );
        // SIGKILL of the shell's own group is refused.
        assert_eq!(
            plan_signal_foreground(100, Some(100), "SIGKILL", false),
            Err(SignalForegroundError::RefusedShellKill(
                "refusing to SIGKILL the terminal shell; terminate the terminal session instead"
                    .to_string()
            ))
        );
        // Missing foreground group is exact.
        assert_eq!(
            plan_signal_foreground(100, None, "SIGTERM", false),
            Err(SignalForegroundError::Unresolvable(
                "cannot resolve foreground process group for terminal 100".to_string()
            ))
        );
        // SIGTSTP/SIGHUP unsupported on Windows, deliverable on POSIX.
        for signal in ["SIGTSTP", "SIGHUP"] {
            match plan_signal_foreground(100, Some(200), signal, true) {
                Err(SignalForegroundError::UnsupportedOnWindows(message)) => {
                    assert_eq!(
                        message,
                        format!(
                            "signal {signal} is unsupported on Windows; only SIGINT, SIGTERM, and SIGKILL are available"
                        )
                    );
                }
                other => panic!("expected unsupported, got {other:?}"),
            }
            assert_eq!(
                plan_signal_foreground(100, Some(200), signal, false),
                Ok((200, SignalDelivery::GroupSignal))
            );
        }
    }

    #[test]
    fn cleanup_failure_text_is_exact() {
        assert_eq!(
            TerminalCleanupDecision::surviving_shell(4242).message(),
            "terminal cleanup failed; surviving pid: 4242"
        );
        assert_eq!(
            TerminalCleanupDecision::surviving_descendants(&[identity(7), identity(9)]).message(),
            "terminal cleanup failed; surviving pids: 7, 9"
        );
    }
}
