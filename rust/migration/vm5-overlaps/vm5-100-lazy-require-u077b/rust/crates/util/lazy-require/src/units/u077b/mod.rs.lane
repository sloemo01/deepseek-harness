//! Caller-relative lazy loading.
//!
//! Node's CommonJS resolver has no direct native Rust equivalent. This port
//! keeps the package's externally visible state machine — bind the caller's
//! resolver eagerly, resolve the specifier on first use, cache only a
//! successful value, and retry after a failure — while the JavaScript
//! compatibility bridge supplies the actual caller-relative `require`
//! operation.

use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

fn lock_initialization(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    // A panicking loader must not poison later retries: the TypeScript helper
    // keeps no failure state and every later call may attempt the load again.
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Create a successful-result cache around a caller-relative `require`.
///
/// `create_require` is invoked immediately with `parent_url`, matching
/// `createRequire(parentURL)` in the TypeScript implementation. The returned
/// zero-argument loader does not invoke the require closure until its first
/// call. Require errors are returned unchanged and are not cached; after one
/// success every call returns the same shared value.
///
/// The generic `create_require` hook is the native boundary for the JS
/// compatibility bridge or a native owner. It owns CommonJS resolution and
/// module evaluation, neither of which exists in Rust's standard library.
pub fn create_lazy_require<T, E, Require, MakeRequire, MakeRequireError>(
    specifier: impl Into<String>,
    parent_url: impl AsRef<str>,
    create_require: MakeRequire,
) -> Result<impl Fn() -> Result<Arc<T>, E>, MakeRequireError>
where
    Require: Fn(&str) -> Result<T, E>,
    MakeRequire: FnOnce(&str) -> Result<Require, MakeRequireError>,
{
    let require = create_require(parent_url.as_ref())?;
    Ok(create_lazy_require_with_require(specifier, require))
}

/// Create the cached zero-argument loader from an already bound
/// caller-relative require closure.
///
/// This is the inner lazy-loading state machine of [`create_lazy_require`]:
/// `specifier` is passed to `require` on every unsuccessful attempt, only the
/// first successful value is retained, and all later calls share that value.
pub fn create_lazy_require_with_require<T, E, Require>(
    specifier: impl Into<String>,
    require: Require,
) -> impl Fn() -> Result<Arc<T>, E>
where
    Require: Fn(&str) -> Result<T, E>,
{
    let specifier = specifier.into();
    let value = OnceLock::<Arc<T>>::new();
    let initialization = Mutex::new(());
    move || {
        if let Some(value) = value.get() {
            return Ok(Arc::clone(value));
        }
        let _guard = lock_initialization(&initialization);
        if let Some(value) = value.get() {
            return Ok(Arc::clone(value));
        }
        let loaded = Arc::new(require(&specifier)?);
        let _ = value.set(loaded);
        Ok(Arc::clone(
            value.get().expect("lazy require value was initialized"),
        ))
    }
}

/// A successful-result cache around a fallible zero-argument loader.
///
/// This lower-level primitive is used by native owners that already have a
/// loader rather than a caller-relative require closure. A failed load is not
/// cached, so a corrected installation can be retried.
pub struct LazyRequire<T> {
    value: OnceLock<T>,
    initialization: Mutex<()>,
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
            initialization: Mutex::new(()),
            error: Mutex::new(None),
        }
    }

    /// Resolve the dependency on first successful use. A failed load is not
    /// cached, so a corrected installation can be retried.
    pub fn get_or_try_init<E>(&self, loader: impl FnOnce() -> Result<T, E>) -> Result<&T, E>
    where
        E: Display,
    {
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        let _guard = lock_initialization(&self.initialization);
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
        if let Some(value) = self.value.get() {
            return value;
        }
        let _guard = lock_initialization(&self.initialization);
        self.value.get_or_init(loader)
    }

    /// Whether one load has completed successfully.
    pub fn is_loaded(&self) -> bool {
        self.value.get().is_some()
    }

    /// The most recent load failure, for diagnostics. Successful loads clear it.
    pub fn last_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|error| error.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{LazyRequire, create_lazy_require};
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn caches_only_successes() {
        let lazy = LazyRequire::new();
        let mut calls = 0;
        let first = lazy.get_or_try_init(|| {
            calls += 1;
            Err::<u32, _>(io::Error::new(io::ErrorKind::NotFound, "missing"))
        });
        assert!(first.is_err());
        assert!(!lazy.is_loaded());
        let second = lazy.get_or_try_init(|| {
            calls += 1;
            Ok::<_, io::Error>(7)
        });
        assert_eq!(second.ok(), Some(&7));
        assert!(lazy.is_loaded());
        let third = lazy.get_or_try_init(|| {
            calls += 1;
            Ok::<_, io::Error>(8)
        });
        assert_eq!(third.ok(), Some(&7));
        assert_eq!(calls, 2);
    }

    #[test]
    fn binds_resolver_eagerly_and_module_lazily() {
        let create_calls = Arc::new(AtomicUsize::new(0));
        let require_calls = Arc::new(AtomicUsize::new(0));
        let require_calls_in_loader = Arc::clone(&require_calls);
        let load = create_lazy_require(
            "./fixtures/value.cjs",
            "file:///host/tests/index.spec.ts",
            |parent_url| {
                assert_eq!(parent_url, "file:///host/tests/index.spec.ts");
                create_calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, io::Error>(move |specifier: &str| {
                    assert_eq!(specifier, "./fixtures/value.cjs");
                    require_calls_in_loader.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, io::Error>(42_u32)
                })
            },
        )
        .expect("caller resolver binds");

        assert_eq!(create_calls.load(Ordering::SeqCst), 1);
        assert_eq!(require_calls.load(Ordering::SeqCst), 0);
        let first = load().expect("first require succeeds");
        assert_eq!(*first, 42);
        let second = load().expect("cached require succeeds");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(require_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn zero_argument_loader_does_not_cache_failure() {
        let require_calls = Arc::new(AtomicUsize::new(0));
        let require_calls_in_loader = Arc::clone(&require_calls);
        let load = create_lazy_require(
            "./fixtures/missing.cjs",
            "file:///host/tests/index.spec.ts",
            |_| {
                Ok::<_, io::Error>(move |specifier: &str| {
                    assert_eq!(specifier, "./fixtures/missing.cjs");
                    require_calls_in_loader.fetch_add(1, Ordering::SeqCst);
                    Err::<u32, _>(io::Error::new(
                        io::ErrorKind::NotFound,
                        "Cannot find module './fixtures/missing.cjs'",
                    ))
                })
            },
        )
        .expect("caller resolver binds");

        for expected_calls in 1..=2 {
            let error = load().expect_err("missing module failure is repeated");
            assert!(error.to_string().contains("missing.cjs"));
            assert_eq!(require_calls.load(Ordering::SeqCst), expected_calls);
        }
    }

    #[test]
    fn resolver_creation_failure_is_eager() {
        let result = create_lazy_require(
            "missing",
            "not-a-file-url",
            |_| -> Result<fn(&str) -> Result<u32, io::Error>, io::Error> {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid parent URL",
                ))
            },
        );
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("invalid caller URL fails immediately"),
        };
        assert!(error.to_string().contains("invalid parent URL"));
    }
}
