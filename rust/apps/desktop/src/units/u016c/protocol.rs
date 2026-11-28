//! Custom protocol routing and loopback credential rewriting owned by `main.ts`.

use std::collections::HashMap;
use url::Url;

use super::windowing::SCHEME;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellDocumentRoot {
    Renderer,
    WelcomeDesignPlatform,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolRoute {
    ShellDocument { root: ShellDocumentRoot },
    ApplicationDocument,
    ForwardToHost,
    HostUnavailable,
    NotFound,
}

/// Route one `dsh-app:` request. Shell-owned dialogs never pass through the
/// Host; application documents come from the bundled Web frontend; all other
/// application paths are reverse-proxied with the owned Host credential.
pub fn route_custom_protocol(
    url: &str,
    host_ready: bool,
) -> Result<ProtocolRoute, url::ParseError> {
    let url = Url::parse(url)?;
    if url.scheme() != SCHEME {
        return Ok(ProtocolRoute::NotFound);
    }
    match url.host_str() {
        Some("shell") => Ok(ProtocolRoute::ShellDocument {
            root: if url.path() == "/design-platform.css" {
                ShellDocumentRoot::WelcomeDesignPlatform
            } else {
                ShellDocumentRoot::Renderer
            },
        }),
        Some("app") => {
            let path = url.path();
            if path == "/"
                || path == "/index.html"
                || path.starts_with("/assets/")
                || path == "/favicon.svg"
                || path == "/manifest.webmanifest"
            {
                Ok(ProtocolRoute::ApplicationDocument)
            } else if host_ready {
                Ok(ProtocolRoute::ForwardToHost)
            } else {
                Ok(ProtocolRoute::HostUnavailable)
            }
        }
        _ => Ok(ProtocolRoute::NotFound),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebSocketHeadersAction {
    /// Forward without modification.
    Unchanged,
    /// Reject a cross-origin or foreign-renderer socket.
    Cancel,
    /// Forward with these lowercased headers.
    Rewrite(HashMap<String, String>),
}

fn host_with_explicit_port(url: &Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_string(),
    }
}

/// Attach the shell-owned Host cookie only to the primary application frame's
/// loopback WebSocket. A mismatched `Origin` is cancelled because accepting it
/// would let another browser context act with the private credential.
pub fn websocket_headers(
    requested_url: &str,
    host_url: Option<&str>,
    host_cookie: Option<&str>,
    owned_application_contents: bool,
    request_headers: &HashMap<String, String>,
) -> WebSocketHeadersAction {
    let (Some(host_url), Some(host_cookie)) = (host_url, host_cookie) else {
        return WebSocketHeadersAction::Unchanged;
    };
    if !owned_application_contents {
        return WebSocketHeadersAction::Unchanged;
    }
    let (Ok(target), Ok(requested)) = (Url::parse(host_url), Url::parse(requested_url)) else {
        return WebSocketHeadersAction::Unchanged;
    };
    let expected_socket_scheme = if target.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    if requested.scheme() != expected_socket_scheme
        || host_with_explicit_port(&requested) != host_with_explicit_port(&target)
    {
        return WebSocketHeadersAction::Unchanged;
    }
    let mut headers: HashMap<String, String> = request_headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .collect();
    if headers.get("origin").map(String::as_str) != Some("dsh-app://app") {
        return WebSocketHeadersAction::Cancel;
    }
    headers.insert("origin".into(), target.origin().ascii_serialization());
    headers.insert("cookie".into(), host_cookie.to_string());
    headers.insert("sec-fetch-site".into(), "same-origin".into());
    WebSocketHeadersAction::Rewrite(headers)
}

/// Boot payload returned to the primary application document after Host readiness.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BootPayload<T> {
    pub injections: Vec<T>,
    pub stream_base_url: String,
}

/// Compute the stream base URL as `new URL(hostUrl).origin` in the oracle.
pub fn boot_payload<T>(
    host_url: &str,
    injections: Vec<T>,
) -> Result<BootPayload<T>, url::ParseError> {
    let origin = Url::parse(host_url)?.origin().ascii_serialization();
    Ok(BootPayload {
        injections,
        stream_base_url: origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_routes_shell_application_host_and_failures() {
        assert_eq!(
            route_custom_protocol("dsh-app://shell/design-platform.css", true).unwrap(),
            ProtocolRoute::ShellDocument {
                root: ShellDocumentRoot::WelcomeDesignPlatform,
            }
        );
        assert_eq!(
            route_custom_protocol("dsh-app://shell/update-dialog.js", true).unwrap(),
            ProtocolRoute::ShellDocument {
                root: ShellDocumentRoot::Renderer,
            }
        );
        for path in [
            "/",
            "/index.html",
            "/assets/app.js",
            "/favicon.svg",
            "/manifest.webmanifest",
        ] {
            assert_eq!(
                route_custom_protocol(&format!("dsh-app://app{path}"), false).unwrap(),
                ProtocolRoute::ApplicationDocument
            );
        }
        assert_eq!(
            route_custom_protocol("dsh-app://app/api/state", true).unwrap(),
            ProtocolRoute::ForwardToHost
        );
        assert_eq!(
            route_custom_protocol("dsh-app://app/api/state", false).unwrap(),
            ProtocolRoute::HostUnavailable
        );
        assert_eq!(
            route_custom_protocol("dsh-app://other/api/state", true).unwrap(),
            ProtocolRoute::NotFound
        );
    }

    #[test]
    fn websocket_credentials_are_scoped_to_the_owned_application_origin() {
        let headers = HashMap::from([
            ("Origin".to_string(), "dsh-app://app".to_string()),
            ("Sec-WebSocket-Protocol".to_string(), "dsh".to_string()),
        ]);
        let rewritten = websocket_headers(
            "ws://127.0.0.1:3080/stream",
            Some("http://127.0.0.1:3080/"),
            Some("dsh-desktop-session=test-private"),
            true,
            &headers,
        );
        let WebSocketHeadersAction::Rewrite(rewritten) = rewritten else {
            panic!("expected rewritten headers")
        };
        assert_eq!(rewritten.get("origin").unwrap(), "http://127.0.0.1:3080");
        assert_eq!(
            rewritten.get("cookie").unwrap(),
            "dsh-desktop-session=test-private"
        );
        assert_eq!(rewritten.get("sec-fetch-site").unwrap(), "same-origin");
        assert_eq!(rewritten.get("sec-websocket-protocol").unwrap(), "dsh");

        assert_eq!(
            websocket_headers(
                "ws://127.0.0.1:3080/stream",
                Some("http://127.0.0.1:3080/"),
                Some("cookie"),
                false,
                &headers,
            ),
            WebSocketHeadersAction::Unchanged
        );
        assert_eq!(
            websocket_headers(
                "ws://127.0.0.1:3081/stream",
                Some("http://127.0.0.1:3080/"),
                Some("cookie"),
                true,
                &headers,
            ),
            WebSocketHeadersAction::Unchanged
        );
        let foreign = HashMap::from([("origin".to_string(), "https://evil.test".to_string())]);
        assert_eq!(
            websocket_headers(
                "ws://127.0.0.1:3080/stream",
                Some("http://127.0.0.1:3080/"),
                Some("cookie"),
                true,
                &foreign,
            ),
            WebSocketHeadersAction::Cancel
        );
    }

    #[test]
    fn boot_payload_exposes_only_the_loopback_origin() {
        let payload = boot_payload("http://127.0.0.1:3080/path", vec!["injection"]).unwrap();
        assert_eq!(payload.stream_base_url, "http://127.0.0.1:3080");
        assert_eq!(payload.injections, vec!["injection"]);
    }
}
