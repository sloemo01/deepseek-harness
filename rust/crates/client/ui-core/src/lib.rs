//! Platform-neutral client UI state and view models.
//!
//! This crate is the shared core consumed by native GPUI adapters and browser
//! renderers. It deliberately has no GPUI, Leptos, DOM, browser, Tokio,
//! host-service, or persistence dependencies: adapters own pixels, input
//! events, networking, and side effects while this crate owns deterministic
//! state transitions, parsed document structure, and projection semantics.

pub mod chat;
pub mod composer;
pub mod conversation;
pub mod layout;
pub mod locale;
pub mod markdown;
pub mod scroll;
pub mod shortcuts;
pub mod theme;
pub mod trajectory;
pub mod workspace;
