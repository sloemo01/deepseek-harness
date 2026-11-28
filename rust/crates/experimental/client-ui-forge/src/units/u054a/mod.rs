//! Migration unit `u054a`: the forge panel Host Remote service
//! (`packages/experimental/client-ui-forge/src/index.ts`).
//!
//! `ForgePanelController` serves the panel: it inspects each followed Session's
//! checkout, recognizes the code host, polls bound change requests, drives the
//! worktree lifecycle, and answers the review page's reads and actions. This
//! unit carries the controller's decision logic — validation, error mapping,
//! binding resolution, cache key formats, review-revision tracking, and worktree
//! gates — with exact wire-visible codes and messages; the asynchronous host,
//! streaming, and process execution bind through the runtime that embeds it.

pub mod controller;
pub mod errors;
pub mod validation;
