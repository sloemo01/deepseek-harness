//! Lifecycle state of one viewer reader: streams, calls, reader peers, and share refusals.
//!
//! Every viewer request is admitted against the share's lifecycle here, and every resource a
//! request opens is released from this module. Closing a share or a viewer walks exactly the
//! resources that belong to it. Rust-specific owner services enter through narrow facades rather
//! than through Typert/Electron types.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use futures::{Stream, future::BoxFuture};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::units::u049d::{ForkRegistry, ForkShareState, is_expired};
use crate::units::u061a::ViewerAnswer;

/// How long one open viewer stream may stay unpolled before this host releases it.
pub const VIEWER_STREAM_IDLE_TTL_MS: i64 = 120_000;
/// How often open streams are checked against the idle deadline.
pub const STREAM_SWEEP_INTERVAL_MS: u64 = 30_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_millis() as i64)
        .unwrap_or(0)
}

fn lock_state<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn identity_of(actor: &ShareRpcActor) -> IdentityTriple {
    IdentityTriple {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    }
}

/// Whether two Relay-asserted actors are the same person for authorization purposes.
pub fn same_actor(left: &ShareRpcActor, right: &ShareRpcActor) -> bool {
    identity_key_of(&identity_of(left)) == identity_key_of(&identity_of(right))
}

/// Attribution-safe actor carried in a share-viewer principal. Credentials and avatars never
/// cross into durable Session-log identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareViewerActor {
    pub provider_id: String,
    pub tenant_id: String,
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// One reader of one share, identified by the share and the Relay-asserted identity triple.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareViewerPrincipal {
    pub kind: ShareViewerPrincipalKind,
    pub share_id: String,
    pub actor: ShareViewerActor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "share-viewer")]
pub struct ShareViewerPrincipalKind;

/// Build the principal one reader's calls speak for, copying only authorization and attribution
/// fields the TypeScript principal permits.
pub fn share_viewer_principal(share_id: &str, actor: &ShareRpcActor) -> ShareViewerPrincipal {
    ShareViewerPrincipal {
        kind: ShareViewerPrincipalKind,
        share_id: share_id.to_owned(),
        actor: ShareViewerActor {
            provider_id: actor.provider_id.clone(),
            tenant_id: actor.tenant_id.clone(),
            subject_id: actor.subject_id.clone(),
            display_name: actor.display_name.clone(),
        },
    }
}

/// The two write actions a reader may take on a Session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderWriteAction {
    Prompt,
    Cancel,
}

impl ReaderWriteAction {
    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Prompt => "session/prompt",
            Self::Cancel => "session/cancel",
        }
    }
}

/// The refusal one share's own lifecycle applies, whatever a viewer asks through it.
pub fn share_lifecycle_refusal(share: Option<&ForkShareState>) -> Option<ViewerAnswer> {
    let share = share?;
    if share.stopped {
        return Some(ViewerAnswer::new(
            403,
            json!({"error":"share-stopped","message":"this share is stopped"}),
        ));
    }
    if is_expired(share.expires_at.as_deref(), now_ms()) {
        return Some(ViewerAnswer::new(
            403,
            json!({"error":"share-expired","message":"this share has expired"}),
        ));
    }
    None
}

pub type ViewerEventStream = Pin<Box<dyn Stream<Item = Value> + Send>>;

static NEXT_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

fn next_resource_id() -> u64 {
    NEXT_RESOURCE_ID.fetch_add(1, Ordering::Relaxed)
}

/// One stream this reader holds open for a viewer page.
#[derive(Clone)]
pub struct OpenStream {
    pub share_id: String,
    /// Stream id the page numbered this read under, unique within one share.
    pub id: u64,
    pub endpoint: String,
    /// Identity the stream opened as, re-checked on every poll.
    pub actor: ShareRpcActor,
    pub controller: CancellationToken,
    /// Upstream stream owned by the gateway. Releasing the lifecycle entry drops it.
    pub stream: Arc<Mutex<Option<ViewerEventStream>>>,
    /// When this stream last answered a poll, epoch milliseconds.
    pub last_polled_at: Arc<AtomicU64>,
    instance: u64,
}

impl OpenStream {
    pub fn new(
        share_id: impl Into<String>,
        id: u64,
        endpoint: impl Into<String>,
        actor: ShareRpcActor,
        controller: CancellationToken,
        stream: ViewerEventStream,
    ) -> Self {
        Self {
            share_id: share_id.into(),
            id,
            endpoint: endpoint.into(),
            actor,
            controller,
            stream: Arc::new(Mutex::new(Some(stream))),
            last_polled_at: Arc::new(AtomicU64::new(now_ms().max(0) as u64)),
            instance: next_resource_id(),
        }
    }

    pub fn abort(&self) {
        self.controller.cancel();
        if let Ok(mut stream) = self.stream.lock() {
            stream.take();
        }
    }

    pub fn mark_polled(&self) {
        self.last_polled_at
            .store(now_ms().max(0) as u64, Ordering::Relaxed);
    }
}

/// Minimal peer object the host connection supplies. The owner gateway owns concrete Typert
/// behavior; lifecycle owns only replacement and disposal.
pub trait ViewerPeer: Send + Sync {
    fn aborted(&self) -> bool;
    fn dispose(&self) -> BoxFuture<'static, Result<(), String>>;
}

/// Host Connection seam that creates one peer for one principal.
pub trait ViewerConnection: Send + Sync {
    fn create_peer(&self, principal: ShareViewerPrincipal) -> Arc<dyn ViewerPeer>;
}

/// The Peer one reader of one share speaks for.
#[derive(Clone)]
pub struct ReaderPeer {
    pub share_id: String,
    pub actor: ShareRpcActor,
    pub peer: Arc<dyn ViewerPeer>,
}

/// One viewer call in flight, tracked so a grant that ends can abort it.
#[derive(Clone)]
pub struct ViewerCall {
    pub id: u64,
    pub share_id: String,
    pub actor: ShareRpcActor,
    pub controller: CancellationToken,
    /// Cancellation of the forwarded request. Admission refresh correlates with this token.
    pub signal: CancellationToken,
    pub refreshing: Arc<AtomicBool>,
}

impl ViewerCall {
    pub fn abort(&self) {
        self.controller.cancel();
    }
}

/// A stream opening reserved before the owner gateway answers.
#[derive(Clone)]
pub struct OpeningReservation {
    pub share_id: String,
    pub actor: ShareRpcActor,
    pub controller: CancellationToken,
    token: u64,
}

impl OpeningReservation {
    pub fn new(share_id: impl Into<String>, actor: ShareRpcActor) -> Self {
        Self {
            share_id: share_id.into(),
            actor,
            controller: CancellationToken::new(),
            token: next_resource_id(),
        }
    }
}

type ForkStateOf = Arc<dyn Fn(&str) -> Option<ForkShareState> + Send + Sync>;
type ViewerAdmitted = Arc<dyn Fn(&str, &ShareRpcActor) -> bool + Send + Sync>;
type RefreshAdmission =
    Arc<dyn Fn(String, CancellationToken) -> BoxFuture<'static, ()> + Send + Sync>;
type WriteRefusal = Arc<
    dyn Fn(ShareViewerPrincipal, ReaderWriteAction, &str, bool) -> Option<String> + Send + Sync,
>;
type ForkShareOfChild = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Host services the lifecycle reads. Each optional member has the same meaning as the optional
/// TypeScript `ViewerReadDeps` member: absent means no additional check is invented.
#[derive(Clone, Default)]
pub struct ViewerLifecycleDeps {
    pub connection: Option<Arc<dyn ViewerConnection>>,
    pub fork_state_of: Option<ForkStateOf>,
    pub viewer_still_admitted: Option<ViewerAdmitted>,
    pub refresh_admission: Option<RefreshAdmission>,
    pub write_refusal: Option<WriteRefusal>,
    /// Registry of forks the host created, used only when enforcement is released with a share.
    pub forks: Option<Arc<ForkRegistry>>,
    /// Narrow alternative to `forks` for hosts that project child ownership elsewhere.
    pub fork_share_of_child: Option<ForkShareOfChild>,
}

#[derive(Default)]
struct ViewerLifecycleState {
    streams: HashMap<(String, u64), OpenStream>,
    opening: HashMap<(String, u64), OpeningReservation>,
    calls: Vec<ViewerCall>,
    peers: HashMap<(String, String), ReaderPeer>,
    enforcement: HashMap<String, Arc<dyn Fn() + Send + Sync>>,
    sweep_armed: bool,
}

/// Access refusal with its policy reason surfaced beside the carrier answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerAccessRefusal {
    pub reason: String,
    pub answer: ViewerAnswer,
}

/// Lifecycle state and refusal answers one viewer reader exposes.
#[derive(Clone)]
pub struct ViewerLifecycle {
    deps: ViewerLifecycleDeps,
    state: Arc<Mutex<ViewerLifecycleState>>,
}

impl ViewerLifecycle {
    pub fn new(deps: ViewerLifecycleDeps) -> Self {
        Self {
            deps,
            state: Arc::new(Mutex::new(ViewerLifecycleState::default())),
        }
    }

    fn key(share_id: &str, id: u64) -> (String, u64) {
        (share_id.to_owned(), id)
    }

    fn peer_key(share_id: &str, actor: &ShareRpcActor) -> (String, String) {
        (
            share_id.to_owned(),
            identity_key_of(&IdentityTriple {
                provider_id: actor.provider_id.clone(),
                tenant_id: actor.tenant_id.clone(),
                subject_id: actor.subject_id.clone(),
            }),
        )
    }

    /// The refusal one share's own lifecycle applies, followed by admission loss.
    pub fn share_refusal(&self, share_id: &str, actor: &ShareRpcActor) -> Option<ViewerAnswer> {
        let share = self
            .deps
            .fork_state_of
            .as_ref()
            .and_then(|state_of| state_of(share_id));
        if let Some(refusal) = share_lifecycle_refusal(share.as_ref()) {
            return Some(refusal);
        }
        let admitted = self.deps.viewer_still_admitted.as_ref()?;
        if admitted(share_id, actor) {
            None
        } else {
            Some(ViewerAnswer::new(
                403,
                json!({
                    "error":"viewer-not-authorized",
                    "message":"this viewer no longer holds access to this share",
                }),
            ))
        }
    }

    /// The policy's refusal of one reader prompt or cancel, as the page's refusal answer.
    pub fn access_refusal(
        &self,
        share_id: &str,
        actor: &ShareRpcActor,
        action: ReaderWriteAction,
        session_id: &str,
        concrete: bool,
    ) -> Option<ViewerAccessRefusal> {
        let write_refusal = self.deps.write_refusal.as_ref()?;
        let reason = write_refusal(
            share_viewer_principal(share_id, actor),
            action,
            session_id,
            concrete,
        )?;
        Some(ViewerAccessRefusal {
            answer: ViewerAnswer::new(403, json!({"error": reason})),
            reason,
        })
    }

    /// The share's lifecycle refusal followed by the policy's write refusal.
    pub fn trusted_state(
        &self,
        share_id: &str,
        actor: &ShareRpcActor,
        action: ReaderWriteAction,
        source: &str,
    ) -> Option<ViewerAccessRefusal> {
        if let Some(answer) = self.share_refusal(share_id, actor) {
            let reason = answer
                .body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("share-refused")
                .to_owned();
            return Some(ViewerAccessRefusal { reason, answer });
        }
        self.access_refusal(share_id, actor, action, source, true)
    }

    /// Refresh authoritative admission. A call doing the refresh is marked so admission rechecks
    /// do not abort the very request that is supposed to report the fresh refusal.
    pub async fn refresh_admission(&self, share_id: &str, current_call: Option<&ViewerCall>) {
        let current = current_call.cloned();
        if let Some(call) = &current {
            call.refreshing.store(true, Ordering::SeqCst);
        }
        if let Some(refresh) = &self.deps.refresh_admission {
            let signal = current
                .as_ref()
                .map(|call| call.signal.clone())
                .unwrap_or_else(CancellationToken::new);
            refresh(share_id.to_owned(), signal).await;
        }
        if let Some(call) = current {
            call.refreshing.store(false, Ordering::SeqCst);
        }
    }

    /// Begin tracking one call. The dispatcher supplies separate owner-call and request-cancel
    /// tokens, mirroring AbortController/AbortSignal in the TypeScript host.
    pub fn begin_call(
        &self,
        share_id: &str,
        actor: &ShareRpcActor,
        controller: CancellationToken,
        signal: CancellationToken,
    ) -> ViewerCall {
        let call = ViewerCall {
            id: next_resource_id(),
            share_id: share_id.to_owned(),
            actor: actor.clone(),
            controller,
            signal,
            refreshing: Arc::new(AtomicBool::new(false)),
        };
        lock_state(&self.state).calls.push(call.clone());
        call
    }

    pub fn end_call(&self, call: &ViewerCall) {
        lock_state(&self.state)
            .calls
            .retain(|entry| entry.id != call.id);
    }

    fn cancel_calls(&self, share_id: &str, actor: Option<&ShareRpcActor>) {
        let mut state = lock_state(&self.state);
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

    /// One peer per share and reader, created on first dispatch and replaced after disposal.
    pub fn peer_for(&self, share_id: &str, actor: &ShareRpcActor) -> Option<Arc<dyn ViewerPeer>> {
        let connection = self.deps.connection.as_ref()?;
        let key = Self::peer_key(share_id, actor);
        {
            let state = lock_state(&self.state);
            if let Some(held) = state.peers.get(&key)
                && !held.peer.aborted()
            {
                return Some(held.peer.clone());
            }
        }
        let peer = connection.create_peer(share_viewer_principal(share_id, actor));
        lock_state(&self.state).peers.insert(
            key,
            ReaderPeer {
                share_id: share_id.to_owned(),
                actor: actor.clone(),
                peer: peer.clone(),
            },
        );
        Some(peer)
    }

    /// Dispose every peer matching `matches`. Disposal failure is contained and reported; the
    /// reader is detached before the disposal future completes.
    pub fn dispose_peers(&self, matches: impl Fn(&ReaderPeer) -> bool) {
        let removed: Vec<ReaderPeer> = {
            let mut state = lock_state(&self.state);
            let keys: Vec<_> = state
                .peers
                .iter()
                .filter(|(_, entry)| matches(entry))
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| state.peers.remove(&key))
                .collect()
        };
        for entry in removed {
            let share_id = entry.share_id.clone();
            let future = entry.peer.dispose();
            let report = move |error: String| {
                eprintln!("[liveshare] viewer peer disposal failed share={share_id} error={error}");
            };
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    if let Err(error) = future.await {
                        report(error);
                    }
                });
            }
        }
    }

    pub fn stream_of(&self, share_id: &str, id: u64) -> Option<OpenStream> {
        lock_state(&self.state)
            .streams
            .get(&Self::key(share_id, id))
            .cloned()
    }

    pub fn opening_of(&self, share_id: &str, id: u64) -> Option<OpeningReservation> {
        lock_state(&self.state)
            .opening
            .get(&Self::key(share_id, id))
            .cloned()
    }

    pub fn reserve_opening(&self, share_id: &str, id: u64, reservation: OpeningReservation) {
        lock_state(&self.state)
            .opening
            .insert(Self::key(share_id, id), reservation);
    }

    /// Release only the reservation object that is still current, mirroring object identity in
    /// the TypeScript implementation.
    pub fn release_opening(
        &self,
        share_id: &str,
        id: u64,
        reservation: &OpeningReservation,
    ) -> bool {
        let mut state = lock_state(&self.state);
        let key = Self::key(share_id, id);
        if state
            .opening
            .get(&key)
            .is_some_and(|current| current.token == reservation.token)
        {
            state.opening.remove(&key);
            true
        } else {
            false
        }
    }

    /// Record one opened stream. The page's id is authoritative within its share.
    pub fn register_stream(&self, stream: OpenStream) {
        lock_state(&self.state)
            .streams
            .insert(Self::key(&stream.share_id, stream.id), stream);
        self.arm_sweep();
    }

    /// Release one stream opening and its upstream subscription.
    pub fn release(&self, share_id: &str, id: u64) {
        let mut state = lock_state(&self.state);
        let key = Self::key(share_id, id);
        if let Some(reserved) = state.opening.remove(&key) {
            reserved.controller.cancel();
        }
        if let Some(stream) = state.streams.remove(&key) {
            stream.abort();
        }
    }

    pub fn stream_is_current(&self, share_id: &str, id: u64, stream: &OpenStream) -> bool {
        !stream.controller.is_cancelled()
            && lock_state(&self.state)
                .streams
                .get(&Self::key(share_id, id))
                .is_some_and(|current| current.instance == stream.instance)
    }

    /// Release enforcement one child holds. The release is idempotent at this layer because the
    /// child key is removed before the callback runs.
    pub fn hold_enforcement(&self, child_session_id: &str, release: Arc<dyn Fn() + Send + Sync>) {
        lock_state(&self.state)
            .enforcement
            .insert(child_session_id.to_owned(), release);
    }

    /// Cancel pending calls without releasing retained streams or child enforcement.
    pub fn cancel_pending_calls(&self, share_id: &str) {
        self.cancel_calls(share_id, None);
    }

    /// End only calls, streams, and reader peers whose reader lost admission.
    pub fn recheck_admission(&self, share_id: &str) {
        let calls: Vec<_> = lock_state(&self.state)
            .calls
            .iter()
            .filter(|call| call.share_id == share_id)
            .cloned()
            .collect();
        for call in calls {
            if !call.refreshing.load(Ordering::SeqCst)
                && self.share_refusal(share_id, &call.actor).is_some()
            {
                call.abort();
            }
        }

        let openings: Vec<_> = lock_state(&self.state)
            .opening
            .iter()
            .filter(|((key_share, _), reservation)| {
                key_share == share_id && self.share_refusal(share_id, &reservation.actor).is_some()
            })
            .map(|((_, id), reservation)| (*id, reservation.clone()))
            .collect();
        for (id, _) in openings {
            self.release(share_id, id);
        }

        let streams: Vec<_> = lock_state(&self.state)
            .streams
            .values()
            .filter(|stream| {
                stream.share_id == share_id && self.share_refusal(share_id, &stream.actor).is_some()
            })
            .map(|stream| stream.id)
            .collect();
        for id in streams {
            self.release(share_id, id);
        }

        self.dispose_peers(|entry| {
            entry.share_id == share_id && self.share_refusal(share_id, &entry.actor).is_some()
        });
    }

    /// Cancel pending calls, release every stream, and dispose every reader peer of one share.
    pub fn close_share(&self, share_id: &str) {
        self.cancel_calls(share_id, None);
        let opening_ids: Vec<u64> = lock_state(&self.state)
            .opening
            .iter()
            .filter(|((key_share, _), _)| key_share == share_id)
            .map(|((_, id), _)| *id)
            .collect();
        for id in opening_ids {
            self.release(share_id, id);
        }
        let stream_ids: Vec<u64> = lock_state(&self.state)
            .streams
            .values()
            .filter(|stream| stream.share_id == share_id)
            .map(|stream| stream.id)
            .collect();
        for id in stream_ids {
            self.release(share_id, id);
        }
        self.dispose_peers(|entry| entry.share_id == share_id);

        let children: Vec<String> = lock_state(&self.state)
            .enforcement
            .keys()
            .cloned()
            .collect();
        for child in children {
            let child_share = if let Some(forks) = &self.deps.forks {
                forks.find(&child).map(|record| record.share_id)
            } else {
                self.deps
                    .fork_share_of_child
                    .as_ref()
                    .and_then(|share_of| share_of(&child))
            };
            if child_share.as_deref() == Some(share_id)
                && let Some(release) = lock_state(&self.state).enforcement.remove(&child)
            {
                release();
            }
        }
    }

    /// End only calls, streams, and reader peers of one reader of one share.
    pub fn close_viewer_streams(&self, share_id: &str, viewer: &ShareRpcActor) -> usize {
        self.cancel_calls(share_id, Some(viewer));
        let mut released = 0;
        let opening_ids: Vec<u64> = lock_state(&self.state)
            .opening
            .iter()
            .filter(|((key_share, _), reservation)| {
                key_share == share_id && same_actor(&reservation.actor, viewer)
            })
            .map(|((_, id), _)| *id)
            .collect();
        for id in opening_ids {
            self.release(share_id, id);
            released += 1;
        }
        let stream_ids: Vec<u64> = lock_state(&self.state)
            .streams
            .values()
            .filter(|stream| stream.share_id == share_id && same_actor(&stream.actor, viewer))
            .map(|stream| stream.id)
            .collect();
        for id in stream_ids {
            self.release(share_id, id);
            released += 1;
        }
        self.dispose_peers(|entry| entry.share_id == share_id && same_actor(&entry.actor, viewer));
        released
    }

    /// Reclaim every stream no page has polled for the idle deadline. Returns the keys released.
    pub fn sweep_idle_streams(&self) -> Vec<(String, u64)> {
        let cutoff = now_ms().saturating_sub(VIEWER_STREAM_IDLE_TTL_MS).max(0) as u64;
        let keys: Vec<_> = lock_state(&self.state)
            .streams
            .iter()
            .filter(|(_, stream)| stream.last_polled_at.load(Ordering::Relaxed) < cutoff)
            .map(|(key, _)| key.clone())
            .collect();
        for (share_id, id) in &keys {
            self.release(share_id, *id);
            if let Some(stream) = self.stream_of(share_id, *id) {
                stream.abort();
            }
        }
        keys
    }

    /// Arm the idle-stream sweep when a Tokio runtime exists. Tests and host shutdown can also
    /// invoke [`ViewerLifecycle::sweep_idle_streams`] directly; the timer is only a delivery
    /// mechanism and carries no ownership of the outer service.
    pub fn arm_sweep(&self) {
        {
            let mut state = lock_state(&self.state);
            if state.sweep_armed {
                return;
            }
            state.sweep_armed = true;
        }
        let weak: Weak<Mutex<ViewerLifecycleState>> = Arc::downgrade(&self.state);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let this = self.clone();
            handle.spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_millis(
                    STREAM_SWEEP_INTERVAL_MS,
                ));
                interval.tick().await;
                loop {
                    interval.tick().await;
                    if weak.upgrade().is_none() {
                        break;
                    }
                    this.sweep_idle_streams();
                    if lock_state(&this.state).streams.is_empty() {
                        lock_state(&this.state).sweep_armed = false;
                        break;
                    }
                }
            });
        }
    }

    /// Cancel pending calls, release every open stream, dispose every peer, and release all
    /// child enforcement this reader holds.
    pub fn close(&self) {
        let calls: Vec<_> = lock_state(&self.state).calls.drain(..).collect();
        for call in calls {
            call.abort();
        }
        let openings: Vec<OpeningReservation> = lock_state(&self.state)
            .opening
            .drain()
            .map(|(_, reservation)| reservation)
            .collect();
        for reservation in openings {
            reservation.controller.cancel();
        }
        let streams: Vec<OpenStream> = lock_state(&self.state)
            .streams
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        for stream in streams {
            stream.abort();
        }
        self.dispose_peers(|_| true);
        let releases: Vec<_> = lock_state(&self.state)
            .enforcement
            .drain()
            .map(|(_, release)| release)
            .collect();
        for release in releases {
            release();
        }
        lock_state(&self.state).sweep_armed = false;
    }
}

/// Build the lifecycle state of one viewer reader.
pub fn create_viewer_lifecycle(deps: ViewerLifecycleDeps) -> ViewerLifecycle {
    ViewerLifecycle::new(deps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;

    fn actor(subject: &str) -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "p".into(),
            tenant_id: "t".into(),
            subject_id: subject.into(),
            display_name: None,
            credential: None,
        }
    }

    fn open_stream(id: u64, actor: ShareRpcActor) -> OpenStream {
        OpenStream::new(
            "share-1",
            id,
            "session/follow",
            actor,
            CancellationToken::new(),
            Box::pin(stream::empty()),
        )
    }

    #[test]
    fn stopped_share_refuses_before_admission() {
        let lifecycle = create_viewer_lifecycle(ViewerLifecycleDeps {
            fork_state_of: Some(Arc::new(|_| {
                Some(ForkShareState {
                    share_id: "share-1".into(),
                    session_ids: vec!["source".into()],
                    allows_fork: false,
                    viewer_admitted: true,
                    session_mode: None,
                    stopped: true,
                    expires_at: None,
                    viewer_plugins: None,
                    viewer_plugin_access: None,
                })
            })),
            ..Default::default()
        });
        let answer = lifecycle.share_refusal("share-1", &actor("alice")).unwrap();
        assert_eq!(answer.status, 403);
        assert_eq!(answer.body["error"], "share-stopped");
    }

    #[test]
    fn reservations_release_only_when_current() {
        let lifecycle = create_viewer_lifecycle(ViewerLifecycleDeps::default());
        let reservation = OpeningReservation::new("share-1", actor("alice"));
        lifecycle.reserve_opening("share-1", 3, reservation.clone());
        assert!(lifecycle.release_opening("share-1", 3, &reservation));
        lifecycle.reserve_opening("share-1", 3, reservation.clone());
        let stale = OpeningReservation::new("share-1", actor("alice"));
        assert!(!lifecycle.release_opening("share-1", 3, &stale));
        lifecycle.release("share-1", 3);
        assert!(reservation.controller.is_cancelled());
        assert!(lifecycle.opening_of("share-1", 3).is_none());
    }

    #[test]
    fn close_viewer_streams_counts_openings_and_streams_for_that_identity() {
        let lifecycle = create_viewer_lifecycle(ViewerLifecycleDeps::default());
        lifecycle.register_stream(open_stream(1, actor("alice")));
        lifecycle.register_stream(open_stream(2, actor("bob")));
        lifecycle.reserve_opening(
            "share-1",
            3,
            OpeningReservation::new("share-1", actor("alice")),
        );
        lifecycle.reserve_opening(
            "share-1",
            4,
            OpeningReservation::new("share-1", actor("bob")),
        );
        assert_eq!(
            lifecycle.close_viewer_streams("share-1", &actor("alice")),
            2
        );
        assert!(lifecycle.stream_of("share-1", 1).is_none());
        assert!(lifecycle.stream_of("share-1", 2).is_some());
        assert!(lifecycle.opening_of("share-1", 4).is_some());
    }

    #[test]
    fn idle_sweep_reclaims_only_stale_streams() {
        let lifecycle = create_viewer_lifecycle(ViewerLifecycleDeps::default());
        let stale = open_stream(1, actor("alice"));
        stale.last_polled_at.store(1, Ordering::Relaxed);
        lifecycle.register_stream(stale);
        let live = open_stream(2, actor("alice"));
        live.mark_polled();
        lifecycle.register_stream(live);
        assert_eq!(
            lifecycle.sweep_idle_streams(),
            vec![("share-1".to_owned(), 1)]
        );
        assert!(lifecycle.stream_of("share-1", 1).is_none());
        assert!(lifecycle.stream_of("share-1", 2).is_some());
    }
}
