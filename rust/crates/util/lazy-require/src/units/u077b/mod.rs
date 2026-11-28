//! Caller-relative lazy loading facade for host dependencies.
//!
//! Native Rust does not use Node's CommonJS resolver. The migration preserves
//! the package's important runtime contract — resolve on first use, cache only
//! success, retry after failure — behind a loader closure supplied by the JS
//! compatibility bridge or native owner.

use std::cell::RefCell;
use std::rc::Rc;

/// Successful-result cache around a caller-owned dependency load. A failed
/// load is not cached, so a corrected installation can be retried.
pub struct LazyRequire<T, E, F> {
    loader: F,
    state: RefCell<Option<Rc<T>>>,
    _error: std::marker::PhantomData<E>,
}

impl<T, E, F> LazyRequire<T, E, F>
where
    F: Fn() -> Result<T, E>,
{
    /// Create a lazy loader around `loader`.
    pub fn new(loader: F) -> Self {
        Self {
            loader,
            state: RefCell::new(None),
            _error: std::marker::PhantomData,
        }
    }

    /// Resolve the dependency on first successful use.
    pub fn get(&self) -> Result<Rc<T>, E> {
        if let Some(value) = self.state.borrow().as_ref() {
            return Ok(Rc::clone(value));
        }
        let value = Rc::new((self.loader)()?);
        *self.state.borrow_mut() = Some(Rc::clone(&value));
        Ok(value)
    }

    /// Whether a value has successfully loaded.
    pub fn is_loaded(&self) -> bool {
        self.state.borrow().is_some()
    }
}

/// Create a successful-result cache around a caller-owned loader.
pub fn create_lazy_require<T, E, F>(loader: F) -> LazyRequire<T, E, F>
where
    F: Fn() -> Result<T, E>,
{
    LazyRequire::new(loader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn caches_success_but_retries_failure() {
        let calls = Cell::new(0);
        let lazy = create_lazy_require(|| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err("missing")
            } else {
                Ok(calls.get())
            }
        });
        assert!(lazy.get().is_err());
        assert_eq!(*lazy.get().unwrap(), 2);
        assert_eq!(*lazy.get().unwrap(), 2);
        assert_eq!(calls.get(), 2);
    }
}
