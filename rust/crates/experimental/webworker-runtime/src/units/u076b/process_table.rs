//! Worker process table used by the child-process shim and process global.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

/// Signal names Node exposes. Only delivery semantics used by the worker table
/// are modeled; serialization keeps Node's exact spellings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessSignal {
    SIGHUP,
    SIGINT,
    SIGQUIT,
    SIGILL,
    SIGTRAP,
    SIGABRT,
    SIGBUS,
    SIGFPE,
    SIGKILL,
    SIGUSR1,
    SIGSEGV,
    SIGUSR2,
    SIGPIPE,
    SIGALRM,
    SIGTERM,
    SIGCHLD,
    SIGCONT,
    SIGSTOP,
    SIGTSTP,
    SIGTTIN,
    SIGTTOU,
    SIGURG,
    SIGVTALRM,
    SIGXCPU,
    SIGXFSZ,
    SIGWINCH,
    SIGIO,
    SIGIOT,
    SIGPOLL,
    SIGPROF,
    SIGPWR,
    SIGSTKFLT,
    SIGSYS,
    SIGUNUSED,
    SIGINFO,
}

/// A running command as the process table can control it.
pub trait RunningProcess: Send + Sync {
    /// Forceful stop (`SIGKILL`).
    fn destroy(&self);
    /// Cooperative stop requested by every other signal.
    fn interrupt(&self);
}

#[derive(Default)]
struct EntryState {
    signal: Option<ProcessSignal>,
    process: Option<Arc<dyn RunningProcess>>,
}

impl std::fmt::Debug for EntryState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EntryState")
            .field("signal", &self.signal)
            .field("process_attached", &self.process.is_some())
            .finish()
    }
}

/// One running command. Clones address the same mutable table entry, matching
/// the object identity of the TypeScript oracle.
#[derive(Clone)]
pub struct WorkerProcessEntry {
    pub pid: u32,
    state: Arc<Mutex<EntryState>>,
}

impl std::fmt::Debug for WorkerProcessEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerProcessEntry")
            .field("pid", &self.pid)
            .field("signal", &self.signal())
            .field("process_attached", &self.lock().process.is_some())
            .finish()
    }
}

impl WorkerProcessEntry {
    fn new(pid: u32) -> Self {
        Self {
            pid,
            state: Arc::new(Mutex::new(EntryState::default())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, EntryState> {
        self.state.lock().expect("worker process entry poisoned")
    }

    pub fn signal(&self) -> Option<ProcessSignal> {
        self.lock().signal
    }

    pub fn attach_process(&self, process: Arc<dyn RunningProcess>) {
        self.lock().process = Some(process);
    }

    pub fn clear_process(&self) {
        self.lock().process = None;
    }
}

#[derive(Debug, Default)]
struct ProcessTable {
    entries: HashMap<u32, WorkerProcessEntry>,
    last_pid: u32,
}

static TABLE: OnceLock<Mutex<ProcessTable>> = OnceLock::new();

fn table() -> MutexGuard<'static, ProcessTable> {
    TABLE
        .get_or_init(|| {
            Mutex::new(ProcessTable {
                entries: HashMap::new(),
                // Pid 1 is the worker host itself, so commands start above it.
                last_pid: 1,
            })
        })
        .lock()
        .expect("worker process table poisoned")
}

/// Reserve one pid before its command starts, so a handle can report it synchronously.
pub fn register_process() -> WorkerProcessEntry {
    let mut table = table();
    table.last_pid += 1;
    let entry = WorkerProcessEntry::new(table.last_pid);
    table.entries.insert(entry.pid, entry.clone());
    entry
}

/// Drop one entry once its command has settled.
pub fn release_process(pid: u32) {
    table().entries.remove(&pid);
}

fn absolute_pid(pid: i64) -> u32 {
    pid.unsigned_abs().min(u32::MAX as u64) as u32
}

/// Whether a command with this pid is still running. Negative values address
/// the process group, which here contains exactly its leader.
pub fn process_alive(pid: i64) -> bool {
    table().entries.contains_key(&absolute_pid(pid))
}

/// Deliver a signal to one running command. `SIGKILL` destroys; every other
/// signal interrupts cooperatively. The first signal is the one recorded.
pub fn signal_process(pid: i64, signal: ProcessSignal) -> bool {
    let entry = table().entries.get(&absolute_pid(pid)).cloned();
    let Some(entry) = entry else { return false };
    let (process, destroy) = {
        let mut state = entry.lock();
        if state.signal.is_none() {
            state.signal = Some(signal);
        }
        (state.process.clone(), signal == ProcessSignal::SIGKILL)
    };
    if let Some(process) = process {
        if destroy {
            process.destroy();
        } else {
            process.interrupt();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Probe {
        destroyed: AtomicUsize,
        interrupted: AtomicUsize,
    }
    impl RunningProcess for Probe {
        fn destroy(&self) {
            self.destroyed.fetch_add(1, Ordering::SeqCst);
        }
        fn interrupt(&self) {
            self.interrupted.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn table_lifecycle_and_signal() {
        let entry = register_process();
        assert!(entry.pid > 1);
        assert!(process_alive(entry.pid as i64));
        assert!(process_alive(-(entry.pid as i64)));
        let probe = Arc::new(Probe {
            destroyed: AtomicUsize::new(0),
            interrupted: AtomicUsize::new(0),
        });
        entry.attach_process(probe.clone());
        assert!(signal_process(entry.pid as i64, ProcessSignal::SIGTERM));
        assert_eq!(probe.interrupted.load(Ordering::SeqCst), 1);
        assert_eq!(probe.destroyed.load(Ordering::SeqCst), 0);
        assert!(signal_process(entry.pid as i64, ProcessSignal::SIGKILL));
        assert_eq!(probe.destroyed.load(Ordering::SeqCst), 1);
        assert_eq!(entry.signal(), Some(ProcessSignal::SIGTERM));
        release_process(entry.pid);
        assert!(!process_alive(entry.pid as i64));
        assert!(!signal_process(entry.pid as i64, ProcessSignal::SIGKILL));
    }
}
