//! Async-context registration hooks.
//!
//! The browser oracle monkey-patches promise/microtask/fetch registration points.
//! Rust cannot patch the language runtime; the native equivalent is an explicit
//! snapshot/run pair plus an idempotent installer used by the worker entry.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

/// Immutable async-context snapshot captured where a callback is registered.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AsyncContextSnapshot {
    values: Vec<(String, Value)>,
}

impl AsyncContextSnapshot {
    pub fn values(&self) -> &[(String, Value)] {
        &self.values
    }
}

thread_local! {
    static CURRENT: RefCell<Option<AsyncContextSnapshot>> = const { RefCell::new(None) };
}

/// Capture the current registration context.
pub fn capture_async_context() -> Option<AsyncContextSnapshot> {
    CURRENT.with(|current| current.borrow().clone())
}

/// Run one callback with a snapshot restored. The prior context is restored even
/// when the callback panics.
pub fn run_with_async_context<T>(
    snapshot: Option<AsyncContextSnapshot>,
    callback: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<AsyncContextSnapshot>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            CURRENT.with(|current| *current.borrow_mut() = previous);
        }
    }
    let previous = CURRENT.with(|current| current.replace(snapshot));
    let _restore = Restore(previous);
    callback()
}

/// Bind a closure to the context present now.
pub fn bind_async_context<F, T>(callback: F) -> impl FnOnce() -> T
where
    F: FnOnce() -> T,
{
    let snapshot = capture_async_context();
    move || run_with_async_context(snapshot, callback)
}

/// Replace the current context for synchronous setup code.
pub fn enter_async_context(snapshot: Option<AsyncContextSnapshot>) {
    CURRENT.with(|current| *current.borrow_mut() = snapshot);
}

/// Construct a snapshot from ordered key/value pairs.
pub fn async_context_snapshot(
    values: impl IntoIterator<Item = (String, Value)>,
) -> AsyncContextSnapshot {
    AsyncContextSnapshot {
        values: values.into_iter().collect(),
    }
}

fn installed() -> &'static AtomicBool {
    static INSTALLED: OnceLock<AtomicBool> = OnceLock::new();
    INSTALLED.get_or_init(|| AtomicBool::new(false))
}

/// Install registration hooks. Idempotent exactly as the oracle; native callers
/// use the explicit capture/bind/run operations because there is no browser
/// global object to patch.
pub fn install_async_context_hooks() {
    installed()
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .ok();
}

/// Whether installation has been requested in this process.
pub fn async_context_hooks_installed() -> bool {
    installed().load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn capture_and_restore_are_scoped() {
        assert!(capture_async_context().is_none());
        let snapshot = async_context_snapshot([("initiator".to_owned(), json!("a"))]);
        let inside = run_with_async_context(Some(snapshot.clone()), || capture_async_context());
        assert_eq!(inside, Some(snapshot));
        assert!(capture_async_context().is_none());
    }

    #[test]
    fn installer_is_idempotent() {
        install_async_context_hooks();
        install_async_context_hooks();
        assert!(async_context_hooks_installed());
    }
}
