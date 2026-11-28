//! Migration unit `u084a`: pi-ai provider metadata, auth-plane adapters,
//! route-catalog materialization, and adapter orchestration.

pub mod adapter;
pub mod auth;
pub mod catalog;
pub mod compose;
pub mod gen_provider_data;
pub mod legacy;
pub mod model;

pub use adapter::*;
pub use auth::*;
pub use catalog::*;
pub use compose::*;
pub use gen_provider_data::*;
pub use legacy::*;
pub use model::*;
