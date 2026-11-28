//! Exact SemVer parsing, precedence, and npm range recognition.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
enum PrereleasePart {
    Numeric(String),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactSemVer {
    major: String,
    minor: String,
    patch: String,
    prerelease: Vec<PrereleasePart>,
}

fn numeric_identifier(text: &str) -> Option<String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    Some(text.to_owned())
}

fn compare_numeric_text(left: &str, right: &str) -> Ordering {
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}

fn prerelease_part(text: &str) -> Option<PrereleasePart> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        if text.len() > 1 && text.starts_with('0') {
            return None;
        }
        return numeric_identifier(text).map(PrereleasePart::Numeric);
    }
    Some(PrereleasePart::Text(text.to_owned()))
}

fn valid_build(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// Parse the exact SemVer 2.0.0 grammar used by market version ids.
pub fn parse_exact(text: &str) -> Option<ExactSemVer> {
    let mut build_split = text.split('+');
    let without_build = build_split.next()?;
    let build = build_split.next();
    if build_split.next().is_some() || !build.map_or(true, valid_build) {
        return None;
    }

    let (main, prerelease_text) = match without_build.find('-') {
        Some(position) => (
            &without_build[..position],
            Some(&without_build[position + 1..]),
        ),
        None => (without_build, None),
    };
    let numbers: Vec<&str> = main.split('.').collect();
    if numbers.len() != 3 {
        return None;
    }
    let major = numeric_identifier(numbers[0])?;
    let minor = numeric_identifier(numbers[1])?;
    let patch = numeric_identifier(numbers[2])?;
    let prerelease = match prerelease_text {
        Some(text) => {
            let mut parts = Vec::new();
            for part in text.split('.') {
                parts.push(prerelease_part(part)?);
            }
            parts
        }
        None => Vec::new(),
    };
    Some(ExactSemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_prerelease(left: &[PrereleasePart], right: &[PrereleasePart]) -> Ordering {
    for position in 0..left.len().min(right.len()) {
        let ordering = match (&left[position], &right[position]) {
            (PrereleasePart::Numeric(a), PrereleasePart::Numeric(b)) => compare_numeric_text(a, b),
            (PrereleasePart::Numeric(_), PrereleasePart::Text(_)) => Ordering::Less,
            (PrereleasePart::Text(_), PrereleasePart::Numeric(_)) => Ordering::Greater,
            (PrereleasePart::Text(a), PrereleasePart::Text(b)) => a.as_bytes().cmp(b.as_bytes()),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

/// Compare SemVer precedence, ignoring build metadata as SemVer requires.
pub fn compare_exact(left: &ExactSemVer, right: &ExactSemVer) -> Ordering {
    compare_numeric_text(&left.major, &right.major)
        .then_with(|| compare_numeric_text(&left.minor, &right.minor))
        .then_with(|| compare_numeric_text(&left.patch, &right.patch))
        .then_with(
            || match (left.prerelease.is_empty(), right.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_prerelease(&left.prerelease, &right.prerelease),
            },
        )
}

fn valid_xrange_identifier(text: &str) -> bool {
    matches!(text, "x" | "X" | "*") || (text.len() <= 16 && numeric_identifier(text).is_some())
}

/// Match npm semver's strict `XRANGEPLAIN` grammar closely enough for validation.
fn valid_xrange_plain(mut text: &str, enforce_x_order: bool) -> bool {
    while let Some(rest) = text.strip_prefix(['v', '=']) {
        text = rest;
    }
    if text.is_empty() {
        return false;
    }

    let mut build_split = text.split('+');
    let without_build = build_split.next().unwrap_or_default();
    let build = build_split.next();
    if build_split.next().is_some() || !build.map_or(true, valid_build) {
        return false;
    }

    let (core, prerelease) = match without_build.find('-') {
        Some(position) => (
            &without_build[..position],
            Some(&without_build[position + 1..]),
        ),
        None => (without_build, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.is_empty()
        || parts.len() > 3
        || !parts.iter().all(|part| valid_xrange_identifier(part))
    {
        return false;
    }
    fn is_x(part: Option<&&str>) -> bool {
        matches!(part, Some(&"x") | Some(&"X") | Some(&"*") | None)
    }
    if enforce_x_order
        && ((is_x(parts.first()) && !is_x(parts.get(1)))
            || (is_x(parts.get(1)) && parts.get(2).is_some() && !is_x(parts.get(2))))
    {
        return false;
    }
    if let Some(prerelease) = prerelease {
        // npm's xrange grammar admits prerelease only after all three numeric positions.
        if parts.len() != 3 || prerelease.is_empty() {
            return false;
        }
        return prerelease
            .split('.')
            .all(|part| prerelease_part(part).is_some());
    }
    true
}

fn valid_simple(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    if let Some(rest) = token.strip_prefix("^") {
        return valid_xrange_plain(rest, false);
    }
    if let Some(rest) = token.strip_prefix("~>").or_else(|| token.strip_prefix('~')) {
        return valid_xrange_plain(rest, false);
    }
    for operator in [">=", "<=", ">", "<", "="] {
        if let Some(rest) = token.strip_prefix(operator) {
            return valid_xrange_plain(rest, true);
        }
    }
    valid_xrange_plain(token, true)
}

fn valid_comparator_set(tokens: &[&str]) -> bool {
    let mut position = 0;
    while position < tokens.len() {
        let token = tokens[position];
        if matches!(token, ">" | ">=" | "<" | "<=" | "=" | "~" | "~>" | "^") {
            if position + 1 >= tokens.len() {
                return false;
            }
            let joined = format!("{}{}", token, tokens[position + 1]);
            if !valid_simple(&joined) {
                return false;
            }
            position += 2;
        } else {
            if !valid_simple(token) {
                return false;
            }
            position += 1;
        }
    }
    true
}

fn build_identifier_length(text: &str, start: usize) -> usize {
    text.as_bytes()[start..]
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'-')
        .count()
}

/// Apply npm semver's unanchored global build-metadata stripper. It removes
/// each valid `+build` sequence even when another one follows immediately.
fn strip_build_metadata(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] != b'+' {
            output.push(bytes[position] as char);
            position += 1;
            continue;
        }
        let mut end = position + 1;
        let first = build_identifier_length(text, end);
        if first == 0 {
            output.push('+');
            position += 1;
            continue;
        }
        end += first;
        loop {
            if end >= bytes.len() || bytes[end] != b'.' {
                break;
            }
            let part = build_identifier_length(text, end + 1);
            if part == 0 {
                break;
            }
            end += 1 + part;
        }
        position = end;
    }
    output
}

fn valid_range_set(text: &str) -> bool {
    let stripped = strip_build_metadata(text);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        // npm treats an empty comparator set, including one side of `||`, as `*`.
        return true;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.iter().any(|token| *token == "-") {
        if tokens.len() != 3 || tokens[1] != "-" {
            return false;
        }
        return valid_xrange_plain(tokens[0], false) && valid_xrange_plain(tokens[2], false);
    }
    valid_comparator_set(&tokens)
}

/// Whether npm's strict `semver.validRange` accepts this range.
pub fn valid_npm_range(text: &str) -> bool {
    text.split("||").all(valid_range_set)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_versions_sort_by_semver_precedence() {
        let mut versions = ["1.2.3-rc.1", "1.2.3", "1.10.0"]
            .into_iter()
            .map(|text| (text, parse_exact(text).unwrap()))
            .collect::<Vec<_>>();
        versions.sort_by(|(_, left), (_, right)| compare_exact(right, left));
        assert_eq!(
            versions
                .into_iter()
                .map(|(text, _)| text)
                .collect::<Vec<_>>(),
            vec!["1.10.0", "1.2.3", "1.2.3-rc.1"]
        );
    }

    #[test]
    fn recognizes_npm_ranges() {
        for valid in [
            "*",
            "1",
            "1.2",
            "1.2.3",
            "x",
            "1.x",
            ">=1.2.3 <2",
            ">= 1.2.3",
            "^1.2",
            "~1",
            "1.2.3 - 2.3.4",
            "1.2.3 ||",
            "1.2.3-alpha.1",
            "1.2.3+a+b",
            "^x.1",
            "~1.x.2",
            "v1.2.3",
        ] {
            assert!(valid_npm_range(valid), "{valid}");
        }
        for invalid in [
            "broken", "=>1", "^", "~", "1.2.3-", "1.2.3+", "01", "1.02.3",
        ] {
            assert!(!valid_npm_range(invalid), "{invalid}");
        }
    }
}
