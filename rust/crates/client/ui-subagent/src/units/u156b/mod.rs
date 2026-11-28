//! Migration unit `u156b`: sidebar-chat resource addresses and lifecycle,
//! Session drop-target measurement/tracking, native GPUI drop/chat presentation,
//! locale access, and the Session-scoped subagents-section fold store.

pub mod conversation;
pub mod geometry;
pub mod locales;
pub mod registration;
pub mod resource;
pub mod store;
pub mod view;
pub mod wire;

pub use conversation::*;
pub use geometry::*;
pub use locales::*;
pub use registration::*;
pub use resource::*;
pub use store::*;
pub use view::*;
pub use wire::*;
