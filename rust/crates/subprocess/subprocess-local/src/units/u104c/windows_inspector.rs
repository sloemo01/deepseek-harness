//! Windows process-table operations for terminal readiness, signalling, and
//! teardown, ported from `windows-inspector.ts`: Toolhelp32-shaped snapshot
//! enumeration with creation-time identity fencing, the shell pid as a pseudo
//! process group, and taskkill tree signalling. All decision logic takes an
//! injectable internals boundary so suites can pin it on any host.

use std::collections::{BTreeMap, BTreeSet};

use crate::units::u104a::process_inspector::ProcessIdentity;

/// One Toolhelp32 process-table row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent_pid: u32,
}

/// Creation identity plus the process object's current wait state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsProcessState {
    /// GetProcessTimes creation identity used to fence PID reuse.
    pub started: String,
    /// Whether a zero-time process-handle wait reports the process still running.
    pub active: bool,
}

/// Injectable Windows process operations used by one local PTY session.
pub trait WindowsProcessInternals {
    /// Enumerate the current process table (pid/parent pairs).
    fn snapshot(&self) -> Vec<ProcessEntry>;
    /// Return one process's creation identity and wait state, or `None` when unreadable.
    fn process_state(&self, pid: u32) -> Option<WindowsProcessState>;
    /// Terminate one process tree; `force` maps to taskkill `/F`.
    fn taskkill(&self, pid: u32, force: bool);
}

/// Walk a process table from one root in children-first order, retaining only
/// members whose start identity is readable (unreadable members are detector
/// misses, exactly like an unreadable `/proc` entry on Linux). Cycles are
/// visited once, so malformed inherited parentage cannot recurse forever.
pub fn windows_process_tree(
    entries: &[ProcessEntry],
    root_pid: u32,
    started: impl Fn(u32) -> Option<String>,
) -> Vec<ProcessIdentity> {
    let by_pid: BTreeMap<u32, &ProcessEntry> =
        entries.iter().map(|entry| (entry.pid, entry)).collect();
    let Some(root) = by_pid.get(&root_pid).copied() else {
        return Vec::new();
    };
    let mut by_parent: BTreeMap<u32, Vec<&ProcessEntry>> = BTreeMap::new();
    for entry in entries {
        by_parent.entry(entry.parent_pid).or_default().push(entry);
    }
    let mut visited = BTreeSet::new();
    let mut result = Vec::new();
    fn visit(
        entry: &ProcessEntry,
        by_parent: &BTreeMap<u32, Vec<&ProcessEntry>>,
        visited: &mut BTreeSet<u32>,
        started: &dyn Fn(u32) -> Option<String>,
        result: &mut Vec<ProcessIdentity>,
    ) {
        if !visited.insert(entry.pid) {
            return;
        }
        if let Some(children) = by_parent.get(&entry.pid) {
            for child in children {
                visit(child, by_parent, visited, started, result);
            }
        }
        if let Some(identity) = started(entry.pid) {
            result.push(ProcessIdentity {
                pid: entry.pid,
                started: identity,
            });
        }
    }
    visit(root, &by_parent, &mut visited, &started, &mut result);
    result
}

/// Terminal signals understood by the inspector boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalSignal {
    Sigint,
    Sigterm,
    Sigkill,
    Sighup,
    Sigtstp,
}

/// Windows process inspector. The shell pid stands in for a foreground
/// process group: it is a stable pseudo-group that lets the prompt-marker
/// readiness path compare foreground identities, while every actual signal
/// targets the console-wide tree through taskkill (SIGINT is delivered by the
/// terminal handle as a `\x03` input write and never reaches this layer).
pub struct WindowsProcessInspector<I: WindowsProcessInternals> {
    internals: I,
}

impl<I: WindowsProcessInternals> WindowsProcessInspector<I> {
    pub fn new(internals: I) -> Self {
        Self { internals }
    }

    /// Access the injected operations (test seams and transport adapters).
    pub fn internals(&self) -> &I {
        &self.internals
    }

    /// Windows has no POSIX process groups; the shell pid is the pseudo group.
    pub fn foreground_pgid(&self, shell_pid: u32) -> u32 {
        shell_pid
    }

    /// Windows console input-waiting detection is not available; always false.
    pub fn is_stdin_waiting(&self, _pgid: u32, _shell_pid: u32) -> bool {
        false
    }

    /// Liveness fences on the exact creation identity: the process must both
    /// still be running and carry the captured start identity.
    pub fn is_alive(&self, identity: &ProcessIdentity) -> bool {
        match self.internals.process_state(identity.pid) {
            Some(state) => state.active && state.started == identity.started,
            None => false,
        }
    }

    /// Root and transitive descendants as observed, children before parents,
    /// enumerated on the first tree question of one snapshot.
    pub fn tree(&self, entries: &[ProcessEntry], root_pid: u32) -> Vec<ProcessIdentity> {
        windows_process_tree(entries, root_pid, |pid| {
            self.internals.process_state(pid).map(|state| state.started)
        })
    }

    /// Enumerate the current process table through the injected internals.
    pub fn snapshot_entries(&self) -> Vec<ProcessEntry> {
        self.internals.snapshot()
    }

    /// Windows has no POSIX sessions; the shell pid stands in as a pseudo group.
    pub fn session(&self) -> Vec<ProcessIdentity> {
        Vec::new()
    }

    /// Group signalling terminates the tree; only SIGKILL maps to `/F`.
    pub fn signal_group(&self, pgid: u32, signal: TerminalSignal) {
        self.internals
            .taskkill(pgid, matches!(signal, TerminalSignal::Sigkill));
    }

    /// Identity-fenced single-process tree termination.
    pub fn signal_process(&self, identity: &ProcessIdentity, force: bool) {
        if self.is_alive(identity) {
            self.internals.taskkill(identity.pid, force);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeInternals {
        entries: Vec<ProcessEntry>,
        states: BTreeMap<u32, WindowsProcessState>,
        kills: Mutex<Vec<(u32, bool)>>,
    }

    impl WindowsProcessInternals for FakeInternals {
        fn snapshot(&self) -> Vec<ProcessEntry> {
            self.entries.clone()
        }

        fn process_state(&self, pid: u32) -> Option<WindowsProcessState> {
            self.states.get(&pid).cloned()
        }

        fn taskkill(&self, pid: u32, force: bool) {
            self.kills.lock().unwrap().push((pid, force));
        }
    }

    fn fixture() -> (WindowsProcessInspector<FakeInternals>, Vec<ProcessEntry>) {
        let entries = vec![
            ProcessEntry {
                pid: 100,
                parent_pid: 4,
            },
            ProcessEntry {
                pid: 200,
                parent_pid: 100,
            },
            ProcessEntry {
                pid: 300,
                parent_pid: 200,
            },
            ProcessEntry {
                pid: 400,
                parent_pid: 100,
            },
        ];
        let states = BTreeMap::from([
            (
                100,
                WindowsProcessState {
                    started: "s100".into(),
                    active: true,
                },
            ),
            (
                200,
                WindowsProcessState {
                    started: "s200".into(),
                    active: true,
                },
            ),
            (
                300,
                WindowsProcessState {
                    started: "s300".into(),
                    active: false,
                },
            ),
            // pid 400 deliberately unreadable: a detector miss.
        ]);
        (
            WindowsProcessInspector::new(FakeInternals {
                entries: entries.clone(),
                states,
                kills: Mutex::new(Vec::new()),
            }),
            entries,
        )
    }

    #[test]
    fn tree_walks_children_first_and_drops_unreadable_members() {
        let (inspector, entries) = fixture();
        let tree = inspector.tree(&entries, 100);
        assert_eq!(
            tree,
            vec![
                ProcessIdentity {
                    pid: 300,
                    started: "s300".into()
                },
                ProcessIdentity {
                    pid: 200,
                    started: "s200".into()
                },
                ProcessIdentity {
                    pid: 100,
                    started: "s100".into()
                },
            ]
        );
        assert!(inspector.tree(&entries, 999).is_empty());
    }

    #[test]
    fn tree_visits_cycles_once() {
        let entries = vec![
            ProcessEntry {
                pid: 1,
                parent_pid: 2,
            },
            ProcessEntry {
                pid: 2,
                parent_pid: 1,
            },
        ];
        let tree = windows_process_tree(&entries, 1, |pid| Some(format!("s{pid}")));
        assert_eq!(tree.len(), 2);
    }

    #[test]
    fn liveness_fences_on_creation_identity() {
        let (inspector, _) = fixture();
        assert!(inspector.is_alive(&ProcessIdentity {
            pid: 100,
            started: "s100".into()
        }));
        assert!(!inspector.is_alive(&ProcessIdentity {
            pid: 100,
            started: "stale".into()
        }));
        assert!(!inspector.is_alive(&ProcessIdentity {
            pid: 300,
            started: "s300".into()
        }));
        assert!(!inspector.is_alive(&ProcessIdentity {
            pid: 400,
            started: "anything".into()
        }));
    }

    #[test]
    fn signalling_maps_force_and_fences_identity() {
        let (inspector, _) = fixture();
        inspector.signal_group(100, TerminalSignal::Sigkill);
        inspector.signal_group(100, TerminalSignal::Sigterm);
        inspector.signal_process(
            &ProcessIdentity {
                pid: 100,
                started: "s100".into(),
            },
            true,
        );
        // A stale identity must not signal a reused pid.
        inspector.signal_process(
            &ProcessIdentity {
                pid: 100,
                started: "stale".into(),
            },
            true,
        );
        let internals = inspector.internals();
        assert_eq!(
            *internals.kills.lock().unwrap(),
            vec![(100, true), (100, false), (100, true)]
        );
    }

    #[test]
    fn pseudo_group_and_sessions_match_windows_contract() {
        let (inspector, _) = fixture();
        assert_eq!(inspector.foreground_pgid(100), 100);
        assert!(!inspector.is_stdin_waiting(100, 100));
        assert!(inspector.session().is_empty());
    }
}
