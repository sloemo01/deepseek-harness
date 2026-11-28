use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use dsh_prelude::anyhow;
use url::Url;

use super::*;
use crate::units::u009b::model::{AuthRequirement, Config, LivePeer, NeverAbort, StaticRequest};

fn block_on<T>(future: impl Future<Output = T>) -> T {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

struct Dist {
    root: PathBuf,
}

impl Dist {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "dsh-frontend-static-test-{}-{}",
            std::process::id(),
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        fs::create_dir(&root).expect("create dist fixture");
        fs::write(root.join("index.html"), "<head></head><body>shell</body>").expect("index");
        fs::write(root.join("app.js"), "export {}").expect("app");
        fs::write(root.join("client-12345678_bg.wasm"), "WASM").expect("wasm");
        fs::write(root.join("font-abcd1234.woff2"), "FONT").expect("font");
        fs::write(root.join("preview.html"), "<body>preview</body>").expect("preview");
        fs::write(root.join("blob.bin"), "BLOB").expect("blob");
        fs::write(root.join("manifest.webmanifest"), "{}").expect("manifest");
        fs::write(root.join("icon-192.png"), "PNG").expect("icon");
        fs::create_dir(root.join("empty")).expect("empty dir");
        Self { root }
    }

    fn resource(&self) -> FallbackResource {
        FallbackResource::new(Config {
            dist_index: self.root.join("index.html").to_string_lossy().into_owned(),
        })
    }
}

impl Drop for Dist {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn request(path: &str) -> StaticRequest {
    StaticRequest::new(
        Method::Get,
        Url::parse(&format!("http://fixture{path}")).expect("url"),
    )
}

struct PassthroughRenderer;

impl IndexRenderer<LivePeer> for PassthroughRenderer {
    fn render_index(&self, html: &str, _peer: &LivePeer) -> Result<String, anyhow::Error> {
        Ok(html.replace("<head>", "<head><script>window.__T__=1</script>"))
    }
}

fn serve(
    resource: &FallbackResource,
    request: &StaticRequest,
) -> Result<StaticResponse, ServeError> {
    block_on(resource.serve(request, &LivePeer, &PassthroughRenderer, &NeverAbort))
}

#[test]
fn serves_assets_with_exact_mime_revalidation_and_head_semantics() {
    let dist = Dist::new();
    let resource = dist.resource();

    let app = serve(&resource, &request("/app.js")).expect("asset");
    assert_eq!(app.status, 200);
    assert_eq!(
        app.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(app.header("cache-control"), Some("no-cache"));
    assert_eq!(
        app.header("etag"),
        Some("W/\"1OsAyJBE_z-5-tq9HMEFoPVInHs\"")
    );
    assert_eq!(app.body, b"export {}");

    let mut head = request("/app.js");
    head.method = Method::Head;
    let head = serve(&resource, &head).expect("head");
    assert_eq!(head.status, 200);
    assert_eq!(
        head.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(head.body.is_empty());

    let mut revalidate = request("/app.js");
    revalidate = revalidate.with_header("if-none-match", "W/\"1OsAyJBE_z-5-tq9HMEFoPVInHs\"");
    let revalidated = serve(&resource, &revalidate).expect("revalidate");
    assert_eq!(revalidated.status, 304);
    assert_eq!(revalidated.header("content-type"), None);
    assert_eq!(revalidated.header("cache-control"), Some("no-cache"));
    assert_eq!(
        revalidated.header("etag"),
        Some("W/\"1OsAyJBE_z-5-tq9HMEFoPVInHs\"")
    );
    assert!(revalidated.body.is_empty());

    fs::write(dist.root.join("app.js"), "export const rebuilt = true").expect("rebuild");
    let rebuilt = serve(&resource, &revalidate).expect("rebuilt asset");
    assert_eq!(rebuilt.status, 200);
    assert_ne!(
        rebuilt.header("etag"),
        Some("W/\"1OsAyJBE_z-5-tq9HMEFoPVInHs\"")
    );
    assert_eq!(rebuilt.body, b"export const rebuilt = true");

    assert_eq!(
        serve(&resource, &request("/blob.bin"))
            .expect("blob")
            .header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(
        serve(&resource, &request("/manifest.webmanifest"))
            .expect("manifest")
            .header("content-type"),
        Some("application/manifest+json")
    );
    assert_eq!(
        serve(&resource, &request("/icon-192.png"))
            .expect("icon")
            .header("content-type"),
        Some("image/png")
    );

    let wasm = serve(&resource, &request("/client-12345678_bg.wasm")).expect("wasm");
    assert_eq!(wasm.header("content-type"), Some("application/wasm"));
    assert_eq!(
        wasm.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert!(
        wasm.header("etag")
            .is_some_and(|etag| etag.starts_with("W/"))
    );
    assert_eq!(
        serve(&resource, &request("/font-abcd1234.woff2"))
            .expect("font")
            .header("content-type"),
        Some("font/woff2")
    );
    assert!(!is_hash_addressed("/assets/app.js"));
    assert!(is_hash_addressed("/assets/client-12345678_bg.wasm"));
}

#[test]
fn renders_only_root_and_index_with_base_before_injected_markup() {
    let dist = Dist::new();
    let resource = dist.resource();

    for path in [
        "/",
        "/index.html",
        "/?view=test",
        "/index.html?token=ordinary-query",
    ] {
        let response = serve(&resource, &request(path)).expect("index");
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(
            response.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(response.header("cache-control"), Some("no-cache"));
        assert_eq!(response.header("etag"), None);
        let html = String::from_utf8(response.body).expect("utf8");
        assert_eq!(html.matches("<base").count(), 1);
        assert!(html.contains("window.__T__=1"));
        assert!(html.contains("shell"));
        assert!(html.find("<base href=\"./\">").unwrap() < html.find("window.__T__=1").unwrap());
    }

    let preview = serve(&resource, &request("/preview.html")).expect("preview");
    assert_eq!(preview.body, b"<body>preview</body>");
    assert_eq!(preview.header("cache-control"), Some("no-cache"));
    assert!(
        preview
            .header("etag")
            .is_some_and(|etag| etag.starts_with("W/"))
    );
}

#[test]
fn auth_selector_requires_only_explicit_index_entries() {
    let dist = Dist::new();
    let resource = dist.resource();
    for path in ["/", "/index.html", "/?view=test"] {
        assert_eq!(
            resource.authorization(&request(path).url).expect("auth"),
            AuthRequirement::Required,
            "{path}"
        );
    }
    for path in [
        "/app.js",
        "/preview.html",
        "/missing.js",
        "/..%2f..%2foutside",
    ] {
        assert_eq!(
            resource.authorization(&request(path).url).expect("auth"),
            AuthRequirement::Anonymous,
            "{path}"
        );
    }
}

#[test]
fn preserves_error_statuses_for_misses_traversal_methods_and_bad_targets() {
    let dist = Dist::new();
    let resource = dist.resource();

    for path in ["/missing.js", "/no/such/route", "/empty", "/app.js/child"] {
        assert_eq!(
            serve(&resource, &request(path)).expect("miss").status,
            404,
            "{path}"
        );
    }
    assert_eq!(
        serve(&resource, &request("/..%2f..%2fetc%2fpasswd"))
            .expect("traversal")
            .status,
        403
    );

    let mut post = request("/app.js");
    post.method = Method::Other("POST".into());
    let post = serve(&resource, &post).expect("post");
    assert_eq!(post.status, 405);
    assert_eq!(post.header("allow"), Some("GET, HEAD"));
    assert!(post.body.is_empty());

    let nul = serve(&resource, &request("/bad%00path"));
    assert!(
        matches!(nul, Err(ServeError::Io(_))),
        "NUL reaches the filesystem failure path"
    );
    assert!(matches!(
        serve(&resource, &request("/bad%zzpath")),
        Err(ServeError::MalformedPathEscape)
    ));
    assert!(matches!(
        serve(&resource, &request("/bad%ffpath")),
        Err(ServeError::MalformedPathEscape)
    ));

    fs::remove_file(dist.root.join("index.html")).expect("remove index");
    for path in ["/", "/index.html"] {
        assert_eq!(
            serve(&resource, &request(path))
                .expect("missing index")
                .status,
            404
        );
    }
}

#[test]
fn abort_and_peer_disposal_reject_before_index_injection() {
    struct Aborted;
    impl AbortSignal for Aborted {
        fn is_aborted(&self) -> bool {
            true
        }
    }
    struct DisposedPeer;
    impl PeerScope for DisposedPeer {
        fn is_disposed(&self) -> bool {
            true
        }
    }

    let dist = Dist::new();
    let resource = dist.resource();
    let renders = AtomicUsize::new(0);
    struct CountingRenderer<'a>(&'a AtomicUsize);
    impl<P> IndexRenderer<P> for CountingRenderer<'_>
    where
        P: ?Sized,
    {
        fn render_index(&self, html: &str, _peer: &P) -> Result<String, anyhow::Error> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(html.to_owned())
        }
    }

    let outcome = block_on(resource.serve(
        &request("/"),
        &LivePeer,
        &CountingRenderer(&renders),
        &Aborted,
    ));
    assert!(matches!(outcome, Err(ServeError::RequestAborted)));
    assert_eq!(renders.load(Ordering::SeqCst), 0);

    let outcome = block_on(resource.serve(
        &request("/"),
        &DisposedPeer,
        &CountingRenderer(&renders),
        &NeverAbort,
    ));
    assert!(matches!(outcome, Err(ServeError::PeerDisposed)));
    assert_eq!(renders.load(Ordering::SeqCst), 0);
}

#[test]
fn document_base_insertion_matches_the_oracle_regex() {
    assert_eq!(
        insert_document_base("<head></head>"),
        "<head><base href=\"./\"></head>"
    );
    assert_eq!(
        insert_document_base("<HEAD data-x='1>'><body>x</body>"),
        "<HEAD data-x='1><base href=\"./\">'><body>x</body>"
    );
    assert_eq!(
        insert_document_base("<html><head class=\"shell\"></head>"),
        "<html><head class=\"shell\"><base href=\"./\"></head>"
    );
    assert_eq!(
        insert_document_base("<body>none</body>"),
        "<body>none</body>"
    );
    assert_eq!(
        insert_document_base("<header><head></head>"),
        "<header><head><base href=\"./\"></head>"
    );
}

#[test]
fn strict_uri_decoding_is_not_form_decoding() {
    assert_eq!(strict_decode_uri_component("/a+b%20c").unwrap(), "/a+b c");
    assert_eq!(
        strict_decode_uri_component("/%e4%b8%ad+d").unwrap(),
        "/中+d"
    );
    assert!(matches!(
        strict_decode_uri_component("/%"),
        Err(ServeError::MalformedPathEscape)
    ));
    assert!(matches!(
        strict_decode_uri_component("/%x0"),
        Err(ServeError::MalformedPathEscape)
    ));
    assert!(matches!(
        strict_decode_uri_component("/%0x"),
        Err(ServeError::MalformedPathEscape)
    ));
}
