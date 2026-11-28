//! Capture readable, path-stable workspace state for recorded-session tests.
//!
//! Exact port of `packages/test-support/session-snapshot/src/workspace.ts`.

use std::fs;
use std::path::{Path, PathBuf};

/// Marker that lets Git retain an expected empty directory without becoming expected workspace state.
pub const EMPTY_WORKSPACE_MARKER: &str = ".empty";

/// One captured workspace entry: the stable complete file, link, and
/// empty-directory state below one workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceSnapshotEntry {
    /// One UTF-8 file in a captured workspace.
    Text {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact UTF-8 contents.
        content: String,
    },
    /// One non-text file in a captured workspace.
    Binary {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact bytes encoded for deterministic diffs.
        base64: String,
    },
    /// One symbolic link in a captured workspace.
    Symlink {
        /// Cwd-relative POSIX path.
        path: String,
        /// Exact link text without resolving the target.
        target: String,
    },
    /// One empty directory in a captured workspace.
    EmptyDirectory {
        /// Cwd-relative POSIX path.
        path: String,
    },
}

impl WorkspaceSnapshotEntry {
    /// The cwd-relative POSIX path of this entry.
    pub fn path(&self) -> &str {
        match self {
            WorkspaceSnapshotEntry::Text { path, .. } => path,
            WorkspaceSnapshotEntry::Binary { path, .. } => path,
            WorkspaceSnapshotEntry::Symlink { path, .. } => path,
            WorkspaceSnapshotEntry::EmptyDirectory { path } => path,
        }
    }
}

/// Options for excluding harness-owned root entries from a runtime workspace.
#[derive(Debug, Clone, Default)]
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

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// RFC 4648 base64 with padding, the encoding Node's `Buffer.toString('base64')` produces.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64_ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(BASE64_ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(BASE64_ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_ALPHABET[triple as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn visit(
    directory: &Path,
    segments: &[String],
    ignored_root_entries: &[String],
    captured: &mut Vec<WorkspaceSnapshotEntry>,
) {
    let mut entries: Vec<(Vec<u8>, fs::DirEntry)> = fs::read_dir(directory)
        .unwrap_or_else(|error| {
            panic!(
                "cannot read workspace directory {}: {error}",
                directory.display()
            )
        })
        .map(|entry| entry.expect("workspace directory entry"))
        .map(|entry| (entry.file_name().as_encoded_bytes().to_vec(), entry))
        .collect();
    entries.retain(|(_, entry)| {
        !segments.is_empty()
            || !ignored_root_entries
                .iter()
                .any(|ignored| entry.file_name() == ignored.as_str())
    });
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    for (_, entry) in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let mut child_segments = segments.to_vec();
        child_segments.push(name.clone());
        let path = child_segments.join("/");
        let absolute = entry.path();
        let file_type = entry.file_type().expect("workspace entry file type");
        if file_type.is_dir() {
            let mut children = Vec::new();
            visit(
                &absolute,
                &child_segments,
                ignored_root_entries,
                &mut children,
            );
            if children.is_empty() {
                captured.push(WorkspaceSnapshotEntry::EmptyDirectory { path });
            } else {
                captured.extend(children);
            }
        } else if file_type.is_file() {
            let bytes = fs::read(&absolute).unwrap_or_else(|error| {
                panic!("cannot read workspace file {}: {error}", absolute.display())
            });
            match text_content(&bytes) {
                Some(content) => captured.push(WorkspaceSnapshotEntry::Text { path, content }),
                None => captured.push(WorkspaceSnapshotEntry::Binary {
                    path,
                    base64: base64_encode(&bytes),
                }),
            }
        } else {
            let target = fs::read_link(&absolute).unwrap_or_else(|error| {
                panic!("cannot read workspace link {}: {error}", absolute.display())
            });
            captured.push(WorkspaceSnapshotEntry::Symlink {
                path,
                target: target.to_string_lossy().into_owned(),
            });
        }
    }
}

/// Capture one workspace without resolving links or depending on host path
/// separators. Returns stable entries sorted by relative path.
pub fn capture_workspace_snapshot(
    root: &Path,
    options: &CaptureWorkspaceSnapshotOptions,
) -> Vec<WorkspaceSnapshotEntry> {
    let mut captured = Vec::new();
    visit(root, &[], &options.ignored_root_entries, &mut captured);
    captured
}

/// Capture a committed `workspace.expected/` tree, interpreting nested
/// `.empty` files as empty directories.
pub fn capture_expected_workspace_snapshot(root: &Path) -> Vec<WorkspaceSnapshotEntry> {
    let options = CaptureWorkspaceSnapshotOptions {
        ignored_root_entries: vec![EMPTY_WORKSPACE_MARKER.to_string()],
    };
    capture_workspace_snapshot(root, &options)
        .into_iter()
        .map(|entry| {
            let suffix = format!("/{EMPTY_WORKSPACE_MARKER}");
            if entry.path().ends_with(&suffix) {
                let trimmed = entry.path()[..entry.path().len() - suffix.len()].to_string();
                WorkspaceSnapshotEntry::EmptyDirectory { path: trimmed }
            } else {
                entry
            }
        })
        .collect()
}

#[allow(dead_code)]
fn unused(_: PathBuf) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dsh-ws-snap-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    #[test]
    fn captures_text_binary_and_empty_directories_sorted() {
        let root = temp_root();
        fs::create_dir_all(root.join("sub/empty-inner")).expect("mkdirs");
        fs::write(root.join("a.txt"), "hello\n").expect("write");
        fs::write(root.join("b.bin"), [0u8, 159, 146, 150]).expect("write bin");
        fs::write(root.join("sub/z.md"), "# hi").expect("write nested");
        let entries =
            capture_workspace_snapshot(&root, &CaptureWorkspaceSnapshotOptions::default());
        assert_eq!(
            entries,
            vec![
                WorkspaceSnapshotEntry::Text {
                    path: "a.txt".into(),
                    content: "hello\n".into()
                },
                WorkspaceSnapshotEntry::Binary {
                    path: "b.bin".into(),
                    base64: base64_encode(&[0, 159, 146, 150])
                },
                WorkspaceSnapshotEntry::EmptyDirectory {
                    path: "sub/empty-inner".into()
                },
                WorkspaceSnapshotEntry::Text {
                    path: "sub/z.md".into(),
                    content: "# hi".into()
                },
            ]
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn non_utf8_without_nul_is_binary() {
        let root = temp_root();
        fs::write(root.join("latin1"), [0xe9u8]).expect("write");
        let entries =
            capture_workspace_snapshot(&root, &CaptureWorkspaceSnapshotOptions::default());
        assert!(matches!(entries[0], WorkspaceSnapshotEntry::Binary { .. }));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ignored_root_entries_are_omitted() {
        let root = temp_root();
        fs::create_dir_all(root.join(".spill")).expect("mkdir");
        fs::write(root.join(".spill/x"), "noise").expect("write");
        fs::write(root.join("keep"), "yes").expect("write");
        let entries = capture_workspace_snapshot(
            &root,
            &CaptureWorkspaceSnapshotOptions {
                ignored_root_entries: vec![".spill".into()],
            },
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path(), "keep");
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_capture_target_text_without_resolving() {
        let root = temp_root();
        std::os::unix::fs::symlink("missing-target", root.join("link")).expect("symlink");
        let entries =
            capture_workspace_snapshot(&root, &CaptureWorkspaceSnapshotOptions::default());
        assert_eq!(
            entries,
            vec![WorkspaceSnapshotEntry::Symlink {
                path: "link".into(),
                target: "missing-target".into()
            }]
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn expected_snapshot_maps_empty_markers_to_directories() {
        let root = temp_root();
        fs::create_dir_all(root.join("empty-dir")).expect("mkdir");
        fs::write(root.join("empty-dir/.empty"), "").expect("marker");
        fs::write(root.join("file.txt"), "x").expect("write");
        let entries = capture_expected_workspace_snapshot(&root);
        assert_eq!(
            entries,
            vec![
                WorkspaceSnapshotEntry::EmptyDirectory {
                    path: "empty-dir".into()
                },
                WorkspaceSnapshotEntry::Text {
                    path: "file.txt".into(),
                    content: "x".into()
                },
            ]
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn base64_matches_node_encoding() {
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(b"he"), "aGU=");
        assert_eq!(base64_encode(b"h"), "aA==");
        assert_eq!(base64_encode(&[]), "");
    }
}
