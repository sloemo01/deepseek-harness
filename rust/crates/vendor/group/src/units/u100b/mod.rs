//! Rust port of `vendor/group` (`@deepseek-ai/cordis-plugin-group`).
//!
//! The source package is a thin re-export of the loader's `Group` plugin:
//!
//! ```ts
//! import { Group } from '@deepseek-ai/cordis-plugin-loader'
//! export default Group
//! ```
//!
//! `Group` is the plugin that mounts a nested loader entry group; its base
//! class `EntryGroup` is the runtime owner for a list of child loader
//! entries. This unit ports both from `vendor/loader/src/config/group.ts`:
//!
//! - [`EntryGroup::create`] validates options (rejecting with
//!   [`EntryValidationError`] and disposing any entry registered under the
//!   same id), generates tree-local ids, and activates entries through the
//!   [`EntryDriver`] seam.
//! - [`EntryGroup::update`] reconciles the group's `data` against a new
//!   config list with the exact keying, ordering, and truthiness semantics of
//!   the JavaScript object maps in the source.
//! - [`EntryGroup::remove`] unregisters entries before disposal so observers
//!   can distinguish removal from self-disposal, and reports the
//!   `loader/partial-dispose` observation through the group hook.
//! - [`Group`] is the mountable plugin: it registers its stop disposer
//!   before running the initial reconciliation, mirroring the source's
//!   `Service.init` generator ordering.
//!
//! Integration boundaries documented in the module docs of [`driver`]:
//! module resolution/fiber internals belong to the loader runtime and sit
//! behind the [`EntryDriver`] trait; the canonical Rust context has no event
//! bus yet, so `loader/partial-dispose` is reported through a hook and
//! `internal/update` is exposed as [`Group::update`] for integration wiring.

pub mod driver;
pub mod error;
pub mod group;
pub mod options;

pub use driver::{EntryDriver, EntryFiber, PluginResolver, RuntimeDriver, resolve_static_disabled};
pub use error::{
    EntryValidationError, SourceLocation, format_issue, format_issues, format_location,
};
pub use group::{ENTRY_TREE_SEP, Entry, EntryGroup, Group, PartialDispose, TreeState};
pub use options::{ReconEntry, ReconKey, ensure_id, generate_id, merge_options, sort_keys};

#[cfg(test)]
mod tests;
