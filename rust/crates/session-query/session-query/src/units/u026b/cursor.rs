//! Opaque cursor identity for session-search pagination.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Provider-owned opaque continuation token returned by session search.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionSearchCursor(pub String);

impl SessionSearchCursor {
    /// Brand an encoded provider cursor for the public search contract.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionSearchCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
