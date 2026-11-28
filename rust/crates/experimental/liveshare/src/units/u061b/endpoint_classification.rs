//! Client-face proof facade for endpoint classification.
//!
//! Rust's crate graph cannot reproduce TypeScript's generated `RemoteEndpoint` key union inside
//! this lane without depending on unrelated in-progress client Remote crates. The narrow facade is
//! therefore a total classifier: unknown generated endpoints conservatively classify `owner-only`,
//! matching the host's refusal-by-default behavior. Integration lanes that assemble the complete
//! generated endpoint inventory can compare every key through [`viewer_endpoint_class`].
pub use crate::units::u049d::{ViewerEndpointClass, viewer_endpoint_class};
