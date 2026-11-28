//! Wire constants, durable data validation, coordinate encoding, and Workspace
//! path semantics ported from `changes.ts`, `presented.ts`, and
//! `util-workspace-path`.

use dsh_prelude::serde_json::{self, Value};

pub const CHANGED_FILES_PATH: &str = "/api/changes.summary";
pub const CHANGES_DIFF_PATH: &str = "/api/changes.diff";
pub const CHANGES_OPEN_PATH: &str = "/api/changes.open";
pub const CHANGED_FILES_ROUTE: &str = "api/changes.summary";
pub const CHANGES_DIFF_ROUTE: &str = "api/changes.diff";
pub const CHANGES_OPEN_ROUTE: &str = "api/changes.open";
pub const CHANGES_REVIEW_ADDRESS: &str = "dsh-resource://changes-review/session/";
pub const PRESENT_OPEN_PATH: &str = "/api/present.open";
pub const PRESENT_HOST_PATH: &str = "/api/present.host";
pub const PRESENT_OPEN_ROUTE: &str = "api/present.open";
pub const PRESENT_HOST_ROUTE: &str = "api/present.host";
pub const CHANGES_REVIEW_KIND: &str = "changes-review";
pub const CHANGES_REVIEW_ID: &str = "@deepseek-ai/dsh-client-ui-deliverables";

const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceChangedFile {
    pub path: String,
    pub display: String,
    pub added: i64,
    pub deleted: i64,
    pub binary: bool,
    pub oversized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangesSummary {
    pub turn: i64,
    pub cwd: String,
    pub files: Vec<WorkspaceChangedFile>,
    pub total: i64,
    pub added: i64,
    pub deleted: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceDiffHunk {
    pub old_start: i64,
    pub old_lines: i64,
    pub new_start: i64,
    pub new_lines: i64,
    /// Unified-diff rows including their leading `'+'`, `'-'`, or `' '` sign.
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesDiff {
    Text {
        path: String,
        display: String,
        before: bool,
        after: bool,
        hunks: Vec<WorkspaceDiffHunk>,
        coarse: bool,
    },
    Binary {
        path: String,
        display: String,
    },
    Oversized {
        path: String,
        display: String,
    },
}

impl ChangesDiff {
    pub fn path(&self) -> &str {
        match self {
            Self::Text { path, .. } | Self::Binary { path, .. } | Self::Oversized { path, .. } => {
                path
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangesReviewCoordinates {
    pub session_id: String,
    pub seq: i64,
    pub turn: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedFile {
    pub path: String,
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedAction {
    Open,
    Reveal,
}

impl PresentedAction {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "reveal" => Some(Self::Reveal),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Reveal => "reveal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileManager {
    Finder,
    Explorer,
    Directory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedHost {
    pub name: String,
    pub available: bool,
    pub file_manager: Option<FileManager>,
}

fn object(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn integer(value: Option<&Value>) -> Option<i64> {
    value?.as_i64().filter(|v| v.abs() <= MAX_SAFE_INTEGER)
}

fn nonnegative(value: Option<&Value>) -> Option<i64> {
    integer(value).filter(|v| *v >= 0)
}

fn bool_true_or_absent(value: Option<&Value>) -> bool {
    value.is_none_or(|v| v.as_bool() == Some(true))
}

pub fn changed_file_from_json(value: &Value) -> Option<WorkspaceChangedFile> {
    let record = object(value)?;
    let path = record.get("path")?.as_str()?.to_owned();
    let display = record.get("display")?.as_str()?.to_owned();
    if path.is_empty() || display.is_empty() {
        return None;
    }
    Some(WorkspaceChangedFile {
        path,
        display,
        added: integer(record.get("added"))?,
        deleted: integer(record.get("deleted"))?,
        binary: record
            .get("binary")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        oversized: record
            .get("oversized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
    .filter(|_| {
        bool_true_or_absent(record.get("binary")) && bool_true_or_absent(record.get("oversized"))
    })
}

pub fn changes_summary_from_json(value: &Value) -> Option<ChangesSummary> {
    let record = object(value)?;
    let turn = integer(record.get("turn"))?;
    if turn < 1 {
        return None;
    }
    let files = record
        .get("files")?
        .as_array()?
        .iter()
        .map(changed_file_from_json)
        .collect::<Option<Vec<_>>>()?;
    Some(ChangesSummary {
        turn,
        cwd: record.get("cwd")?.as_str()?.to_owned(),
        files,
        total: integer(record.get("total"))?,
        added: integer(record.get("added"))?,
        deleted: integer(record.get("deleted"))?,
    })
}

fn hunk_from_json(value: &Value) -> Option<WorkspaceDiffHunk> {
    let record = object(value)?;
    let lines = record.get("lines")?.as_array()?;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let line = line.as_str()?;
        if !line.starts_with(['+', '-', ' ']) {
            return None;
        }
        out.push(line.to_owned());
    }
    Some(WorkspaceDiffHunk {
        old_start: nonnegative(record.get("oldStart"))?,
        old_lines: nonnegative(record.get("oldLines"))?,
        new_start: nonnegative(record.get("newStart"))?,
        new_lines: nonnegative(record.get("newLines"))?,
        lines: out,
    })
}

pub fn changes_diff_from_json(value: &Value) -> Option<ChangesDiff> {
    let record = object(value)?;
    let path = record.get("path")?.as_str()?.to_owned();
    let display = record.get("display")?.as_str()?.to_owned();
    if path.is_empty() || display.is_empty() {
        return None;
    }
    match record.get("kind")?.as_str()? {
        "binary" => Some(ChangesDiff::Binary { path, display }),
        "oversized" => Some(ChangesDiff::Oversized { path, display }),
        "text" => Some(ChangesDiff::Text {
            path,
            display,
            before: record.get("before")?.as_bool()?,
            after: record.get("after")?.as_bool()?,
            coarse: record.get("coarse")?.as_bool()?,
            hunks: record
                .get("hunks")?
                .as_array()?
                .iter()
                .map(hunk_from_json)
                .collect::<Option<Vec<_>>>()?,
        }),
        _ => None,
    }
}

pub fn is_changes_event(value: &Value) -> bool {
    integer(value.get("turn")).is_some_and(|turn| turn >= 1)
}

pub fn presented_file_from_json(value: &Value) -> Option<PresentedFile> {
    let record = object(value)?;
    let path = record.get("path")?.as_str()?;
    if path.trim().is_empty() {
        return None;
    }
    let description = match record.get("description") {
        None => None,
        Some(value) => Some(value.as_str()?.to_owned()),
    };
    Some(PresentedFile {
        path: path.to_owned(),
        description,
    })
}

pub fn is_presented_data(value: &Value) -> bool {
    let Some(record) = object(value) else {
        return false;
    };
    integer(record.get("turn")).is_some_and(|turn| turn >= 1)
        && record
            .get("callId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        && record.get("files").is_some_and(Value::is_array)
}

pub fn presented_host_from_json(value: &Value) -> Option<PresentedHost> {
    let record = object(value)?;
    let file_manager = match record.get("fileManager") {
        Some(Value::Null) => None,
        Some(Value::String(value)) => match value.as_str() {
            "finder" => Some(FileManager::Finder),
            "explorer" => Some(FileManager::Explorer),
            "directory" => Some(FileManager::Directory),
            _ => return None,
        },
        _ => return None,
    };
    Some(PresentedHost {
        name: record.get("name")?.as_str()?.to_owned(),
        available: record.get("available")?.as_bool()?,
        file_manager,
    })
}

fn query_escape(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Query pairs represent document-relative Host coordinates exactly as URLSearchParams does.
fn query(session_id: &str, seq: i64, index: Option<i64>) -> String {
    let mut out = format!("sessionId={}&seq={seq}", query_escape(session_id));
    if let Some(index) = index {
        out.push_str(&format!("&index={index}"));
    }
    out
}

pub fn changes_summary_url(session_id: &str, seq: i64) -> String {
    format!("{}?{}", CHANGED_FILES_ROUTE, query(session_id, seq, None))
}

pub fn changes_diff_url(session_id: &str, seq: i64, index: i64) -> String {
    format!(
        "{}?{}",
        CHANGES_DIFF_ROUTE,
        query(session_id, seq, Some(index))
    )
}

pub fn changed_file_url(session_id: &str, seq: i64, index: i64) -> String {
    format!(
        "{}?{}",
        CHANGES_OPEN_ROUTE,
        query(session_id, seq, Some(index))
    )
}

pub fn presented_file_url(session_id: &str, seq: i64, index: i64) -> String {
    format!(
        "{}?{}",
        PRESENT_OPEN_ROUTE,
        query(session_id, seq, Some(index))
    )
}

fn component_escape(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn component_unescape(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        if at + 2 >= bytes.len() {
            return None;
        }
        let hex = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        };
        let high = hex(bytes[at + 1])?;
        let low = hex(bytes[at + 2])?;
        out.push(high * 16 + low);
        at += 3;
    }
    String::from_utf8(out).ok()
}

pub fn changes_review_address(coordinates: &ChangesReviewCoordinates) -> String {
    format!(
        "{}{}/{}/{}",
        CHANGES_REVIEW_ADDRESS,
        component_escape(&coordinates.session_id),
        coordinates.seq,
        coordinates.turn
    )
}

pub fn parse_changes_review_address(address: &str) -> Option<ChangesReviewCoordinates> {
    let rest = address.strip_prefix(CHANGES_REVIEW_ADDRESS)?;
    let parts = rest.split('/').collect::<Vec<_>>();
    if parts.len() != 3 || parts[0].is_empty() {
        return None;
    }
    if parts[1].is_empty() || !parts[1].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if parts[2].len() < 1
        || !parts[2].bytes().all(|b| b.is_ascii_digit())
        || parts[2].starts_with('0')
    {
        return None;
    }
    Some(ChangesReviewCoordinates {
        session_id: component_unescape(parts[0])?,
        seq: parts[1].parse().ok()?,
        turn: parts[2].parse().ok()?,
    })
}

pub fn basename(path: &str) -> &str {
    let slash = path.rfind('/');
    let backslash = path.rfind('\\');
    match slash.max(backslash) {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

pub fn file_extension(path: &str) -> &str {
    let name = basename(path);
    name.rfind('.').map_or("", |dot| &name[dot + 1..])
}

fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_owned();
    }
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_owned();
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    let mut relative = path;
    loop {
        let stripped = relative
            .strip_prefix("./")
            .or_else(|| relative.strip_prefix(".\\"))
            .or_else(|| relative.strip_prefix('/'))
            .or_else(|| relative.strip_prefix('\\'));
        match stripped {
            Some(next) => relative = next,
            None => break,
        }
    }
    format!("{base}{separator}{relative}")
}

/// `Intl.NumberFormat('en-US')` for the integer line counts used by the oracle.
pub fn grouped_count(mut value: i64) -> String {
    if value == 0 {
        return "0".into();
    }
    let negative = value < 0;
    if negative {
        value = -value;
    }
    let digits = value.to_string();
    let mut out = String::new();
    for (at, ch) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if negative {
        out.insert(0, '-');
    }
    out
}

pub fn translate(template: &str, args: &[(&str, String)]) -> String {
    let mut out = template.to_owned();
    for (key, value) in args {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn validates_wire_shapes() {
        let summary = changes_summary_from_json(&json!({
            "turn": 2, "cwd": "/repo", "total": 1, "added": 3, "deleted": 2,
            "files": [{"path":"src/a.ts","display":"src/a.ts","added":3,"deleted":2}]
        }))
        .unwrap();
        assert_eq!(summary.files[0].added, 3);
        assert!(
            changes_diff_from_json(&json!({
                "kind":"text","path":"a","display":"a","before":true,"after":true,"coarse":false,
                "hunks":[{"oldStart":0,"oldLines":1,"newStart":0,"newLines":1,"lines":[" x"]}]
            }))
            .is_some()
        );
        assert!(
            changes_diff_from_json(&json!({
                "kind":"text","path":"a","display":"a","before":true,"after":true,"coarse":false,
                "hunks":[{"oldStart":0,"oldLines":1,"newStart":0,"newLines":1,"lines":["\\bad"]}]
            }))
            .is_none()
        );
    }

    #[test]
    fn coordinates_and_paths_match_the_wire_rules() {
        assert_eq!(
            changes_diff_url("s s/☃", 7, 2),
            "api/changes.diff?sessionId=s+s%2F%E2%98%83&seq=7&index=2"
        );
        let coordinates = ChangesReviewCoordinates {
            session_id: "s s/☃".into(),
            seq: 7,
            turn: 2,
        };
        let address = changes_review_address(&coordinates);
        assert_eq!(parse_changes_review_address(&address), Some(coordinates));
        assert_eq!(
            parse_changes_review_address("dsh-resource://changes-review/session/%E0%A4%A/1/1"),
            None
        );
        assert_eq!(basename("c:\\a\\b.txt"), "b.txt");
        assert_eq!(file_extension("x/y.tar.gz"), "gz");
        assert!(is_absolute_workspace_path("C:/x"));
        assert!(is_absolute_workspace_path("\\\\server\\x"));
        assert_eq!(
            resolve_workspace_path(Some("/repo/"), "./src/a"),
            "/repo/src/a"
        );
        assert_eq!(grouped_count(12_345_678), "12,345,678");
    }
}
