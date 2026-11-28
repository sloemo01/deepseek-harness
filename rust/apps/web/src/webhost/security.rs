//! Browser security response headers.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, Request, Response, header};
use axum::middleware::Next;

use super::WebHostState;

/// The browser boot is external Rust/WASM plus generated wasm-bindgen glue;
/// no inline script is authorized. `wasm-unsafe-eval` is the minimum WebAssembly
/// evaluation capability and does not permit JavaScript `eval`.
///
/// Temporary exception: `style-src` includes `unsafe-inline` because Leptos
/// components can emit per-node style attributes before the client lane lands
/// its generated stylesheet/class policy. This exception never authorizes
/// inline scripts and must be removed by the client UI lane once styles are
/// fully external/class-based.
pub const CONTENT_SECURITY_POLICY: &str = concat!(
    "default-src 'none'; ",
    "script-src 'self' 'wasm-unsafe-eval'; ",
    "style-src 'self' 'unsafe-inline'; ",
    "img-src 'self' data: blob:; ",
    "font-src 'self'; ",
    "connect-src 'self'; ",
    "worker-src 'self'; ",
    "manifest-src 'self'; ",
    "object-src 'none'; ",
    "base-uri 'none'; ",
    "form-action 'none'; ",
    "frame-ancestors 'none'"
);

pub const PERMISSIONS_POLICY: &str = concat!(
    "accelerometer=(), ambient-light-sensor=(), autoplay=(), battery=(), bluetooth=(), ",
    "camera=(), display-capture=(), document-domain=(), encrypted-media=(), fullscreen=(), ",
    "geolocation=(), gyroscope=(), hid=(), idle-detection=(), local-fonts=(), magnetometer=(), ",
    "microphone=(), midi=(), payment=(), picture-in-picture=(), publickey-credentials-create=(), ",
    "screen-wake-lock=(), serial=(), usb=(), web-share=(), xr-spatial-tracking=()"
);

fn overwrite(headers: &mut axum::http::HeaderMap, name: header::HeaderName, value: &'static str) {
    headers.insert(name, HeaderValue::from_static(value));
}

/// Apply one consistent browser security policy to every response, including
/// errors, API envelopes, upgrades denied before upgrade, static assets, and index.
/// Cross-origin isolation headers are intentionally absent: the v1 WASM client
/// does not require threaded shared memory, so COOP/COEP would be broader than needed.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csp_blocks_inline_script_and_frames() {
        assert!(CONTENT_SECURITY_POLICY.contains("script-src 'self' 'wasm-unsafe-eval'"));
        assert!(!CONTENT_SECURITY_POLICY.contains("script-src 'unsafe-inline'"));
        assert!(CONTENT_SECURITY_POLICY.contains("frame-ancestors 'none'"));
        assert!(CONTENT_SECURITY_POLICY.contains("object-src 'none'"));
    }

    #[test]
    fn wasm_eval_is_not_javascript_eval() {
        assert!(CONTENT_SECURITY_POLICY.contains("'wasm-unsafe-eval'"));
        assert!(!CONTENT_SECURITY_POLICY.contains("'unsafe-eval'"));
    }
}
