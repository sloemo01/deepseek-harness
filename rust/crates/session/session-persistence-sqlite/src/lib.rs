//! Rust migration crate for `packages/session/session-persistence-sqlite`.
//!
//! Provides SQLite v1 Segment schema DDL/verification, logical header/event
//! codecs, UTF-8/Zstd frame codec, and routing marker codec outside `units`.

pub mod units;

pub mod codec;
pub mod frame;
pub mod routing;
pub mod schema;

pub use codec::{decode_event_json, decode_header_json, encode_event_json, encode_header_json};
pub use frame::{
    EncodedFrame, FRAME_CODEC_UTF8, FRAME_CODEC_ZSTD, FRAME_ZSTD_LEVEL, FrameCompression,
    ZstdFrameCodec, decode_frame, encode_frame,
};
pub use routing::{
    RoutingMarker, decode_routing_marker, encode_routing_marker, verify_routing_marker,
};
pub use schema::{
    BUSY_TIMEOUT_MS, COMMIT_GROUP_MAX_EVENTS, CREATE_ANCESTRY_SCHEMA_SQL, CREATE_SCHEMA_SQL,
    DEFAULT_FRAME_EVENTS, LIVE_WRITE_BATCH_MAX_DELAY_MS, LIVE_WRITE_BATCH_MAX_EVENTS,
    SQLITE_APPLICATION_ID, SQLITE_SCHEMA_VERSION, SQLITE_SESSION_FORMAT_VERSION,
    init_or_verify_schema,
};
