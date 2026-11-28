//! Host-side Computer Use backend: wire protocol validation and response decoding,
//! the agent-scoped native JSONL client, observation filtering, native admission
//! schema derivation, system-input approval, and tool-registration contracts.
//!
//! Cross-lane facades documented in place:
//! - `native_client::NativeChannel` — platform subprocess channel (cua-macos/cua-windows lanes).
//! - `native_observation::NativeWindowCache` — per-Agent coordinate/screenshot cache.
//! - `system_input::SystemInputAnswerer` — user-questions service.

pub mod error;
pub mod native_client;
pub mod native_observation;
pub mod native_schema;
pub mod protocol;
pub mod system_input;
pub mod tool_registration;

pub use error::{
    AggregateFailure, ConnectionCause, NativeError, OperationFailure, combine_failures,
    connection_failure,
};
pub use native_client::{NativeChannel, NativeClient, NativeClientConfig};
pub use native_observation::{NativeWindowCache, ObservedWindows, observe_native_windows};
pub use native_schema::{NativeProtocol, native_protocol};
pub use system_input::{SystemInputAnswerer, SystemInputControl, SystemInputResolution};
pub use tool_registration::{
    CuaScreenshotTarget, ImageAttachmentDimensions, ImageRequestTarget, fixed_screenshot_target,
};
