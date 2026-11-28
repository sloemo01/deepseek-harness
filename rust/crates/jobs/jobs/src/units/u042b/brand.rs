//! Job identities and compatibility constructors.
//!
//! Ported from `packages/jobs/jobs/src/brand.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::fmt;

/// Identifies one job across registry lifetimes.
///
/// The registry generates `<kind>-<short-uuid>`; access still requires owner
/// authorization. Like the TypeScript brand, construction performs no
/// validation and the wire representation is exactly the source string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct JobId(String);

impl JobId {
    /// Brand a raw job-id string without validation.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Borrow the raw job-id string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the brand and return the raw job-id string.
    pub fn into_inner(self) -> String {
        self.0
    }
}

/// Brand a string as a [`JobId`]; no validation is performed.
pub fn job_id(id: impl Into<String>) -> JobId {
    JobId::new(id)
}

impl From<String> for JobId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for JobId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl AsRef<str> for JobId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::borrow::Borrow<str> for JobId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
