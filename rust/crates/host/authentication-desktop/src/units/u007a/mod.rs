//! Migration unit `u007a`: Desktop private-credential verifier.
//!
//! The credential is accepted only as exactly one well-formed
//! `dsh-desktop-session` cookie, compared in constant time. It never enters a
//! browser cookie jar; desktop startup supplies it in memory.

/// Parse the semicolon-separated cookie header and return the unique trimmed value.
/// Malformed pairs and duplicate `dsh-desktop-session` cookies are rejected.
pub fn desktop_session_cookie(cookie_header: &str) -> Option<&str> {
    let mut value = None;
    for part in cookie_header.split(';') {
        let Some(equals) = part.find('=') else {
            continue;
        };
        if part[..equals].trim() != "dsh-desktop-session" {
            continue;
        }
        if value.is_some() {
            return None;
        }
        value = Some(part[equals + 1..].trim());
    }
    value
}

fn base64url_43(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn timing_safe_equal_ascii(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.bytes()
        .zip(right.bytes())
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// Authenticate one cookie header against the private expected credential.
pub fn authenticate_desktop_cookie(cookie_header: Option<&str>, expected_secret: &str) -> bool {
    let Some(value) = cookie_header.and_then(desktop_session_cookie) else {
        return false;
    };
    base64url_43(value) && timing_safe_equal_ascii(value, expected_secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_and_malformed_cookies_are_rejected() {
        let secret = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ"; // 43 chars
        assert!(authenticate_desktop_cookie(
            Some(&format!("a=1; dsh-desktop-session={secret}")),
            secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some(&format!(
                "dsh-desktop-session={secret};dsh-desktop-session={secret}"
            )),
            secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some("dsh-desktop-session=too-short"),
            secret
        ));
    }
}
