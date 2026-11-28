//! Migration unit `u110a`: native glob/grep search tool behavior.
//!
//! The TypeScript product runs the packaged ripgrep binary with a plain argv
//! vector. The native implementation preserves that process contract, using
//! `DSH_RG_PATH` when supplied and otherwise the `rg` executable resolved by
//! the host platform. All parsing, retention, sampling, display relativization,
//! and model-facing recovery wording are implemented here rather than through
//! a shell or JavaScript bridge.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const GLOB_MAX_RESULTS: usize = 100;
pub const GREP_MAX_MATCHES: usize = 250;
pub const GREP_MAX_LINE_BYTES: usize = 2_000;
pub const RAW_OUTPUT_MAX_BYTES: usize = 20_000_000;
pub const SEARCH_TIMEOUT_MS: u64 = 30_000;
pub const SEARCH_STDERR_MAX_BYTES: usize = 64 * 1024;
pub const SEARCH_GRACE_MS: u64 = 3_000;
pub const SEARCH_META_MAX_BYTES: usize = 65_536;
pub const GLOB_VCS_EXCLUDES: [&str; 6] = [".git", ".svn", ".hg", ".bzr", ".jj", ".sl"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError(pub Vec<String>);
impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}
impl std::error::Error for ToolArgsError {}
fn args_error(message: impl Into<String>) -> ToolArgsError {
    ToolArgsError(vec![message.into()])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchError {
    pub code: &'static str,
    pub message: String,
}
impl SearchError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for SearchError {}
pub type SearchResult<T> = Result<T, SearchError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchCaps {
    pub sample_over_cap_glob_results: bool,
    pub glob_max_results: usize,
    pub grep_max_matches: usize,
    pub grep_max_line_bytes: usize,
    pub meta_max_bytes: usize,
    pub raw_output_max_bytes: usize,
    pub grace_ms: u64,
    pub stderr_max_bytes: usize,
    pub timeout_ms: u64,
}
impl Default for SearchCaps {
    fn default() -> Self {
        Self {
            sample_over_cap_glob_results: true,
            glob_max_results: GLOB_MAX_RESULTS,
            grep_max_matches: GREP_MAX_MATCHES,
            grep_max_line_bytes: GREP_MAX_LINE_BYTES,
            meta_max_bytes: SEARCH_META_MAX_BYTES,
            raw_output_max_bytes: RAW_OUTPUT_MAX_BYTES,
            grace_ms: SEARCH_GRACE_MS,
            stderr_max_bytes: SEARCH_STDERR_MAX_BYTES,
            timeout_ms: SEARCH_TIMEOUT_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobInput {
    pub pattern: String,
    pub path: Option<String>,
}

pub fn parse_glob_args(pattern: &str, path: Option<&str>) -> Result<GlobInput, ToolArgsError> {
    if pattern.trim().is_empty() {
        return Err(args_error("pattern must be a non-empty string"));
    }
    if path.is_some_and(|path| path.trim().is_empty()) {
        return Err(args_error("path must be a non-empty string when given"));
    }
    Ok(GlobInput {
        pattern: pattern.into(),
        path: path.map(str::to_owned),
    })
}

/// Build the exact fixed `rg --files` argv. Model-controlled values are argv
/// elements, never shell text; the search root follows `--`.
pub fn build_glob_command(input: &GlobInput) -> Vec<String> {
    let directories: Vec<&str> = input
        .pattern
        .split('/')
        .collect::<Vec<_>>()
        .split_at(input.pattern.split('/').count().saturating_sub(1))
        .0
        .to_vec();
    let mut pruning = Vec::new();
    if input.path.is_none()
        && !directories.is_empty()
        && directories.iter().all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | ' ' | '.' | '-'))
                && *part != "."
                && *part != ".."
                && !GLOB_VCS_EXCLUDES.contains(part)
        })
    {
        let mut unique = Vec::new();
        for part in &directories {
            if !unique.contains(part) {
                unique.push(*part);
            }
        }
        let directory_glob = format!("--glob={{{}}}/", unique.join(","));
        if directory_glob.len() + "--glob=!**".len() + 2 <= 8 * 1024 {
            pruning.push("--glob=!**".into());
            pruning.push(directory_glob);
        }
    }
    let mut parts = vec!["--files".into()];
    parts.extend(pruning);
    parts.push(format!("--glob={}", input.pattern));
    parts.extend([
        "--sort=modified".into(),
        "--no-ignore".into(),
        "--hidden".into(),
    ]);
    for name in GLOB_VCS_EXCLUDES {
        parts.push(format!("--glob=!**/{name}"));
        parts.push(format!("--glob=!**/{name}/**"));
    }
    if let Some(path) = &input.path {
        parts.push("--".into());
        parts.push(path.clone());
    }
    parts
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobSample {
    pub items: Vec<String>,
    pub shown: usize,
    pub total: usize,
}

fn strip_leading_separators(path: &str) -> &str {
    path.trim_start_matches(std::path::MAIN_SEPARATOR)
}

fn relative_to_search_root(path: &str, root: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    if root == "." {
        return path
            .strip_prefix(&format!(".{sep}"))
            .unwrap_or(path)
            .to_owned();
    }
    let trimmed = root.trim_end_matches(sep);
    if trimmed.is_empty() {
        return strip_leading_separators(path).to_owned();
    }
    if path == trimmed {
        return String::new();
    }
    path.strip_prefix(&format!("{trimmed}{sep}"))
        .unwrap_or(path)
        .to_owned()
}

fn top_level_segment(path: &str) -> String {
    let trimmed = strip_leading_separators(path);
    trimmed
        .split(std::path::MAIN_SEPARATOR)
        .next()
        .unwrap_or(trimmed)
        .to_owned()
}

/// Round-robin an over-cap result across distinct top-level entries. Every
/// entry receives one slot before any receives a second; group and item order
/// preserve ripgrep's modification-time ordering.
pub fn sample_across_top_level(paths: &[String], max_items: usize, root: &str) -> GlobSample {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut order = Vec::new();
    for path in paths {
        let key = top_level_segment(&relative_to_search_root(path, root));
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(path.clone());
    }
    let mut indices: BTreeMap<String, usize> = BTreeMap::new();
    let mut taken: Vec<(String, String)> = Vec::new();
    while taken.len() < max_items {
        let mut progressed = false;
        for key in &order {
            if taken.len() >= max_items {
                break;
            }
            let index = indices.get(key).copied().unwrap_or(0);
            if let Some(path) = groups[key].get(index) {
                taken.push((key.clone(), path.clone()));
                indices.insert(key.clone(), index + 1);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    let shown = taken
        .iter()
        .map(|(key, _)| key)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    GlobSample {
        items: taken.into_iter().map(|(_, path)| path).collect(),
        shown,
        total: groups.len(),
    }
}

fn format_glob_page(
    items: &[String],
    seen: usize,
    spill: Option<(&str, &str)>,
    basis: &str,
) -> String {
    let recovery = spill.map_or(
        "The complete result could not be saved; narrow pattern or path to see more.".to_owned(),
        |(locator, hint)| format!("Full sorted result stored at: {locator}. {hint}"),
    );
    format!(
        "{}\n\n(Showing {} of {} paths{} {})",
        items.join("\n"),
        items.len(),
        seen,
        basis,
        recovery
    )
}

pub fn format_glob_output(sample: &GlobSample, seen: usize, spill: Option<(&str, &str)>) -> String {
    let basis = if sample.total == seen {
        ".".to_owned()
    } else {
        format!(
            ", sampled across {} of the {} top-level entries this pattern matched instead of taken in modification-time order.{}",
            sample.shown,
            sample.total,
            if sample.shown < sample.total {
                " Narrow path to inspect a specific subtree."
            } else {
                ""
            }
        )
    };
    format_glob_page(&sample.items, seen, spill, &basis)
}

pub fn render_glob_paths(
    paths: &[String],
    caps: SearchCaps,
    root: &str,
    spill: Option<(&str, &str)>,
) -> String {
    if paths.is_empty() {
        return "No files found".into();
    }
    if paths.len() <= caps.glob_max_results {
        return paths.join("\n");
    }
    if !caps.sample_over_cap_glob_results {
        return format_glob_page(&paths[..caps.glob_max_results], paths.len(), spill, ".");
    }
    format_glob_output(
        &sample_across_top_level(paths, caps.glob_max_results, root),
        paths.len(),
        spill,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepInput {
    pub pattern: String,
    pub path: Option<String>,
    pub include: Option<String>,
}

fn validate_include(include: &str) -> Result<(), ToolArgsError> {
    if include.trim().is_empty() {
        return Err(args_error("include must be a non-empty glob when given"));
    }
    if include.starts_with('!') {
        return Err(args_error(
            "include must be a positive glob filter; negated patterns (\"!…\") are not supported",
        ));
    }
    let mut depth = 0usize;
    for ch in include.chars() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
        } else if ch == ',' && depth == 0 {
            return Err(args_error(
                "include must be one glob, not a comma-separated list (use {a,b} alternation instead)",
            ));
        }
    }
    Ok(())
}

pub fn parse_grep_args(
    pattern: &str,
    path: Option<&str>,
    include: Option<&str>,
) -> Result<GrepInput, ToolArgsError> {
    if pattern.is_empty() {
        return Err(args_error("pattern must be a non-empty string"));
    }
    if path.is_some_and(|path| path.trim().is_empty()) {
        return Err(args_error("path must be a non-empty string when given"));
    }
    let include = include.filter(|include| !include.is_empty());
    if let Some(include) = include {
        validate_include(include)?;
    }
    Ok(GrepInput {
        pattern: pattern.into(),
        path: path.map(str::to_owned),
        include: include.map(str::to_owned),
    })
}

pub fn build_grep_command(input: &GrepInput) -> Vec<String> {
    let mut parts = vec!["--json".into(), format!("--regexp={}", input.pattern)];
    if let Some(include) = &input.include {
        parts.push(format!("--glob={include}"));
    }
    if let Some(path) = &input.path {
        parts.push("--".into());
        parts.push(path.clone());
    }
    parts
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrepMatch {
    pub path: String,
    #[serde(rename = "lineNumber")]
    pub line_number: usize,
    pub line: String,
}

fn malformed_record(detail: &str) -> SearchError {
    SearchError::new(
        "SEARCH_FAILED",
        format!("grep received malformed ripgrep --json output ({detail})"),
    )
}

fn parse_record(line: &str) -> SearchResult<Option<GrepMatch>> {
    let parsed: serde_json::Value =
        serde_json::from_str(line).map_err(|_| malformed_record("a line is not JSON"))?;
    if parsed.get("type").and_then(|value| value.as_str()) != Some("match") {
        return Ok(None);
    }
    let data = parsed
        .get("data")
        .filter(|value| value.is_object())
        .ok_or_else(|| malformed_record("a match record has no data"))?;
    let path = data
        .get("path")
        .and_then(|value| value.get("text"))
        .and_then(|value| value.as_str())
        .ok_or_else(|| malformed_record("a match record has no path text"))?;
    let line_number =
        data.get("line_number")
            .and_then(|value| value.as_u64())
            .ok_or_else(|| malformed_record("a match record has no line number"))? as usize;
    let lines = data
        .get("lines")
        .filter(|value| value.is_object())
        .ok_or_else(|| malformed_record("a match record has no line content"))?;
    if let Some(text) = lines.get("text").and_then(|value| value.as_str()) {
        return Ok(Some(GrepMatch {
            path: path.into(),
            line_number,
            line: text
                .strip_suffix("\r\n")
                .or_else(|| text.strip_suffix('\n'))
                .unwrap_or(text)
                .into(),
        }));
    }
    if lines
        .get("bytes")
        .and_then(|value| value.as_str())
        .is_some()
    {
        return Ok(Some(GrepMatch {
            path: path.into(),
            line_number,
            line: "(line is not valid UTF-8)".into(),
        }));
    }
    Err(malformed_record(
        "a match record has neither line text nor bytes",
    ))
}

pub fn parse_grep_matches(stdout: &str) -> SearchResult<Vec<GrepMatch>> {
    let mut matches = Vec::new();
    for line in stdout.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(found) = parse_record(line)? {
            matches.push(found);
        }
    }
    Ok(matches)
}

pub fn preview_line(line: &str, max_bytes: usize) -> String {
    if line.len() <= max_bytes {
        return line.into();
    }
    let mut end = max_bytes;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} (line truncated)", &line[..end])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedMatches {
    pub items: Vec<GrepMatch>,
    pub kept: usize,
    pub seen: usize,
    pub truncated: bool,
}

pub fn retain_grep_matches(
    matches: &[GrepMatch],
    max_matches: usize,
    max_line_bytes: usize,
) -> RetainedMatches {
    let items: Vec<GrepMatch> = matches
        .iter()
        .take(max_matches)
        .map(|found| GrepMatch {
            path: found.path.clone(),
            line_number: found.line_number,
            line: preview_line(&found.line, max_line_bytes),
        })
        .collect();
    RetainedMatches {
        kept: items.len(),
        seen: matches.len(),
        truncated: matches.len() > max_matches,
        items,
    }
}

pub fn format_grep_matches(matches: &[GrepMatch]) -> String {
    let mut sections: Vec<(String, Vec<&GrepMatch>)> = Vec::new();
    for found in matches {
        if let Some((_, group)) = sections.iter_mut().find(|(path, _)| *path == found.path) {
            group.push(found);
        } else {
            sections.push((found.path.clone(), vec![found]));
        }
    }
    sections
        .into_iter()
        .map(|(path, group)| {
            format!(
                "{}\n{}",
                path,
                group
                    .iter()
                    .map(|found| format!("Line {}: {}", found.line_number, found.line))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn format_grep_output(retained: &RetainedMatches, spill: Option<(&str, &str)>) -> String {
    let header = if retained.truncated {
        format!("Found {} of {} matches", retained.kept, retained.seen)
    } else {
        format!(
            "Found {} {}",
            retained.seen,
            if retained.seen == 1 {
                "match"
            } else {
                "matches"
            }
        )
    };
    let body = format_grep_matches(&retained.items);
    if !retained.truncated {
        return format!("{header}\n\n{body}");
    }
    let recovery = spill.map_or(
        "The complete result could not be saved; narrow pattern, path, or include to see more."
            .to_owned(),
        |(locator, hint)| format!("Full grep result stored at: {locator}. {hint}"),
    );
    format!("{header}\n\n{body}\n\n({recovery})")
}

pub fn format_retained_grep(retained: &RetainedMatches, spill: Option<(&str, &str)>) -> String {
    if retained.seen == 0 {
        "No matches found".into()
    } else {
        format_grep_output(retained, spill)
    }
}

pub fn to_workdir_relative(path: &str, workdir: &Path) -> String {
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return path.into();
    }
    match candidate.strip_prefix(workdir) {
        Ok(relative) if relative.as_os_str().is_empty() => ".".into(),
        Ok(relative) => relative.display().to_string(),
        Err(_) => path.into(),
    }
}

pub struct RipgrepRun {
    pub stdout: String,
    pub no_matches: bool,
    pub workdir: PathBuf,
}

fn stderr_tail(bytes: &[u8], cap: usize) -> (String, bool) {
    let truncated = bytes.len() > cap;
    let start = bytes.len().saturating_sub(cap);
    let mut text = String::from_utf8_lossy(&bytes[start..]).trim().to_owned();
    if truncated && !text.is_empty() {
        text.push_str(" [stderr truncated]");
    }
    (text, truncated)
}

fn classify_run_failure(tool: &str, code: i32, stderr: &str) -> SearchError {
    if stderr.to_ascii_lowercase().contains("regex parse error")
        || stderr.to_ascii_lowercase().contains("error parsing glob")
    {
        return SearchError::new(
            "SEARCH_INVALID_PATTERN",
            format!("{tool} pattern rejected by ripgrep: {stderr}"),
        );
    }
    SearchError::new(
        "SEARCH_FAILED",
        format!(
            "{tool} search failed (exit {code}){}",
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            }
        ),
    )
}

/// Run ripgrep without a shell. `--no-config` prevents host configuration from
/// injecting preprocessors. Exit 0 means results; exit 1 means a successful
/// zero-result search. Oversized stdout is never parsed as a partial result.
pub fn run_ripgrep(
    tool: &str,
    argv: &[String],
    workdir: &Path,
    caps: SearchCaps,
) -> SearchResult<RipgrepRun> {
    let program = env::var_os("DSH_RG_PATH").unwrap_or_else(|| "rg".into());
    let output = Command::new(program)
        .arg("--no-config")
        .args(argv)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            SearchError::new(
                "SEARCH_FAILED",
                format!(
                    "{tool} could not start its search command (ripgrep launch failed): {error}"
                ),
            )
        })?;
    if output.stdout.len() > caps.raw_output_max_bytes {
        return Err(SearchError::new(
            "SEARCH_RAW_OUTPUT_OVERFLOW",
            format!(
                "{tool} produced {} bytes of raw output, over the {}-byte cap; narrow pattern, path, or include and retry",
                output.stdout.len(),
                caps.raw_output_max_bytes
            ),
        ));
    }
    let (stderr, _) = stderr_tail(&output.stderr, caps.stderr_max_bytes);
    let code = output.status.code();
    if code.is_none() {
        return Err(SearchError::new(
            "SEARCH_FAILED",
            format!("{tool} search command was killed by signal (unknown)"),
        ));
    }
    let code = code.unwrap();
    if code != 0 && code != 1 {
        return Err(classify_run_failure(tool, code, &stderr));
    }
    Ok(RipgrepRun {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        no_matches: code == 1,
        workdir: workdir.to_path_buf(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobValue {
    pub root: String,
    pub paths: Vec<String>,
}

pub fn execute_glob(
    input: &GlobInput,
    workdir: &Path,
    caps: SearchCaps,
) -> SearchResult<GlobValue> {
    let run = run_ripgrep("glob", &build_glob_command(input), workdir, caps)?;
    let root = input
        .path
        .as_deref()
        .map_or(".".into(), |path| to_workdir_relative(path, &run.workdir));
    if run.no_matches {
        return Ok(GlobValue {
            root,
            paths: vec![],
        });
    }
    Ok(GlobValue {
        root,
        paths: run
            .stdout
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| to_workdir_relative(line, &run.workdir))
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepValue {
    pub matches: Vec<GrepMatch>,
}

pub fn execute_grep(
    input: &GrepInput,
    workdir: &Path,
    caps: SearchCaps,
) -> SearchResult<GrepValue> {
    let run = run_ripgrep("grep", &build_grep_command(input), workdir, caps)?;
    if run.no_matches {
        return Ok(GrepValue { matches: vec![] });
    }
    Ok(GrepValue {
        matches: parse_grep_matches(&run.stdout)?
            .into_iter()
            .map(|mut found| {
                found.path = to_workdir_relative(&found.path, &run.workdir);
                found
            })
            .collect(),
    })
}

pub fn present_glob_call(pattern: &str, path: Option<&str>) -> String {
    format!(
        "Glob {pattern}{}",
        path.map_or(String::new(), |path| format!(" in {path}"))
    )
}

pub fn present_grep_call(pattern: &str, path: Option<&str>, include: Option<&str>) -> String {
    format!(
        "Grep {pattern}{}{}",
        path.map_or(String::new(), |path| format!(" in {path}")),
        include
            .filter(|include| !include.is_empty())
            .map_or(String::new(), |include| format!(" ({include})"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_command_uses_plain_argv_and_excludes_vcs() {
        let argv = build_glob_command(&GlobInput {
            pattern: "**/*.ts".into(),
            path: Some("src".into()),
        });
        assert!(argv.contains(&"--glob=**/*.ts".into()));
        assert!(argv.contains(&"--glob=!**/.git".into()));
        assert_eq!(argv.last().unwrap(), "src");
    }

    #[test]
    fn grep_json_parses_matches_and_skips_framing() {
        let line = r#"{"type":"match","data":{"path":{"text":"a"},"lines":{"text":"hit\n"},"line_number":3}}"#;
        let matches = parse_grep_matches(line).unwrap();
        assert_eq!(matches[0].line, "hit");
        assert_eq!(matches[0].line_number, 3);
    }

    #[test]
    fn sample_reaches_distinct_top_level_entries() {
        let paths = vec!["a/1".into(), "a/2".into(), "b/1".into(), "c/1".into()];
        let sample = sample_across_top_level(&paths, 3, ".");
        assert_eq!(sample.items, vec!["a/1", "b/1", "c/1"]);
        assert_eq!(sample.shown, 3);
        assert_eq!(sample.total, 3);
    }
}
