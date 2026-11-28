//! Desktop packaging/build support: target paths, versions, release environment,
//! toolchain preflight, runtime patch staging, macOS signing/packaging, upload
//! evidence, and installed-update qualification guards.

mod build_paths;
mod build_version;
mod dev;
mod flock;
mod installed_application;
mod installed_update;
mod macos_runtime;
mod package_macos;
mod release_environment;
mod runtime_patches;
mod signature_cache;
mod toolchain;
mod upload_run;
mod version_discovery;

pub use build_paths::*;
pub use build_version::*;
pub use dev::*;
pub use flock::*;
pub use installed_application::*;
pub use installed_update::*;
pub use macos_runtime::*;
pub use package_macos::*;
pub use release_environment::*;
pub use runtime_patches::*;
pub use signature_cache::*;
pub use toolchain::*;
pub use upload_run::*;
pub use version_discovery::*;
