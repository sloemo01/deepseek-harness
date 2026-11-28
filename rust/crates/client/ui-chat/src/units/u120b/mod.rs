//! `u120b` — exact context expansion and message-item presentation.
//!
//! `context` owns form selection, malformed durable-source fallback, UTF-16 display
//! bounds, and semantic body trees. `message` owns row preparation, retry/failure copy,
//! and pending-echo conversion. `view` is the isolated GPUI adapter; cross-lane slot and
//! row occupants enter through narrow documented renderer facades.

pub mod context;
pub mod message;
pub mod view;

pub use context::*;
pub use message::*;
pub use view::*;
