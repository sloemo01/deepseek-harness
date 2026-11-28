//! Unified-patch parsing and untracked-file diff construction.

use sha2::{Digest, Sha256};

use super::types::{
    ForgeChangedFile, ForgeDiffFile, ForgeDiffHunk, ForgeDiffStatus, ForgeFileLayer,
};

/// A changed file before review-layer classification.
pub type ParsedDiffFile = ForgeDiffFile;

const NULL_PATH: &str = "/dev/null";
const BINARY_PROBE_BYTES: usize = 8000;

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn change_digest(
    path: &str,
    previous_path: Option<&str>,
    status: ForgeDiffStatus,
    hunks: &[ForgeDiffHunk],
    content: &str,
    modes: &str,
) -> String {
    let status = match status {
        ForgeDiffStatus::Added => "added",
        ForgeDiffStatus::Deleted => "deleted",
        ForgeDiffStatus::Modified => "modified",
        ForgeDiffStatus::Renamed => "renamed",
    };
    // Preserve the exact JSON array shape of the TypeScript digest input.
    let value = serde_json::json!([path, previous_path, status, hunks, content, modes]);
    sha256_hex(
        serde_json::to_string(&value)
            .expect("digest input serializes")
            .as_bytes(),
    )[..32]
        .to_string()
}

fn strip_prefix_path(name: &str, prefix: &str) -> Option<String> {
    if name == NULL_PATH {
        return None;
    }
    Some(name.strip_prefix(prefix).unwrap_or(name).to_string())
}

fn unquote_path(value: &str) -> String {
    let value = value.trim();
    if !(value.starts_with('"') && value.ends_with('"') && value.len() >= 2) {
        return value.to_string();
    }
    let mut out = String::new();
    let mut chars = value[1..value.len() - 1].chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some(other) => {
                out.push('\\');
                out.push(other)
            }
            None => out.push('\\'),
        }
    }
    out
}

fn split_diff_paths(line: &str) -> (String, String) {
    // Git paths are unquoted in the panel's own diffs (`core.quotePath=false`); quoted paths are accepted for host patches.
    let rest = line.strip_prefix("diff --git ").unwrap_or(line).trim();
    if let Some(rest) = rest.strip_prefix("\"a/") {
        let mut escaped = false;
        let mut end = None;
        for (i, c) in rest.char_indices() {
            if c == '"' && !escaped {
                end = Some(i);
                break;
            }
            escaped = c == '\\' && !escaped;
            if c != '\\' {
                escaped = false
            }
        }
        if let Some(end) = end {
            let old = unquote_path(&rest[..=end]);
            let new = rest[end + 1..].trim();
            return (old, unquote_path(new));
        }
    }
    let mut fields = rest.split_whitespace();
    let old = fields.next().unwrap_or("").to_string();
    let new = fields.next().unwrap_or("").to_string();
    (old, new)
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let re = regex::Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
        .expect("hunk header regex");
    let captures = re.captures(line)?;
    let number = |index: usize| {
        captures
            .get(index)
            .and_then(|m| m.as_str().parse::<u32>().ok())
    };
    Some((
        number(1)?,
        number(2).or(Some(1))?,
        number(3)?,
        number(4).or(Some(1))?,
    ))
}

#[derive(Default)]
struct Section {
    header: String,
    old_name: String,
    new_name: String,
    old_mode: Option<String>,
    new_mode: Option<String>,
    new_file: bool,
    deleted: bool,
    renamed: bool,
    binary: bool,
    hunks: Vec<ForgeDiffHunk>,
}

fn finish_section(section: Section) -> Option<ParsedDiffFile> {
    let before = strip_prefix_path(&section.old_name, "a/");
    let after = strip_prefix_path(&section.new_name, "b/");
    let path = after.clone().or(before.clone())?;
    let status = if section.new_file || before.is_none() {
        ForgeDiffStatus::Added
    } else if section.deleted || after.is_none() {
        ForgeDiffStatus::Deleted
    } else if section.renamed || before.as_ref() != after.as_ref() {
        ForgeDiffStatus::Renamed
    } else {
        ForgeDiffStatus::Modified
    };
    let mut additions = 0;
    let mut deletions = 0;
    for hunk in &section.hunks {
        for line in &hunk.lines {
            if line.starts_with('+') {
                additions += 1
            } else if line.starts_with('-') {
                deletions += 1
            }
        }
    }
    let blobs = section
        .header
        .lines()
        .find_map(|line| {
            line.strip_prefix("index ")
                .and_then(|rest| rest.split_whitespace().next())
        })
        .unwrap_or("");
    let modes = format!(
        "{}..{}",
        section.old_mode.unwrap_or_default(),
        section.new_mode.unwrap_or_default()
    );
    let previous_path = (status == ForgeDiffStatus::Renamed)
        .then_some(before)
        .flatten();
    let digest = change_digest(
        &path,
        previous_path.as_deref(),
        status,
        &section.hunks,
        blobs,
        &modes,
    );
    Some(ParsedDiffFile {
        path: path.clone(),
        previous_path: previous_path.clone(),
        status,
        binary: section.binary,
        oversized: false,
        untracked: false,
        additions,
        deletions,
        hunks: section.hunks,
        layer: ForgeFileLayer::Implementation,
        digest,
    })
}

/// Parse a Git-style unified patch into panel files, in patch order.
pub fn parse_diff(patch: &str) -> Vec<ParsedDiffFile> {
    let mut files = Vec::new();
    let mut section: Option<Section> = None;
    let mut current_hunk: Option<ForgeDiffHunk> = None;
    let mut in_hunks = false;

    fn end_hunk(section: &mut Section, hunk: &mut Option<ForgeDiffHunk>) {
        if let Some(h) = hunk.take() {
            section.hunks.push(h)
        }
    }

    for line in patch.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with("diff --git ") {
            if let Some(mut old) = section.take() {
                end_hunk(&mut old, &mut current_hunk);
                if let Some(file) = finish_section(old) {
                    files.push(file)
                }
            }
            let (old_name, new_name) = split_diff_paths(line);
            section = Some(Section {
                header: format!("{line}\n"),
                old_name,
                new_name,
                ..Section::default()
            });
            in_hunks = false;
            continue;
        }
        let Some(current) = section.as_mut() else {
            continue;
        };
        if let Some((old_start, old_lines, new_start, new_lines)) = parse_hunk_header(line) {
            end_hunk(current, &mut current_hunk);
            current_hunk = Some(ForgeDiffHunk {
                old_start,
                old_lines,
                new_start,
                new_lines,
                lines: Vec::new(),
            });
            in_hunks = true;
            continue;
        }
        if in_hunks {
            if let Some(hunk) = current_hunk.as_mut() {
                if line.starts_with('+')
                    || line.starts_with('-')
                    || line.starts_with(' ')
                    || line.starts_with('\\')
                    || line.is_empty()
                {
                    hunk.lines.push(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line.to_string()
                    });
                    continue;
                }
            }
            end_hunk(current, &mut current_hunk);
            in_hunks = false;
        }
        current.header.push_str(line);
        current.header.push('\n');
        if let Some(rest) = line.strip_prefix("old mode ") {
            current.old_mode = Some(rest.trim().to_string())
        } else if let Some(rest) = line.strip_prefix("new mode ") {
            current.new_mode = Some(rest.trim().to_string())
        } else if line.starts_with("new file mode ") {
            current.new_file = true
        } else if line.starts_with("deleted file mode ") {
            current.deleted = true
        } else if line.starts_with("rename from ") || line.starts_with("rename to ") {
            current.renamed = true
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            current.binary = true
        }
    }
    if let Some(mut old) = section.take() {
        end_hunk(&mut old, &mut current_hunk);
        if let Some(file) = finish_section(old) {
            files.push(file)
        }
    }
    files
}

/// Decode content as text by Git's NUL probe plus strict UTF-8.
pub fn decode_text(content: &[u8]) -> Option<String> {
    if content.iter().take(BINARY_PROBE_BYTES).any(|b| *b == 0) {
        return None;
    }
    String::from_utf8(content.to_vec()).ok()
}

fn added_file(
    path: &str,
    hunks: Vec<ForgeDiffHunk>,
    binary: bool,
    oversized: bool,
    content: &str,
) -> ParsedDiffFile {
    ParsedDiffFile {
        path: path.to_string(),
        previous_path: None,
        status: ForgeDiffStatus::Added,
        binary,
        oversized,
        untracked: true,
        additions: hunks.first().map_or(0, |h| u64::from(h.new_lines)),
        deletions: 0,
        digest: change_digest(path, None, ForgeDiffStatus::Added, &hunks, content, ""),
        hunks,
        layer: ForgeFileLayer::Implementation,
    }
}

/// Describe an untracked file as added in full.
pub fn untracked_file(path: &str, content: &[u8]) -> ParsedDiffFile {
    let Some(text) = decode_text(content) else {
        return added_file(path, Vec::new(), true, false, &sha256_hex(content));
    };
    if text.is_empty() {
        return added_file(path, Vec::new(), false, false, "");
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    let ended = lines.last() == Some(&"");
    if ended {
        lines.pop();
    }
    let hunk_lines: Vec<String> = lines
        .iter()
        .map(|line| format!("+{line}"))
        .chain((!ended).then(|| "\\ No newline at end of file".to_string()))
        .collect();
    added_file(
        path,
        vec![ForgeDiffHunk {
            old_start: 1,
            old_lines: 0,
            new_start: 1,
            new_lines: lines.len() as u32,
            lines: hunk_lines,
        }],
        false,
        false,
        "",
    )
}

/// Describe an untracked file whose content was not read because it exceeds the diff cap.
pub fn oversized_untracked_file(path: &str) -> ParsedDiffFile {
    added_file(path, Vec::new(), false, true, "oversized")
}

/// Parse `git diff --numstat -z` output.
pub fn parse_numstat(output: &str) -> Vec<ForgeChangedFile> {
    let fields: Vec<&str> = output.split('\0').collect();
    let mut files = Vec::new();
    let mut skip = 0usize;
    for (index, record) in fields.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if record.is_empty() {
            continue;
        }
        let mut parts = record.splitn(3, '\t');
        let added = parts.next().unwrap_or("");
        let deleted = parts.next().unwrap_or("");
        let mut path = parts.next().unwrap_or("").to_string();
        if path.is_empty() {
            let Some(renamed) = fields.get(index + 2) else {
                break;
            };
            path = (*renamed).to_string();
            skip = 2;
        }
        let binary = added == "-";
        files.push(ForgeChangedFile {
            path,
            additions: if binary {
                0
            } else {
                added.parse().unwrap_or(0)
            },
            deletions: if binary {
                0
            } else {
                deleted.parse().unwrap_or(0)
            },
            binary,
        });
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_unified_patch() {
        let patch = "diff --git a/src/x.rs b/src/x.rs\nindex abc..def 100644\n--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1,2 +1,3 @@\n old\n-new\n+newer\n+tail\n";
        let files = parse_diff(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/x.rs");
        assert_eq!(files[0].additions, 2);
        assert_eq!(files[0].deletions, 1);
        assert_eq!(files[0].hunks[0].lines.len(), 4);
    }

    #[test]
    fn untracked_text_and_numstat() {
        let file = untracked_file("x", b"a\nb");
        assert_eq!(file.additions, 2);
        assert!(file.hunks[0].lines.iter().any(|l| l.starts_with("\\")));
        let rows = parse_numstat("1\t2\tx\0-\t-\t\0old\0new\0");
        assert_eq!(rows.len(), 2);
        assert!(rows[1].binary);
        assert_eq!(rows[1].path, "new");
    }
}
