//! Changed-file label splitting and shortening.

/// Characters at the end of a name or directory that stay whole while its start shortens.
pub const KEPT_END: usize = 12;
/// Shortest start worth shortening.
pub const MIN_START: usize = 4;
/// Hover delay before the complete path shows.
pub const TOOLTIP_DELAY_MS: u64 = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortenedParts {
    pub start: String,
    pub end: String,
}

/// Split off the end that stays whole, by Unicode scalar values so surrogate pairs are never cut.
pub fn parts_of(text: &str) -> ShortenedParts {
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= KEPT_END + MIN_START {
        return ShortenedParts {
            start: text.to_string(),
            end: String::new(),
        };
    }
    ShortenedParts {
        start: characters[..characters.len() - KEPT_END].iter().collect(),
        end: characters[characters.len() - KEPT_END..].iter().collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLabelParts {
    pub name: ShortenedParts,
    pub directory: Option<ShortenedParts>,
    pub accessible_path: String,
    pub tooltip: String,
}

/// Split a workspace path exactly as `pathPartsOf`: either slash is a separator and a trailing
/// separator belongs to the directory of the final component.
pub fn path_parts_of(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return (String::new(), path.to_string());
    }
    let Some(index) = trimmed.rfind(['/', '\\']) else {
        return (String::new(), trimmed.to_string());
    };
    (
        trimmed[..=index].to_string(),
        trimmed[index + 1..].to_string(),
    )
}

/// Label model: name first, directory second; assistive technology reads the complete path.
pub fn file_label(path: &str, tooltip: Option<&str>) -> FileLabelParts {
    let (directory, name) = path_parts_of(path);
    let folder = directory.trim_end_matches(['/', '\\']).to_string();
    FileLabelParts {
        name: parts_of(&name),
        directory: (!folder.is_empty()).then(|| parts_of(&folder)),
        accessible_path: path.to_string(),
        tooltip: tooltip.unwrap_or(path).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_tail_stays_whole() {
        let parts = parts_of("abcdefghijklmnop😀qrst");
        assert_eq!(parts.end.chars().count(), KEPT_END);
        assert!(!parts.end.is_empty());
    }
    #[test]
    fn path_parts_cover_windows_and_trailing_slash() {
        assert_eq!(
            path_parts_of("C:\\work\\project\\notes.md"),
            ("C:\\work\\project\\".into(), "notes.md".into())
        );
        assert_eq!(
            path_parts_of("/work/project/"),
            ("/work/".into(), "project".into())
        );
    }
}
