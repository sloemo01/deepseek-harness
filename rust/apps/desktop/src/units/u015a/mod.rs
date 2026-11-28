//! Migration unit `u015a`: desktop packaging script behavior.
//!
//! Ports of the packaging environment selection, packaging-run supervision, development
//! project mirroring, runtime preparation, package-set closure selection, installed-update
//! publication, installer test identity, upload argument validation, and macOS/Windows
//! signature verification logic from `apps/desktop/scripts/`.

pub mod development_project;
pub mod dotenv;
pub mod hash;
pub mod installed_update_publication;
pub mod package_environment;
pub mod packaging_run;
pub mod prepare_dsh;
pub mod prepare_package_set;
pub mod test_windows_installer;
pub mod types;
pub mod upload_target;
pub mod verify_macos_signature;
pub mod windows_runtime_signature;
