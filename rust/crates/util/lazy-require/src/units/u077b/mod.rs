//! Successful-result lazy loading.
//!
//! Node's caller-relative `require` has no direct Rust equivalent. The native
//! migration keeps the package's behavioral contract as a synchronization
//! primitive: load at first use, cache successes, and retry after failures.
//! JavaScript plugin compatibility resolves actual CommonJS modules in the
//! webworker bridge rather than through this utility.

use std::sync::{Mutex, OnceLock};

/// A successful-result cache around a fallible zero-argument loader.
pub struct LazyRequire<T> {
    value: OnceLock<T>,
    error: Mutex<Option<String>>,
}

impl<T> Default for LazyRequire<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> LazyRequire<T> {
    /// Create an empty cache.
    pub fn new() -> Self {
        Self {
            value: OnceLock::new(),
            error: Mutex::new(None),
        }
    }

    /// Resolve the dependency on first successful use. A failed load is not
    /// cached, so a corrected installation can be retried.
    pub fn get_or_try_init<E>(&self, loader: impl FnOnce() -> Result<T, E>) -> Result<&T, E>
    where
        E: std::error::Error,
    {
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        match loader() {
            Ok(value) => {
                let _ = self.value.set(value);
                if let Ok(mut error) = self.error.lock() {
                    *error = None;
                }
                Ok(self.value.get().expect("value was initialized"))
            }
            Err(error) => {
                if let Ok(mut slot) = self.error.lock() {
                    *slot = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    /// Resolve with an infallible loader.
    pub fn get_or_init(&self, loader: impl FnOnce() -> T) -> &T {
        self.value.get_or_init(loader)
    }

    /// The most recent load failure, for diagnostics. Successful loads clear it.
    pub fn last_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|error| error.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::LazyRequire;
    use std::io;

    #[test]
    fn caches_only_successes() {
        let lazy = LazyRequire::new();
        let mut calls = 0;
        let first = lazy.get_or_try_init(|| {
            calls += 1;
            Err::<u32, _>(io::Error::new(io::ErrorKind::NotFound, "missing"))
        });
        assert!(first.is_err());
        let second = lazy.get_or_try_init(|| {
            calls += 1;
            Ok::<_, io::Error>(7)
        });
        assert_eq!(second.ok(), Some(&7));
        let third = lazy.get_or_try_init(|| {
            calls += 1;
            Ok::<_, io::Error>(8)
        });
        assert_eq!(third.ok(), Some(&7));
        assert_eq!(calls, 2);
    }
}
