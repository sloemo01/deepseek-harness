//! Migration unit `u021b`: subagent service definition, lifecycle dispatch,
//! and recursive child discovery.

pub mod lifecycle;
pub mod list_children;
pub mod runtime;

pub use lifecycle::*;
pub use list_children::*;
pub use runtime::*;
