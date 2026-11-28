//! Fiber-owned connection status cells.
//!
//! The cell semantics are a direct port of `status.ts`: status remains readable
//! after supervisor disposal, closure is tracked independently, observers are
//! invoked from an insertion-ordered snapshot, and observer failure is contained.
//! Rust has no Cordis `Fiber` object yet, so the registry is keyed by the narrow
//! [`StatusFiber`] identity facade documented below.

use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock, RwLock, Weak};

use futures::FutureExt;

use super::types::{McpCloseResult, McpConnectionStatus};

type Listener = Arc<dyn Fn(&McpConnectionStatus) + Send + Sync>;
type WarningSink = Arc<dyn Fn(&str, &str) + Send + Sync>;

struct StatusState {
    value: McpConnectionStatus,
    close_result: McpCloseResult,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    warn: WarningSink,
}

/// Read-and-observe handle over one instance's [`McpConnectionStatus`].
#[derive(Clone)]
pub struct McpStatusCell {
    state: Arc<RwLock<StatusState>>,
}

impl Default for McpStatusCell {
    fn default() -> Self {
        Self::new(|_, _| {})
    }
}

impl McpStatusCell {
    /// `warn` is the contained-listener diagnostic sink (the owning plugin's logger).
    pub fn new(warn: impl Fn(&str, &str) + Send + Sync + 'static) -> Self {
        Self {
            state: Arc::new(RwLock::new(StatusState {
                value: McpConnectionStatus::Connecting { attempt: 0 },
                close_result: McpCloseResult::confirmed(),
                listeners: Vec::new(),
                next_listener: 0,
                warn: Arc::new(warn),
            })),
        }
    }

    /// The latest status the supervisor published.
    pub fn current(&self) -> McpConnectionStatus {
        self.state
            .read()
            .expect("status cell poisoned")
            .value
            .clone()
    }

    /// The latest generation's cleanup result, independent of connection status.
    pub fn closure(&self) -> McpCloseResult {
        self.state
            .read()
            .expect("status cell poisoned")
            .close_result
            .clone()
    }

    /// Mark the next generation's closure as unconfirmed.
    pub fn opened(&self) {
        self.state
            .write()
            .expect("status cell poisoned")
            .close_result = McpCloseResult::unconfirmed();
    }

    /// Record cleanup without publishing a connection-status transition.
    pub fn record_closure(&self, result: McpCloseResult) {
        self.state
            .write()
            .expect("status cell poisoned")
            .close_result = result;
    }

    /// Remove existing observers without discarding readable state.
    pub fn detach(&self) {
        self.state
            .write()
            .expect("status cell poisoned")
            .listeners
            .clear();
    }

    /// Associate observer diagnostics with the Fiber's current supervisor.
    pub fn set_warning_sink(&self, warn: impl Fn(&str, &str) + Send + Sync + 'static) {
        self.state.write().expect("status cell poisoned").warn = Arc::new(warn);
    }

    fn insert_listener(&self, listener: Listener) -> impl FnOnce() {
        let id = {
            let mut state = self.state.write().expect("status cell poisoned");
            let id = state.next_listener;
            state.next_listener += 1;
            state.listeners.push((id, listener));
            id
        };
        let state = self.state.clone();
        move || {
            if let Ok(mut state) = state.write() {
                state.listeners.retain(|(listener, _)| *listener != id);
            }
        }
    }

    /// Observe status transitions synchronously. Callbacks run in publish order;
    /// a panic is contained and logged without affecting later callbacks.
    pub fn on_change(
        &self,
        callback: impl Fn(&McpConnectionStatus) + Send + Sync + 'static,
    ) -> impl FnOnce() {
        self.insert_listener(Arc::new(callback))
    }

    /// Observe status transitions with an asynchronous Rust callback.
    ///
    /// This is the direct analogue of a TypeScript observer returning a promise:
    /// the callback is invoked synchronously at publish time, while its future is
    /// spawned and its rejection is contained through the same warning text.
    pub fn on_change_async<F, Fut>(&self, callback: F) -> impl FnOnce()
    where
        F: Fn(&McpConnectionStatus) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let cell = self.clone();
        self.insert_listener(Arc::new(move |status| {
            let future = catch_unwind(AssertUnwindSafe(|| callback(status)));
            let warn = cell.warning_sink();
            match future {
                Ok(future) => {
                    tokio::spawn(async move {
                        match AssertUnwindSafe(future).catch_unwind().await {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => warn("an onChange status observer failed", &error),
                            Err(_) => {
                                warn("an onChange status observer failed", "observer panicked")
                            }
                        }
                    });
                }
                Err(_) => warn("an onChange status observer failed", "observer panicked"),
            }
        }))
    }

    fn warning_sink(&self) -> WarningSink {
        self.state
            .read()
            .expect("status cell poisoned")
            .warn
            .clone()
    }

    /// Publish the next status and notify observers. Listeners are cloned before
    /// dispatch, matching JavaScript's iteration over a snapshot of the Set.
    pub fn update(&self, next: McpConnectionStatus) {
        let (listeners, warn) = {
            let mut state = self.state.write().expect("status cell poisoned");
            state.value = next.clone();
            (state.listeners.clone(), state.warn.clone())
        };
        for (_, listener) in listeners {
            if catch_unwind(AssertUnwindSafe(|| listener(&next))).is_err() {
                warn("an onChange status observer failed", "observer panicked");
            }
        }
    }
}

/// Narrow identity facade for the actual Cordis fiber that owns a supervisor.
///
/// INTEGRATION POINT: when the native Cordis fiber/handle lands, use its stable
/// root-fiber identity here. `ctx.plugin()` handles must map to the owner fiber,
/// mirroring `connectionStatusIn(fiber.ctx.fiber)` in TypeScript. The registry
/// holds the cell strongly only while this identity object is alive.
#[derive(Clone)]
pub struct StatusFiber(Arc<()>);

impl StatusFiber {
    pub fn new() -> Self {
        Self(Arc::new(()))
    }

    fn key(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    fn weak(&self) -> Weak<()> {
        Arc::downgrade(&self.0)
    }
}

impl Default for StatusFiber {
    fn default() -> Self {
        Self::new()
    }
}

struct FiberEntry {
    fiber: Weak<()>,
    cell: McpStatusCell,
}

static CELLS: OnceLock<RwLock<HashMap<usize, FiberEntry>>> = OnceLock::new();

fn cells() -> &'static RwLock<HashMap<usize, FiberEntry>> {
    CELLS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn prune_dead_fibers(map: &mut HashMap<usize, FiberEntry>) {
    map.retain(|_, entry| entry.fiber.upgrade().is_some());
}

/// Create or reuse a Fiber's status cell without discarding prior cleanup results.
pub fn register_status_cell(
    fiber: &StatusFiber,
    warn: impl Fn(&str, &str) + Send + Sync + 'static,
) -> McpStatusCell {
    let mut map = cells().write().expect("status registry poisoned");
    prune_dead_fibers(&mut map);
    let key = fiber.key();
    if let Some(entry) = map.get(&key)
        && entry.fiber.upgrade().is_some()
    {
        entry.cell.set_warning_sink(warn);
        return entry.cell.clone();
    }
    let cell = McpStatusCell::new(warn);
    map.insert(
        key,
        FiberEntry {
            fiber: fiber.weak(),
            cell: cell.clone(),
        },
    );
    cell
}

/// Look up status through the owner fiber identity, or `None` before registration.
pub fn connection_status_in(fiber: &StatusFiber) -> Option<McpStatusCell> {
    let mut map = cells().write().expect("status registry poisoned");
    prune_dead_fibers(&mut map);
    let entry = map.get(&fiber.key())?;
    if entry.fiber.upgrade().is_none() {
        return None;
    }
    Some(entry.cell.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn publication_is_ordered_and_observer_removal_is_exact() {
        let cell = McpStatusCell::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let target = seen.clone();
        let dispose = cell.on_change(move |status| {
            target.lock().unwrap().push(match status {
                McpConnectionStatus::Connecting { .. } => "connecting",
                _ => "other",
            });
        });
        cell.update(McpConnectionStatus::Connecting { attempt: 1 });
        dispose();
        cell.update(McpConnectionStatus::Connected {
            tool_count: 2,
            connected_at: 3,
        });
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_panicking_observer_is_contained() {
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let warning_target = warnings.clone();
        let cell = McpStatusCell::new(move |message, detail| {
            warning_target
                .lock()
                .unwrap()
                .push((message.to_owned(), detail.to_owned()));
        });
        let _dispose = cell.on_change(|_| panic!("broken observer"));
        cell.update(McpConnectionStatus::Connecting { attempt: 1 });
        assert_eq!(warnings.lock().unwrap().len(), 1);
    }

    #[test]
    fn fiber_registration_reuses_and_detaches_without_losing_status() {
        let fiber = StatusFiber::new();
        let first = register_status_cell(&fiber, |_, _| {});
        first.update(McpConnectionStatus::Connecting { attempt: 4 });
        let second = register_status_cell(&fiber, |_, _| {});
        assert!(matches!(
            connection_status_in(&fiber).unwrap().current(),
            McpConnectionStatus::Connecting { attempt: 4 }
        ));
        second.detach();
    }
}
