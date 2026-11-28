//! Migration unit `u005b` for `packages/host/directory-picker-auto`.
//!
//! Implements the adaptive directory-picker composition: the boot-time backend
//! resolution (`native` vs `browse`) as a pure function of sampled host facts,
//! the PATH probe for the Linux chooser binaries, the SSH launch detection,
//! and the Loader composition that mounts the resolved backend/surface pair
//! with the oracle's ordering, failure-cleanup, and disposal-join semantics —
//! behind narrow facades for the Loader, launch-environment, webserver, and
//! connection units. See `README.md` in this directory for the integration
//! points.

pub mod compose;
pub mod facades;
pub mod probe;
pub mod resolve;

pub use compose::{
    MountedInteraction, NAME, apply, backend_package, sample_host_facts, surface_package,
};
pub use facades::{BoxedResultFuture, BoxedVoidFuture, DirectoryPickerLoader, EntryFiber};
pub use probe::{LINUX_CHOOSER_BINARIES, can_execute, has_linux_chooser_binary, path_delimiter};
pub use resolve::{
    DirectoryPickerBackendKind, DirectoryPickerEnv, DirectoryPickerHostFacts, HostPlatform,
    is_loopback_host, launched_through_ssh, resolve_directory_picker_backend,
};
