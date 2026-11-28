//! Rust implementation of `packages/context/session-reference` (unit `u035a`).
//!
//! The unit implements canonical session URIs and mention normalization,
//! current-surface projection, exact byte-bounded retention, tag-safe prompt
//! serialization, full-transcript spill outcomes, candidate discovery, and
//! immutable referenced-session message preparation. Cordis composition is
//! represented by narrow ports in `resolver` because those service lanes are
//! outside this unit's ownership boundary.

pub mod config;
mod fuzzysort;
pub mod projection;
pub mod resolver;
pub mod search;
pub mod serialization;
pub mod spill;
pub mod types;
mod unicode_normalization;
pub mod uri;

pub use config::*;
pub use projection::*;
pub use resolver::*;
pub use search::{SearchKeys, TextSearchIndex};
pub use serialization::*;
pub use spill::*;
pub use types::*;
pub use uri::*;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Compatibility record retained from the first migration scaffold. New code
/// should use [`SessionReferenceInput`], which is the source package's public type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReference {
    pub session_id: String,
}

/// Compatibility wrapper retained from the first migration scaffold. It is not
/// the canonical parser: use [`parse_session_reference_text`] for exact
/// `dsh-session:` URI and Markdown-mention behavior.
pub fn parse_session_references(text: &str) -> Vec<SessionReference> {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        if let Some(rest) = token.strip_prefix("@session:") {
            let id = rest.trim_end_matches(|c| matches!(c, ',' | '.' | ';' | ')' | ']'));
            if !id.is_empty() {
                out.push(SessionReference {
                    session_id: id.to_owned(),
                });
            }
        }
    }
    out
}

/// Compatibility formatter retained from the first migration scaffold.
pub fn format_session_reference_context(session_id: &str, title: &str, excerpt: &str) -> String {
    format!(
        "<referenced-session id=\"{session_id}\" title=\"{title}\">\n{excerpt}\n</referenced-session>"
    )
}

#[cfg(test)]
mod tests;
