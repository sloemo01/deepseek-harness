//! Local application documents and authenticated Host forwarding.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use dsh_prelude::{anyhow::Result, async_trait};

const BOOT: &str = "<script>globalThis.__DSH_BOOT_READY__ = Promise.withResolvers()</script>";

fn mime_type(extension: &str) -> &'static str {
    match extension {
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".svg" => "image/svg+xml",
        ".json" => "application/json",
        ".woff2" => "font/woff2",
        ".png" => "image/png",
        ".ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebRequest {
    pub method: String,
    pub url: String,
    /// Header names are lowercase in this platform-neutral representation.
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

impl WebRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".into(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

impl WebResponse {
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: None,
        }
    }
    pub fn body(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: BTreeMap::from([("content-type".into(), content_type.into())]),
            body: Some(body),
        }
    }
}

fn normalize_absolute(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

fn resolve_local_target(root: &Path, pathname: &str) -> (PathBuf, PathBuf) {
    let relative = if pathname == "/" {
        "/index.html"
    } else {
        pathname
    };
    let target = normalize_absolute(&root.join(format!(".{relative}")));
    (target, normalize_absolute(root))
}

/// Read an application-owned static asset; the index waits for asynchronous Host injections.
pub async fn serve_web_document(request: &WebRequest, root: &Path) -> Result<WebResponse> {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return Ok(WebResponse::empty(405));
    }
    let url = url::Url::parse(&request.url)?;
    let pathname = match percent_decode(url.path()) {
        Some(pathname) => pathname,
        None => return Ok(WebResponse::empty(400)),
    };
    let (target, directory) = resolve_local_target(root, &pathname);
    if !target.starts_with(&directory) || target == directory {
        return Ok(WebResponse::empty(403));
    }
    let body = match tokio::fs::read(&target).await {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WebResponse::empty(404));
        }
        Err(error) => return Err(error.into()),
    };
    let content = if pathname == "/" || pathname == "/index.html" {
        String::from_utf8(body)?
            .replacen("<head>", &format!("<head>{BOOT}"), 1)
            .into_bytes()
    } else {
        body
    };
    let extension = target
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    Ok(WebResponse {
        status: 200,
        headers: BTreeMap::from([("content-type".into(), mime_type(&extension).into())]),
        body: if request.method == "HEAD" {
            None
        } else {
            Some(content)
        },
    })
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            output.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

/// Cookie store operations used to remove legacy Host authentication cookies.
#[async_trait]
pub trait HostCookieStore: Send + Sync {
    async fn get(&self, url: &str) -> Result<Vec<String>>;
    async fn remove(&self, url: &str, name: &str) -> Result<()>;
}

/// Remove every `dsh-auth-*` cookie left in a store for the Host's hostname.
pub async fn remove_legacy_host_cookies(cookies: &dyn HostCookieStore, url: &str) -> Result<()> {
    let origin = url::Url::parse(url)?.origin().ascii_serialization();
    for name in cookies.get(&origin).await? {
        if name.starts_with("dsh-auth-") {
            cookies.remove(&origin, &name).await?;
        }
    }
    Ok(())
}

const WITHHELD_RESPONSE_HEADERS: [&str; 11] = [
    "set-cookie",
    "content-encoding",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "upgrade",
    "proxy-authenticate",
    "proxy-authorization",
];

/// Authenticated Host transport used by the native shell protocol owner.
#[async_trait]
pub trait HostFetch: Send + Sync {
    async fn fetch(&self, request: WebRequest) -> Result<WebResponse>;
}

/// Forward local application requests to their authenticated Host, preserving method,
/// body, response status and end-to-end caching semantics represented by the shell.
pub async fn forward_web_request(
    request: &WebRequest,
    host: &str,
    cookie: &str,
    transport: &dyn HostFetch,
) -> Result<WebResponse> {
    let source = url::Url::parse(&request.url)?;
    if let Some(origin) = request.headers.get("origin") {
        if origin != "dsh-app://app" {
            return Ok(WebResponse::empty(403));
        }
    }
    let mut target = url::Url::parse(host)?;
    target.set_path(source.path());
    target.set_query(source.query());
    let mut headers = request.headers.clone();
    for name in ["host", "origin", "cookie", "sec-fetch-site"] {
        headers.remove(name);
    }
    headers.insert("cookie".into(), cookie.into());
    let forwarded = WebRequest {
        method: request.method.clone(),
        url: target.to_string(),
        headers,
        body: request.body.clone(),
    };
    let response = transport.fetch(forwarded).await?;
    let mut outgoing = response.headers;
    for name in WITHHELD_RESPONSE_HEADERS {
        outgoing.remove(name);
    }
    if source.path().starts_with("/plugins/") {
        outgoing.insert("cache-control".into(), "no-store".into());
    }
    Ok(WebResponse {
        status: response.status,
        headers: outgoing,
        body: response.body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn serves_index_boot_and_static_types() {
        let root = std::env::temp_dir().join(format!("dsh-webdoc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(
            root.join("index.html"),
            "<html><head></head><body></body></html>",
        )
        .unwrap();
        std::fs::write(root.join("assets/entry.js"), "entryLoaded").unwrap();
        let index = serve_web_document(&WebRequest::get("dsh-app://app/"), &root)
            .await
            .unwrap();
        assert_eq!(index.status, 200);
        assert!(
            String::from_utf8(index.body.unwrap())
                .unwrap()
                .contains("__DSH_BOOT_READY__")
        );
        let entry = serve_web_document(&WebRequest::get("dsh-app://app/assets/entry.js"), &root)
            .await
            .unwrap();
        assert_eq!(
            entry.headers["content-type"],
            "text/javascript; charset=utf-8"
        );
        assert_eq!(entry.body.unwrap(), b"entryLoaded");
        assert_eq!(
            serve_web_document(&WebRequest::get("dsh-app://app/missing.js"), &root)
                .await
                .unwrap()
                .status,
            404
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn percent_decoding_rejects_malformed_escape() {
        assert_eq!(
            percent_decode("/%2e%2e%2fprivate"),
            Some("/../private".into())
        );
        assert_eq!(percent_decode("/%zz"), None);
    }
}
