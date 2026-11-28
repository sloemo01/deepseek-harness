//! Install the inherited runtime resolution in one Harness-owned worker.

use super::resolver::{
    RuntimeInterception, inherited_worker_resolution, install_runtime_interception,
};

/// Install the resolution inherited through [`register_worker_resolution`].
///
/// Node's worker bootstrap is a module side effect. Rust workers call this
/// function during their own bootstrap; it returns the installed interception
/// when registration data was present, matching the conditional side effect.
///
/// [`register_worker_resolution`]: super::resolver::register_worker_resolution
pub fn install_inherited_worker_resolution() -> Option<RuntimeInterception> {
    inherited_worker_resolution().map(install_runtime_interception)
}
