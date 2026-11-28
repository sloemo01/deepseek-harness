//! Dispatch of viewer requests to the owner's connection, streams, assets, and fork orchestration.
//!
//! This module ports `host/viewer-dispatch.ts`. Rust has no `Request`/`AbortSignal` runtime, so the
//! transport and cancellation seams are explicit native traits; endpoint classification, refusal
//! re-checks around every await, answer bodies, asset admission, and batching limits mirror the
//! TypeScript implementation.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use base64::Engine as _;
use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use futures::{FutureExt, Stream, StreamExt};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use crate::units::u049a::ViewerAnswer;
use crate::units::u049d::{
    STREAM_BATCH_MAX, STREAM_BATCH_WINDOW_MS, STREAM_POLL_HOLD_MS, STREAM_POLL_SLACK_MS,
};

/// Viewer principal comparison uses the canonical identity key, never display data.
pub fn same_actor(left: &ShareRpcActor, right: &ShareRpcActor) -> bool {
    identity_key_of(&IdentityTriple {
        provider_id: left.provider_id.clone(),
        tenant_id: left.tenant_id.clone(),
        subject_id: left.subject_id.clone(),
    }) == identity_key_of(&IdentityTriple {
        provider_id: right.provider_id.clone(),
        tenant_id: right.tenant_id.clone(),
        subject_id: right.subject_id.clone(),
    })
}

/// Read the request object one unary envelope or stream payload addresses.
pub fn viewer_request_target(envelope: &Value) -> Option<&Map<String, Value>> {
    let envelope = envelope.as_object()?;
    let payload = envelope
        .get("payload")
        .and_then(Value::as_object)
        .unwrap_or(envelope);
    let args = payload.get("args").and_then(Value::as_object);
    if let Some(request) = args
        .and_then(|args| args.get("request"))
        .and_then(Value::as_object)
    {
        return Some(request);
    }
    Some(payload)
}

/// The caller's stable identifier for one logical fork request.
pub fn requested_operation_id(envelope: &Value) -> Option<String> {
    let request = viewer_request_target(envelope);
    if let Some(explicit) = request
        .and_then(|request| request.get("operationId"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        return Some(explicit.to_owned());
    }
    let envelope = envelope.as_object()?;
    envelope
        .get("rpcId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(|value| format!("rpc:{value}"))
}

/// The correlation id of one request envelope, when it carries one.
pub fn requested_rpc_id(envelope: &Value) -> Option<String> {
    envelope
        .as_object()?
        .get("rpcId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn safe_integer(value: &Value) -> Option<u64> {
    const MAX_SAFE: u64 = 9_007_199_254_740_991;
    if let Some(value) = value.as_u64() {
        return (value <= MAX_SAFE).then_some(value);
    }
    let value = value.as_f64()?;
    (value >= 0.0 && value.fract() == 0.0 && value <= MAX_SAFE as f64).then_some(value as u64)
}

/// The completed-history prefix one fork request asks its child to branch from.
pub fn requested_boundary(body: &Value) -> Option<u64> {
    viewer_request_target(body)
        .and_then(|request| request.get("atSeq"))
        .and_then(safe_integer)
}

/// The Session one prompt, cancel, or fork envelope names.
pub fn requested_session_id(envelope: &Value) -> Option<String> {
    viewer_request_target(envelope)
        .and_then(|request| request.get("sessionId"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The ordinary Session a `session/page` or `session/follow` request addresses.
pub fn requested_address_session(envelope: &Value) -> Option<String> {
    let address = viewer_request_target(envelope)
        .and_then(|request| request.get("address"))
        .and_then(Value::as_object)?;
    if address.get("kind").and_then(Value::as_str) != Some("session") {
        return None;
    }
    address
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Every request the viewer sends through the Relay to its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerRequest {
    Call {
        path: String,
        body: Value,
    },
    StreamOpen {
        id: u64,
        endpoint: String,
        payload: Value,
    },
    StreamNext {
        id: u64,
    },
    StreamCancel {
        id: u64,
    },
    Asset {
        path: String,
    },
}

/// Validate one decoded viewer request using the carrier's exact shapes.
pub fn parse_viewer_request(value: &Value) -> Option<ViewerRequest> {
    let object = value.as_object()?;
    match object.get("op").and_then(Value::as_str)? {
        "call" => {
            let path = object.get("path")?.as_str()?;
            let body = object.get("body")?;
            path.starts_with('/').then(|| ViewerRequest::Call {
                path: path.to_owned(),
                body: body.clone(),
            })
        }
        "stream-open" => {
            let id = safe_integer(object.get("id")?).filter(|id| *id > 0)?;
            let endpoint = object
                .get("endpoint")
                .and_then(Value::as_str)
                .filter(|endpoint| !endpoint.is_empty())?;
            let payload = object.get("payload")?;
            Some(ViewerRequest::StreamOpen {
                id,
                endpoint: endpoint.to_owned(),
                payload: payload.clone(),
            })
        }
        "stream-next" => safe_integer(object.get("id")?)
            .filter(|id| *id > 0)
            .map(|id| ViewerRequest::StreamNext { id }),
        "stream-cancel" => safe_integer(object.get("id")?)
            .filter(|id| *id > 0)
            .map(|id| ViewerRequest::StreamCancel { id }),
        "asset" => Some(ViewerRequest::Asset {
            path: object.get("path")?.as_str()?.to_owned(),
        }),
        _ => None,
    }
}

/// Refusal answer for an endpoint a share reader may not call.
pub fn viewer_read_only_answer(endpoint: &str) -> ViewerAnswer {
    ViewerAnswer {
        status: 403,
        body: json!({
            "ok": false,
            "error": {
                "code": "liveshare/read-only",
                "message": format!("liveshare: {endpoint} is not readable through a share"),
                "details": {},
            }
        }),
    }
}

/// Native owner response returned by the connection seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerHttpResponse {
    pub status: u16,
    pub text: String,
}

/// Peer object scoped by the owner connection. It is intentionally opaque outside the adapter.
pub type ViewerPeer = Arc<dyn std::any::Any + Send + Sync>;

/// Shared-fetch seam the native Connection implements.
#[async_trait]
pub trait ViewerOwnerFetch: Send + Sync {
    async fn fetch(
        &self,
        url: &str,
        body: &Value,
        peer: &ViewerPeer,
        cancel: Option<&CancellationToken>,
    ) -> Result<OwnerHttpResponse, String>;
}

/// Connection seam: `/api` selects the shared handler namespace.
pub trait ViewerConnectionPort: Send + Sync {
    fn create_shared_fetch_handler(&self, prefix: &str) -> Option<Arc<dyn ViewerOwnerFetch>>;
}

/// One access refusal plus the stable policy reason the dispatch path reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerAccessRefusal {
    pub answer: ViewerAnswer,
    pub reason: String,
}

/// Fork prompt gate result.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerForkPromptDecision {
    Allowed,
    Refused { code: String, message: String },
}

impl ViewerForkPromptDecision {
    pub fn allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// Viewer stream item. Strings are owner/gateway failure descriptions without payloads.
pub type ViewerEventStream = Pin<Box<dyn Stream<Item = Result<Value, String>> + Send>>;

/// Gateway wire-stream seam owned by the Typert gateway migration.
#[async_trait]
pub trait ViewerGatewayPort: Send + Sync {
    async fn open_stream(
        &self,
        endpoint: &str,
        payload: Value,
        peer: &ViewerPeer,
        cancel: CancellationToken,
    ) -> Result<ViewerEventStream, String>;
    fn failure(&self, error: &str) -> Value;
}

/// Fork orchestration seam owned by `viewer-fork`.
#[async_trait]
pub trait ViewerForkPort: Send + Sync {
    async fn answer_fork(
        &self,
        share_id: &str,
        target: &str,
        body: Value,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> ViewerAnswer;
    async fn prepare_cold_child(
        &self,
        child_session_id: &str,
        actor: &ShareRpcActor,
        decision: ViewerForkPromptDecision,
    ) -> ViewerForkPromptDecision;
    fn annotate_session_list(
        &self,
        answer: ViewerAnswer,
        share_id: &str,
        actor: &ShareRpcActor,
    ) -> ViewerAnswer;
    fn lineage_for(&self, share_id: &str, session_id: &str, actor: &ShareRpcActor)
    -> Option<Value>;
    fn with_lineage_answer(&self, answer: ViewerAnswer, lineage: Value) -> ViewerAnswer;
}

/// Lifecycle seam owned by `viewer-lifecycle`.
#[async_trait]
pub trait ViewerDispatchLifecyclePort: Send + Sync {
    fn peer_for(&self, share_id: &str, actor: &ShareRpcActor) -> Option<ViewerPeer>;
    fn share_refusal(&self, share_id: &str, actor: &ShareRpcActor) -> Option<ViewerAnswer>;
    fn access_refusal(
        &self,
        share_id: &str,
        actor: &ShareRpcActor,
        action: &str,
        session_id: &str,
        concrete: bool,
    ) -> Option<ViewerAccessRefusal>;
    fn trusted_state(
        &self,
        share_id: &str,
        actor: &ShareRpcActor,
        action: &str,
        session_id: &str,
    ) -> Option<ViewerAnswer>;
    async fn refresh_admission(&self, share_id: &str, cancel: Option<&CancellationToken>);
    fn begin_call(&self, share_id: &str, actor: &ShareRpcActor, cancel: CancellationToken);
    fn end_call(&self, share_id: &str, actor: &ShareRpcActor);
}

/// Reader dependencies outside lifecycle and fork orchestration.
#[async_trait]
pub trait ViewerReadDispatchPort: Send + Sync {
    fn connection(&self) -> Option<Arc<dyn ViewerConnectionPort>>;
    fn gateway(&self) -> Option<Arc<dyn ViewerGatewayPort>>;
    fn shared_session_ids(&self, share_id: &str) -> Option<Vec<String>>;
    fn source_refusal(&self, share_id: &str, session_id: &str) -> Option<String>;
    async fn prepare_source(&self, session_id: &str) -> Result<(), String>;
    fn prepare_source_for_reader(&self, share_id: &str);
    /// Whether this composition exposes the owner asset reader at all.
    fn has_read_asset(&self) -> bool {
        true
    }
    async fn read_asset(&self, path: &str, peer: &ViewerPeer) -> ViewerAnswer;
    fn fork_prompt_decision(
        &self,
        child_session_id: &str,
        actor: &ShareRpcActor,
    ) -> ViewerForkPromptDecision;
    fn debug(&self) -> bool;
}

/// Dependency bundle for viewer dispatch.
#[derive(Clone)]
pub struct ViewerDispatchDeps {
    pub host: Arc<dyn ViewerReadDispatchPort>,
    pub lifecycle: Arc<dyn ViewerDispatchLifecyclePort>,
    pub fork: Arc<dyn ViewerForkPort>,
}

/// Future of one owned stream pull. It owns the stream while in flight, exactly as the TypeScript
/// `stream.pending` promise does; a timeout therefore leaves the pull intact rather than cancelling it.
type StreamPullFuture =
    Pin<Box<dyn Future<Output = (Option<Result<Value, String>>, ViewerEventStream)> + Send>>;

enum StreamPullState {
    Idle(ViewerEventStream),
    Pulling(StreamPullFuture),
    /// A settled end or failure left in the pending slot by batch draining. Re-reading it is exact:
    /// JavaScript promises keep their settlement, and the next poll answers with the same outcome.
    Settled {
        result: Option<Result<Value, String>>,
        source: ViewerEventStream,
    },
}

struct OpeningDispatchStream {
    actor: ShareRpcActor,
    cancel: CancellationToken,
}

/// One open stream owned by dispatch while the cross-lane lifecycle adapter is absent.
struct OpenDispatchStream {
    actor: ShareRpcActor,
    cancel: CancellationToken,
    pull: Arc<tokio::sync::Mutex<Option<StreamPullState>>>,
    last_polled: Mutex<Instant>,
}

enum OwnedPull {
    Value(Value),
    Failure(String),
    End,
    Pending,
    Busy,
}

enum PullRace {
    Settled((Option<Result<Value, String>>, ViewerEventStream)),
    TimedOut,
    Cancelled,
}

/// Race one stream pull against its bounded hold while preserving an unanswered pull for the next poll.
async fn pull_owned_stream(
    stream: &Arc<OpenDispatchStream>,
    hold_ms: u64,
    cancel: Option<&CancellationToken>,
    preserve_settled_non_value: bool,
) -> Result<OwnedPull, String> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err("Viewer request cancelled".to_owned());
    }
    let state = {
        let mut pull = stream.pull.lock().await;
        pull.take()
    };
    let mut pending = match state {
        Some(StreamPullState::Idle(source)) => source.into_future().boxed(),
        Some(StreamPullState::Pulling(pending)) => pending,
        Some(StreamPullState::Settled { result, source }) => {
            let mut pull = stream.pull.lock().await;
            *pull = Some(StreamPullState::Settled {
                result: result.clone(),
                source,
            });
            drop(pull);
            return Ok(match result {
                None => OwnedPull::End,
                Some(Ok(value)) => OwnedPull::Value(value),
                Some(Err(error)) => OwnedPull::Failure(error),
            });
        }
        None => return Ok(OwnedPull::Busy),
    };
    let raced = tokio::select! {
        result = &mut pending => PullRace::Settled(result),
        _ = tokio::time::sleep(Duration::from_millis(hold_ms)) => PullRace::TimedOut,
        _ = stream.cancel.cancelled() => PullRace::Cancelled,
        _ = async {
            if let Some(cancel) = cancel {
                cancel.cancelled().await;
            }
        }, if cancel.is_some() => PullRace::Cancelled,
    };
    let cancelled = matches!(&raced, PullRace::Cancelled);
    match raced {
        PullRace::Settled((item, source)) => {
            let mut pull = stream.pull.lock().await;
            let outcome = match item.clone() {
                None => OwnedPull::End,
                Some(Ok(value)) => OwnedPull::Value(value),
                Some(Err(error)) => OwnedPull::Failure(error),
            };
            *pull = if preserve_settled_non_value && !matches!(&outcome, OwnedPull::Value(_)) {
                Some(StreamPullState::Settled {
                    result: item,
                    source,
                })
            } else {
                Some(StreamPullState::Idle(source))
            };
            drop(pull);
            Ok(outcome)
        }
        PullRace::TimedOut | PullRace::Cancelled => {
            let mut pull = stream.pull.lock().await;
            if pull.is_none() {
                *pull = Some(StreamPullState::Pulling(pending));
            }
            drop(pull);
            if cancelled {
                Err("Viewer request cancelled".to_owned())
            } else {
                Ok(OwnedPull::Pending)
            }
        }
    }
}

/// Stream registry. The lifecycle owner can replace this store, but identity, replacement, and
/// release semantics are part of dispatch behavior and therefore live behind one narrow type here.
#[derive(Default)]
struct DispatchStreamStore {
    streams: Mutex<HashMap<(String, u64), Arc<OpenDispatchStream>>>,
    openings: Mutex<HashMap<(String, u64), Arc<OpeningDispatchStream>>>,
}

impl DispatchStreamStore {
    fn stream_actor_of(&self, share_id: &str, id: u64) -> Option<ShareRpcActor> {
        self.streams
            .lock()
            .ok()?
            .get(&(share_id.to_owned(), id))
            .map(|stream| stream.actor.clone())
    }

    fn opening_actor_of(&self, share_id: &str, id: u64) -> Option<ShareRpcActor> {
        self.openings
            .lock()
            .ok()?
            .get(&(share_id.to_owned(), id))
            .map(|opening| opening.actor.clone())
    }

    fn actor_of(&self, share_id: &str, id: u64) -> Option<ShareRpcActor> {
        self.stream_actor_of(share_id, id)
            .or_else(|| self.opening_actor_of(share_id, id))
    }

    fn get(&self, share_id: &str, id: u64) -> Option<Arc<OpenDispatchStream>> {
        self.streams
            .lock()
            .ok()?
            .get(&(share_id.to_owned(), id))
            .cloned()
    }

    fn insert(&self, share_id: &str, id: u64, stream: Arc<OpenDispatchStream>) {
        if let Ok(mut streams) = self.streams.lock() {
            if let Some(previous) = streams.insert((share_id.to_owned(), id), stream) {
                previous.cancel.cancel();
            }
        }
    }

    fn reserve_opening(&self, share_id: &str, id: u64, opening: Arc<OpeningDispatchStream>) {
        if let Ok(mut openings) = self.openings.lock() {
            if let Some(previous) = openings.insert((share_id.to_owned(), id), opening) {
                previous.cancel.cancel();
            }
        }
    }

    fn release_opening(&self, share_id: &str, id: u64, opening: &Arc<OpeningDispatchStream>) {
        if let Ok(mut openings) = self.openings.lock() {
            if openings
                .get(&(share_id.to_owned(), id))
                .is_some_and(|current| Arc::ptr_eq(current, opening))
            {
                openings.remove(&(share_id.to_owned(), id));
            }
        }
    }

    fn release(&self, share_id: &str, id: u64) {
        if let Ok(mut openings) = self.openings.lock() {
            if let Some(opening) = openings.remove(&(share_id.to_owned(), id)) {
                opening.cancel.cancel();
            }
        }
        if let Ok(mut streams) = self.streams.lock() {
            if let Some(stream) = streams.remove(&(share_id.to_owned(), id)) {
                stream.cancel.cancel();
            }
        }
    }

    fn is_current(&self, share_id: &str, id: u64, stream: &Arc<OpenDispatchStream>) -> bool {
        self.streams
            .lock()
            .ok()
            .and_then(|streams| streams.get(&(share_id.to_owned(), id)).cloned())
            .is_some_and(|current| Arc::ptr_eq(&current, stream))
            && !stream.cancel.is_cancelled()
    }
}

fn with_fork_lineage_values(block: &Value, lineage: &Value) -> Value {
    let mut record = block.as_object().cloned().unwrap_or_default();
    let as_of = record
        .get("asOfSeq")
        .filter(|value| value.is_number())
        .cloned()
        .unwrap_or_else(|| json!(0));
    let mut values = record
        .get("values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    values.insert("forkLineage".to_owned(), lineage.clone());
    record.insert("asOfSeq".to_owned(), as_of);
    record.insert("values".to_owned(), Value::Object(values));
    Value::Object(record)
}

fn annotate_lineage_frame(
    mut frame: Value,
    endpoint: &str,
    requested: Option<&str>,
    lineage_of: &dyn Fn(&str) -> Option<Value>,
) -> Value {
    let Some(object) = frame.as_object().cloned() else {
        return frame;
    };
    if endpoint == "session/follow" {
        let Some(requested) = requested else {
            return frame;
        };
        let Some(lineage) = lineage_of(requested) else {
            return frame;
        };
        if object.get("type").and_then(Value::as_str) != Some("snapshot") {
            return frame;
        }
        let projections = object.get("projections").cloned().unwrap_or(Value::Null);
        frame["projections"] = with_fork_lineage_values(&projections, &lineage);
        return frame;
    }
    if object.get("type").and_then(Value::as_str) != Some("baseline") {
        return frame;
    }
    let Some(value) = object.get("value").and_then(Value::as_object).cloned() else {
        return frame;
    };
    let Some(projections) = value.get("projections").and_then(Value::as_object).cloned() else {
        return frame;
    };
    let mut annotated = Map::new();
    for (session_id, block) in projections {
        annotated.insert(
            session_id.clone(),
            match lineage_of(&session_id) {
                Some(lineage) => with_fork_lineage_values(&block, &lineage),
                None => block,
            },
        );
    }
    let mut value = value;
    value.insert("projections".to_owned(), Value::Object(annotated));
    frame["value"] = Value::Object(value);
    frame
}

/// Viewer request dispatcher.
pub struct ViewerDispatch {
    deps: ViewerDispatchDeps,
    streams: Arc<DispatchStreamStore>,
}

fn owner_unavailable() -> ViewerAnswer {
    ViewerAnswer {
        status: 503,
        body: json!({"error":"viewer-read-unavailable"}),
    }
}

fn share_not_found(status: u16) -> ViewerAnswer {
    ViewerAnswer {
        status,
        body: json!({"error":"share-not-found"}),
    }
}

fn normalize_target(path: &str) -> (String, String, bool) {
    let base = reqwest::Url::parse("http://liveshare.invalid").expect("static base URL");
    let parsed = reqwest::Url::options()
        .base_url(Some(&base))
        .parse(path)
        .ok();
    if let Some(parsed) = parsed {
        let mut target = parsed.path().to_owned();
        if let Some(query) = parsed.query() {
            target.push('?');
            target.push_str(query);
        }
        let endpoint = parsed.path().strip_prefix("/api/").unwrap_or("").to_owned();
        (target, endpoint, true)
    } else {
        (path.to_owned(), String::new(), false)
    }
}

impl ViewerDispatch {
    pub fn new(deps: ViewerDispatchDeps) -> Self {
        Self {
            deps,
            streams: Arc::new(DispatchStreamStore::default()),
        }
    }

    /// Dispatch one ordinary owner call for one admitted viewer.
    pub async fn dispatch_call(
        &self,
        path: &str,
        body: &Value,
        share_id: &str,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err("Viewer request cancelled".to_owned());
        }
        let Some(connection) = self.deps.host.connection() else {
            return Ok(owner_unavailable());
        };
        let Some(handler) = connection.create_shared_fetch_handler("/api") else {
            return Ok(owner_unavailable());
        };
        let Some(peer) = self.deps.lifecycle.peer_for(share_id, actor) else {
            return Ok(owner_unavailable());
        };
        let response = handler
            .fetch(
                &format!("http://liveshare.internal{path}"),
                body,
                &peer,
                cancel,
            )
            .await
            .map_err(|error| {
                if error.is_empty() {
                    "Viewer request cancelled".to_owned()
                } else {
                    error
                }
            })?;
        let payload = if response.text.is_empty() {
            None
        } else {
            serde_json::from_str::<Value>(&response.text).ok()
        };
        if let Some(payload) = payload {
            return Ok(ViewerAnswer {
                status: response.status,
                body: payload,
            });
        }
        if response.status == 403 || response.status == 404 {
            return Ok(ViewerAnswer {
                status: response.status,
                body: json!({
                    "error": "owner-route-not-shared",
                    "hint": "The owner route is available to the owner only. Register the method as a Typert Remote so LiveShare can authorize the viewer call.",
                }),
            });
        }
        Ok(ViewerAnswer {
            status: response.status,
            body: json!({"error":"invalid-owner-response"}),
        })
    }

    async fn answer_source_write(
        &self,
        share_id: &str,
        action: &'static str,
        path: &str,
        body: &Value,
        actor: &ShareRpcActor,
        source: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        let before = self
            .deps
            .lifecycle
            .access_refusal(share_id, actor, action, source, true);
        if let Some(before) = before {
            if before.reason != "source-write-unavailable" {
                return Ok(before.answer);
            }
            let mut prepared = true;
            if self.deps.host.prepare_source(source).await.is_err() {
                prepared = false;
            }
            if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
                return Ok(refused);
            }
            let after = self
                .deps
                .lifecycle
                .access_refusal(share_id, actor, action, source, true);
            if let Some(after) = after {
                if after.reason == "source-write-unavailable" {
                    let mut body = json!({
                        "error": "source-write-unavailable",
                        "message": "this host could not confine the shared session, so it cannot drive it",
                        "prepared": prepared,
                        "session": "known",
                    });
                    if let Some(reason) = self.deps.host.source_refusal(share_id, source) {
                        body["reason"] = Value::String(reason);
                    }
                    return Ok(ViewerAnswer { status: 403, body });
                }
                return Ok(after.answer);
            }
        }
        self.deps
            .lifecycle
            .refresh_admission(share_id, cancel)
            .await;
        if let Some(refused) = self
            .deps
            .lifecycle
            .trusted_state(share_id, actor, action, source)
        {
            return Ok(refused);
        }
        let answer = self
            .dispatch_call(path, body, share_id, actor, cancel)
            .await?;
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        if let Some(after) = self
            .deps
            .lifecycle
            .access_refusal(share_id, actor, action, source, true)
        {
            if after.reason == "source-write-unavailable" {
                return Ok(ViewerAnswer {
                    status: 403,
                    body: json!({
                        "error":"source-write-unavailable",
                        "message":"the shared session stopped being confined while this request ran",
                    }),
                });
            }
            return Ok(after.answer);
        }
        Ok(answer)
    }

    async fn answer_child_write(
        &self,
        share_id: &str,
        endpoint: &'static str,
        path: &str,
        body: &Value,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        let Some(target) = requested_session_id(body) else {
            return self
                .dispatch_call(path, body, share_id, actor, cancel)
                .await;
        };
        if let Some(refusal) = self
            .deps
            .lifecycle
            .access_refusal(share_id, actor, endpoint, &target, false)
        {
            return Ok(refusal.answer);
        }
        if endpoint == "session/prompt" {
            let decision = self.deps.host.fork_prompt_decision(&target, actor);
            let preparing = matches!(
                &decision,
                ViewerForkPromptDecision::Refused { code, .. } if code == "fork-ceiling-uninstalled"
            );
            let prepared = if preparing {
                self.deps
                    .fork
                    .prepare_cold_child(&target, actor, decision)
                    .await
            } else {
                decision
            };
            if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
                return Ok(refused);
            }
            if let Some(racing) = self
                .deps
                .lifecycle
                .access_refusal(share_id, actor, endpoint, &target, false)
            {
                return Ok(racing.answer);
            }
            if let ViewerForkPromptDecision::Refused { code, message } = prepared {
                tracing::warn!(
                    "[liveshare] child write refused share={} child={} endpoint={} code={} viewer={}",
                    share_id,
                    target,
                    path,
                    code,
                    actor.subject_id
                );
                return Ok(ViewerAnswer {
                    status: 403,
                    body: json!({"error": code, "message": message}),
                });
            }
        }
        self.deps
            .lifecycle
            .refresh_admission(share_id, cancel)
            .await;
        if let Some(refused) = self
            .deps
            .lifecycle
            .share_refusal(share_id, actor)
            .or_else(|| {
                self.deps
                    .lifecycle
                    .access_refusal(share_id, actor, endpoint, &target, true)
                    .map(|refusal| refusal.answer)
            })
        {
            return Ok(refused);
        }
        self.dispatch_call(path, body, share_id, actor, cancel)
            .await
    }

    async fn answer_call(
        &self,
        share_id: &str,
        path: &str,
        body: &Value,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        let (target, endpoint, _) = normalize_target(path);
        if endpoint == "session/fork" {
            return Ok(self
                .deps
                .fork
                .answer_fork(share_id, &target, body.clone(), actor, cancel)
                .await);
        }
        if endpoint == "session/prompt" || endpoint == "session/cancel" {
            let Some(sources) = self.deps.host.shared_session_ids(share_id) else {
                return Ok(share_not_found(403));
            };
            if let Some(requested) = requested_session_id(body) {
                if sources.iter().any(|source| source == &requested) {
                    return self
                        .answer_source_write(
                            share_id,
                            if endpoint == "session/prompt" {
                                "session/prompt"
                            } else {
                                "session/cancel"
                            },
                            &target,
                            body,
                            actor,
                            &requested,
                            cancel,
                        )
                        .await;
                }
            }
            return self
                .answer_child_write(
                    share_id,
                    if endpoint == "session/prompt" {
                        "session/prompt"
                    } else {
                        "session/cancel"
                    },
                    &target,
                    body,
                    actor,
                    cancel,
                )
                .await;
        }
        if self.deps.host.shared_session_ids(share_id).is_none() {
            return Ok(share_not_found(404));
        }
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        let answer = self
            .dispatch_call(&target, body, share_id, actor, cancel)
            .await?;
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        if endpoint == "session/list" {
            return Ok(self
                .deps
                .fork
                .annotate_session_list(answer, share_id, actor));
        }
        let requested = if endpoint == "session/page" {
            requested_address_session(body)
        } else {
            None
        };
        let lineage =
            requested.and_then(|requested| self.deps.fork.lineage_for(share_id, &requested, actor));
        Ok(match lineage {
            Some(lineage) => self.deps.fork.with_lineage_answer(answer, lineage),
            None => answer,
        })
    }

    async fn answer_stream_open(
        &self,
        share_id: &str,
        id: u64,
        endpoint: &str,
        payload: Value,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        if self.deps.host.shared_session_ids(share_id).is_none() {
            return Ok(share_not_found(404));
        }
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        let Some(gateway) = self.deps.host.gateway() else {
            return Ok(owner_unavailable());
        };
        if let Some(existing) = self.streams.stream_actor_of(share_id, id) {
            if !same_actor(&existing, actor) {
                return Ok(viewer_read_only_answer(endpoint));
            }
            tracing::warn!(
                "[liveshare] viewer stream replaced share={} streamId={} endpoint={} — two viewer pages numbered their streams identically, or the page re-opened this id",
                share_id,
                id,
                endpoint
            );
        }
        if let Some(reserved) = self.streams.opening_actor_of(share_id, id) {
            if !same_actor(&reserved, actor) {
                return Ok(viewer_read_only_answer(endpoint));
            }
        }
        let Some(peer) = self.deps.lifecycle.peer_for(share_id, actor) else {
            return Ok(owner_unavailable());
        };
        self.streams.release(share_id, id);
        let controller = CancellationToken::new();
        let reservation = Arc::new(OpeningDispatchStream {
            actor: actor.clone(),
            cancel: controller.clone(),
        });
        self.streams
            .reserve_opening(share_id, id, reservation.clone());
        let opened = gateway
            .open_stream(endpoint, payload.clone(), &peer, controller.clone())
            .await;
        self.streams.release_opening(share_id, id, &reservation);
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            controller.cancel();
            return Ok(refused);
        }
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            controller.cancel();
            return Err("Viewer request cancelled".to_owned());
        }
        let stream = match opened {
            Ok(stream) => {
                if endpoint == "session/follow" || endpoint == "session/control" {
                    let requested = if endpoint == "session/follow" {
                        requested_address_session(&payload)
                    } else {
                        None
                    };
                    let endpoint_name = endpoint.to_owned();
                    let share_for_lineage = share_id.to_owned();
                    let actor_for_lineage = actor.clone();
                    let fork = self.deps.fork.clone();
                    Box::pin(stream.map(move |frame| {
                        frame.map(|value| {
                            annotate_lineage_frame(
                                value,
                                &endpoint_name,
                                requested.as_deref(),
                                &|session| {
                                    fork.lineage_for(
                                        &share_for_lineage,
                                        session,
                                        &actor_for_lineage,
                                    )
                                },
                            )
                        })
                    })) as ViewerEventStream
                } else {
                    stream
                }
            }
            Err(error) => {
                tracing::warn!(
                    "[liveshare] viewer stream open failed share={} streamId={} endpoint={} cause={}",
                    share_id,
                    id,
                    endpoint,
                    error
                );
                return Ok(ViewerAnswer {
                    status: 200,
                    body: json!({"failure": gateway.failure(&error)}),
                });
            }
        };
        if viewer_read_debug_enabled() {
            tracing::info!(
                "[liveshare] viewer stream open share={} streamId={} endpoint={}",
                share_id,
                id,
                endpoint
            );
        }
        self.streams.insert(
            share_id,
            id,
            Arc::new(OpenDispatchStream {
                actor: actor.clone(),
                cancel: controller,
                pull: Arc::new(tokio::sync::Mutex::new(Some(StreamPullState::Idle(stream)))),
                last_polled: Mutex::new(Instant::now()),
            }),
        );
        Ok(ViewerAnswer {
            status: 200,
            body: json!({"opened": true}),
        })
    }

    async fn answer_stream_next(
        &self,
        share_id: &str,
        id: u64,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        let Some(gateway) = self.deps.host.gateway() else {
            return Ok(ViewerAnswer {
                status: 404,
                body: json!({"error":"stream-not-found"}),
            });
        };
        let Some(stream) = self.streams.get(share_id, id) else {
            if viewer_read_debug_enabled() {
                tracing::info!(
                    "[liveshare] viewer stream missing share={} streamId={}",
                    share_id,
                    id
                );
            }
            return Ok(ViewerAnswer {
                status: 404,
                body: json!({"error":"stream-not-found"}),
            });
        };
        if !same_actor(&stream.actor, actor) {
            return Ok(viewer_read_only_answer("stream-next"));
        }
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            self.streams.release(share_id, id);
            return Ok(refused);
        }
        if let Ok(mut last_polled) = stream.last_polled.lock() {
            *last_polled = Instant::now();
        }
        let started = Instant::now();
        let first = pull_owned_stream(&stream, STREAM_POLL_HOLD_MS, cancel, false).await?;
        let elapsed = started.elapsed();
        if elapsed.as_millis() as u64 > STREAM_POLL_HOLD_MS + STREAM_POLL_SLACK_MS {
            tracing::warn!(
                "[liveshare] viewer stream poll late share={} id={} elapsedMs={} holdMs={} outcome={}",
                share_id,
                id,
                elapsed.as_millis(),
                STREAM_POLL_HOLD_MS,
                match first {
                    OwnedPull::Pending | OwnedPull::Busy => "pending",
                    OwnedPull::Failure(_) => "failure",
                    OwnedPull::End | OwnedPull::Value(_) => "value",
                }
            );
        }
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        if !self.streams.is_current(share_id, id, &stream) {
            return Ok(ViewerAnswer {
                status: 404,
                body: json!({"error":"stream-not-found"}),
            });
        }
        let first = match first {
            OwnedPull::Pending | OwnedPull::Busy => {
                return Ok(ViewerAnswer {
                    status: 200,
                    body: json!({"pending": true}),
                });
            }
            OwnedPull::End => {
                self.streams.release(share_id, id);
                return Ok(ViewerAnswer {
                    status: 200,
                    body: json!({"end": true}),
                });
            }
            OwnedPull::Failure(error) => {
                tracing::warn!(
                    "[liveshare] viewer stream failed share={} streamId={} elapsedMs={} cause={}",
                    share_id,
                    id,
                    started.elapsed().as_millis(),
                    error
                );
                self.streams.release(share_id, id);
                return Ok(ViewerAnswer {
                    status: 200,
                    body: json!({"failure": gateway.failure(&error)}),
                });
            }
            OwnedPull::Value(value) => value,
        };
        let mut values = vec![first];
        while values.len() < STREAM_BATCH_MAX {
            match pull_owned_stream(&stream, STREAM_BATCH_WINDOW_MS, None, true).await? {
                OwnedPull::Value(value) => values.push(value),
                OwnedPull::Pending | OwnedPull::Busy | OwnedPull::End | OwnedPull::Failure(_) => {
                    break;
                }
            }
        }
        if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
            return Ok(refused);
        }
        if !self.streams.is_current(share_id, id, &stream) {
            return Ok(ViewerAnswer {
                status: 404,
                body: json!({"error":"stream-not-found"}),
            });
        }
        Ok(ViewerAnswer {
            status: 200,
            body: json!({"values": values}),
        })
    }

    /// Answer one request for one share.
    pub async fn answer(
        &self,
        share_id: &str,
        request: ViewerRequest,
        actor: &ShareRpcActor,
        cancel: Option<&CancellationToken>,
    ) -> Result<ViewerAnswer, String> {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err("Viewer request cancelled".to_owned());
        }
        if matches!(
            request,
            ViewerRequest::Asset { .. } | ViewerRequest::StreamOpen { .. }
        ) {
            self.deps.host.prepare_source_for_reader(share_id);
        }
        if !matches!(
            request,
            ViewerRequest::Call { .. } | ViewerRequest::Asset { .. }
        ) {
            if let Some(cancelled) = cancel.cloned() {
                let streams = self.streams.clone();
                let share = share_id.to_owned();
                let actor = actor.clone();
                let id = match &request {
                    ViewerRequest::StreamOpen { id, .. }
                    | ViewerRequest::StreamNext { id }
                    | ViewerRequest::StreamCancel { id } => Some(*id),
                    _ => None,
                };
                if let Some(id) = id {
                    tokio::spawn(async move {
                        cancelled.cancelled().await;
                        if streams
                            .actor_of(&share, id)
                            .is_some_and(|opening| same_actor(&opening, &actor))
                        {
                            streams.release(&share, id);
                        }
                    });
                }
            }
        }
        self.deps
            .lifecycle
            .refresh_admission(share_id, cancel)
            .await;
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err("Viewer request cancelled".to_owned());
        }
        let answer = match request {
            ViewerRequest::Call { path, body } => {
                if self.deps.host.debug() {
                    tracing::info!("[liveshare] viewer read share={} path={}", share_id, path);
                }
                let controller = CancellationToken::new();
                self.deps
                    .lifecycle
                    .begin_call(share_id, actor, controller.clone());
                let answer = self
                    .answer_call(share_id, &path, &body, actor, Some(&controller))
                    .await;
                self.deps.lifecycle.end_call(share_id, actor);
                answer?
            }
            ViewerRequest::StreamOpen {
                id,
                endpoint,
                payload,
            } => {
                if self.deps.host.debug() {
                    tracing::info!(
                        "[liveshare] viewer stream open share={} endpoint={}",
                        share_id,
                        endpoint
                    );
                }
                self.answer_stream_open(share_id, id, &endpoint, payload, actor, cancel)
                    .await?
            }
            ViewerRequest::StreamNext { id } => {
                self.answer_stream_next(share_id, id, actor, cancel).await?
            }
            ViewerRequest::StreamCancel { id } => {
                if let Some(stream_actor) = self.streams.actor_of(share_id, id) {
                    if !same_actor(&stream_actor, actor) {
                        return Ok(viewer_read_only_answer("stream-cancel"));
                    }
                }
                if viewer_read_debug_enabled() {
                    tracing::info!(
                        "[liveshare] viewer stream cancel share={} streamId={}",
                        share_id,
                        id
                    );
                }
                self.streams.release(share_id, id);
                ViewerAnswer {
                    status: 200,
                    body: json!({"cancelled": true}),
                }
            }
            ViewerRequest::Asset { path } => {
                if let Some(refused) = self.deps.lifecycle.share_refusal(share_id, actor) {
                    return Ok(refused);
                }
                if !is_viewer_asset_path(&path) {
                    return Ok(ViewerAnswer {
                        status: 404,
                        body: json!({"error":"asset-not-found"}),
                    });
                }
                if !self.deps.host.has_read_asset() {
                    return Ok(ViewerAnswer {
                        status: 503,
                        body: json!({"error":"viewer-page-unavailable"}),
                    });
                }
                let Some(peer) = self.deps.lifecycle.peer_for(share_id, actor) else {
                    return Ok(ViewerAnswer {
                        status: 503,
                        body: json!({"error":"viewer-page-unavailable"}),
                    });
                };
                let started = Instant::now();
                let read = self.deps.host.read_asset(&path, &peer).await;
                let served = if path.is_empty() {
                    without_manifest_link(read)
                } else {
                    read
                };
                if self.deps.host.debug() && served.status == 200 {
                    tracing::info!(
                        "[liveshare] viewer asset share={} path={} bytes={} ms={}",
                        share_id,
                        path,
                        asset_body_bytes(&served.body)
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                        started.elapsed().as_millis()
                    );
                }
                served
            }
        };
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err("Viewer request cancelled".to_owned());
        }
        if self.deps.host.debug() && answer.status != 200 {
            tracing::info!(
                "[liveshare] viewer read refused share={} status={}",
                share_id,
                answer.status
            );
        }
        Ok(answer)
    }
}

/// Build viewer dispatch. This free function mirrors the TypeScript factory name.
pub fn create_viewer_dispatch(deps: ViewerDispatchDeps) -> ViewerDispatch {
    ViewerDispatch::new(deps)
}

/// The viewer channel is request/poll only, so an open stream has no uplink values.
pub fn empty_viewer_uplink() -> ViewerEventStream {
    Box::pin(futures::stream::empty())
}

/// Result of one bounded stream pull.
#[derive(Clone, Debug, PartialEq)]
pub enum PollStreamOutcome<T> {
    Value(T),
    Failure(String),
    Pending,
}

/// Wait for one owned pull, bounded by time or cancellation.
pub async fn poll_stream<T, F>(
    pending: F,
    ms: u64,
    cancel: Option<&CancellationToken>,
) -> Result<PollStreamOutcome<T>, String>
where
    F: std::future::Future<Output = Result<T, String>>,
{
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err("Viewer request cancelled".to_owned());
    }
    tokio::select! {
        result = pending => Ok(match result {
            Ok(value) => PollStreamOutcome::Value(value),
            Err(error) => PollStreamOutcome::Failure(error),
        }),
        _ = tokio::time::sleep(Duration::from_millis(ms)) => Ok(PollStreamOutcome::Pending),
        _ = async { if let Some(cancel) = cancel { cancel.cancelled().await } }, if cancel.is_some() => {
            Err("Viewer request cancelled".to_owned())
        },
    }
}

/// Exact top-level files of the owner's served page the owner answers.
pub const VIEWER_TOP_LEVEL_FILES: [&str; 3] =
    ["manifest.webmanifest", "favicon.svg", "favicon-dark.svg"];

fn has_source_map_extension(path: &str) -> bool {
    let bytes = path.as_bytes();
    let mut at = 0;
    while let Some(offset) = path.get(at..).and_then(|rest| rest.find(".map")) {
        let index = at + offset + 4;
        if index == bytes.len() || matches!(bytes[index], b'?' | b'&') {
            return true;
        }
        at += offset + 1;
    }
    false
}

/// Whether one asset path names a source map.
pub fn names_source_map(path: &str) -> bool {
    if has_source_map_extension(path) {
        return true;
    }
    match dsh_experimental_liveshare_protocol::units::u083a::decode_uri_component(path) {
        Some(decoded) => has_source_map_extension(&decoded),
        None => false,
    }
}

/// Whether one page-relative path names a resource of the served page.
pub fn is_viewer_asset_path(path: &str) -> bool {
    if names_source_map(path) {
        return false;
    }
    if path.is_empty()
        || path == "index.html"
        || path.starts_with("assets/")
        || path.starts_with("plugins/")
    {
        return true;
    }
    let pathname = path.split('?').next().unwrap_or(path);
    VIEWER_TOP_LEVEL_FILES.iter().any(|name| pathname == *name)
}

/// Whether one owner answer body carries a decoded page resource.
pub fn is_viewer_asset_body(body: &Value) -> bool {
    body.as_object().is_some_and(|body| {
        body.get("contentType").and_then(Value::as_str).is_some()
            && body.get("base64").and_then(Value::as_str).is_some()
    })
}

/// Drop the document's manifest link from one served viewer document.
pub fn without_manifest_link(answer: ViewerAnswer) -> ViewerAnswer {
    if answer.status != 200 || !is_viewer_asset_body(&answer.body) {
        return answer;
    }
    let Some(base64_text) = answer.body.get("base64").and_then(Value::as_str) else {
        return answer;
    };
    let Some(content_type) = answer.body.get("contentType").and_then(Value::as_str) else {
        return answer;
    };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(base64_text) else {
        return answer;
    };
    let Ok(html) = String::from_utf8(bytes) else {
        return answer;
    };
    let stripped = html
        .split('\n')
        .filter(|line| !line.contains("rel=\"manifest\""))
        .collect::<Vec<_>>()
        .join("\n");
    if stripped == html {
        return answer;
    }
    ViewerAnswer {
        status: 200,
        body: json!({
            "contentType": content_type,
            "base64": base64::engine::general_purpose::STANDARD.encode(stripped),
        }),
    }
}

/// Whether per-request viewer-read lines are recorded; anomalies log regardless.
pub fn viewer_read_debug_enabled() -> bool {
    std::env::var("LIVESHARE_DEBUG_READS").ok().as_deref() == Some("1")
}

/// Describe one stream cause without carrying payload or credentials.
pub fn describe_viewer_stream_cause(cause: &Value) -> String {
    if let Some(object) = cause.as_object() {
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("object");
        let message = object
            .get("message")
            .and_then(Value::as_str)
            .map(|message| format!(": {message}"))
            .unwrap_or_default();
        return format!("{code}{message}");
    }
    match cause {
        Value::Null => "object".to_owned(),
        Value::Bool(_) => "boolean".to_owned(),
        Value::Number(_) => "number".to_owned(),
        Value::String(_) => "string".to_owned(),
        Value::Array(_) => "object".to_owned(),
        Value::Object(_) => unreachable!(),
    }
}

/// Rust streams are typed, so this predicate is a compile-time marker rather than a runtime
/// `Symbol.asyncIterator` probe. It is retained for parity with the generated migration surface.
pub fn is_async_iterable<T>(_value: &Pin<Box<T>>) -> bool {
    true
}

/// Decoded byte count of one served page resource, measured from its base64 body.
pub fn asset_body_bytes(body: &Value) -> Option<usize> {
    let base64 = body.as_object()?.get("base64")?.as_str()?;
    let padding = if base64.ends_with("==") {
        2
    } else if base64.ends_with('=') {
        1
    } else {
        0
    };
    Some((base64.len() * 3 / 4).saturating_sub(padding))
}

/// Rust analogue of the TypeScript exhaustive-switch trap.
pub fn assert_never(value: &Value) -> ! {
    panic!("liveshare: unhandled viewer request {}", value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classification_helpers_match_envelope_shapes() {
        assert_eq!(
            requested_operation_id(&json!({"payload":{"args":{"request":{"operationId":"op-1"}}}})),
            Some("op-1".into())
        );
        assert_eq!(
            requested_operation_id(&json!({"rpcId":"rpc-1"})),
            Some("rpc:rpc-1".into())
        );
        assert_eq!(
            requested_rpc_id(&json!({"rpcId":"rpc-1"})).as_deref(),
            Some("rpc-1")
        );
        assert_eq!(
            requested_boundary(&json!({"payload":{"args":{"request":{"atSeq":12}}}})),
            Some(12)
        );
        assert_eq!(
            requested_session_id(
                &json!({"payload":{"args":{"request":{"sessionId":"session-1"}}}})
            ),
            Some("session-1".into())
        );
        assert_eq!(
            requested_address_session(
                &json!({"address":{"kind":"session","sessionId":"session-1"}})
            ),
            Some("session-1".into())
        );
    }

    #[test]
    fn viewer_targets_and_requests_follow_the_wire_shapes() {
        let nested = json!({"payload":{"args":{"request":{"operationId":"op","x":1}}}});
        assert_eq!(
            viewer_request_target(&nested).and_then(|target| target.get("x")),
            Some(&json!(1))
        );
        assert_eq!(
            viewer_request_target(&json!({"payload":{"x":2}})).and_then(|target| target.get("x")),
            Some(&json!(2))
        );
        assert_eq!(
            parse_viewer_request(&json!({
                "op":"stream-open","id":7,"endpoint":"session/follow","payload":{"a":1}
            })),
            Some(ViewerRequest::StreamOpen {
                id: 7,
                endpoint: "session/follow".into(),
                payload: json!({"a":1}),
            })
        );
        assert!(parse_viewer_request(&json!({"op":"call","path":"relative","body":{}})).is_none());
        assert!(
            parse_viewer_request(&json!({"op":"stream-open","id":0,"endpoint":"x","payload":{}}))
                .is_none()
        );
    }

    #[test]
    fn asset_paths_refuse_source_maps_including_encoded_forms() {
        assert!(is_viewer_asset_path(""));
        assert!(is_viewer_asset_path("assets/app.js"));
        assert!(is_viewer_asset_path("plugins/a,b/x.js"));
        assert!(is_viewer_asset_path("favicon.svg?v=1"));
        assert!(!is_viewer_asset_path("assets/app.js.map"));
        assert!(!is_viewer_asset_path("assets/app.js%2Emap"));
        assert!(!is_viewer_asset_path("favicon.svg.map"));
        assert!(!is_viewer_asset_path("other.txt"));
    }

    #[test]
    fn manifest_link_is_stripped_only_from_html_documents() {
        let html = "<html>\n<link rel=\"manifest\" href=\"/m\">\n</html>";
        let answer = ViewerAnswer {
            status: 200,
            body: json!({"contentType":"text/html","base64":base64::engine::general_purpose::STANDARD.encode(html)}),
        };
        let stripped = without_manifest_link(answer);
        let encoded = stripped.body.get("base64").and_then(Value::as_str).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), "<html>\n</html>");
    }

    #[test]
    fn base64_byte_count_matches_decoded_length() {
        assert_eq!(asset_body_bytes(&json!({"base64":"AAAA"})), Some(3));
        assert_eq!(asset_body_bytes(&json!({"base64":"AAA="})), Some(2));
        assert_eq!(asset_body_bytes(&json!({"base64":"AA=="})), Some(1));
    }
}
