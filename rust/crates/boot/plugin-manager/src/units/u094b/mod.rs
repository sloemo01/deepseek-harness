//! Migration unit `u094b`: install-spec parsing, failure classification,
//! official install targets, and the native profile plugin manager.

pub mod install_failure;
pub mod install_spec;
pub mod manager;
pub mod official_install_target;

pub use crate::units::u094c::types;
pub use install_failure::{InstallFailureFacts, classify_install_failure};
pub use install_spec::{
    InvalidInstallSpecError, ParsedInstallSpec, dependency_spec, parse_install_spec,
    pinned_git_origin, strip_http_user_info,
};
pub use manager::*;
pub use official_install_target::{OfficialInstallTargetError, official_bundle_install_target};
