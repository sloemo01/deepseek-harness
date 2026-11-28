//! Viewer request admission, lifecycle bookkeeping, stream reservations, and dispatch facades.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use futures::{Stream, StreamExt};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::units::u049d::{ForkRegistry, ForkShareState, ViewerSessionMode, is_expired};

use super::{ReaderWriteAction, ReaderWriteAction::*, ShareViewerPrincipal, reader_write_refusal};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_millis() as i64)
        .unwrap_or(0)
}

/// One viewer-facing answer. Carrier JSON preserves these exact fields and status codes.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerAnswer {
    pub status: u16,
    pub body: Value,
}

impl ViewerAnswer {
    pub fn error(status: u16, code: &str, message: &str) -> Self {
        Self {
            status,
            body: json!({"error": code, "message": message}),
        }
    }

    pub fn refused_with_reason(code: &str, reason: &str) -> Self {
        Self {
            status: 403,
            body: json!({"error": code, "reason": reason}),
        }
    }
}

/// How long one open viewer stream may stay unpolled before this host releases it.
pub const VIEWER_STREAM_IDLE_TTL_MS: i64 = 120_000;
/// How often open streams are checked against the idle deadline.
pub const STREAM_SWEEP_INTERVAL_MS: u64 = 30_000;

fn same_actor(left: &ShareRpcActor, right: &ShareRpcActor) -> bool {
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

/// Public identity comparison for dispatch layers; actor keys are canonical identity keys.
pub fn same_actor_public(left: &ShareRpcActor, right: &ShareRpcActor) -> bool {
    same_actor(left, right)
}

/// The refusal one share's own lifecycle applies, whatever a viewer asks through it.
pub fn share_lifecycle_refusal(share: Option<&ForkShareState>) -> Option<ViewerAnswer> {
    let share = share?;
    if share.stopped {
        return Some(ViewerAnswer::error(
            403,
            "share-stopped",
            "this share is stopped",
        ));
    }
    if is_expired(share.expires_at.as_deref(), now_ms()) {
        return Some(ViewerAnswer::error(
            403,
            "share-expired",
            "this share has expired",
        ));
    }
    None
}

/// One stream this reader holds open for a viewer page. The page's id is authoritative,
/// while actor binding is rechecked on every poll.
#[derive(Clone)]
pub struct OpenStream {
    pub share_id: String,
    pub id: u64,
    pub endpoint: String,
    pub actor: ShareRpcActor,
    pub controller: CancellationToken,
    pub last_polled_at: i64,
    pub stream: Arc<Mutex<ViewerEventStream>>,
    pub aborted: Arc<AtomicBool>,
}

impl OpenStream {
    fn new(
        share_id: String,
        id: u64,
        endpoint: String,
        actor: ShareRpcActor,
        controller: CancellationToken,
        stream: ViewerEventStream,
    ) -> Self {
        Self {
            share_id,
            id,
            endpoint,
            actor,
            controller,
            last_polled_at: now_ms(),
            stream: Arc::new(Mutex::new(stream)),
            aborted: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn abort(&self) {
        if !self.aborted.swap(true, Ordering::SeqCst) {
            self.controller.cancel();
        }
    }
}

/// A stream opening reserved before the owner gateway answers. Releasing compares the
/// reservation token, so a late completion can never overwrite a replacement opening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningReservation {
    pub token: String,
    pub share_id: String,
    pub actor: ShareRpcActor,
}

/// One viewer call in flight, tracked so a grant that ends can abort it.
#[derive(Clone)]
pub struct ViewerCall {
    pub share_id: String,
    pub actor: ShareRpcActor,
    pub controller: CancellationToken,
    pub refreshing: Arc<AtomicBool>,
}

impl ViewerCall {
    pub fn abort(&self) {
        self.controller.cancel();
    }
}

#[derive(Default)]
struct ViewerLifecycleState {
    streams: HashMap<(String, u64), OpenStream>,
    openings: HashMap<(String, u64), OpeningReservation>,
    calls: Vec<ViewerCall>,
    child_releases: HashMap<String, Vec<CancellationToken>>,
}

/// Lifecycle state of one viewer reader: streams, calls, reader resources, and share
/// refusals. Closing a share or viewer walks exactly the resources that belong to it.
pub struct ViewerLifecycle {
    state: Arc<Mutex<ViewerLifecycleState>>,
}

impl Default for ViewerLifecycle {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(ViewerLifecycleState::default())),
        }
    }
}

impl Clone for ViewerLifecycle {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
        }
    }
}

impl ViewerLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn share_refusal(
        &self,
        share_id: &str,
        share: Option<&ForkShareState>,
        _actor: &ShareRpcActor,
        viewer_admitted: bool,
    ) -> Option<ViewerAnswer> {
        if let Some(refusal) = share_lifecycle_refusal(share) {
            return Some(refusal);
        }
        let Some(share) = share else { return None };
        if share.share_id != share_id {
            return Some(ViewerAnswer::error(
                404,
                "share-not-found",
                "this share is not published",
            ));
        }
        (!viewer_admitted).then(|| {
            ViewerAnswer::error(
                403,
                "viewer-not-authorized",
                "this share does not admit this viewer",
            )
        })
    }

    /// The share's lifecycle refusal followed by the policy's write refusal.
    pub async fn access_refusal(
        &self,
        share: Option<&ForkShareState>,
        principal: &ShareViewerPrincipal,
        action: ReaderWriteAction,
        session_id: &str,
        concrete: bool,
        forks: &ForkRegistry,
        viewer_admitted: bool,
        source_confined: bool,
    ) -> Option<(ViewerAnswer, String)> {
        if let Some(refusal) = self
            .share_refusal(
                &principal.share_id,
                share,
                &principal.actor,
                viewer_admitted,
            )
            .await
        {
            return Some((refusal, "lifecycle".to_owned()));
        }
        reader_write_refusal(
            share,
            principal,
            action,
            session_id,
            concrete,
            forks,
            viewer_admitted,
            source_confined,
            now_ms(),
        )
        .map(|reason| {
            (
                ViewerAnswer::refused_with_reason("reader-write-refused", &reason),
                reason,
            )
        })
    }

    /// Reserve one stream id before the owner gateway answers. A replacement opening wins.
    pub async fn reserve_opening(
        &self,
        share_id: &str,
        id: u64,
        actor: &ShareRpcActor,
    ) -> OpeningReservation {
        let reservation = OpeningReservation {
            token: uuid::Uuid::new_v4().to_string(),
            share_id: share_id.to_owned(),
            actor: actor.clone(),
        };
        let mut state = self.state.lock().await;
        state
            .openings
            .insert((share_id.to_owned(), id), reservation.clone());
        reservation
    }

    pub async fn opening_of(&self, share_id: &str, id: u64) -> Option<OpeningReservation> {
        self.state
            .lock()
            .await
            .openings
            .get(&(share_id.to_owned(), id))
            .cloned()
    }

    /// Drop one opening only when it is still the reservation held.
    pub async fn release_opening(
        &self,
        share_id: &str,
        id: u64,
        reservation: &OpeningReservation,
    ) -> bool {
        let mut state = self.state.lock().await;
        let key = (share_id.to_owned(), id);
        if state.openings.get(&key) == Some(reservation) {
            state.openings.remove(&key);
            true
        } else {
            false
        }
    }

    /// Record one opened stream, replacing and aborting any stream under the same id.
    pub async fn register_stream(&self, stream: OpenStream) {
        let mut state = self.state.lock().await;
        let key = (stream.share_id.clone(), stream.id);
        if let Some(previous) = state.streams.insert(key, stream) {
            previous.abort();
        }
    }

    pub async fn stream_of(&self, share_id: &str, id: u64) -> Option<OpenStream> {
        self.state
            .lock()
            .await
            .streams
            .get(&(share_id.to_owned(), id))
            .cloned()
    }

    /// Release one stream and the upstream subscription it holds.
    pub async fn release(&self, share_id: &str, id: u64) {
        let mut state = self.state.lock().await;
        let key = (share_id.to_owned(), id);
        if let Some(stream) = state.streams.remove(&key) {
            stream.abort();
        }
        state.openings.remove(&key);
    }

    pub async fn stream_is_current(&self, share_id: &str, id: u64, stream: &OpenStream) -> bool {
        let state = self.state.lock().await;
        state
            .streams
            .get(&(share_id.to_owned(), id))
            .is_some_and(|current| {
                current.endpoint == stream.endpoint
                    && same_actor(&current.actor, &stream.actor)
                    && Arc::ptr_eq(&current.aborted, &stream.aborted)
            })
            && !stream.aborted.load(Ordering::SeqCst)
            && !stream.controller.is_cancelled()
    }

    /// Mark one poll answer and reclaim every stream no page has polled for the idle deadline.
    pub async fn poll_stream(
        &self,
        share_id: &str,
        id: u64,
        actor: &ShareRpcActor,
    ) -> Option<OpenStream> {
        let mut state = self.state.lock().await;
        let key = (share_id.to_owned(), id);
        let current = state.streams.get(&key)?.clone();
        if !same_actor(&current.actor, actor) {
            return None;
        }
        if let Some(stored) = state.streams.get_mut(&key) {
            stored.last_polled_at = now_ms();
        }
        Some(current)
    }

    /// Reclaim idle streams. Returns stream keys so the owner gateway can close upstream subscriptions.
    pub async fn sweep_idle_streams(&self) -> Vec<(String, u64)> {
        let cutoff = now_ms() - VIEWER_STREAM_IDLE_TTL_MS;
        let mut state = self.state.lock().await;
        let keys: Vec<_> = state
            .streams
            .iter()
            .filter(|(_, stream)| stream.last_polled_at < cutoff)
            .map(|(key, _)| key.clone())
            .collect();
        for key in &keys {
            if let Some(stream) = state.streams.remove(key) {
                stream.abort();
            }
        }
        keys
    }

    pub async fn begin_call(&self, share_id: &str, actor: &ShareRpcActor) -> ViewerCall {
        let call = ViewerCall {
            share_id: share_id.to_owned(),
            actor: actor.clone(),
            controller: CancellationToken::new(),
            refreshing: Arc::new(AtomicBool::new(false)),
        };
        self.state.lock().await.calls.push(call.clone());
        call
    }

    pub async fn end_call(&self, call: &ViewerCall) {
        let mut state = self.state.lock().await;
        state.calls.retain(|entry| {
            !(entry.share_id == call.share_id && same_actor(&entry.actor, &call.actor))
        });
    }

    /// Abort every in-flight call for one share, optionally narrowed to one viewer.
    pub async fn cancel_calls(&self, share_id: &str, actor: Option<&ShareRpcActor>) {
        let mut state = self.state.lock().await;
        let mut retained = Vec::with_capacity(state.calls.len());
        for call in state.calls.drain(..) {
            let matches = call.share_id == share_id
                && actor.is_none_or(|actor| same_actor(&call.actor, actor));
            if matches {
                call.abort();
            } else {
                retained.push(call);
            }
        }
        state.calls = retained;
    }

    pub async fn keep_child_release(&self, child_session_id: &str, token: CancellationToken) {
        self.state
            .lock()
            .await
            .child_releases
            .entry(child_session_id.to_owned())
            .or_default()
            .push(token);
    }

    pub async fn release_child_enforcement(&self, child_session_id: &str) {
        if let Some(tokens) = self
            .state
            .lock()
            .await
            .child_releases
            .remove(child_session_id)
        {
            for token in tokens {
                token.cancel();
            }
        }
    }

    /// Close every resource belonging to one share.
    pub async fn close_share(&self, share_id: &str) {
        let mut state = self.state.lock().await;
        let stream_keys: Vec<_> = state
            .streams
            .keys()
            .filter(|key| key.0 == share_id)
            .cloned()
            .collect();
        for key in stream_keys {
            if let Some(stream) = state.streams.remove(&key) {
                stream.abort();
            }
        }
        state.openings.retain(|key, _| key.0 != share_id);
        let mut retained = Vec::new();
        for call in state.calls.drain(..) {
            if call.share_id == share_id {
                call.abort();
            } else {
                retained.push(call);
            }
        }
        state.calls = retained;
    }

    /// Close every resource belonging to one viewer within one share.
    pub async fn close_viewer(&self, share_id: &str, actor: &ShareRpcActor) {
        let mut state = self.state.lock().await;
        let stream_keys: Vec<_> = state
            .streams
            .iter()
            .filter(|(key, stream)| key.0 == share_id && same_actor(&stream.actor, actor))
            .map(|(key, _)| key.clone())
            .collect();
        for key in stream_keys {
            if let Some(stream) = state.streams.remove(&key) {
                stream.abort();
            }
        }
        state
            .openings
            .retain(|key, reservation| key.0 != share_id || !same_actor(&reservation.actor, actor));
        let mut retained = Vec::new();
        for call in state.calls.drain(..) {
            if call.share_id == share_id && same_actor(&call.actor, actor) {
                call.abort();
            } else {
                retained.push(call);
            }
        }
        state.calls = retained;
    }
}

pub type ViewerEventStream = Pin<Box<dyn Stream<Item = Value> + Send>>;

/// Narrow facade the owner gateway implements for stream dispatch. It owns actual
/// subscriptions; lifecycle owns admission, replacement, cancellation, and reclaim order.
#[async_trait]
pub trait ViewerStreamSource: Send + Sync {
    async fn open(
        &self,
        endpoint: &str,
        params: Value,
        principal: &ShareViewerPrincipal,
        cancel: CancellationToken,
    ) -> Result<ViewerEventStream, ViewerAnswer>;
}

/// Open one viewer stream with exact replacement ordering: reserve first, then upstream
/// dispatch, then register or reject. A stale reservation's late answer is aborted.
pub async fn open_viewer_stream(
    lifecycle: &ViewerLifecycle,
    source: &dyn ViewerStreamSource,
    share_id: &str,
    id: u64,
    endpoint: &str,
    params: Value,
    actor: ShareRpcActor,
) -> Result<(), ViewerAnswer> {
    let reservation = lifecycle.reserve_opening(share_id, id, &actor).await;
    let principal = ShareViewerPrincipal {
        share_id: share_id.to_owned(),
        actor: actor.clone(),
    };
    let controller = CancellationToken::new();
    let result = source
        .open(endpoint, params, &principal, controller.clone())
        .await;
    match result {
        Ok(stream) => {
            if lifecycle.release_opening(share_id, id, &reservation).await {
                lifecycle
                    .register_stream(OpenStream::new(
                        share_id.to_owned(),
                        id,
                        endpoint.to_owned(),
                        actor,
                        controller,
                        stream,
                    ))
                    .await;
                Ok(())
            } else {
                controller.cancel();
                Err(ViewerAnswer::error(
                    409,
                    "stream-replaced",
                    "this stream was replaced while opening",
                ))
            }
        }
        Err(answer) => {
            lifecycle.release_opening(share_id, id, &reservation).await;
            Err(answer)
        }
    }
}

/// Poll one open stream, batching the immediate upstream burst. Answers use the carrier's
/// `values`, `value`, `end`, and `pending` shapes in exact stream order.
pub async fn poll_viewer_stream(
    lifecycle: &ViewerLifecycle,
    share_id: &str,
    id: u64,
    actor: &ShareRpcActor,
) -> Result<Value, ViewerAnswer> {
    let Some(stream) = lifecycle.poll_stream(share_id, id, actor).await else {
        return Err(ViewerAnswer::refused_with_reason(
            "liveshare/read-only",
            "stream-next",
        ));
    };
    let mut source = stream.stream.lock().await;
    let first = tokio::time::timeout(
        std::time::Duration::from_millis(crate::units::u049d::STREAM_POLL_HOLD_MS),
        source.next(),
    )
    .await;
    match first {
        Err(_) => Ok(serde_json::json!({"pending": true})),
        Ok(None) => {
            drop(source);
            lifecycle.release(share_id, id).await;
            Ok(serde_json::json!({"end": true}))
        }
        Ok(Some(first)) => {
            let mut batch = crate::units::u049d::StreamBatch::new();
            batch.push(first.clone());
            let window =
                std::time::Duration::from_millis(crate::units::u049d::STREAM_BATCH_WINDOW_MS);
            while batch.values.len() < crate::units::u049d::STREAM_BATCH_MAX {
                match tokio::time::timeout(window, source.next()).await {
                    Ok(Some(value)) if batch.push(value.clone()) => {}
                    Ok(Some(_value)) => {
                        break;
                    }
                    Ok(None) | Err(_) => break,
                }
            }
            let values = batch.take();
            if values.len() == 1 {
                Ok(serde_json::json!({"value": values[0]}))
            } else {
                Ok(serde_json::json!({"values": values}))
            }
        }
    }
}

/// Decide whether one endpoint is a write that must pass the reader-write policy.
pub fn write_action_for_endpoint(endpoint: &str) -> Option<ReaderWriteAction> {
    match endpoint {
        "session/prompt" => Some(Prompt),
        "session/cancel" => Some(Cancel),
        _ => None,
    }
}

/// Input mode needed by the host's reader. Write mode is the only tier that drives sources.
pub fn read_mode_allows_source_write(mode: ViewerSessionMode) -> bool {
    mode == ViewerSessionMode::Write
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(subject: &str) -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "test".into(),
            tenant_id: "default".into(),
            subject_id: subject.into(),
            display_name: None,
            credential: None,
        }
    }

    #[tokio::test]
    async fn replacement_stream_wins_and_idle_reclaims() {
        let lifecycle = ViewerLifecycle::default();
        lifecycle
            .register_stream(OpenStream::new(
                "s".into(),
                1,
                "a".into(),
                actor("u"),
                CancellationToken::new(),
                Box::pin(futures::stream::empty()),
            ))
            .await;
        let first = lifecycle.stream_of("s", 1).await.unwrap();
        lifecycle
            .register_stream(OpenStream::new(
                "s".into(),
                1,
                "b".into(),
                actor("u"),
                CancellationToken::new(),
                Box::pin(futures::stream::empty()),
            ))
            .await;
        assert!(first.aborted.load(Ordering::SeqCst));
        let mut state = lifecycle.state.lock().await;
        state
            .streams
            .get_mut(&("s".into(), 1))
            .unwrap()
            .last_polled_at = now_ms() - VIEWER_STREAM_IDLE_TTL_MS - 1;
        drop(state);
        assert_eq!(lifecycle.sweep_idle_streams().await, vec![("s".into(), 1)]);
        assert!(lifecycle.stream_of("s", 1).await.is_none());
    }

    #[tokio::test]
    async fn viewer_close_is_scoped_by_identity() {
        let lifecycle = ViewerLifecycle::default();
        lifecycle
            .register_stream(OpenStream::new(
                "s".into(),
                1,
                "a".into(),
                actor("u"),
                CancellationToken::new(),
                Box::pin(futures::stream::empty()),
            ))
            .await;
        lifecycle
            .register_stream(OpenStream::new(
                "s".into(),
                2,
                "a".into(),
                actor("v"),
                CancellationToken::new(),
                Box::pin(futures::stream::empty()),
            ))
            .await;
        lifecycle.close_viewer("s", &actor("u")).await;
        assert!(lifecycle.stream_of("s", 1).await.is_none());
        assert!(lifecycle.stream_of("s", 2).await.is_some());
    }
}
