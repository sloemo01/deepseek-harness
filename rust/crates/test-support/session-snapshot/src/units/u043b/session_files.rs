//! Immutable Session-generation filenames used by recorded-session fixtures.
//!
//! Ported from `packages/test-support/session-snapshot/src/session-files.ts`.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::{self, Value};

/// Largest exactly representable nonnegative integer in the TypeScript numeric API.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Result type for filename and fixture validation helpers.
pub type SessionFilesResult<T> = Result<T, String>;

/// One canonical recorded-session fixture filename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFixtureFile {
    /// Parent is `0`; positive values are child/ordinal slots.
    pub index: u64,
    /// Physical Session format generation; zero is encoded by omission.
    pub version: u64,
    /// Canonical filename.
    pub name: String,
}

/// Physical compression selected by a persistence backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SessionCompression {
    /// Uncompressed JSONL.
    #[default]
    Raw,
    /// Zstandard-compressed JSONL.
    Zstd,
}

impl SessionCompression {
    /// The TypeScript wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Zstd => "zstd",
        }
    }
}

/// One canonical persistence filename in a Session's own storage directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedSessionFile {
    /// Physical Session format generation; zero is encoded by omission.
    pub version: u64,
    /// Physical compression selected by the backend.
    pub compression: SessionCompression,
    /// Canonical basename.
    pub name: String,
}

fn non_negative_safe_integer(value: u64, label: &str) -> SessionFilesResult<()> {
    if value > MAX_SAFE_INTEGER {
        Err(format!("{label} must be a non-negative safe integer"))
    } else {
        Ok(())
    }
}

fn parse_canonical_number(text: &str) -> Option<u64> {
    if text.is_empty() || text.starts_with('0') {
        return None;
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = text.parse::<u64>().ok()?;
    (value <= MAX_SAFE_INTEGER).then_some(value)
}

/// Return the canonical fixture filename for one parent/ordinal and generation.
pub fn session_fixture_name(index: u64, version: u64) -> SessionFilesResult<String> {
    non_negative_safe_integer(index, "session fixture index")?;
    non_negative_safe_integer(version, "Session format version")?;
    let ordinal = if index == 0 {
        String::new()
    } else {
        format!(".{index}")
    };
    let generation = if version == 0 {
        String::new()
    } else {
        format!(".v{version}")
    };
    Ok(format!("session{ordinal}{generation}.jsonl"))
}

/// Name the native-writer oracle for a retained historical replay role.
pub fn writer_snapshot_name(index: u64) -> SessionFilesResult<String> {
    non_negative_safe_integer(index, "writer snapshot index")?;
    Ok(if index == 0 {
        "writer.expected.jsonl".to_string()
    } else {
        format!("writer.{index}.expected.jsonl")
    })
}

fn parse_fixture_middle(middle: &str) -> Option<(u64, u64)> {
    if middle.is_empty() {
        return Some((0, 0));
    }
    let rest = middle.strip_prefix('.')?;
    if let Some(version) = rest.strip_prefix('v') {
        return parse_canonical_number(version).map(|version| (0, version));
    }
    let (index_text, version_text) = match rest.split_once(".v") {
        Some((index_text, version_text)) => (index_text, Some(version_text)),
        None => (rest, None),
    };
    if index_text.is_empty() || index_text.contains('.') {
        return None;
    }
    let index = parse_canonical_number(index_text)?;
    let version = match version_text {
        Some(text) if !text.is_empty() && !text.contains('.') => parse_canonical_number(text)?,
        Some(_) => return None,
        None => 0,
    };
    Some((index, version))
}

/// Parse one canonical recorded-session fixture filename.
///
/// Names beginning with `session` and ending in `.jsonl` but failing the canonical
/// grammar are invalid fixture names rather than unrelated files.
pub fn parse_session_fixture_name(name: &str) -> SessionFilesResult<Option<SessionFixtureFile>> {
    if !name.starts_with("session") || !name.ends_with(".jsonl") {
        return Ok(None);
    }
    let middle = &name["session".len()..name.len() - ".jsonl".len()];
    let Some((index, version)) = parse_fixture_middle(middle) else {
        return Err(format!("invalid session fixture name: {name}"));
    };
    Ok(Some(SessionFixtureFile {
        index,
        version,
        name: name.to_string(),
    }))
}

/// Select the highest generation for every parent/ordinal fixture role.
pub fn session_fixture_files(
    names: &[impl AsRef<str>],
) -> SessionFilesResult<Vec<SessionFixtureFile>> {
    let mut selected = BTreeMap::<u64, SessionFixtureFile>::new();
    let mut identities = Vec::<(u64, u64)>::new();
    for name in names {
        let name = name.as_ref();
        let Some(fixture) = parse_session_fixture_name(name)? else {
            continue;
        };
        let identity = (fixture.index, fixture.version);
        if identities.contains(&identity) {
            return Err(format!("duplicate session fixture generation: {name}"));
        }
        identities.push(identity);
        let replace = selected
            .get(&fixture.index)
            .is_none_or(|previous| fixture.version > previous.version);
        if replace {
            selected.insert(fixture.index, fixture);
        }
    }
    if !selected.contains_key(&0) {
        return Err("missing parent session fixture".to_string());
    }
    let ordered = selected.into_values().collect::<Vec<_>>();
    for (offset, fixture) in ordered.iter().enumerate() {
        if fixture.index != offset as u64 {
            return Err(format!(
                "session fixture roles must be contiguous: expected index {offset}, found {}",
                fixture.name
            ));
        }
    }
    Ok(ordered)
}

/// Validate and order a scenario directory's selected Session fixture filenames.
pub fn session_fixture_names(names: &[impl AsRef<str>]) -> SessionFilesResult<Vec<String>> {
    Ok(session_fixture_files(names)?
        .into_iter()
        .map(|file| file.name)
        .collect())
}

/// Split like JavaScript's `/\r?\n/` rather than treating a lone carriage
/// return as a line ending.
fn split_crlf_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let mut end = index;
        if end > start && text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        lines.push(&text[start..end]);
        start = index + 1;
    }
    lines.push(&text[start..]);
    lines
}

fn is_js_whitespace_character(character: char) -> bool {
    character.is_whitespace() || character == '\u{feff}'
}

fn js_trim_empty(value: &str) -> bool {
    value.trim_matches(is_js_whitespace_character).is_empty()
}

fn first_nonempty_line(content: &str) -> Option<&str> {
    split_crlf_lines(content)
        .into_iter()
        .find(|candidate| !js_trim_empty(candidate))
}

/// Read the declared physical generation from one Session JSONL header.
pub fn session_header_version(content: &str, label: &str) -> SessionFilesResult<u64> {
    let Some(line) = first_nonempty_line(content) else {
        return Err(format!("{label}: session fixture is empty"));
    };
    let value = serde_json::from_str::<Value>(line)
        .map_err(|error| format!("{label}: session header contains invalid JSON: {error}"))?;
    let is_header = value
        .as_object()
        .is_some_and(|record| record.get("type").and_then(Value::as_str) == Some("session"));
    if !is_header {
        return Err(format!("{label}: first record must be a Session header"));
    }
    let version = value.get("version").and_then(|version| {
        if let Some(integer) = version.as_u64() {
            return Some(integer);
        }
        let float = version.as_f64()?;
        if float.is_finite()
            && float.fract() == 0.0
            && float >= 0.0
            && float <= MAX_SAFE_INTEGER as f64
        {
            Some(float as u64)
        } else {
            None
        }
    });
    let negative_zero = value
        .get("version")
        .and_then(Value::as_f64)
        .is_some_and(|version| version == 0.0 && version.is_sign_negative());
    match version {
        Some(version) if version <= MAX_SAFE_INTEGER && !negative_zero => Ok(version),
        _ => Err(format!(
            "{label}: Session header version must be a non-negative safe integer"
        )),
    }
}

/// Require one fixture's canonical filename generation to equal its header.
pub fn assert_session_fixture_version(name: &str, content: &str) -> SessionFilesResult<u64> {
    let Some(fixture) = parse_session_fixture_name(name)? else {
        return Err(format!("not a session fixture name: {name}"));
    };
    if let Some(first) = first_nonempty_line(content)
        && let Ok(projected) = serde_json::from_str::<Value>(first)
        && projected
            .as_object()
            .is_some_and(|record| record.get("type").and_then(Value::as_str) == Some("session"))
        && projected.get("version").is_none()
    {
        if fixture.version != 0 {
            return Err(format!(
                "{name}: a versionless projected Session header is format v0"
            ));
        }
        return Ok(0);
    }
    let header_version = session_header_version(content, name)?;
    if header_version != fixture.version {
        return Err(format!(
            "{name}: filename declares Session format v{}, header declares v{header_version}",
            fixture.version
        ));
    }
    Ok(header_version)
}

fn canonical_session_format_name(version: u64) -> Option<String> {
    if version > MAX_SAFE_INTEGER {
        return None;
    }
    Some(if version == 0 {
        "session.jsonl".to_string()
    } else {
        format!("session.v{version}.jsonl")
    })
}

/// Return the canonical persistence basename for one generation and compression.
pub fn persisted_session_filename(
    version: u64,
    compression: impl Into<Option<SessionCompression>>,
) -> SessionFilesResult<String> {
    let compression = compression.into().unwrap_or_default();
    non_negative_safe_integer(version, "Session log generation version")?;
    let base = canonical_session_format_name(version).ok_or_else(|| {
        "Session log generation version must be a non-negative safe integer".to_string()
    })?;
    Ok(if compression == SessionCompression::Zstd {
        format!("{base}.zstd")
    } else {
        base
    })
}

fn parse_session_format_log_filename(name: &str) -> Option<u64> {
    if name == "session.jsonl" {
        return Some(0);
    }
    let version = name.strip_prefix("session.v")?.strip_suffix(".jsonl")?;
    parse_canonical_number(version).filter(|version| *version != 0)
}

/// Parse a canonical persistence basename from a Session's own directory.
pub fn parse_persisted_session_filename(name: &str) -> Option<PersistedSessionFile> {
    let (compression, base) = if let Some(base) = name.strip_suffix(".zstd") {
        (SessionCompression::Zstd, base)
    } else {
        (SessionCompression::Raw, name)
    };
    let version = parse_session_format_log_filename(base)?;
    Some(PersistedSessionFile {
        version,
        compression,
        name: name.to_string(),
    })
}

fn is_path_separator(character: char) -> bool {
    character == '/' || (cfg!(windows) && character == '\\')
}

fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches(is_path_separator);
    let end = if trimmed.is_empty() { path } else { trimmed };
    end.rsplit(is_path_separator).next().unwrap_or(end)
}

fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches(is_path_separator);
    let end = if trimmed.is_empty() { path } else { trimmed };
    match end.rfind(is_path_separator) {
        Some(0) => end[..1].to_string(),
        Some(index) => end[..index].trim_end_matches(is_path_separator).to_string(),
        None => ".".to_string(),
    }
}

/// Select one highest-generation persistence path per physical Session directory.
pub fn latest_persisted_session_paths(
    paths: &[impl AsRef<str>],
    compression: impl Into<Option<SessionCompression>>,
) -> Vec<String> {
    let compression = compression.into().unwrap_or_default();
    let mut selected = BTreeMap::<String, (String, u64)>::new();
    for path in paths {
        let path = path.as_ref();
        let Some(parsed) = parse_persisted_session_filename(basename(path)) else {
            continue;
        };
        if parsed.compression != compression {
            continue;
        }
        let directory = dirname(path);
        let replace = selected
            .get(&directory)
            .is_none_or(|(_, version)| parsed.version > *version);
        if replace {
            selected.insert(directory, (path.to_string(), parsed.version));
        }
    }
    let mut output = selected
        .into_values()
        .map(|(path, _)| path)
        .collect::<Vec<_>>();
    output.sort();
    output
}

/// Require one persistence basename's generation to equal its Session header.
pub fn assert_persisted_session_version(name: &str, content: &str) -> SessionFilesResult<u64> {
    let Some(persisted) = parse_persisted_session_filename(name) else {
        return Err(format!(
            "not a canonical Session persistence filename: {name}"
        ));
    };
    let header_version = session_header_version(content, name)?;
    if header_version != persisted.version {
        return Err(format!(
            "{name}: filename declares Session format v{}, header declares v{header_version}",
            persisted.version
        ));
    }
    Ok(header_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_selects_canonical_fixture_names() {
        assert_eq!(session_fixture_name(0, 0).unwrap(), "session.jsonl");
        assert_eq!(session_fixture_name(0, 2).unwrap(), "session.v2.jsonl");
        assert_eq!(session_fixture_name(3, 2).unwrap(), "session.3.v2.jsonl");
        assert_eq!(writer_snapshot_name(2).unwrap(), "writer.2.expected.jsonl");
        assert_eq!(
            session_fixture_names(&[
                "stdout.expected.jsonl",
                "session.2.jsonl",
                "session.jsonl",
                "session.1.jsonl",
                "session.v2.jsonl",
                "session.v1.jsonl",
                "session.1.v3.jsonl",
                "input.json",
            ])
            .unwrap(),
            ["session.v2.jsonl", "session.1.v3.jsonl", "session.2.jsonl"]
        );
    }

    #[test]
    fn rejects_noncanonical_names_and_selects_latest_persistence_paths() {
        for name in [
            "session.0.jsonl",
            "session.01.jsonl",
            "session.v0.jsonl",
            "session.v01.jsonl",
            "session.1.v0.jsonl",
        ] {
            assert!(
                parse_session_fixture_name(name)
                    .unwrap_err()
                    .contains("invalid session fixture name")
            );
        }
        assert_eq!(
            persisted_session_filename(2, None).unwrap(),
            "session.v2.jsonl"
        );
        assert_eq!(
            parse_persisted_session_filename("session.v2.jsonl.zstd")
                .unwrap()
                .compression,
            SessionCompression::Zstd
        );
        assert_eq!(
            latest_persisted_session_paths(
                &[
                    "b/session.v1.jsonl",
                    "a/session.jsonl",
                    "b/session.v2.jsonl",
                    "b/session.v3.jsonl.zstd",
                    "noise.txt",
                ],
                SessionCompression::Raw,
            ),
            ["a/session.jsonl", "b/session.v2.jsonl"]
        );
    }

    #[test]
    fn validates_header_and_persistence_versions() {
        let v0 = "{\"type\":\"session\",\"version\":0}\n";
        let v1 = "{\"type\":\"session\",\"version\":1}\n";
        assert_eq!(session_header_version(v1, "fixture").unwrap(), 1);
        assert_eq!(
            assert_session_fixture_version("session.jsonl", v0).unwrap(),
            0
        );
        assert_eq!(
            assert_persisted_session_version("session.v1.jsonl", v1).unwrap(),
            1
        );
        assert!(
            assert_session_fixture_version("session.v1.jsonl", v0)
                .unwrap_err()
                .contains("filename declares Session format v1, header declares v0")
        );
    }
}
