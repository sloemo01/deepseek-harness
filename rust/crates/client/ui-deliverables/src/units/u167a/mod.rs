//! Native Rust implementation of the deliverables migration unit `u167a`.
//!
//! Cross-lane framework seams (HTTP transport, conversation registration,
//! sidebar tabs, and syntax highlighting) are represented as narrow traits or
//! closure types in this module until the owning crates land; the wire formats,
//! projection rules, state transitions, localization, geometry, colors, and
//! interaction behavior are implemented locally.

pub mod cards;
pub mod diff;
pub mod foundation;
pub mod host;
pub mod locales;
pub mod present_row;
pub mod registration;
pub mod review;
pub mod turn;
pub mod wire;

pub use cards::*;
pub use diff::*;
pub use host::*;
pub use locales::*;
pub use present_row::*;
pub use registration::*;
pub use review::*;
pub use turn::*;
pub use wire::*;
