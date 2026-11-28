//! Local filesystem `@file` resolver: resolves relative paths against workspace root,
//! enforces containment, slices optional 1-based line ranges, and bounds bytes.
//!
//! Ported from `packages/context/file-reference-local/src/index.ts`.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalFile {
    pub path: PathBuf,
    pub content: String,
    pub truncated: bool,
}

pub fn resolve_local_file_reference(
    root: &Path,
    rel_path: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    max_bytes: usize,
) -> Result<ResolvedLocalFile, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let target = fs::canonicalize(root.join(rel_path)).map_err(|e| e.to_string())?;
    if !target.starts_with(&canon_root) {
        return Err(format!(
            "file reference `{rel_path}` escapes workspace root"
        ));
    }
    let raw = fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let selected = if let Some(start) = start_line {
        let s = start.saturating_sub(1);
        let e = end_line.unwrap_or(usize::MAX);
        raw.lines()
            .enumerate()
            .filter(|(i, _)| *i >= s && *i < e)
            .map(|(_, l)| l)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        raw
    };
    let truncated = selected.len() > max_bytes;
    let content = if truncated {
        let mut end = max_bytes;
        while end > 0 && !selected.is_char_boundary(end) {
            end -= 1;
        }
        selected[..end].to_owned()
    } else {
        selected
    };
    Ok(ResolvedLocalFile {
        path: target,
        content,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sliced_file_and_blocks_escape() {
        let dir = std::env::temp_dir().join(format!(
            "dsh-file-ref-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "l1\nl2\nl3\nl4").unwrap();
        let res = resolve_local_file_reference(&dir, "a.txt", Some(2), Some(3), 1024).unwrap();
        assert_eq!(res.content, "l2\nl3");
        assert!(!res.truncated);
        assert!(resolve_local_file_reference(&dir, "/etc/hosts", None, None, 1024).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
