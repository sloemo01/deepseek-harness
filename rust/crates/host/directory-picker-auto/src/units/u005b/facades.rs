//! Narrow integration facades for contracts owned by other migration units.
//!
//! Each trait here is the narrowest local seam this unit needs; the
//! integration pass binds them to the real implementations. See `README.md` in
//! this unit directory for the precise mapping.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_prelude::anyhow;

/// A boxed future with a typed output, used by the object-safe facades.
pub type BoxedResultFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'static>>;
/// A boxed future with no output, used for teardown joins.
pub type BoxedVoidFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// One Loader entry's live fiber, narrowed to the two joins this unit performs.
///
/// INTEGRATION POINT (`cordis` Loader): the integration pass implements this
/// facade over the real entry fiber. The contract mirrors the vendored fiber:
///
/// - `await_load` settles once the fiber's plugin effect finished loading, and
///   yields `Err` when the load failed — the oracle's `entry.fiber.await()`.
/// - `dispose` initiates the fiber's teardown and settles when it quiesced —
///   the oracle's `entry.fiber.dispose()`. Rust futures are lazy, so the
///   implementation must begin teardown eagerly (at `dispose` call time or on
///   first poll before any external synchronization) for the oracle's
///   dispose-then-remove ordering to hold.
pub trait EntryFiber: Send + Sync {
    /// Settles when the fiber's plugin finished loading; error when it failed.
    fn await_load(&self) -> BoxedResultFuture<()>;
    /// Dispose the fiber; settles when its teardown quiesced.
    fn dispose(&self) -> BoxedVoidFuture;
}

/// The Loader narrowed to the root-tree operations the adaptive chooser
/// performs: create an entry by package specifier, inspect its fiber, and
/// remove it.
///
/// INTEGRATION POINT (`cordis-plugin-loader`): the integration pass implements
/// this facade over the real Loader service. The contract mirrors the oracle's
/// reads:
///
/// - `create` mounts `{ name }` into the in-memory root tree and resolves the
///   new entry's id once the module import and fiber spawn settled — the
///   oracle's `ctx.loader.create({ name })`. The root tree is in-memory, so
///   the mounted rows can never persist back into a config file.
/// - `contains` is whether the entry id is still present in the store — tree
///   teardown (`group.stop`) can have removed it already.
/// - `fiber` is the entry's live fiber, or `None` when the entry is absent or
///   carries none (a load that never spawned).
/// - `remove` deletes the entry from the tree — the oracle's
///   `ctx.loader.remove(id)`.
pub trait DirectoryPickerLoader: Send + Sync {
    /// Mount one package specifier as a root-tree entry; resolves its entry id.
    fn create(&self, name: &str) -> BoxedResultFuture<String>;
    /// Whether the entry id is still present in the store.
    fn contains(&self, id: &str) -> bool;
    /// The entry's live fiber, or `None` when absent or fiberless.
    fn fiber(&self, id: &str) -> Option<Arc<dyn EntryFiber>>;
    /// Remove the entry from the tree.
    fn remove(&self, id: &str);
}
