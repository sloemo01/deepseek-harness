//! Migration unit `u020c`: JSONL persistence operating-runtime primitives.
//!
//! This unit owns the Rust ports of:
//!
//! - `lease.ts` — cross-process write ownership;
//! - `win32.ts` — Windows durable namespace and named semaphore primitives;
//! - `zstd.ts` plus both decoder implementation files — concatenated-frame
//!   scanning, checksummed compression, validation, lifecycle, and torn-prefix recovery;
//! - `migration-verifier.ts` / `worker.ts` — bounded isolated current-generation verification;
//! - `storage.ts` — mutation-serialized handles, live write-behind buffering,
//!   and backend writer/pending-session bookkeeping.
//!
//! The tiny `testing/generation.ts` shim intentionally has no local duplicate:
//! it delegates to `createJsonlGenerationRuntime` in `generation.ts`, which is
//! owned by unit `u020a` and is not yet present as a runtime API in this crate.

pub mod cancellation;
pub mod lease;
pub mod migration_verifier;
mod sha256;
pub mod storage;
pub mod win32;
pub mod zstd;

pub use cancellation::CancellationToken;
pub use lease::{LEASE_FILENAME, SessionWriteLease, is_lock_contention};
pub use migration_verifier::{
    JsonlExpectedPrefix, JsonlVerifiedGeneration, MAX_CONCURRENT_VERIFIERS,
    MigrationVerificationError, VerificationRequest, VerificationResponse,
    VerifiedPhysicalIdentity, decode_current_generation, parse_verification_request,
    verify_current_generation, verify_current_generation_in_worker, verify_worker_request,
};
pub use storage::{
    CloseCompletion, JsonlBackendTracker, JsonlHandleStorage, JsonlOperationOptions,
    JsonlSessionHandle, LIVE_WRITE_BATCH_MAX_DELAY_MS, PendingSession, StorageHandleState,
};
pub use win32::{
    Win32ErrnoException, acquire_lock_handle_win32, ensure_durable_directory_win32, errno_code,
    publish_new_file_win32, release_lock_handle_win32, to_namespaced_path, win32_error,
};
pub use zstd::{
    NodePrivateZstdFrameDecoder, PublicZstdFrameDecoder, SelectedZstdFrameDecoder, ZstdError,
    ZstdFrameDecoder, ZstdFrameRange, ZstdFrameScan, compress_zstd_frame, compress_zstd_frame_sync,
    create_zstd_frame_decoder, decompress_zstd_frame, decompress_zstd_frame_sync,
    decompress_zstd_prefix, scan_zstd_frames,
};
