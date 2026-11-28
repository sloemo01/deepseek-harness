//! Unified-patch parsing and untracked-file diff construction for migration unit `u050a`.

use sha2::{Digest, Sha256};

use crate::units::u044::types::{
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

fn parse_quoted_at(text: &str) -> Option<(String, usize)> {
    if !text.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        if c == '"' {
            return Some((out, index + 1));
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some((_, escaped)) = chars.next() else {
            return None;
        };
        match escaped {
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\x0b'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            _ => return None,
        }
    }
    None
}

fn split_diff_paths(line: &str) -> (String, String) {
    // This is jsdiff's Git-header rule: quoted paths use C-style quoting, and
    // unquoted paths split at the middle occurrence of " b/" so spaces in a
    // path do not become field separators.
    let rest = line.strip_prefix("diff --git ").unwrap_or(line).trim();
    if rest.starts_with('"') {
        if let Some((old, used)) = parse_quoted_at(rest) {
            let tail = rest.get(used..).unwrap_or("").trim_start();
            let new = if tail.starts_with('"') {
                parse_quoted_at(tail).map(|(path, _)| path)
            } else {
                Some(tail.to_string())
            };
            if let Some(new) = new {
                return (old, new);
            }
        }
    } else if let Some(quote) = rest.find('"').filter(|index| *index > 0) {
        if let Some((new, _)) = parse_quoted_at(&rest[quote..]) {
            return (rest[..quote].trim_end().to_string(), new);
        }
    } else if rest.starts_with("a/") {
        let splits: Vec<usize> = rest.match_indices(" b/").map(|(index, _)| index).collect();
        if !splits.is_empty() {
            let split = splits[splits.len() / 2];
            return (rest[..split].to_string(), rest[split + 1..].to_string());
        }
    }
    (String::new(), String::new())
}

fn file_header_path(line: &str, marker: &str) -> Option<String> {
    let rest = line.strip_prefix(marker)?;
    let first = rest.trim().split('\t').next().unwrap_or("").trim();
    if first.is_empty() {
        return None;
    }
    if first.starts_with('"') {
        parse_quoted_at(first).map(|(path, _)| path)
    } else {
        Some(first.replace("\\\\", "\\"))
    }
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
    let mut old_start = number(1)?;
    let old_lines = number(2).or(Some(1))?;
    let mut new_start = number(3)?;
    let new_lines = number(4).or(Some(1))?;
    // Unified diff numbers an empty range one line before the position it
    // describes; jsdiff exposes the position the range comes before.
    if old_lines == 0 {
        old_start += 1;
    }
    if new_lines == 0 {
        new_start += 1;
    }
    Some((old_start, old_lines, new_start, new_lines))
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

fn finish_section(section: Section, include_blob_names: bool) -> Option<ParsedDiffFile> {
    let before = strip_prefix_path(&section.old_name, "a/").filter(|path| !path.is_empty());
    let after = strip_prefix_path(&section.new_name, "b/").filter(|path| !path.is_empty());
    let path = after.clone().or(before.clone())?;
    let status = if section.new_file || before.is_none() {
        ForgeDiffStatus::Added
    } else if section.deleted || after.is_none() {
        ForgeDiffStatus::Deleted
    } else if section.renamed {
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
    let blobs = if include_blob_names {
        section
            .header
            .lines()
            .find_map(|line| {
                line.strip_prefix("index ")
                    .and_then(|rest| rest.split_whitespace().next())
            })
            .unwrap_or("")
    } else {
        ""
    };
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
    let mut sections: Vec<Section> = Vec::new();
    let mut section: Option<Section> = None;
    let mut current_hunk: Option<ForgeDiffHunk> = None;
    let mut in_hunks = false;

    fn end_hunk(section: &mut Section, hunk: &mut Option<ForgeDiffHunk>) {
        if let Some(h) = hunk.take() {
            section.hunks.push(h)
        }
    }

    fn hunk_complete(hunk: &ForgeDiffHunk) -> bool {
        let mut added = 0u32;
        let mut removed = 0u32;
        for line in &hunk.lines {
            match line.chars().next() {
                Some('+') => added += 1,
                Some('-') => removed += 1,
                Some(' ') => {
                    added += 1;
                    removed += 1;
                }
                _ => {}
            }
        }
        added >= hunk.new_lines && removed >= hunk.old_lines
    }

    for line in patch.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if in_hunks && current_hunk.as_ref().is_some_and(hunk_complete) && !line.starts_with('\\') {
            if let Some(current) = section.as_mut() {
                end_hunk(current, &mut current_hunk);
            }
            in_hunks = false;
        }
        if line.starts_with("diff --git ") {
            if let Some(mut old) = section.take() {
                end_hunk(&mut old, &mut current_hunk);
                sections.push(old)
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
        if section.is_none() && line.starts_with("--- ") {
            section = Some(Section::default());
        } else if section.is_some()
            && !in_hunks
            && line.starts_with("--- ")
            && section
                .as_ref()
                .is_some_and(|current| current.new_name.len() > 0 && !current.hunks.is_empty())
        {
            let mut old = section.take().expect("checked");
            end_hunk(&mut old, &mut current_hunk);
            sections.push(old);
            section = Some(Section::default());
        }
        let Some(current) = section.as_mut() else {
            continue;
        };
        if !in_hunks && line.starts_with("--- ") {
            if let Some(path) = file_header_path(line, "---") {
                current.old_name = path;
            }
            current.header.push_str(line);
            current.header.push('\n');
            continue;
        }
        if !in_hunks && line.starts_with("+++ ") {
            if let Some(path) = file_header_path(line, "+++") {
                current.new_name = path;
            }
            current.header.push_str(line);
            current.header.push('\n');
            continue;
        }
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
        sections.push(old)
    }
    let git_headers = patch
        .lines()
        .filter(|line| line.starts_with("diff --git "))
        .count();
    // The TypeScript digest uses blob names only when every parsed section is
    // backed by a Git section header; a leading plain-unified section makes
    // those identities unavailable to binary sections.
    let include_blob_names = git_headers == sections.len();
    sections
        .into_iter()
        .filter_map(|section| finish_section(section, include_blob_names))
        .collect()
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
    fn oracle_plain_patch_and_empty_range_positions() {
        let files = parse_diff("--- old\n+++ new\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "new");
        assert_eq!(files[0].status, ForgeDiffStatus::Modified);

        let added = parse_diff(
            "diff --git a/nonl.txt b/nonl.txt\nnew file mode 100644\n--- /dev/null\n+++ b/nonl.txt\n@@ -0,0 +1 @@\n+no newline\n\\ No newline at end of file\n",
        );
        assert_eq!(added[0].hunks[0].old_start, 1);
        assert_eq!(added[0].hunks[0].old_lines, 0);

        let deleted = parse_diff(
            "diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-q\n-z\n",
        );
        assert_eq!(deleted[0].hunks[0].new_start, 1);
        assert_eq!(deleted[0].hunks[0].new_lines, 0);
    }

    #[test]
    fn oracle_git_paths_binary_modes_and_leader_digest_rules() {
        let patch = [
            "diff --git \"a/quo\\\"te.txt\" \"b/quo\\\"te.txt\"",
            "index bca70f3..9e1ab28 100644",
            "--- \"a/quo\\\"te.txt\"",
            "+++ \"b/quo\\\"te.txt\"",
            "@@ -1 +1,2 @@",
            " q",
            "+z",
            "diff --git a/with space.txt b/with space.txt",
            "index de98044..7be73ce 100644",
            "--- a/with space.txt\t",
            "+++ b/with space.txt\t",
            "@@ -1 +1 @@",
            "-x",
            "+y",
            "",
        ]
        .join("\n");
        let files = parse_diff(&patch);
        assert_eq!(files[0].path, "quo\"te.txt");
        assert_eq!(files[1].path, "with space.txt");

        let mode_only = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
        assert_ne!(
            parse_diff(mode_only)[0].digest,
            parse_diff(&mode_only.replace("100755", "100700"))[0].digest
        );

        let binary = "diff --git a/x.png b/x.png\nindex 1111111..2222222 100644\nBinary files a/x.png and b/x.png differ\n";
        assert_ne!(
            parse_diff(binary)[0].digest,
            parse_diff(&binary.replace("2222222", "3333333"))[0].digest
        );
        let with_leader = format!("--- a/y\n+++ b/y\n@@ -1 +1 @@\n-a\n+b\n{binary}");
        assert_eq!(
            parse_diff(&with_leader)[1].digest,
            parse_diff(&with_leader.replace("2222222", "3333333"))[1].digest
        );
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
