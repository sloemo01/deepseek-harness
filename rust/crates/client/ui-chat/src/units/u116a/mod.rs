//! `u116a` — durable Chat settings, transcript-view ownership, presentation policy,
//! and the public Chat client type surface.
//!
//! The value enums and parsing rules are shared with the already landed native
//! transcript implementation in `u115a`; this unit owns their live settings and
//! observable-policy composition contract. Keeping the values shared avoids two
//! native representations of the same Host settings document.

pub mod chat_settings;
pub mod client_index;
pub mod presentation_policy;
pub mod transcript_view;

pub use chat_settings::*;
pub use client_index::*;
pub use presentation_policy::*;
pub use transcript_view::*;
