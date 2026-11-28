//! Native Rust migration of the Desktop publication pipeline (unit `u017a`).
//!
//! The module keeps the TypeScript publication boundary intact: validated routing and retained
//! release inventory feed reconciliation-based COS publication, rollout control, website upload,
//! and recoverable EdgeOne cache purge. Network clients are native Rust implementations; tests and
//! local integrations can substitute the documented factories/traits.

pub mod config;
pub mod cos;
pub mod env;
pub mod failure;
pub mod hash;
pub mod package_selection;
pub mod preflight;
pub mod publish;
pub mod publish_record;
pub mod publish_route;
pub mod purge;
pub mod release_store;
pub mod releases_root;
pub mod retained_resolution;
pub mod rollout;
pub mod rollout_ci;
pub mod teo;
pub mod types;
pub mod website_ci;
pub mod website_installer;
pub mod yaml_meta;

pub use config::*;
pub use cos::*;
pub use env::*;
pub use failure::*;
pub use package_selection::*;
pub use preflight::*;
pub use publish::*;
pub use publish_record::*;
pub use publish_route::*;
pub use purge::*;
pub use release_store::*;
pub use releases_root::*;
pub use retained_resolution::*;
pub use rollout::*;
pub use rollout_ci::*;
pub use teo::*;
pub use types::*;
pub use website_ci::*;
pub use website_installer::*;
