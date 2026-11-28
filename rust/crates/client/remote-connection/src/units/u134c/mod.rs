//! Client-side Remote connection controllers, pairing reconciliation, locales, and overlays.
//!
//! Business state is platform-neutral. GPUI is isolated to the small overlay
//! presentation adapters in [`overlay`]; generated-remote transport and resource
//! registry integration use the narrow facade traits in [`remote`].

pub mod approval;
pub mod composition;
pub mod connection_controller;
pub mod locales;
pub mod login_link;
pub mod overlay;
pub mod pairing_resource;
pub mod presentation;
pub mod remote;
pub mod styles;
pub mod types;

pub use approval::*;
pub use composition::*;
pub use connection_controller::*;
pub use locales::*;
pub use login_link::*;
pub use overlay::*;
pub use pairing_resource::*;
pub use presentation::*;
pub use remote::*;
pub use styles::*;
pub use types::*;
