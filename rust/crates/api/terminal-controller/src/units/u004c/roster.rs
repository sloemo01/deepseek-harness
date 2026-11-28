//! One reference-counted terminal roster stream per watched Session.

use super::reconnect::{is_carrier_failure, wait_for_replacement};
use super::remote::TerminalRemote;
use super::remote::{TerminalRemote, is_carrier_failure};
use crate::units::u004b::signal::CancelToken;
use crate::units::u004b::types::{SessionId, WebTerminalInfo};
use dsh_prelude::tokio::task::JoinHandle;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Receives each whole roster; a listener added to a live stream first receives its latest roster.
pub type TerminalRosterListener = Arc<dyn Fn(&[WebTerminalInfo]) + Send + Sync>;
type FailureListener = Arc<dyn Fn(String) + Send + Sync>;
type RosterReceived = Arc<dyn Fn(&SessionId, &[WebTerminalInfo]) + Send + Sync>;

struct RosterEntry {
    listeners: Mutex<HashMap<u64, TerminalRosterListener>>,
    latest: Mutex<Option<Vec<WebTerminalInfo>>>,
    stopped: Mutex<bool>,
    cancellation: Mutex<Option<CancelToken>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// Shares one Host roster stream among a Session's watchers and stops it with the last watcher.
pub struct TerminalRosters {
    runtime: dsh_prelude::tokio::runtime::Handle,
    remote: Arc<dyn TerminalRemote>,
    received: RosterReceived,
    failed: FailureListener,
    entries: Mutex<HashMap<SessionId, Arc<RosterEntry>>>,
    next_listener: AtomicU64,
}

impl TerminalRosters {
    pub fn new(
        runtime: dsh_prelude::tokio::runtime::Handle,
        remote: Arc<dyn TerminalRemote>,
        received: RosterReceived,
        failed: FailureListener,
    ) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            remote,
            received,
            failed,
            entries: Mutex::new(HashMap::new()),
            next_listener: AtomicU64::new(1),
        })
    }

    /// Watch one Session's terminals. Dropping the guard releases the watcher; the stream stops with the last watcher.
    pub fn watch(
        self: &Arc<Self>,
        session: &SessionId,
        listener: TerminalRosterListener,
    ) -> TerminalRosterWatch {
        let entry = {
            let mut entries = self.entries.lock().expect("terminal rosters poisoned");
            entries
                .entry(session.clone())
                .or_insert_with(|| {
                    Arc::new(RosterEntry {
                        listeners: Mutex::new(HashMap::new()),
                        latest: Mutex::new(None),
                        stopped: Mutex::new(false),
                        cancellation: Mutex::new(None),
                        task: Mutex::new(None),
                    })
                })
                .clone()
        };
        *entry
            .stopped
            .lock()
            .expect("terminal roster entry poisoned") = false;
        if entry
            .cancellation
            .lock()
            .expect("terminal roster entry poisoned")
            .is_none()
        {
            self.open(session, &entry);
        }
        let listener_id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        entry
            .listeners
            .lock()
            .expect("terminal roster listeners poisoned")
            .insert(listener_id, Arc::clone(&listener));
        if let Some(latest) = entry
            .latest
            .lock()
            .expect("terminal roster latest poisoned")
            .clone()
        {
            self.notify(&listener, &latest);
        }
        TerminalRosterWatch {
            rosters: Arc::clone(self),
            session: session.clone(),
            entry,
            listener_id,
            released: false,
        }
    }

    /// Reopen streams that failed while watched, for example after connection replacement.
    pub fn resume(self: &Arc<Self>) {
        let entries: Vec<_> = self
            .entries
            .lock()
            .expect("terminal rosters poisoned")
            .iter()
            .map(|(session, entry)| (session.clone(), entry.clone()))
            .collect();
        for (session, entry) in entries {
            if entry
                .cancellation
                .lock()
                .expect("terminal roster entry poisoned")
                .is_none()
                && !entry
                    .listeners
                    .lock()
                    .expect("terminal roster listeners poisoned")
                    .is_empty()
                && !*entry
                    .stopped
                    .lock()
                    .expect("terminal roster entry poisoned")
            {
                self.open(&session, &entry);
            }
        }
    }

    /// Stop every stream.
    pub async fn dispose(&self) {
        let entries: Vec<_> = self
            .entries
            .lock()
            .expect("terminal rosters poisoned")
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        for entry in entries {
            Self::stop_entry(&entry);
        }
    }

    fn release(&self, session: &SessionId, entry: &Arc<RosterEntry>, listener_id: u64) {
        entry
            .listeners
            .lock()
            .expect("terminal roster listeners poisoned")
            .remove(&listener_id);
        if !entry
            .listeners
            .lock()
            .expect("terminal roster listeners poisoned")
            .is_empty()
        {
            return;
        }
        self.entries
            .lock()
            .expect("terminal rosters poisoned")
            .remove(session);
        Self::stop_entry(entry);
    }

    fn open(self: &Arc<Self>, session: &SessionId, entry: &Arc<RosterEntry>) {
        let cancellation = CancelToken::new();
        *entry
            .cancellation
            .lock()
            .expect("terminal roster entry poisoned") = Some(cancellation.clone());
        let session = session.clone();
        let task_entry = Arc::clone(entry);
        let remote = Arc::clone(&self.remote);
        let received = Arc::clone(&self.received);
        let failed = Arc::clone(&self.failed);
        let rosters = std::sync::Arc::downgrade(self);
        let task = self.runtime.spawn(async move {
            let entry = task_entry;
            while !cancellation.is_aborted() {
                let mut receiver = remote.watch(&session, cancellation.clone());
                let mut accepted = false;
                let mut replace = false;
                let mut terminal_failure = None;
                while let Some(item) = receiver.recv().await {
                    match item {
                        Ok(terminals) => {
                            accepted = true;
                            *entry
                                .latest
                                .lock()
                                .expect("terminal roster latest poisoned") =
                                Some(terminals.clone());
                            received(&session, &terminals);
                            let listeners: Vec<_> = entry
                                .listeners
                                .lock()
                                .expect("terminal roster listeners poisoned")
                                .values()
                                .cloned()
                                .collect();
                            for listener in listeners {
                                notify_catching(&listener, &terminals, &failed);
                            }
                        }
                        Err(error) if is_carrier_failure(&error) => {
                            replace = true;
                            break;
                        }
                        Err(error) => {
                            terminal_failure = Some(error);
                            break;
            let mut accepted = false;
            let mut carrier_lost = false;
            while let Some(item) = receiver.recv().await {
                match item {
                    Ok(terminals) => {
                        accepted = true;
                        *entry
                            .latest
                            .lock()
                            .expect("terminal roster latest poisoned") = Some(terminals.clone());
                        received(&session, &terminals);
                        let listeners: Vec<_> = entry
                            .listeners
                            .lock()
                            .expect("terminal roster listeners poisoned")
                            .values()
                            .cloned()
                            .collect();
                        for listener in listeners {
                            notify_catching(&listener, &terminals, &failed);
                        }
                    }
                }
                if cancellation.is_aborted() {
                    break;
                }
                if let Some(error) = terminal_failure {
                    failed(error);
                    break;
                }
                // The roster has no natural end while watched. An end after its first
                // frame is a carrier interruption; an end before it is a live stream failure.
                if replace || accepted {
                    if wait_for_replacement(&cancellation).await {
                        continue;
                    Err(error) => {
                        if is_carrier_failure(&error) {
                            carrier_lost = true;
                        } else {
                            failed(error);
                        }
                        break;
                    }
                    break;
                }
                if !*entry
                    .stopped
                    .lock()
                    .expect("terminal roster entry poisoned")
                {
                    failed(format!(
                        "terminal roster {session} ended before its first frame"
                    ));
                }
                break;
            }
            entry
                .cancellation
                .lock()
                .expect("terminal roster entry poisoned")
                .take();
            if *entry
                .stopped
                .lock()
                .expect("terminal roster entry poisoned")
            {
                return;
            }
            if carrier_lost {
                if let Some(rosters) = rosters.upgrade() {
                    let runtime = rosters.runtime.clone();
                    runtime.spawn(async move {
                        dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(200))
                            .await;
                        rosters.resume();
                    });
                }
                return;
            }
            let name = format!("terminal roster {session}");
            failed(if accepted {
                format!("{name} ended before release")
            } else {
                format!("{name} ended before its first frame")
            });
        });
        *entry.task.lock().expect("terminal roster task poisoned") = Some(task);
    }

    fn stop_entry(entry: &Arc<RosterEntry>) {
        *entry
            .stopped
            .lock()
            .expect("terminal roster entry poisoned") = true;
        if let Some(cancellation) = entry
            .cancellation
            .lock()
            .expect("terminal roster entry poisoned")
            .take()
        {
            cancellation.abort("Terminal roster released");
        }
        if let Some(task) = entry
            .task
            .lock()
            .expect("terminal roster task poisoned")
            .take()
        {
            task.abort();
        }
    }

    fn notify(&self, listener: &TerminalRosterListener, terminals: &[WebTerminalInfo]) {
        notify_catching(listener, terminals, &self.failed);
    }
}

fn notify_catching(
    listener: &TerminalRosterListener,
    terminals: &[WebTerminalInfo],
    failed: &FailureListener,
) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(terminals)));
    if result.is_err() {
        failed("Terminal roster listener failed".into());
    }
}

/// Release guard returned by `watch`.
pub struct TerminalRosterWatch {
    rosters: Arc<TerminalRosters>,
    session: SessionId,
    entry: Arc<RosterEntry>,
    listener_id: u64,
    released: bool,
}

impl TerminalRosterWatch {
    pub fn release(mut self) {
        self.release_now();
    }

    fn release_now(&mut self) {
        if !self.released {
            self.released = true;
            self.rosters
                .release(&self.session, &self.entry, self.listener_id);
        }
    }
}

impl Drop for TerminalRosterWatch {
    fn drop(&mut self) {
        self.release_now();
    }
}
