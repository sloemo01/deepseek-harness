//! String case, path, and property formatting helpers.

/// Uppercase the first character of a string.
pub fn capitalize(source: &str) -> String {
    let mut chars = source.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Lowercase the first character of a string.
pub fn uncapitalize(source: &str) -> String {
    let mut chars = source.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Convert dash or underscore delimited lowercase text to camelCase.
///
/// This intentionally follows the source regular expression `[_-][a-z]`:
/// uppercase letters after a delimiter are not transformed.
pub fn camel_case(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut result = String::with_capacity(source.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if (ch == '_' || ch == '-')
            && index + 1 < chars.len()
            && chars[index + 1].is_ascii_lowercase()
        {
            result.push(chars[index + 1].to_ascii_uppercase());
            index += 2;
        } else {
            result.push(ch);
            index += 1;
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Delim,
    Upper,
    Lower,
}

fn tokenize(source: &str, delimiters: &[char], delimiter: char) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut output = String::with_capacity(source.len());
    let mut state = State::Delim;
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            if state == State::Upper {
                if chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_lowercase())
                {
                    output.push(delimiter);
                }
                output.push(ch.to_ascii_lowercase());
            } else {
                if state != State::Delim {
                    output.push(delimiter);
                }
                output.push(ch.to_ascii_lowercase());
            }
            state = State::Upper;
        } else if ch.is_ascii_lowercase() {
            output.push(ch);
            state = State::Lower;
        } else if delimiters.contains(&ch) {
            if state != State::Delim {
                output.push(delimiter);
            }
            state = State::Delim;
        } else {
            output.push(ch);
        }
    }
    output
}

/// Convert text to dash-delimited parameter case.
pub fn param_case(source: &str) -> String {
    tokenize(source, &['-', '_'], '-')
}

/// Convert text to underscore-delimited snake case.
pub fn snake_case(source: &str) -> String {
    tokenize(source, &['-', '_'], '_')
}

/// Runtime alias for [`camel_case`].
pub fn camelize(source: &str) -> String {
    camel_case(source)
}

/// Runtime alias for [`param_case`].
pub fn hyphenate(source: &str) -> String {
    param_case(source)
}

fn is_js_identifier(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

/// Format a property key as a JavaScript member access suffix.
pub fn format_property(key: &str) -> String {
    if is_js_identifier(key) {
        format!(".{key}")
    } else {
        format!(
            "[{}]",
            dsh_prelude::serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into())
        )
    }
}

/// Remove one trailing slash from a path string.
pub fn trim_slash(source: &str) -> String {
    source.strip_suffix('/').unwrap_or(source).to_owned()
}

/// Ensure a path starts with `/` and has no trailing slash.
pub fn sanitize(source: &str) -> String {
    let owned = if source.starts_with('/') {
        source.to_owned()
    } else {
        format!("/{source}")
    };
    trim_slash(&owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_conversion_matches_upstream_examples() {
        assert_eq!(camel_case("foo-bar_baz"), "fooBarBaz");
        assert_eq!(param_case("FooBarHTTPServer"), "foo-bar-http-server");
        assert_eq!(snake_case("foo-barBaz"), "foo_bar_baz");
        assert_eq!(hyphenate("XMLHttpRequest"), "xml-http-request");
    }

    #[test]
    fn property_format_matches_javascript_member_access() {
        assert_eq!(format_property("abc_$"), ".abc_$");
        assert_eq!(format_property("0x"), "[\"0x\"]");
        assert_eq!(trim_slash("/a/"), "/a");
        assert_eq!(sanitize("a/"), "/a");
    }
}
