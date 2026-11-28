//! Workspace state capture for recorded-session tests.
//!
//! Ported from `packages/test-support/session-snapshot/src/workspace.ts`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dsh_prelude::anyhow::{Context as _, Result};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::fs;

/// Marker that lets Git retain an expected empty directory without becoming expected workspace state.
pub const EMPTY_WORKSPACE_MARKER: &str = ".empty";

/// Stable complete file, link, and empty-directory state below one workspace root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum WorkspaceSnapshotEntry {
    /// One UTF-8 file in a captured workspace.
    #[serde(rename = "text")]
    Text {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact UTF-8 contents.
        content: String,
    },
    /// One non-text file in a captured workspace.
    #[serde(rename = "binary")]
    Binary {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact bytes encoded for deterministic diffs.
        base64: String,
    },
    /// One symbolic link in a captured workspace.
    #[serde(rename = "symlink")]
    Symlink {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact link text without resolving the target.
        target: String,
    },
    /// One empty directory in a captured workspace.
    #[serde(rename = "empty-directory")]
    EmptyDirectory {
        /// Cwd-relative POSIX path.
        path: String,
    },
}

impl WorkspaceSnapshotEntry {
    /// Return the cwd-relative POSIX path for ordering and diagnostics.
    pub fn path(&self) -> &str {
        match self {
            Self::Text { path, .. }
            | Self::Binary { path, .. }
            | Self::Symlink { path, .. }
            | Self::EmptyDirectory { path } => path,
        }
    }
}

/// Options for excluding harness-owned root entries from a runtime workspace.
#[derive(Clone, Debug, Default)]
pub struct CaptureWorkspaceSnapshotOptions {
    /// Exact immediate children of the workspace root to omit.
    pub ignored_root_entries: Vec<String>,
}

fn text_content(bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}

fn byte_name(name: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        name.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().as_bytes().to_vec()
    }
}

fn visit<'a>(
    directory: &'a Path,
    segments: &'a [String],
    ignored_root_entries: &'a HashSet<&'a str>,
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<Vec<WorkspaceSnapshotEntry>>> + Send + 'a>,
> {
    Box::pin(async move {
        let mut read = fs::read_dir(directory).await.with_context(|| {
            format!("failed to read workspace directory {}", directory.display())
        })?;
        let mut entries = Vec::new();
        while let Some(entry) = read.next_entry().await? {
            let name = entry.file_name();
            let name_text = name.to_string_lossy().into_owned();
            if segments.is_empty() && ignored_root_entries.contains(name_text.as_str()) {
                continue;
            }
            entries.push((entry, name_text));
        }
        entries.sort_by(|left, right| {
            byte_name(&left.0.file_name()).cmp(&byte_name(&right.0.file_name()))
        });

        let mut captured = Vec::new();
        for (entry, name) in entries {
            let mut child_segments = segments.to_vec();
            child_segments.push(name);
            let path = child_segments.join("/");
            let absolute: PathBuf = entry.path();
            let file_type = entry.file_type().await?;
            if file_type.is_dir() {
                let children = visit(&absolute, &child_segments, ignored_root_entries).await?;
                if children.is_empty() {
                    captured.push(WorkspaceSnapshotEntry::EmptyDirectory { path });
                } else {
                    captured.extend(children);
                }
            } else if file_type.is_file() {
                let bytes = fs::read(&absolute).await.with_context(|| {
                    format!("failed to read workspace file {}", absolute.display())
                })?;
                if let Some(content) = text_content(&bytes) {
                    captured.push(WorkspaceSnapshotEntry::Text { path, content });
                } else {
                    captured.push(WorkspaceSnapshotEntry::Binary {
                        path,
                        base64: BASE64.encode(bytes),
                    });
                }
            } else {
                let target = fs::read_link(&absolute).await.with_context(|| {
                    format!("failed to read workspace link {}", absolute.display())
                })?;
                captured.push(WorkspaceSnapshotEntry::Symlink {
                    path,
                    target: target.to_string_lossy().into_owned(),
                });
            }
        }
        Ok(captured)
    })
}

/// Capture one workspace without resolving links or depending on host path separators.
///
/// Entries are sorted byte-wise by their relative path, matching Node's Buffer comparison.
pub async fn capture_workspace_snapshot(
    root: impl AsRef<Path>,
    options: CaptureWorkspaceSnapshotOptions,
) -> Result<Vec<WorkspaceSnapshotEntry>> {
    let ignored = options
        .ignored_root_entries
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    visit(root.as_ref(), &[], &ignored).await
}

/// Capture a committed `workspace.expected/` tree, interpreting nested `.empty` files as empty directories.
pub async fn capture_expected_workspace_snapshot(
    root: impl AsRef<Path>,
) -> Result<Vec<WorkspaceSnapshotEntry>> {
    let entries = capture_workspace_snapshot(
        root,
        CaptureWorkspaceSnapshotOptions {
            ignored_root_entries: vec![EMPTY_WORKSPACE_MARKER.to_string()],
        },
    )
    .await?;
    Ok(entries
        .into_iter()
        .map(|entry| {
            let path = entry.path().to_string();
            let suffix = format!("/{EMPTY_WORKSPACE_MARKER}");
            if path.ends_with(&suffix) {
                WorkspaceSnapshotEntry::EmptyDirectory {
                    path: path[..path.len() - suffix.len()].to_string(),
                }
            } else {
                entry
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_text_binary_links_and_empty_directories_in_order() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let root = tempfile::tempdir().unwrap();
                fs::write(root.path().join("a.txt"), "hello\n")
                    .await
                    .unwrap();
                fs::write(root.path().join("b.bin"), [0xff, 0x01])
                    .await
                    .unwrap();
                fs::create_dir(root.path().join("empty")).await.unwrap();
                #[cfg(unix)]
                std::os::unix::fs::symlink("a.txt", root.path().join("link")).unwrap();

                let entries = capture_workspace_snapshot(
                    root.path(),
                    CaptureWorkspaceSnapshotOptions::default(),
                )
                .await
                .unwrap();
                assert!(entries.contains(&WorkspaceSnapshotEntry::Text {
                    path: "a.txt".into(),
                    content: "hello\n".into(),
                }));
                assert!(entries.contains(&WorkspaceSnapshotEntry::Binary {
                    path: "b.bin".into(),
                    base64: "/wE=".into(),
                }));
                assert!(entries.contains(&WorkspaceSnapshotEntry::EmptyDirectory {
                    path: "empty".into(),
                }));
                #[cfg(unix)]
                assert!(entries.contains(&WorkspaceSnapshotEntry::Symlink {
                    path: "link".into(),
                    target: "a.txt".into(),
                }));
            });
    }

    #[test]
    fn nested_empty_marker_projects_an_empty_directory() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let root = tempfile::tempdir().unwrap();
                fs::create_dir(root.path().join("locked")).await.unwrap();
                fs::write(root.path().join("locked").join(EMPTY_WORKSPACE_MARKER), "")
                    .await
                    .unwrap();
                assert_eq!(
                    capture_expected_workspace_snapshot(root.path())
                        .await
                        .unwrap(),
                    vec![WorkspaceSnapshotEntry::EmptyDirectory {
                        path: "locked".into()
                    }],
                );
            });
    }
}
