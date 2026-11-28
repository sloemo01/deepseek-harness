//! Desktop packaging support: upload planning, installed-update qualification,
//! notarization proxy recovery, Windows signing helpers, runtime smoke probes,
//! electron-builder statics, and the native welcome presentation contract.

mod electron_builder_config;
mod installed_update;
mod notarization_proxy;
mod smoke_runtime;
mod support;
mod upload_plan;
mod welcome;
mod windows_sign;

pub use electron_builder_config::*;
pub use installed_update::*;
pub use notarization_proxy::*;
pub use smoke_runtime::*;
pub use support::*;
pub use upload_plan::*;
pub use welcome::*;
pub use windows_sign::*;
