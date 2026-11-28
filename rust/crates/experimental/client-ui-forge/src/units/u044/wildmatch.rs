//! Git wildmatch translation for `.gitattributes` patterns.

use regex::Regex;

fn class_members(name: &str) -> Option<&'static str> {
    Some(match name {
        "alnum" => "a-zA-Z0-9",
        "alpha" => "a-zA-Z",
        "blank" => " \\t",
        "cntrl" => "\\x00-\\x1f\\x7f",
        "digit" => "0-9",
        "graph" => "\\x21-\\x7e",
        "lower" => "a-z",
        "print" => "\\x20-\\x7e",
        "punct" => "\\x21-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\x7e",
        "space" => "\\t-\\r ",
        "upper" => "A-Z",
        "xdigit" => "0-9a-fA-F",
        _ => return None,
    })
}

fn literal(c: char) -> String {
    if "\\^$.*+?()[]{}|/-".contains(c) {
        format!("\\{c}")
    } else {
        c.to_string()
    }
}

fn bracket(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    let negated = matches!(chars.get(index), Some('!') | Some('^'));
    if negated {
        index += 1
    }
    let mut members = String::new();
    let mut first = true;
    while first || chars.get(index) != Some(&']') {
        let mut c = *chars.get(index)?;
        if c == '[' && chars.get(index + 1) == Some(&':') {
            let mut close = index + 2;
            while close < chars.len() && chars[close] != ']' {
                close += 1
            }
            if close == chars.len() {
                return None;
            }
            if close > index + 2 && chars[close - 1] == ':' {
                let name: String = chars[index + 2..close - 1].iter().collect();
                members.push_str(class_members(&name)?);
                index = close;
                first = false;
                index += 1;
                continue;
            }
        }
        if c == '\\' {
            index += 1;
            c = *chars.get(index)?;
        }
        if chars.get(index + 1) == Some(&'-') {
            if let Some(mut end) = chars.get(index + 2).copied().filter(|c| *c != ']') {
                index += 2;
                if end == '\\' {
                    index += 1;
                    end = *chars.get(index)?;
                }
                if c <= end {
                    members.push_str(&format!("{}-{}", literal(c), literal(end)));
                } else {
                    members.push_str(&literal(c));
                }
                first = false;
                index += 1;
                continue;
            }
        }
        members.push_str(&literal(c));
        first = false;
        index += 1;
    }
    // A set never matches `/`. Positive expressions that do not include `/` need no extra guard.
    let source = if negated {
        format!("[^/{members}]")
    } else {
        format!("[{members}]")
    };
    Some((source, index))
}

/// Compile one unanchored wildmatch pattern. Returns `None` for a pattern that can match nothing.
pub fn wildmatch_regex(pattern: &str) -> Option<Regex> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut source = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' {
            let next = *chars.get(index + 1)?;
            source.push_str(&literal(next));
            index += 1;
        } else if c == '?' {
            source.push_str("[^/]");
        } else if c == '*' {
            let mut last = index;
            while chars.get(last + 1) == Some(&'*') {
                last += 1
            }
            let after = chars.get(last + 1).copied();
            let crossing = last > index
                && (index == 0 || chars[index - 1] == '/')
                && (after.is_none() || after == Some('/'));
            if crossing && after == Some('/') {
                source.push_str("(?:.*/)?");
                index = last + 1;
            } else {
                source.push_str(if crossing { ".*" } else { "[^/]*" });
                index = last;
            }
        } else if c == '[' {
            let (set, end) = bracket(&chars, index)?;
            source.push_str(&set);
            index = end;
        } else {
            source.push_str(&literal(c));
        }
        index += 1;
    }
    Regex::new(&format!("^(?s:{source})$")).ok()
}

/// Whether `pattern` matches the complete text.
pub fn wildmatch(pattern: &str, text: &str) -> Option<bool> {
    wildmatch_regex(pattern).map(|re| re.is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_git_shapes() {
        assert_eq!(wildmatch("*.rs", "x.rs"), Some(true));
        assert_eq!(wildmatch("*.rs", "a/x.rs"), Some(false));
        assert_eq!(wildmatch("**/x.rs", "a/b/x.rs"), Some(true));
        assert_eq!(wildmatch("a/**/x.rs", "a/x.rs"), Some(true));
        assert_eq!(wildmatch("[!a]x", "ax"), Some(false));
        assert_eq!(wildmatch("[[:digit:]]x", "7x"), Some(true));
    }
}
