//! Owner-side resources of the served viewer page: the rendered index, shell assets,
//! and client plugin bundles, read for a viewer the Relay already authenticated.
//!
//! Behavior port of `host/viewer-assets.ts`. The page is the owner's own web shell, so
//! every byte comes from the services that serve the owner's page: the webserver's
//! resource read for the index and shell assets, and the client module registry for
//! plugin bundles. The resource read receives the reader's own peer, so the index
//! renders that reader's opening access snapshot.

use serde_json::json;

use crate::units::u049a::ViewerAnswer;

/// Placeholder origin the page-relative path is resolved against; only the path and
/// query are read.
pub const ASSET_ORIGIN: &str = "http://viewer.invalid/";

/// Owner answer body for one asset request with status 200.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerAssetBody {
    pub content_type: String,
    /// Resource bytes, base64-encoded so the answer stays JSON on every hop.
    pub base64: String,
}

/// One served-page resource response, as the webserver or the module registry answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerResourceResponse {
    pub status: u16,
    pub ok: bool,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// The reader's own peer scope, opaque to this module: the resource read renders the
/// opening access rows for it.
pub trait ViewerPeer: Send + Sync {
    /// Stable key identifying the peer's principal kind and identity.
    fn peer_key(&self) -> String;
}

/// The services that serve the owner's page.
#[dsh_prelude::async_trait]
pub trait ViewerAssetHost: Send + Sync {
    /// Read one plugin bundle resource; absent when no client module registry is mounted.
    async fn fetch_bundle(
        &self,
        path_and_query: &str,
    ) -> Option<Result<ViewerResourceResponse, String>>;

    /// Read one index or shell asset through the webserver, for the reader's own peer;
    /// absent when no webserver is mounted.
    async fn read_resource(
        &self,
        path_and_query: &str,
        peer: &dyn ViewerPeer,
    ) -> Option<Result<ViewerResourceResponse, String>>;
}

fn asset_answer(content_type: String, body: &[u8]) -> ViewerAnswer {
    use base64::Engine as _;
    ViewerAnswer {
        status: 200,
        body: json!({
            "contentType": content_type,
            "base64": base64::engine::general_purpose::STANDARD.encode(body),
        }),
    }
}

fn unavailable() -> ViewerAnswer {
    ViewerAnswer {
        status: 503,
        body: json!({"error": "viewer-page-unavailable"}),
    }
}

fn not_found(status: u16) -> ViewerAnswer {
    ViewerAnswer {
        status,
        body: json!({"error": "asset-not-found"}),
    }
}

/// Read one served-page resource.
///
/// `path` is a validated page-relative path and query: the index, `assets/...`, or
/// `plugins/...`. The path is resolved against the placeholder origin exactly as the
/// oracle resolves it against `ASSET_ORIGIN` — a leading slash or `..` segment cannot
/// escape the host because only the path-and-query the resolution produces is read.
pub async fn read_viewer_asset(
    host: &dyn ViewerAssetHost,
    path: &str,
    peer: &dyn ViewerPeer,
) -> ViewerAnswer {
    let Ok(target) = reqwest::Url::parse(ASSET_ORIGIN).and_then(|base| base.join(path)) else {
        return not_found(400);
    };
    let path_and_query = match target.query() {
        Some(query) => format!("{}?{query}", target.path()),
        None => target.path().to_owned(),
    };
    if path.starts_with("plugins/") {
        let Some(response) = host.fetch_bundle(&path_and_query).await else {
            return unavailable();
        };
        let Ok(response) = response else {
            return unavailable();
        };
        if !response.ok {
            return not_found(response.status);
        }
        return asset_answer(
            response
                .content_type
                .unwrap_or_else(|| "text/javascript; charset=utf-8".to_owned()),
            &response.body,
        );
    }
    let Some(response) = host.read_resource(&path_and_query, peer).await else {
        return unavailable();
    };
    let Ok(response) = response else {
        return unavailable();
    };
    if !response.ok {
        return not_found(response.status);
    }
    asset_answer(
        response
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_owned()),
        &response.body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestPeer;
    impl ViewerPeer for TestPeer {
        fn peer_key(&self) -> String {
            "share-viewer:test".to_owned()
        }
    }

    struct Host {
        bundle: Option<ViewerResourceResponse>,
        resource: Option<ViewerResourceResponse>,
    }

    #[dsh_prelude::async_trait]
    impl ViewerAssetHost for Host {
        async fn fetch_bundle(
            &self,
            _path: &str,
        ) -> Option<Result<ViewerResourceResponse, String>> {
            self.bundle.clone().map(Ok)
        }
        async fn read_resource(
            &self,
            _path: &str,
            _peer: &dyn ViewerPeer,
        ) -> Option<Result<ViewerResourceResponse, String>> {
            self.resource.clone().map(Ok)
        }
    }

    fn body(bytes: &[u8]) -> ViewerResourceResponse {
        ViewerResourceResponse {
            status: 200,
            ok: true,
            content_type: None,
            body: bytes.to_vec(),
        }
    }

    #[tokio::test]
    async fn plugin_bundles_default_to_javascript() {
        let host = Host {
            bundle: Some(body(b"bundle()")),
            resource: None,
        };
        let answer = read_viewer_asset(&host, "plugins/demo.js", &TestPeer).await;
        assert_eq!(answer.status, 200);
        assert_eq!(
            answer.body,
            json!({"contentType": "text/javascript; charset=utf-8", "base64": "YnVuZGxlKCk="})
        );
    }

    #[tokio::test]
    async fn shell_assets_default_to_octet_stream() {
        let host = Host {
            bundle: None,
            resource: Some(body(b"<html>")),
        };
        let answer = read_viewer_asset(&host, "index.html", &TestPeer).await;
        assert_eq!(answer.status, 200);
        assert_eq!(
            answer.body,
            json!({"contentType": "application/octet-stream", "base64": "PGh0bWw+"})
        );
    }

    #[tokio::test]
    async fn missing_services_and_failed_reads_answer_their_own_status() {
        let host = Host {
            bundle: None,
            resource: None,
        };
        assert_eq!(
            read_viewer_asset(&host, "plugins/demo.js", &TestPeer)
                .await
                .status,
            503
        );
        assert_eq!(
            read_viewer_asset(&host, "index.html", &TestPeer)
                .await
                .status,
            503
        );
        let missing = Host {
            bundle: None,
            resource: Some(ViewerResourceResponse {
                status: 404,
                ok: false,
                content_type: None,
                body: Vec::new(),
            }),
        };
        let answer = read_viewer_asset(&missing, "assets/absent.css", &TestPeer).await;
        assert_eq!(answer.status, 404);
        assert_eq!(answer.body, json!({"error": "asset-not-found"}));
    }
}
