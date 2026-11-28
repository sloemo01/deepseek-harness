//! Browser security response headers and stylesheet policy.
//!
//! The product shell uses external Rust/WASM, generated wasm-bindgen glue, and
//! compile-time stylesheet assets. Responses therefore permit WebAssembly
//! execution but never inline JavaScript or inline CSS.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, Request, Response, header};
use axum::middleware::Next;

use super::WebHostState;

/// Content-Security-Policy for the product shell document.
pub const CONTENT_SECURITY_POLICY: &str = concat!(
    "default-src 'none'; ",
    "script-src 'self' 'wasm-unsafe-eval'; ",
    "style-src 'self'; ",
    "img-src 'self' data: blob:; ",
    "font-src 'self' data:; ",
    "connect-src 'self' ws: wss:; ",
    "worker-src 'self' blob:; ",
    "manifest-src 'self'; ",
    "object-src 'none'; ",
    "base-uri 'self'; ",
    "form-action 'none'; ",
    "frame-ancestors 'none'"
);

/// Alias used by the browser-shell security contract.
pub const WEB_SHELL_CSP: &str = CONTENT_SECURITY_POLICY;

pub const PERMISSIONS_POLICY: &str = concat!(
    "accelerometer=(), ambient-light-sensor=(), autoplay=(), battery=(), bluetooth=(), ",
    "camera=(), display-capture=(), document-domain=(), encrypted-media=(), fullscreen=(), ",
    "geolocation=(), gyroscope=(), hid=(), idle-detection=(), local-fonts=(), magnetometer=(), ",
    "microphone=(), midi=(), payment=(), picture-in-picture=(), publickey-credentials-create=(), ",
    "screen-wake-lock=(), serial=(), usb=(), web-share=(), xr-spatial-tracking=()"
);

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

fn overwrite(headers: &mut axum::http::HeaderMap, name: header::HeaderName, value: &'static str) {
    headers.insert(name, HeaderValue::from_static(value));
}

/// Apply one consistent browser security policy to every response, including
/// errors, API envelopes, upgrades denied before upgrade, static assets, and index.
pub async fn apply(
    State(_state): State<Arc<WebHostState>>,
    request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    overwrite(
        headers,
        header::HeaderName::from_static("content-security-policy"),
        CONTENT_SECURITY_POLICY,
    );
    overwrite(
        headers,
        header::HeaderName::from_static("x-frame-options"),
        "DENY",
    );
    overwrite(
        headers,
        header::HeaderName::from_static("x-content-type-options"),
        "nosniff",
    );
    overwrite(headers, header::REFERRER_POLICY, "no-referrer");
    overwrite(
        headers,
        header::HeaderName::from_static("permissions-policy"),
        PERMISSIONS_POLICY,
    );
    response
}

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
        validate_no_unsafe_inline(CONTENT_SECURITY_POLICY).unwrap();
        assert!(CONTENT_SECURITY_POLICY.contains("script-src 'self' 'wasm-unsafe-eval'"));
        assert!(CONTENT_SECURITY_POLICY.contains("style-src 'self'"));
        assert!(!CONTENT_SECURITY_POLICY.contains("unsafe-inline"));
        assert!(CONTENT_SECURITY_POLICY.contains("frame-ancestors 'none'"));
        assert!(CONTENT_SECURITY_POLICY.contains("object-src 'none'"));
        assert_eq!(WEB_SHELL_SECURITY_HEADERS.x_content_type_options, "nosniff");
    }

    #[test]
    fn wasm_eval_is_not_javascript_eval() {
        assert!(CONTENT_SECURITY_POLICY.contains("'wasm-unsafe-eval'"));
        assert!(!CONTENT_SECURITY_POLICY.contains("'unsafe-eval'"));
    }

    #[test]
    fn shell_html_accepts_the_oracle_shape_and_rejects_inline_css() {
        validate_shell_html(
            "<!doctype html><html><body><div id=\"root\"></div><script type=\"module\" src=\"/src/main.ts\"></script></body></html>",
        )
        .unwrap();
        assert!(validate_shell_html("<div id=\"root\" style=\"color:red\"></div>").is_err());
        assert!(validate_shell_html("<style>body{}</style><div id=\"root\"></div>").is_err());
    }
}
