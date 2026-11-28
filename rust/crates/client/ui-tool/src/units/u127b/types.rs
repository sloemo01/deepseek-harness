//! Shared platform-neutral detail types, translation facade, and workspace-path
//! display helpers used by the pure tool-card models.

use std::collections::BTreeMap;
use std::rc::Rc;

/// Translator supplied by the conversation locale owner. The first argument is
/// the typed dictionary key in TypeScript; the second carries already-rendered
/// interpolation values.
pub type Translate = Rc<dyn Fn(&str, &BTreeMap<String, String>) -> String>;

/// Translate a key without interpolation arguments.
pub fn tr(t: &Translate, key: &str) -> String {
    static EMPTY: BTreeMap<String, String> = BTreeMap::new();
    t(key, &EMPTY)
}

/// Translate a key with one interpolated numeric/string argument set.
pub fn tr_args(t: &Translate, key: &str, args: &[(&str, String)]) -> String {
    let args = args
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    t(key, &args)
}

/// Semantic tone of a detail badge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DetailTone {
    /// Neutral recorded value.
    Neutral,
    /// Informational/running value.
    Info,
    /// Successful terminal value.
    Success,
    /// Warning/blocked/inactive value.
    Warning,
    /// Failed terminal value.
    Error,
}

/// One localized badge on a detail row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetailBadge {
    /// Label.
    pub label: String,
    /// Tone.
    pub tone: DetailTone,
}

/// Todo status value and localized label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailStatus {
    /// Durable status value.
    pub value: String,
    /// Localized label.
    pub label: String,
}

/// Added/removed/updated change value and localized label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailChange {
    /// Durable change value.
    pub value: String,
    /// Localized label.
    pub label: String,
}

/// One scalar detail field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailField {
    /// Label.
    pub label: String,
    /// Value.
    pub value: String,
}

/// One code payload in a detail row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailCode {
    /// Verbatim text.
    pub text: String,
    /// Language token.
    pub language: Option<String>,
}

/// JSON number-valued detail coordinate. JSON cannot carry NaN or infinities,
/// so bit equality is the exact equality semantic for the values this model can hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailNumber(pub f64);

impl Eq for DetailNumber {}

impl From<f64> for DetailNumber {
    fn from(value: f64) -> Self {
        Self(value)
    }
}

/// One file location.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailLocation {
    /// Path.
    pub path: String,
    /// Optional one-based line.
    pub line: Option<DetailNumber>,
}

/// One nested disclosure group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailGroup {
    /// Group label.
    pub label: String,
    /// Rows.
    pub items: Vec<ToolDetailItem>,
}

/// One recorded entity, receipt, or collapsible group of related values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailItem {
    /// Optional title.
    pub title: Option<String>,
    /// Optional secondary identifier.
    pub subtitle: Option<String>,
    /// Optional prose description.
    pub description: Option<String>,
    /// Semantic badge.
    pub badge: Option<DetailBadge>,
    /// Todo status.
    pub status: Option<ToolDetailStatus>,
    /// Previous todo status label for an update.
    pub previous_status: Option<String>,
    /// Todo change marker.
    pub change: Option<ToolDetailChange>,
    /// Scalar fields.
    pub fields: Vec<ToolDetailField>,
    /// Plain lines.
    pub lines: Option<Vec<String>>,
    /// Markdown text.
    pub markdown: Option<String>,
    /// Code payload.
    pub code: Option<ToolDetailCode>,
    /// Openable location.
    pub location: Option<ToolDetailLocation>,
    /// Nested disclosure groups.
    pub groups: Option<Vec<ToolDetailGroup>>,
}

impl ToolDetailItem {
    /// Construct an empty row.
    pub fn new() -> Self {
        Self {
            title: None,
            subtitle: None,
            description: None,
            badge: None,
            status: None,
            previous_status: None,
            change: None,
            fields: Vec::new(),
            lines: None,
            markdown: None,
            code: None,
            location: None,
            groups: None,
        }
    }
}

impl Default for ToolDetailItem {
    fn default() -> Self {
        Self::new()
    }
}

/// Collapsed unchanged rows in a diff detail card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailUnchanged {
    /// Disclosure label.
    pub label: String,
    /// Unchanged rows.
    pub items: Vec<ToolDetailItem>,
}

/// Localized display data shared by the built-in detail cards.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDetailsModel {
    /// Rows in recorded order.
    pub items: Vec<ToolDetailItem>,
    /// Tight spacing for recorded entity rows.
    pub compact: bool,
    /// Collapsed-row summary.
    pub summary: Option<String>,
    /// Header text while expanded.
    pub expanded_summary: Option<String>,
    /// Empty-state text.
    pub empty: Option<String>,
    /// Caption.
    pub caption: Option<String>,
    /// Unchanged disclosure.
    pub unchanged: Option<ToolDetailUnchanged>,
}

impl ToolDetailsModel {
    /// Construct a model containing the supplied rows.
    pub fn items(items: Vec<ToolDetailItem>) -> Self {
        Self {
            items,
            compact: false,
            summary: None,
            expanded_summary: None,
            empty: None,
            caption: None,
            unchanged: None,
        }
    }
}

/// Whether a path uses a Windows drive or UNC prefix.
pub fn is_windows_style_path(value: &str) -> bool {
    (value.len() >= 3
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value.as_bytes()[1] == b':'
        && matches!(value.as_bytes()[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

/// Whether a path is absolute in either spelling the host accepts.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/') || is_windows_style_path(path)
}

/// Resolve a workspace-relative path into the host-facing spelling.
pub fn resolve_workspace_path(cwd: Option<&str>, path: &str) -> String {
    if is_absolute_workspace_path(path) {
        return path.to_string();
    }
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return path.to_string();
    };
    let separator = if is_windows_style_path(cwd) && cwd.contains('\\') {
        '\\'
    } else {
        '/'
    };
    let base = cwd.trim_end_matches(['/', '\\']);
    // TypeScript strips the exact leading regex `(?:\.?[/\\])+`: either a
    // separator, or one dot immediately followed by a separator. A bare `..`
    // path segment is therefore not consumed.
    let bytes = path.as_bytes();
    let mut at = 0usize;
    loop {
        if bytes
            .get(at)
            .is_some_and(|byte| matches!(byte, b'/' | b'\\'))
        {
            at += 1;
            continue;
        }
        if bytes.get(at) == Some(&b'.')
            && bytes
                .get(at + 1)
                .is_some_and(|byte| matches!(byte, b'/' | b'\\'))
        {
            at += 2;
            continue;
        }
        break;
    }
    let relative = &path[at..];
    format!("{base}{separator}{relative}")
}

/// Abbreviate a POSIX home directory for display.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_string();
    };
    if is_windows_style_path(path) || is_windows_style_path(home) {
        return path.to_string();
    }
    let root = home.trim_end_matches('/');
    if root.is_empty() || root == "/" {
        return path.to_string();
    }
    if path.trim_end_matches('/') == root {
        return "~".into();
    }
    if let Some(rest) = path.strip_prefix(&format!("{root}/")) {
        return format!("~/{rest}");
    }
    path.to_string()
}

/// Strip the workspace root from a workspace-rooted absolute path for display.
pub fn relativize_to_cwd(text: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return text.to_string();
    };
    let root = cwd.trim_end_matches(['/', '\\']);
    for separator in ['/', '\\'] {
        let prefix = format!("{root}{separator}");
        if let Some(rest) = text.strip_prefix(&prefix) {
            return rest.to_string();
        }
    }
    text.to_string()
}

/// Display path exactly as the TypeScript workspace helpers do.
pub fn display_path(path: &str, cwd: Option<&str>, home: Option<&str>) -> String {
    abbreviate_home_path(&relativize_to_cwd(path, cwd), home)
}

fn omission_text(text: &str) -> bool {
    let mut text = text;
    if let Some(index) = text.rfind(" Omitted ")
        && text[index..].ends_with(" images.")
    {
        let start = index + " Omitted ".len();
        let end = text.len() - " images.".len();
        let digits = &text[start..end];
        if digits.len() > 1 && digits.starts_with('0') {
            return false;
        }
        let Ok(count) = digits.parse::<u64>() else {
            return false;
        };
        if count > 9_007_199_254_740_991 {
            return false;
        }
        text = &text[..index];
    }
    if text.is_empty() || text == "More bytes were omitted." {
        return true;
    }
    let Some(digits) = text
        .strip_prefix("Omitted ")
        .and_then(|rest| rest.strip_suffix(" bytes."))
    else {
        return false;
    };
    let Ok(count) = digits.parse::<u64>() else {
        return false;
    };
    count <= 9_007_199_254_740_991 && format!("Omitted {count} bytes.") == text
}

/// Recognize a final spill-policy notice in persisted text, including
/// notice-only output. This mirrors the browser-safe spill-policy recognizer;
/// matching text identifies a convention, not authenticated output provenance.
pub fn has_spill_notice(text: &str) -> bool {
    const OPEN: &str = "(";
    const CLOSE: &str = ")";
    const LOCATION: &str = " Full formatted result stored at: ";
    const GUIDANCE_SEPARATOR: &str = ". ";
    const SEPARATOR: &str = "\n\n";
    if !text.ends_with(CLOSE) {
        return false;
    }
    let mut start = 0usize;
    loop {
        let needle = format!("{SEPARATOR}{OPEN}");
        let next = text[start..].find(&needle).map(|index| start + index);
        let end = next.unwrap_or(text.len() - CLOSE.len());
        if end < start {
            return false;
        }
        let candidate = &text[start..end];
        let location = candidate
            .get(OPEN.len()..)
            .and_then(|rest| rest.find(LOCATION))
            .map(|index| OPEN.len() + index);
        if candidate.starts_with(OPEN)
            && let Some(location) = location
            && omission_text(&candidate[OPEN.len()..location])
        {
            return text
                .get(start + location + LOCATION.len()..)
                .is_some_and(|rest| rest.contains(GUIDANCE_SEPARATOR));
        }
        let Some(next) = next else {
            return false;
        };
        start = next + SEPARATOR.len();
    }
}
