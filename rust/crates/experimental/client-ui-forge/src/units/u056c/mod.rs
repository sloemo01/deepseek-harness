//! Migration unit `u056c`: the forge review page — its store, stream
//! sources, notice store, review draft queue, mount-time decisions, localized
//! copy, and the native GPUI detail, status, chat, and page views —
//! transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page` and
//! `packages/experimental/client-ui-forge/src/client/{review-queue,source}.ts`.
//!
//! Platform-neutral behavior (state machines, persistence, folding, copy)
//! lives in plain Rust modules; GPUI-specific rendering is isolated in the
//! view structs so a future browser UI can reuse the logic.

pub mod copy;
pub mod forge;
pub mod review_chat;
pub mod review_detail;
pub mod review_mount;
pub mod review_page;
pub mod review_queue;
pub mod review_status;
pub mod source;
pub mod types;
