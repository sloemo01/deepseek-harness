//! Derived observable projections of `session-actions/derived.ts`.
//!
//! The TypeScript helper projects one observable into another, recomputing
//! only when the source snapshot changes identity, so consumers that select
//! from the projection (a Set lookup per row) never rebuild it per read.
//! Rust snapshots are owned values compared by the caller's identity rule;
//! the memoization keys on the source generation the integration store
//! publishes, keeping the same recompute-only-on-change guarantee.

use std::cell::RefCell;

/// Memoizing projection over a pull-based snapshot source.
///
/// `source` returns `(generation, snapshot)`: `generation` is any value that
/// changes identity exactly when the snapshot does (the TypeScript object
/// identity, or a store version counter). While the generation is unchanged
/// `get` returns the cached projection without recomputing it.
pub struct Derived<S, T> {
    seen: RefCell<Option<(u64, T)>>,
    source: Box<dyn Fn() -> (u64, S)>,
    project: Box<dyn Fn(&S) -> T>,
}

impl<S, T> Derived<S, T> {
    pub fn new(
        source: impl Fn() -> (u64, S) + 'static,
        project: impl Fn(&S) -> T + 'static,
    ) -> Self {
        Self {
            seen: RefCell::new(None),
            source: Box::new(source),
            project: Box::new(project),
        }
    }

    /// The projected snapshot, recomputed only when the source generation
    /// moved since the last read.
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        let (generation, snapshot) = (self.source)();
        {
            let seen = self.seen.borrow();
            if let Some((seen_generation, _)) = seen.as_ref() {
                if *seen_generation == generation {
                    return seen
                        .as_ref()
                        .map(|(_, value)| value.clone())
                        .expect("generation present implies value present");
                }
            }
        }
        let value = (self.project)(&snapshot);
        *self.seen.borrow_mut() = Some((generation, value.clone()));
        value
    }
}

/// Identity-based variant for already-in-memory snapshots: recompute only
/// when the snapshot itself differs. Used where the integration layer has no
/// generation counter but snapshots are cheap to compare.
pub fn derive_by_value<S: PartialEq, T: Clone>(
    snapshot: S,
    cache: &mut Option<(S, T)>,
    project: impl FnOnce(&S) -> T,
) -> T {
    if let Some((seen, value)) = cache.as_ref() {
        if *seen == snapshot {
            return value.clone();
        }
    }
    let value = project(&snapshot);
    *cache = Some((snapshot, value.clone()));
    value
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn projects_only_when_generation_moves() {
        let generation = std::rc::Rc::new(Cell::new(0u64));
        let calls = std::rc::Rc::new(Cell::new(0u32));
        let derived = {
            let generation = std::rc::Rc::clone(&generation);
            let calls = std::rc::Rc::clone(&calls);
            Derived::new(
                move || (generation.get(), generation.get() * 10),
                move |snapshot: &u64| {
                    calls.set(calls.get() + 1);
                    snapshot + 1
                },
            )
        };
        let generation = Rc::new(Cell::new(0u64));
        let calls = Rc::new(Cell::new(0u32));
        let source_generation = generation.clone();
        let project_calls = calls.clone();
        let derived = Derived::new(
            move || (source_generation.get(), source_generation.get() * 10),
            move |snapshot: &u64| {
                project_calls.set(project_calls.get() + 1);
                snapshot + 1
            },
        );
        assert_eq!(derived.get(), 1);
        assert_eq!(derived.get(), 1);
        assert_eq!(calls.get(), 1);
        generation.set(1);
        assert_eq!(derived.get(), 11);
        assert_eq!(calls.get(), 2);
        assert_eq!(derived.get(), 11);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn derive_by_value_memoizes() {
        let mut cache = None;
        let mut calls = 0u32;
        let first: String = derive_by_value(vec!["a".to_string()], &mut cache, |snapshot| {
            calls += 1;
            snapshot.join(",")
        });
        let second: String = derive_by_value(vec!["a".to_string()], &mut cache, |snapshot| {
            calls += 1;
            snapshot.join(",")
        });
        assert_eq!(first, "a");
        assert_eq!(second, "a");
        assert_eq!(calls, 1);
    }
}
