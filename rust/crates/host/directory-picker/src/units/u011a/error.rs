//! Typed failure vocabulary of the browse primitives.

use serde::{Deserialize, Serialize};

/// Closed failure vocabulary of the browse primitives.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum DirectoryPickerErrorCode {
    #[serde(rename = "directory-unreadable")]
    DirectoryUnreadable,
    #[serde(rename = "directory-exists")]
    DirectoryExists,
    #[serde(rename = "directory-create-failed")]
    DirectoryCreateFailed,
}

impl DirectoryPickerErrorCode {
    /// Exact wire/code string used by the TypeScript seam.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectoryUnreadable => "directory-unreadable",
            Self::DirectoryExists => "directory-exists",
            Self::DirectoryCreateFailed => "directory-create-failed",
        }
    }
}

impl std::fmt::Display for DirectoryPickerErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed failure thrown by browse primitives so consumers can map business
/// codes without string matching.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectoryPickerError {
    /// Closed business code of the failure.
    pub code: DirectoryPickerErrorCode,
    /// Absolute path the failure is about.
    pub path: String,
    /// Operator-facing description.
    pub message: String,
}

impl DirectoryPickerError {
    pub const NAME: &'static str = "DirectoryPickerError";

    pub fn new(
        code: DirectoryPickerErrorCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
        }
    }

    /// JavaScript `Error.name` equivalent carried by the oracle implementation.
    pub fn name(&self) -> &'static str {
        Self::NAME
    }
}

impl std::fmt::Display for DirectoryPickerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DirectoryPickerError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_the_business_code_and_subject_path() {
        let failure = DirectoryPickerError::new(
            DirectoryPickerErrorCode::DirectoryExists,
            "/home/u/x",
            "/home/u/x already exists",
        );

        assert_eq!(failure.name(), "DirectoryPickerError");
        assert_eq!(failure.code.as_str(), "directory-exists");
        assert_eq!(failure.path, "/home/u/x");
        assert!(failure.message.contains("already exists"));
    }
}
