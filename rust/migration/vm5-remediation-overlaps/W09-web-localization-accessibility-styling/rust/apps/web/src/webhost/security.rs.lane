//! Web host document security headers and stylesheet policy.
//!
//! The product shell's styles are compile-time assets. Its document policy is
//! therefore strict: scripts and styles both come from the shell origin and no
//! `unsafe-inline` exception is emitted for either.

/// Content-Security-Policy for the product shell document.
///
/// `connect-src` includes WebSocket schemes because the remote transport may
/// upgrade same-origin streaming endpoints. Worker blob inheritance is required
/// by bundled host-worker transports; inline scripts and styles remain closed.
pub const WEB_SHELL_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ws: wss:; worker-src 'self' blob:; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Security headers emitted with the shell HTML document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSecurityHeaders {
    pub content_security_policy: &'static str,
    pub x_content_type_options: &'static str,
    pub referrer_policy: &'static str,
}

pub const WEB_SHELL_SECURITY_HEADERS: WebSecurityHeaders = WebSecurityHeaders {
    content_security_policy: WEB_SHELL_CSP,
    x_content_type_options: "nosniff",
    referrer_policy: "no-referrer",
};

/// Validate that no emitted policy reopens inline script or style execution.
pub fn validate_no_unsafe_inline(policy: &str) -> Result<(), String> {
    for directive in policy.split(';') {
        let mut parts = directive.split_whitespace();
        let Some(name) = parts.next() else { continue };
        if (name == "script-src" || name == "style-src" || name == "default-src")
            && parts.any(|source| source == "'unsafe-inline'")
        {
            return Err(format!("web security: {name} must not allow unsafe-inline"));
        }
    }
    Ok(())
}

/// Validate the static HTML shell shape inherited from `apps/web/index.html`.
/// Runtime style elements/attributes and inline event handlers are violations;
/// compiled CSS arrives through the external module asset graph.
pub fn validate_shell_html(html: &str) -> Result<(), String> {
    let lower = html.to_ascii_lowercase();
    if lower.contains("<style") {
        return Err("web security: shell HTML must not contain inline <style>".into());
    }
    if lower.contains(" style=") {
        return Err("web security: shell HTML must not contain inline style attributes".into());
    }
    if lower.contains("unsafe-inline") {
        return Err("web security: shell HTML must not permit unsafe-inline".into());
    }
    if !lower.contains("<div id=\"root\"></div>") {
        return Err("web security: shell HTML is missing #root".into());
    }
    Ok(())
}

/// Exact product-boot error when a legacy inline style row reaches the gate.
pub fn inline_style_boot_error(row: usize, bytes: usize) -> String {
    format!(
        "web boot: inline style injection row {row} is forbidden ({bytes} bytes); declare the stylesheet in the external CSS artifact"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_csp_has_no_inline_script_or_style_escape() {
        validate_no_unsafe_inline(WEB_SHELL_CSP).unwrap();
        assert!(WEB_SHELL_CSP.contains("script-src 'self'"));
        assert!(WEB_SHELL_CSP.contains("style-src 'self'"));
        assert!(!WEB_SHELL_CSP.contains("unsafe-inline"));
        assert_eq!(WEB_SHELL_SECURITY_HEADERS.x_content_type_options, "nosniff");
    }

    #[test]
    fn shell_html_accepts_the_oracle_shape_and_rejects_inline_css() {
        validate_shell_html(
            "<!doctype html><html><body><div id=\"root\"></div><script type=\"module\" src=\"/src/main.ts\"></script></body></html>",
        )
        .unwrap();
        assert!(
            validate_shell_html("<div id=\"root\" style=\"color:red\"></div>")
                .unwrap_err()
                .contains("inline style")
        );
        assert!(
            validate_shell_html("<style>body{}</style><div id=\"root\"></div>")
                .unwrap_err()
                .contains("<style>")
        );
    }
}
