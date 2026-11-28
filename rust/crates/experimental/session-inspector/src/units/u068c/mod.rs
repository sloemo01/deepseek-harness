//! Migration unit `u068c`.
//!
//! Chat-node and session-log coordination for the native Session Inspector:
//! exact target ranking, hit/match semantics, grouped Chat table projection,
//! object references, stream hierarchy, picking and reveal state machines.
//! Browser DOM access is replaced by the narrow native scene/conversation
//! facades documented in `scene.rs` and `chat_types.rs`.

pub mod chat_model;
pub mod chat_types;
pub mod objects;
pub mod observable;
pub mod picker;
pub mod reveal;
pub mod reveal_target;
pub mod scene;
pub mod session_log;

pub use chat_model::*;
pub use chat_types::*;
pub use objects::*;
pub use observable::*;
pub use picker::*;
pub use reveal::*;
pub use reveal_target::*;
pub use scene::*;
pub use session_log::*;
