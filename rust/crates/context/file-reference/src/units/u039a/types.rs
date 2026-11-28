//! Public file-reference discovery and mention-token records.
//!
//! Rust port of `packages/context/file-reference/src/types.ts`.

/// Active `@` token ending at the editor cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAtToken {
    /// Complete token replaced when the user accepts a completion.
    pub prefix: String,
    /// Path query after `@` or `@"`.
    pub query: String,
    /// Whether the user opened a quoted path.
    pub quoted: bool,
}

/// Whether a candidate is a file or directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileReferenceKind {
    File,
    Directory,
}

/// One path-only completion candidate inside the target session cwd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReferenceCandidate {
    /// User-facing path accepted by normal prompts and filesystem tools.
    pub path: String,
    /// Directories keep completion open; files finish the mention.
    pub kind: FileReferenceKind,
}
