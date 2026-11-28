//! Migration unit `u032b`: incremental DeepSeek session-log upload contribution.
//!
//! Behavior port of `packages/session/session-log-deepseek` (oracle:
//! `src/index.ts`, `src/types.ts`). Implements the wire DTOs with exact member
//! order and JavaScript byte semantics, the byte-bounded longest-prefix upload
//! budget, the incremental acceptance watermark fold with malformed-record
//! rejections, caller-owned upload exclusions, and the once-per-event blocked
//! upload warning.

mod service;
mod types;
mod wire;

#[cfg(test)]
mod tests;

pub use service::{
    AcceptanceTracker, Config, DEFAULT_MAX_BYTES, EXTENSION_FIELD, ExclusionRegistration,
    PreparedSessionLogUpload, SessionLogDeepSeekError, SessionLogDeepSeekService,
    SessionLogUploadExclusion, VolatileBool,
};
pub use types::{
    ASSISTANT_MESSAGE_EVENT_TYPE, DELIVERY_ACCEPTED_EVENT_TYPE, DeepSeekSessionLogExtension,
    DeepSeekSessionLogWireEvent, DeepSeekSessionLogWireHeader, KNOWN_SESSION_EVENT_TYPES,
    SURFACE_EVENT_TYPES_WITH_SOURCES, SessionEventView, SessionHeaderView, SessionLogSource,
    SessionLogUploadRequest, SessionResolver, SurfaceOp, is_known_session_event_type,
};
pub use wire::{JsObject, js_json_stringify, json_bytes, wire_event, wire_header};
