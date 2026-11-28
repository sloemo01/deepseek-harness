//! Human-in-the-loop interaction projections and queue mutation semantics.
//!
//! This unit is the Chat-owned integration point for approval, question,
//! plan-review, queue-editing, steering, cancellation, and feedback controls.
//! Business state stays platform-neutral here; GPUI/render adapters are small
//! and explicit.

pub mod feedback;
pub mod interactions;
pub mod queue;
pub mod queue_controls;

pub use feedback::*;
pub use interactions::*;
pub use queue::*;
pub use queue_controls::*;
