//! Native GPUI composer input adapter.

#[path = "composer_view.rs"]
mod view;

pub use dsh_client_ui_core::composer::draft_state::{Draft, EnterAction, EnterGesture, Motion};
pub use view::{ComposerInput, ComposerInputEvent};
