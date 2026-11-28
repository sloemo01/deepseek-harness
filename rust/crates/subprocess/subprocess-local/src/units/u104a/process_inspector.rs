//! Platform process-table parsing and identity-safe tree/session decisions.

use std::collections::{BTreeMap, BTreeSet};

/// PID plus start identity, preventing teardown escalation after PID reuse.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub started: String,
}

/// Fields used from Linux `/proc/<pid>/stat`, including parenthesized comm text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcStat {
    pub pid: u32,
    pub parent_pid: u32,
    pub pgrp: u32,
    pub session: u32,
    pub state: char,
    pub tty_device: i32,
    pub tpgid: i32,
    pub started: String,
}

fn parse_i32(text: Option<&str>) -> Option<i32> {
    text?.parse::<i32>().ok()
}

/// Parse one Linux `/proc/<pid>/stat` line. The comm field may contain spaces
/// and parentheses, so parsing is anchored on the first `(` and last `)`.
pub fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if open == 0 || close <= open {
        return None;
    }
    let pid = text[..open].trim().parse::<u32>().ok()?;
    let rest = text
        .get(close + 2..)?
        .split_whitespace()
        .collect::<Vec<_>>();
    let state_text = *rest.first()?;
    if state_text.chars().count() != 1 {
        return None;
    }
    let state = state_text.chars().next()?;
    if rest.len() <= 19 {
        return None;
    }
    Some(ProcStat {
        pid,
        parent_pid: parse_i32(rest.get(1).copied())?.try_into().ok()?,
        pgrp: parse_i32(rest.get(2).copied())?.try_into().ok()?,
        session: parse_i32(rest.get(3).copied())?.try_into().ok()?,
        state,
        tty_device: parse_i32(rest.get(4).copied())?,
        tpgid: parse_i32(rest.get(5).copied())?,
        started: rest.get(19)?.to_string(),
    })
}

/// Zombie/dead states answer present-in-table but never still-running.
pub fn quiescent(state: Option<char>) -> bool {
    matches!(state, Some('Z' | 'X' | 'x'))
}

/// One process-table row, carrying the fields a platform table exposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRow {
    pub pid: u32,
    pub parent_pid: u32,
    pub started: String,
    pub session: Option<u32>,
    pub state: Option<char>,
}

impl ProcessRow {
    pub fn identity(&self) -> ProcessIdentity {
        ProcessIdentity {
            pid: self.pid,
            started: self.started.clone(),
        }
    }
}

/// Walk a process table from one root in children-first order. Cycles are
/// visited once, so malformed inherited parentage cannot recurse forever.
pub fn process_tree(entries: &[ProcessRow], root_pid: u32) -> Vec<ProcessIdentity> {
    let by_pid = entries
        .iter()
        .map(|entry| (entry.pid, entry))
        .collect::<BTreeMap<_, _>>();
    let Some(root) = by_pid.get(&root_pid).copied() else {
        return Vec::new();
    };
    let mut by_parent: BTreeMap<u32, Vec<&ProcessRow>> = BTreeMap::new();
    for entry in entries {
        by_parent.entry(entry.parent_pid).or_default().push(entry);
    }
    let mut visited = BTreeSet::new();
    let mut result = Vec::new();
    fn visit(
        entry: &ProcessRow,
        by_parent: &BTreeMap<u32, Vec<&ProcessRow>>,
        visited: &mut BTreeSet<u32>,
        result: &mut Vec<ProcessIdentity>,
    ) {
        if !visited.insert(entry.pid) {
            return;
        }
        if let Some(children) = by_parent.get(&entry.pid) {
            for child in children {
                visit(child, by_parent, visited, result);
            }
        }
        result.push(entry.identity());
    }
    visit(root, &by_parent, &mut visited, &mut result);
    result
}

/// Read-only snapshot decisions shared by POSIX and Windows inspectors.
pub struct ProcessSnapshot {
    rows: Vec<ProcessRow>,
    by_pid: BTreeMap<u32, ProcessRow>,
    /// Whether the scan omitted no unreadable rows.
    pub complete: bool,
}

impl ProcessSnapshot {
    pub fn new(rows: Vec<ProcessRow>, complete: bool) -> Self {
        let by_pid = rows.iter().cloned().map(|row| (row.pid, row)).collect();
        Self {
            rows,
            by_pid,
            complete,
        }
    }

    /// Root and transitive descendants as observed, children before parents.
    pub fn tree(&self, root_pid: u32) -> Vec<ProcessIdentity> {
        process_tree(&self.rows, root_pid)
    }

    /// Observed members of one POSIX session, empty on platforms without a session column.
    pub fn session(&self, session_id: u32) -> Vec<ProcessIdentity> {
        self.rows
            .iter()
            .filter(|row| row.session == Some(session_id))
            .map(ProcessRow::identity)
            .collect()
    }

    /// Whether the exact identity was non-quiescent in this observation.
    pub fn alive(&self, identity: &ProcessIdentity) -> bool {
        self.by_pid
            .get(&identity.pid)
            .is_some_and(|row| row.started == identity.started && !quiescent(row.state))
    }
}

/// Member liveness result for a Linux process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupLiveMember {
    /// An executing member PID.
    Live(u32),
    /// The group contains only zombie/dead entries.
    Exhausted,
    /// The process table could not prove either outcome.
    Unknown,
}

/// Decide group liveness from already-read stat rows. `known_member` is
/// checked first so repeated polls of a long-lived group cost one stat read
/// rather than a complete process-table enumeration.
pub fn linux_process_group_live_member(
    process_group_id: u32,
    known_member: Option<&ProcStat>,
    table: Option<&[ProcStat]>,
) -> GroupLiveMember {
    if let Some(known) = known_member
        && known.pgrp == process_group_id
        && !quiescent(Some(known.state))
    {
        return GroupLiveMember::Live(known.pid);
    }
    let Some(table) = table else {
        return GroupLiveMember::Unknown;
    };
    let mut matched = false;
    for stat in table {
        if stat.pgrp != process_group_id {
            continue;
        }
        matched = true;
        if !quiescent(Some(stat.state)) {
            return GroupLiveMember::Live(stat.pid);
        }
    }
    if matched {
        GroupLiveMember::Exhausted
    } else {
        GroupLiveMember::Unknown
    }
}

/// Parse `/proc/<pid>/task/<tid>/syscall`; `running` and kernel `-1` rows are
/// not blocking waits and return `None`.
pub fn parse_syscall(text: &str) -> Option<(u64, Vec<u64>)> {
    let text = text.trim();
    if text == "running" || text.starts_with("-1 ") {
        return None;
    }
    let fields = text.split_whitespace().collect::<Vec<_>>();
    let number = fields.first()?.parse::<u64>().ok()?;
    let args = fields
        .get(1..7)
        .unwrap_or(&[])
        .iter()
        .map(|field| u64::from_str_radix(field, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    Some((number, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_accepts_spaces_and_parentheses_in_comm() {
        let stat = parse_proc_stat(
            "123 (weird (shell) name) S 100 123 123 456 789 0 0 0 0 0 0 0 0 20 0 1 0 0 9999 0 0 0",
        )
        .unwrap();
        assert_eq!(stat.pid, 123);
        assert_eq!(stat.parent_pid, 100);
        assert_eq!(stat.pgrp, 123);
        assert_eq!(stat.session, 123);
        assert_eq!(stat.state, 'S');
        assert_eq!(stat.tty_device, 456);
        assert_eq!(stat.tpgid, 789);
        assert_eq!(stat.started, "9999");
    }

    #[test]
    fn process_tree_is_children_first_and_cycle_safe() {
        let rows = vec![
            ProcessRow {
                pid: 1,
                parent_pid: 0,
                started: "a".into(),
                session: Some(1),
                state: Some('S'),
            },
            ProcessRow {
                pid: 2,
                parent_pid: 1,
                started: "b".into(),
                session: Some(1),
                state: Some('S'),
            },
            ProcessRow {
                pid: 3,
                parent_pid: 2,
                started: "c".into(),
                session: Some(1),
                state: Some('S'),
            },
        ];
        assert_eq!(
            process_tree(&rows, 1)
                .into_iter()
                .map(|row| row.pid)
                .collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
    }

    #[test]
    fn group_liveness_distinguishes_zombie_exhaustion() {
        let row = ProcStat {
            pid: 2,
            parent_pid: 1,
            pgrp: 7,
            session: 1,
            state: 'Z',
            tty_device: 0,
            tpgid: 0,
            started: "x".into(),
        };
        assert_eq!(
            linux_process_group_live_member(7, None, Some(&[row])),
            GroupLiveMember::Exhausted
        );
    }
}
