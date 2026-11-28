//! Viewer request dispatch: fail-closed endpoint admission plus narrow execution facades.

use async_trait::async_trait;
use base64::Engine as _;
use dsh_experimental_liveshare_protocol::units::u083a::ShareRpcActor;
use serde_json::{Value, json};

use crate::units::u049d::{
    ForkRegistry, ForkShareState, ShareCapabilityGroup, ViewerEndpointClass, ViewerPluginAccess,
    ViewerRequest, exposed_endpoints, parse_viewer_request, viewer_endpoint_class,
    viewer_read_only_answer, viewer_request_target,
};

use super::{
    ReaderWriteAction, ShareViewerPrincipal, ViewerAnswer, ViewerLifecycle, ViewerStreamSource,
    open_viewer_stream, write_action_for_endpoint,
};

/// Narrow host facade one dispatched unary call uses. The owner gateway implements the real
/// Remote invocation; this module owns admission, cancellation binding, and wire answers.
#[async_trait]
pub trait ViewerRpcExecutor: Send + Sync {
    async fn execute(
        &self,
        path: &str,
        body: Value,
        principal: &ShareViewerPrincipal,
        call: super::ViewerCall,
    ) -> ViewerAnswer;
}

/// Narrow host facade one decoded asset read uses. It serves the owner shell resource and
/// must already enforce the serving document's base path.
#[async_trait]
pub trait ViewerAssetSource: Send + Sync {
    async fn read(&self, path: &str, principal: &ShareViewerPrincipal)
    -> Option<(String, Vec<u8>)>;
}

fn invalid_request() -> ViewerAnswer {
    ViewerAnswer::error(
        400,
        "invalid-viewer-request",
        "the forwarded viewer request is not readable",
    )
}

fn endpoint_refusal(endpoint: &str) -> ViewerAnswer {
    viewer_read_only_answer(endpoint)
}

fn path_session_id(path: &str, body: &Value) -> Option<String> {
    viewer_request_target(body)
        .and_then(|target| target.get("sessionId"))
        .and_then(Value::as_str)
        .filter(|session| !session.is_empty())
        .map(str::to_owned)
}

/// Whether one endpoint is exposed by this share's plugin policy. Built-in classes never
/// depend on the plugin catalog.
pub fn endpoint_plugin_allowed(
    endpoint: &str,
    offered: &[ShareCapabilityGroup],
    share: &ForkShareState,
) -> bool {
    exposed_endpoints(
        offered,
        share
            .viewer_plugin_access
            .unwrap_or(ViewerPluginAccess::None),
        share.viewer_plugins.as_deref().unwrap_or(&[]),
    )
    .iter()
    .any(|exposed| exposed == endpoint)
}

/// Admit one unary endpoint before dispatch. This is fail closed for owner-only and
/// unclassified rows; reader classes are the rows the complete generated table declares.
pub fn unary_endpoint_admitted(
    endpoint: &str,
    offered: &[ShareCapabilityGroup],
    share: &ForkShareState,
) -> bool {
    match viewer_endpoint_class(endpoint) {
        ViewerEndpointClass::ReaderGlobalRead
        | ViewerEndpointClass::ReaderSessionRead
        | ViewerEndpointClass::ReaderWorkspaceRead
        | ViewerEndpointClass::ReaderFork
        | ViewerEndpointClass::ReaderChildRename
        | ViewerEndpointClass::AlwaysAllowed => true,
        ViewerEndpointClass::ReaderSessionInput => true,
        ViewerEndpointClass::PluginOffered => endpoint_plugin_allowed(endpoint, offered, share),
        ViewerEndpointClass::OwnerOnly => false,
    }
}

/// Sanitize one page-relative asset path. Forward/backtracking, absolute paths, NULs, and
/// backslashes never reach the owner asset layer.
pub fn sanitize_asset_path(path: &str) -> Option<String> {
    if path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Serve one asset as the channel's base64 JSON body, preserving exact bytes across every hop.
pub async fn dispatch_asset(
    source: &dyn ViewerAssetSource,
    principal: &ShareViewerPrincipal,
    path: &str,
) -> ViewerAnswer {
    let Some(path) = sanitize_asset_path(path) else {
        return ViewerAnswer::error(400, "invalid-asset-path", "the asset path is not readable");
    };
    match source.read(&path, principal).await {
        Some((content_type, bytes)) => ViewerAnswer {
            status: 200,
            body: json!({
                "contentType": content_type,
                "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }),
        },
        None => ViewerAnswer::error(404, "asset-not-found", "the asset is not available"),
    }
}

/// Inputs needed to admit and execute one forwarded request.
pub struct ViewerDispatchContext<'a> {
    pub lifecycle: &'a ViewerLifecycle,
    pub share: Option<&'a ForkShareState>,
    pub forks: &'a ForkRegistry,
    pub offered: &'a [ShareCapabilityGroup],
    pub viewer_admitted: bool,
    pub source_confined: bool,
}

/// Dispatch one unary viewer call after lifecycle and endpoint admission. `path` is the
/// client-facing `/api/...` path; the Remote endpoint classification key strips `/api/`.
pub async fn dispatch_viewer_call(
    context: &ViewerDispatchContext<'_>,
    executor: &dyn ViewerRpcExecutor,
    actor: ShareRpcActor,
    path: &str,
    body: Value,
) -> ViewerAnswer {
    let principal = ShareViewerPrincipal {
        share_id: context
            .share
            .map(|share| share.share_id.clone())
            .unwrap_or_default(),
        actor: actor.clone(),
    };
    if let Some(refusal) = context
        .lifecycle
        .share_refusal(
            &principal.share_id,
            context.share,
            &actor,
            context.viewer_admitted,
        )
        .await
    {
        return refusal;
    }
    let Some(share) = context.share else {
        return ViewerAnswer::error(404, "share-not-found", "this share is not published");
    };
    let endpoint = path.strip_prefix("/api/").unwrap_or(path);
    if !unary_endpoint_admitted(endpoint, context.offered, share) {
        return endpoint_refusal(endpoint);
    }
    if let Some(action) = write_action_for_endpoint(endpoint) {
        let Some(session_id) = path_session_id(path, &body) else {
            return ViewerAnswer::error(
                400,
                "missing-session-id",
                "the write request does not name a Session",
            );
        };
        if let Some((refusal, _)) = context
            .lifecycle
            .access_refusal(
                Some(share),
                &principal,
                action,
                &session_id,
                true,
                context.forks,
                context.viewer_admitted,
                context.source_confined,
            )
            .await
        {
            return refusal;
        }
    }
    let call = context.lifecycle.begin_call(&share.share_id, &actor).await;
    let answer = executor.execute(path, body, &principal, call.clone()).await;
    context.lifecycle.end_call(&call).await;
    answer
}

/// Dispatch one complete forwarded viewer request. Stream operations bind to the opening
/// actor on every poll; assets never use endpoint admission because they name owner shell resources.
pub async fn dispatch_viewer_request(
    context: &ViewerDispatchContext<'_>,
    executor: &dyn ViewerRpcExecutor,
    streams: &dyn ViewerStreamSource,
    assets: &dyn ViewerAssetSource,
    actor: ShareRpcActor,
    raw: &Value,
) -> ViewerAnswer {
    let Some(request) = parse_viewer_request(raw) else {
        return invalid_request();
    };
    let share_id = context
        .share
        .map(|share| share.share_id.clone())
        .unwrap_or_default();
    match request {
        ViewerRequest::Call { path, body } => {
            dispatch_viewer_call(context, executor, actor, &path, body).await
        }
        ViewerRequest::StreamOpen {
            id,
            endpoint,
            payload,
        } => {
            let principal = ShareViewerPrincipal {
                share_id: share_id.clone(),
                actor: actor.clone(),
            };
            if let Some(refusal) = context
                .lifecycle
                .share_refusal(&share_id, context.share, &actor, context.viewer_admitted)
                .await
            {
                return refusal;
            }
            let Some(share) = context.share else {
                return ViewerAnswer::error(404, "share-not-found", "this share is not published");
            };
            if !unary_endpoint_admitted(&endpoint, context.offered, share) {
                return endpoint_refusal(&endpoint);
            }
            match open_viewer_stream(
                context.lifecycle,
                streams,
                &share_id,
                id,
                &endpoint,
                payload,
                actor,
            )
            .await
            {
                Ok(()) => ViewerAnswer {
                    status: 200,
                    body: json!({"ok":true}),
                },
                Err(answer) => answer,
            }
        }
        ViewerRequest::StreamNext { id } => {
            match context.lifecycle.poll_stream(&share_id, id, &actor).await {
                Some(_stream) => ViewerAnswer {
                    status: 200,
                    body: json!({"pending":true}),
                },
                None => endpoint_refusal("stream-next"),
            }
        }
        ViewerRequest::StreamCancel { id } => {
            let bound = context
                .lifecycle
                .stream_of(&share_id, id)
                .await
                .is_some_and(|stream| super::viewer::same_actor_public(&stream.actor, &actor));
            if !bound {
                return endpoint_refusal("stream-cancel");
            }
            context.lifecycle.release(&share_id, id).await;
            ViewerAnswer {
                status: 200,
                body: json!({"ok":true}),
            }
        }
        ViewerRequest::Asset { path } => {
            let principal = ShareViewerPrincipal { share_id, actor };
            dispatch_asset(assets, &principal, &path).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn asset_paths_are_page_relative_and_cannot_escape() {
        assert_eq!(sanitize_asset_path("assets/../x"), None);
        assert_eq!(sanitize_asset_path("/index.html"), None);
        assert_eq!(
            sanitize_asset_path("assets//a/./b.js").as_deref(),
            Some("assets/a/b.js")
        );
        assert_eq!(sanitize_asset_path(""), Some(String::new()));
    }

    #[test]
    fn owner_only_endpoints_are_never_admitted() {
        let share = ForkShareState {
            share_id: "s".into(),
            session_ids: vec!["session".into()],
            allows_fork: false,
            viewer_admitted: true,
            session_mode: None,
            stopped: false,
            expires_at: None,
            viewer_plugins: None,
            viewer_plugin_access: None,
        };
        assert!(!unary_endpoint_admitted(
            "liveshareShares/list",
            &[],
            &share
        ));
        assert!(unary_endpoint_admitted("session/page", &[], &share));
    }
}
