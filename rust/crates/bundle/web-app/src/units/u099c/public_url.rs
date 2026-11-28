//! Canonical public HTTP(S) root parsing for prefix-stripping deployments.

/// Parsed advertised root. `href` is normalized to end in `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicUrl {
    pub href: String,
    pub protocol: String,
    pub host: String,
    pub port: Option<u16>,
    pub pathname: String,
}

fn contains_ascii_control_or_space(value: &str) -> bool {
    value.bytes().any(|byte| byte <= 0x20 || byte == 0x7f)
}

fn split_authority(rest: &str) -> (&str, &str) {
    let end = rest
        .char_indices()
        .find_map(|(index, character)| matches!(character, '/' | '\\').then_some(index))
        .unwrap_or(rest.len());
    (&rest[..end], &rest[end..])
}

fn parse_host_port(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.is_empty() {
        return None;
    }
    if let Some(stripped) = authority.strip_prefix('[') {
        let close = stripped.find(']')?;
        let host = stripped[..close].to_ascii_lowercase();
        let remainder = &stripped[close + 1..];
        if remainder.is_empty() {
            return Some((format!("[{host}]"), None));
        }
        let port_text = remainder.strip_prefix(':')?;
        if port_text.is_empty() {
            return None;
        }
        let port = port_text.parse::<u16>().ok()?;
        return Some((format!("[{host}]"), Some(port)));
    }
    if authority.matches(':').count() > 1 {
        // WHATWG requires brackets around IPv6 literals.
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port_text)) => {
            if port_text.is_empty() {
                return None;
            }
            (host, Some(port_text.parse::<u16>().ok()?))
        }
        None => (authority, None),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

fn normalize_path(path: &str) -> String {
    // WHATWG treats backslash as a path separator for HTTP(S).
    let path = path.replace('\\', "/");
    let trailing_slash = path.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    let mut normalized = if segments.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", segments.join("/"))
    };
    if trailing_slash && !normalized.ends_with('/') {
        normalized.push('/');
    }
    normalized
}

/// Parse and canonicalize the advertised public HTTP(S) root.
///
/// This preserves the TypeScript fence before URL normalization: no ASCII
/// whitespace/control characters, no query/fragment, no userinfo (not even an
/// empty user), a nonempty host, and only absolute `http:` or `https:` roots.
pub fn parse_public_url(value: &str, label: &str) -> Result<PublicUrl, String> {
    if contains_ascii_control_or_space(value) {
        return Err(format!(
            "{label} must not contain ASCII whitespace or control characters"
        ));
    }
    let lower = value.to_ascii_lowercase();
    let scheme_len = if lower.starts_with("http://") {
        7
    } else if lower.starts_with("https://") {
        8
    } else {
        return Err(format!(
            "{label} must be an absolute http or https URL of the form http(s)://host[/prefix]"
        ));
    };
    if value.contains('?') || value.contains('#') {
        return Err(format!(
            "{label} must not include a query or fragment (? or #)"
        ));
    }
    let rest = &value[scheme_len..];
    let (authority, raw_path) = split_authority(rest);
    if authority.is_empty() {
        return Err(format!(
            "{label} must name a host after http:// or https://"
        ));
    }
    if authority.contains('@') {
        return Err(format!(
            "{label} must not include credentials (a username or password before @, including an empty user)"
        ));
    }
    let Some((host, port)) = parse_host_port(authority) else {
        return Err(format!("{label} must be an absolute http or https URL"));
    };
    let protocol = if scheme_len == 7 { "http:" } else { "https:" };
    let default_port = if protocol == "http:" { 80 } else { 443 };
    let visible_port = port.filter(|port| *port != default_port);
    let mut pathname = normalize_path(raw_path);
    if !pathname.ends_with('/') {
        pathname.push('/');
    }
    let authority_out = match visible_port {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let href = format!("{}//{}{}", protocol, authority_out, pathname);
    Ok(PublicUrl {
        href,
        protocol: protocol.trim_end_matches(':').to_owned(),
        host,
        port: visible_port,
        pathname,
    })
}

/// Convenience production-label wrapper.
pub fn parse_config_public_url(value: &str) -> Result<PublicUrl, String> {
    parse_public_url(value, "publicUrl")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_trailing_slash_and_default_port() {
        let url = parse_public_url("https://Example.com:443/ui", "publicUrl").unwrap();
        assert_eq!(url.href, "https://example.com/ui/");
    }

    #[test]
    fn rejects_credentials_query_and_space() {
        for value in [
            "https://@example/",
            "https://u:p@example/",
            "https://example/?x",
            "https://example/ a",
        ] {
            assert!(parse_public_url(value, "publicUrl").is_err(), "{value}");
        }
    }

    #[test]
    fn dot_segments_are_normalized() {
        let url = parse_public_url("http://example.com/a/../ui", "x").unwrap();
        assert_eq!(url.href, "http://example.com/ui/");
    }
}
