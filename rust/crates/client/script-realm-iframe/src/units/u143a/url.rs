//! URL resolution against the page base, mirroring `new URL(input, base).href`.
//!
//! This implements the RFC 3986 resolution core of the WHATWG URL algorithm
//! covering the schemes and shapes script URLs realistically take (absolute
//! `scheme:` URLs, host-relative, and relative references). Inputs that fail
//! WHATWG host parsing, such as an unterminated IPv6 bracket, reject like the
//! TypeScript `TypeError`. Exotic normalization differences of the full
//! living standard are a documented platform-adapter gap.

use super::error::Cause;

fn is_scheme_char(position: usize, c: char) -> bool {
    c.is_ascii_alphanumeric() || (position > 0 && matches!(c, '+' | '-' | '.'))
}

/// Split off a leading RFC 3986 scheme, e.g. `https:`.
fn scheme_end(input: &str) -> Option<usize> {
    for (index, c) in input.char_indices() {
        if c == ':' {
            return if index > 0 { Some(index) } else { None };
        }
        if !is_scheme_char(index, c) {
            return None;
        }
    }
    None
}

struct Parts {
    scheme: String,
    authority: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl Parts {
    fn serialize(&self) -> String {
        let mut out = format!("{}:", self.scheme);
        if let Some(authority) = &self.authority {
            out.push_str("//");
            out.push_str(authority);
        }
        out.push_str(&self.path);
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        if let Some(fragment) = &self.fragment {
            out.push('#');
            out.push_str(fragment);
        }
        out
    }
}

fn invalid(input: &str) -> Cause {
    Cause::message(format!("Invalid URL: '{input}'"))
}

/// Validate host characters the WHATWG parser rejects: an IPv6 opening
/// bracket without its closing bracket, and spaces inside the authority.
fn validate_authority(input: &str, authority: &str) -> Result<(), Cause> {
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    if host.contains('[') != host.contains(']') || authority.contains(' ') {
        return Err(invalid(input));
    }
    Ok(())
}

fn parse_absolute(input: &str) -> Result<Parts, Cause> {
    let end = scheme_end(input).ok_or_else(|| invalid(input))?;
    let scheme = input[..end].to_ascii_lowercase();
    let rest = &input[end + 1..];
    let (without_fragment, fragment) = match rest.split_once('#') {
        Some((head, tail)) => (head, Some(tail.to_string())),
        None => (rest, None),
    };
    let (without_query, query) = match without_fragment.split_once('?') {
        Some((head, tail)) => (head, Some(tail.to_string())),
        None => (without_fragment, None),
    };
    let (authority, path) = if let Some(stripped) = without_query.strip_prefix("//") {
        let slash = stripped.find('/').unwrap_or(stripped.len());
        let authority = &stripped[..slash];
        validate_authority(input, authority)?;
        if authority.is_empty() {
            return Err(invalid(input));
        }
        (Some(authority.to_string()), stripped[slash..].to_string())
    } else {
        (None, without_query.to_string())
    };
    Ok(Parts {
        scheme,
        authority,
        path: remove_dot_segments(&path),
        query,
        fragment,
    })
}

fn remove_dot_segments(path: &str) -> String {
    let mut output: Vec<&str> = Vec::new();
    let absolute = path.starts_with('/');
    let trailing_slash = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
    for segment in path.split('/') {
        match segment {
            "." => {}
            ".." => {
                output.pop();
            }
            other => output.push(other),
        }
    }
    let mut joined = output.join("/");
    if absolute && !joined.starts_with('/') {
        joined.insert(0, '/');
    }
    if trailing_slash && !joined.ends_with('/') {
        joined.push('/');
    }
    joined
}

fn merge_paths(base_path: &str, relative_path: &str) -> String {
    match base_path.rfind('/') {
        Some(index) => format!("{}{}", &base_path[..=index], relative_path),
        None => relative_path.to_string(),
    }
}

/// `new URL(input, base).href`; rejects what the WHATWG parser rejects.
pub fn resolve_url(base: &str, input: &str) -> Result<String, Cause> {
    if scheme_end(input).is_some() {
        return parse_absolute(input).map(|parts| parts.serialize());
    }
    if input.is_empty() {
        return Ok(base.to_string());
    }
    let base_parts = parse_absolute(base).map_err(|_| invalid(base))?;
    if let Some(rest) = input.strip_prefix("//") {
        return parse_absolute(&format!("{}://{}", base_parts.scheme, rest))
            .map(|parts| parts.serialize());
    }
    let (without_fragment, fragment) = match input.split_once('#') {
        Some((head, tail)) => (head, Some(tail.to_string())),
        None => (input, None),
    };
    let (without_query, query) = match without_fragment.split_once('?') {
        Some((head, tail)) => (head, Some(tail.to_string())),
        None => (without_fragment, None),
    };
    let path = if without_query.is_empty() {
        base_parts.path.clone()
    } else if let Some(stripped) = without_query.strip_prefix('/') {
        remove_dot_segments(&format!("/{stripped}"))
    } else {
        remove_dot_segments(&merge_paths(&base_parts.path, without_query))
    };
    let query = if without_query.is_empty() && query.is_none() {
        base_parts.query.clone()
    } else {
        query
    };
    Ok(Parts {
        scheme: base_parts.scheme,
        authority: base_parts.authority,
        path,
        query,
        fragment,
    }
    .serialize())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://localhost:3000/";

    #[test]
    fn root_relative_paths_resolve_against_the_base_origin() {
        assert_eq!(
            resolve_url(BASE, "/plugin.js").unwrap(),
            "http://localhost:3000/plugin.js"
        );
    }

    #[test]
    fn relative_paths_merge_with_the_base_directory() {
        assert_eq!(
            resolve_url("http://localhost:3000/app/index.html", "plugin.js").unwrap(),
            "http://localhost:3000/app/plugin.js"
        );
    }

    #[test]
    fn dot_segments_are_removed() {
        assert_eq!(
            resolve_url("http://localhost:3000/a/b/c.js", "../d.js").unwrap(),
            "http://localhost:3000/a/d.js"
        );
    }

    #[test]
    fn absolute_urls_pass_through_normalized() {
        assert_eq!(
            resolve_url(BASE, "https://cdn.example.com/x.js").unwrap(),
            "https://cdn.example.com/x.js"
        );
    }

    #[test]
    fn malformed_hosts_reject_like_the_whatwg_parser() {
        assert!(resolve_url(BASE, "http://[").is_err());
        assert!(resolve_url(BASE, "http://[::1").is_err());
    }

    #[test]
    fn empty_input_resolves_to_the_base() {
        assert_eq!(resolve_url(BASE, "").unwrap(), BASE);
    }
}
