//! Migration unit `u002` for `packages/api/session-controller`.
//!
//! This module implements the Remote Session Controller behavior in native
//! Rust: wire contracts, activation/reuse routing, event history windows,
//! assistant-stream repair and compaction, projection baselines, listener
//! fan-out, state/list/search commands, cancellation, and catalog facades.

pub mod agent;
pub mod assistant_stream;
pub mod catalog;
pub mod commands;
pub mod composer;
pub mod composition;
pub mod control;
pub mod error;
pub mod event_window;
pub mod history;
pub mod history_controller;
pub mod lifecycle;
pub mod list;
pub mod listeners;
pub mod live;
pub mod locale;
pub mod projection_publication;
pub mod presets;
pub mod projection_store;
pub mod skill_catalog;
pub mod state;
pub mod transport;
pub mod wire;
