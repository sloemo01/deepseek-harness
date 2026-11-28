//! Markdown fence/delegate support, TeX layout, CJK emphasis logic, viewport
//! highlighting state, and settings-form chrome migrated from `ui-primitives` part 4.
//!
//! DOM-specific browser seams (selection serialization and IntersectionObserver)
//! are represented as explicit narrow facades; the behavior that is platform-neutral
//! is implemented and tested here.

pub mod markdown;
pub mod settings_form;

pub use markdown::*;
pub use settings_form::*;
