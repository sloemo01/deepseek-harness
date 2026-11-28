//! Rust migration crate for `packages/session/session-persistence-jsonl`.
//!
//! Provides UTF-16 path encoding, JSONL v4 header/event codecs, generation
//! discovery/selection, and incremental torn-tail scanning outside `units`.

pub mod units;

pub mod codec;
pub mod generation;
pub mod migration_generation;
pub mod paths;

pub use codec::{
    JsonlCompression, JsonlHeaderLine, SessionLogCheckpoint, SessionLogScan, SessionLogScanner,
    decode_event_line, decode_header_line, encode_event_line, encode_event_lines,
    encode_header_line, generation_log_filename, generation_log_path, log_path,
    parse_generation_log_filename, scan_log,
};
pub use generation::{JsonlPhysicalIdentity, discover_generations, select_generation};
pub use paths::{encode_segment, project_dir, project_key, session_dir};
