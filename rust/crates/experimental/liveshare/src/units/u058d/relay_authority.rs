//! Oracle-exact port of `packages/experimental/liveshare/src/host/relay-authority.ts`.
//!
//! The Relay's statement of one share's access, and the reads that adopt it. A share's ACL, tier,
//! and expiry belong to the Relay once it states them, so this module holds the last state frame it
//! reported, fences each read against the generation of the share it was for, and decides whether a
//! viewer still holds the admission a frame describes. Pure helpers shared across units live in
//! `u049d::relay` and are re-exported here; this unit owns the host-coupled service and the HTTP
//! read path, which the transport-neutral sibling does not carry.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use dsh_experimental_liveshare_protocol::units::u083a::{
    AccessMode as ProtocolAccessMode, IdentityActor, IdentityTriple, ShareAccessStateFrame,
    ShareRpcActor, ViewerSessionMode as ProtocolViewerSessionMode, parse_share_access_state,
};
use serde_json::Value;

use crate::units::u049d::{
    ForkCreator, ForkRecord, OwnerShare, ViewerSessionMode, access_summary_for_acl,
    admission_narrowed, is_expired, requester_still_admitted,
};

pub use crate::units::u049d::relay::{
    admission_narrowed as admission_narrowed_frames, identity_for_granted_subject,
};

/// Re-export the pure admission rule so consumers of this port need no second import path.
pub use crate::units::u049d::relay::requester_still_admitted as requester_still_admitted_rule;

/// What one authoritative Relay read of a share produced.
#[derive(Clone, Debug, PartialEq)]
pub enum RelayAuthorityRead {
    Ok { access_state: ShareAccessStateFrame },
    Failed,
}

fn triple_of(actor: &ShareRpcActor) -> IdentityTriple {
    IdentityTriple {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    }
}

fn triple_of_creator(creator: &ForkCreator) -> IdentityTriple {
    IdentityTriple {
        provider_id: creator.provider_id.clone(),
        tenant_id: creator.tenant_id.clone(),
        subject_id: creator.subject_id.clone(),
    }
}

/// Read one frame's mode in the owner-state type.
fn state_access_mode(mode: ProtocolAccessMode) -> crate::units::u049d::AccessMode {
    match mode {
        ProtocolAccessMode::Open => crate::units::u049d::AccessMode::Open,
        ProtocolAccessMode::Selected => crate::units::u049d::AccessMode::Selected,
    }
}

fn frame_admits(state: &ShareAccessStateFrame, requester: &IdentityTriple) -> bool {
    requester_still_admitted(
        state_access_mode(state.access_mode),
        &state.allowed_subject_ids,
        requester,
    )
}

/// Host state one Relay authority read and the frames it adopts read and mutate. Every method is
/// synchronous exactly as the oracle's in-memory deps are; work that needs an await stays in the
/// read path below.
pub trait RelayAuthorityHost: Send + Sync {
    /// Share this host publishes, as it currently holds it.
    fn share(&self, share_id: &str) -> Option<OwnerShare>;
    /// Replace one share's held record.
    fn insert_share(&self, share_id: &str, share: OwnerShare);
    /// Whether the host has been disposed.
    fn disposed(&self) -> bool;
    /// This host's own identity, used to read subject ids as identities.
    fn owner_identity(&self) -> Option<IdentityActor>;
    /// Subjects this deployment admits to every share.
    fn deployment_allowed_subject_ids(&self) -> Vec<String>;
    /// Tell remote access that reader answers may have changed.
    fn access_changed(&self);
    /// Stop the running turn one share may no longer drive.
    fn cancel_share_turn(&self, share_id: &str, revoked_subject: Option<&str>);
    /// Stop child work whose grant is narrowed or removed.
    fn cancel_child_turns(&self, share_id: &str, viewer: Option<&ForkCreator>);
    /// Arm or re-arm one share's expiry cancellation.
    fn schedule_share_expiry(&self, share: &OwnerShare);
    /// Reconcile one Session's sandbox after its shares' tiers, deadlines, or admissions changed.
    fn reconcile_source_access(&self, session_id: &str);
    /// The viewer reader releasing work admitted against a superseded snapshot.
    fn viewer_close_share(&self, share_id: &str);
    fn viewer_cancel_pending_calls(&self, share_id: &str);
    fn viewer_recheck_admission(&self, share_id: &str);
    fn viewer_close_viewer_streams(&self, share_id: &str, viewer: &ForkCreator);
    /// Children this host created for one share, whose grants a narrowed frame ends.
    fn forks_list_for_share(&self, share_id: &str) -> Vec<ForkRecord>;
}

/// One HTTP answer body and status, as the oracle's `relayRequests` produces it: a transport
/// failure or deadline is already rewritten to the 502 `relay-unavailable` answer by the fetch
/// implementation, so a local stall cannot be mistaken for a revocation.
pub struct RelayHttpAnswer {
    pub status: u16,
    pub body: String,
}

pub type RelayFetchFuture = Pin<Box<dyn Future<Output = RelayHttpAnswer> + Send>>;
/// Relay transport owned by the share host; receives the resolved `__liveshare/requests` URL and
/// the share's gateway token, and applies the five-second deadline.
pub type RelayFetch = Arc<dyn Fn(String, String) -> RelayFetchFuture + Send + Sync>;

/// What one HTTP answer from a Relay states about one share.
enum RelayAuthorityAnswer {
    State { access_state: ShareAccessStateFrame },
    Missing,
    Refused,
    Unavailable,
}

const RELAY_READ_TIMEOUT: Duration = Duration::from_millis(5_000);

/// Fetch one share's request surface from its Relay with the oracle's transport discipline: bearer
/// authorization, a five-second deadline, and a transport failure rewritten to 502.
pub fn default_relay_fetch(client: reqwest::Client) -> RelayFetch {
    Arc::new(move |url: String, gateway_token: String| {
        let client = client.clone();
        Box::pin(async move {
            let response = tokio::time::timeout(
                RELAY_READ_TIMEOUT,
                client.get(&url).bearer_auth(&gateway_token).send(),
            )
            .await;
            let sent = match response {
                Ok(Ok(sent)) => sent,
                // A timeout or a restart of the Relay says nothing about the owner's own Session:
                // relayRequests turns it into the unavailable answer.
                Ok(Err(_)) | Err(_) => {
                    return RelayHttpAnswer {
                        status: 502,
                        body: "{\"error\":\"relay-unavailable\"}".to_owned(),
                    };
                }
            };
            let status = sent.status().as_u16();
            let body = match sent.text().await {
                Ok(body) => body,
                Err(_) => {
                    return RelayHttpAnswer {
                        status: 502,
                        body: "{\"error\":\"relay-unavailable\"}".to_owned(),
                    };
                }
            };
            RelayHttpAnswer { status, body }
        })
    })
}

/// Read the Relay's authority for one share over HTTP.
async fn relay_authority_read(share: &OwnerShare, fetch: &RelayFetch) -> RelayAuthorityAnswer {
    let mut url = format!("{}/__liveshare/requests", share.relay.trim_end_matches('/'));
    let separator = if url.contains('?') { '&' } else { '?' };
    url.push_str(&format!(
        "{}shareId={}",
        separator,
        dsh_experimental_liveshare_protocol::units::u083a::encode_uri_component(&share.share_id)
    ));
    let answer = fetch(url, share.gateway_token.clone()).await;
    // Only "this Relay has no such share" states that the grant ended. A refused, failed, or
    // unreadable answer is an unavailable one.
    if answer.status == 404 || answer.status == 410 {
        return RelayAuthorityAnswer::Missing;
    }
    // The Relay decides a credential or a share it will not serve this host, and repeating the
    // read with this token reaches the same answer, so the share serves no further viewer input.
    if answer.status == 401 || answer.status == 403 {
        return RelayAuthorityAnswer::Refused;
    }
    if !(200..300).contains(&answer.status) {
        return RelayAuthorityAnswer::Unavailable;
    }
    let Ok(mut data) = serde_json::from_str::<Value>(&answer.body) else {
        return RelayAuthorityAnswer::Unavailable;
    };
    let Some(object) = data.as_object_mut() else {
        return RelayAuthorityAnswer::Unavailable;
    };
    object.insert(
        "type".to_owned(),
        Value::String("share-access-state".to_owned()),
    );
    match parse_share_access_state(&data) {
        Some(access_state) => RelayAuthorityAnswer::State { access_state },
        None => RelayAuthorityAnswer::Unavailable,
    }
}

/// Reads and adopted states of the Relay's authority over this host's shares.
pub struct RelayAuthority {
    host: Arc<dyn RelayAuthorityHost>,
    fetch: RelayFetch,
    relay_access: Arc<Mutex<HashMap<String, ShareAccessStateFrame>>>,
    relay_generations: Arc<Mutex<HashMap<String, u64>>>,
}

impl RelayAuthority {
    pub fn new(host: Arc<dyn RelayAuthorityHost>, fetch: RelayFetch) -> Self {
        Self {
            host,
            fetch,
            relay_access: Arc::new(Mutex::new(HashMap::new())),
            relay_generations: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn generation_of(&self, share_id: &str) -> u64 {
        self.relay_generations
            .lock()
            .map(|generations| generations.get(share_id).copied().unwrap_or(0))
            .unwrap_or(0)
    }

    fn held_state(&self, share_id: &str) -> Option<ShareAccessStateFrame> {
        self.relay_access.lock().ok()?.get(share_id).cloned()
    }

    /// Whether one Relay admission still stands for one viewer.
    pub fn viewer_admitted(&self, share_id: &str, viewer: &ShareRpcActor) -> bool {
        if self.host.disposed() {
            return false;
        }
        let Some(state) = self.held_state(share_id) else {
            return false;
        };
        if is_expired(state.expires_at.as_deref(), now_ms()) {
            return false;
        }
        frame_admits(&state, &triple_of(viewer))
    }

    /// Whether one creator identity still holds the admission the held frame describes.
    fn creator_admitted(&self, share_id: &str, creator: &ForkCreator) -> bool {
        if self.host.disposed() {
            return false;
        }
        let Some(state) = self.held_state(share_id) else {
            return false;
        };
        if is_expired(state.expires_at.as_deref(), now_ms()) {
            return false;
        }
        frame_admits(&state, &triple_of_creator(creator))
    }

    /// Forget one share's held authority after the worker reconnected it.
    pub fn forget_relay_access(&self, share_id: &str) {
        if let Ok(mut access) = self.relay_access.lock() {
            access.remove(share_id);
        }
        self.host.access_changed();
    }

    /// Fence off one share's held authority and release the work admitted against it.
    ///
    /// `stop_turn` decides whether the turn this share started is stopped too; a withdrawn share
    /// is, a refused one is not, because the owner's own turn there keeps running.
    pub fn invalidate_relay_access(&self, share_id: &str, stop_turn: Option<bool>) {
        let generation = self.generation_of(share_id) + 1;
        if let Ok(mut generations) = self.relay_generations.lock() {
            generations.insert(share_id.to_owned(), generation);
        }
        let held_authority = self
            .relay_access
            .lock()
            .ok()
            .and_then(|mut access| access.remove(share_id))
            .is_some();
        let online = self.host.share(share_id).is_some_and(|share| share.online);
        if stop_turn != Some(false) && (held_authority || online) {
            self.host.cancel_share_turn(share_id, None);
            self.host.cancel_child_turns(share_id, None);
        }
        self.host.viewer_close_share(share_id);
        self.host.access_changed();
    }

    /// Adopt one Relay's statement of a share's access.
    ///
    /// The frame is the authority for what a viewer receives, but only for what it states: the
    /// fork switch is guarded, so a Relay older than that switch leaves the owner's own decision
    /// standing rather than silently narrowing the share.
    pub fn apply_relay_access(&self, share_id: &str, state: ShareAccessStateFrame) {
        if self.host.disposed() {
            return;
        }
        let previous = self.held_state(share_id);
        if let Some(previous) = &previous
            && previous.version >= state.version
        {
            return;
        }
        if let Ok(mut access) = self.relay_access.lock() {
            access.insert(share_id.to_owned(), state.clone());
        }
        let Some(share) = self.host.share(share_id) else {
            return;
        };
        // The Relay's stated fork switch replaces the owner's decision; one it never stated leaves
        // it intact.
        let next_allows_fork = state.allows_fork.unwrap_or(share.allows_fork);
        let owner_access_mode = state_access_mode(state.access_mode);
        let summary_share = OwnerShare {
            access_mode: owner_access_mode,
            ..share.clone()
        };
        let next = OwnerShare {
            access_mode: owner_access_mode,
            allowed_subject_ids: state.allowed_subject_ids.clone(),
            allows_fork: next_allows_fork,
            access: Some(access_summary_for_acl(
                &summary_share,
                &state.allowed_subject_ids,
                &self.host.deployment_allowed_subject_ids(),
                self.host.owner_identity().as_ref(),
            )),
            revision: share.revision + 1,
            // The owner's own deadline is dropped on adoption: only a deadline the frame states
            // is carried, exactly as the oracle strips `expiresAt` out of the retained record.
            expires_at: state.expires_at.clone(),
            ..share.clone()
        };
        self.host.insert_share(share_id, next.clone());
        self.host.schedule_share_expiry(&next);
        if let Some(previous) = &previous {
            let acl_changed = previous.allowed_subject_ids.len() != state.allowed_subject_ids.len()
                || !previous
                    .allowed_subject_ids
                    .iter()
                    .all(|subject| state.allowed_subject_ids.contains(subject));
            if previous.session_mode != state.session_mode
                || previous.allows_fork != Some(next_allows_fork)
                || previous.access_mode != state.access_mode
                || acl_changed
                || previous.expires_at != state.expires_at
            {
                // End requests admitted against the superseded snapshot before any later operation.
                if previous.session_mode == ProtocolViewerSessionMode::Write
                    && state.session_mode != ProtocolViewerSessionMode::Write
                {
                    self.host.viewer_cancel_pending_calls(share_id);
                }
                self.host.viewer_recheck_admission(share_id);
                for child in self.host.forks_list_for_share(share_id) {
                    // A fork outlives a tier narrowing: the child runs under its own read-only
                    // ceiling. It ends with the viewer's admission, or with the switch that
                    // created it.
                    if !self.creator_admitted(share_id, &child.creator)
                        || state.allows_fork != Some(true)
                    {
                        self.host.cancel_child_turns(share_id, Some(&child.creator));
                        self.host
                            .viewer_close_viewer_streams(share_id, &child.creator);
                    }
                }
                // An admission that narrowed can have ended a viewer's grant.
                if admission_narrowed(previous, &state) {
                    self.host.cancel_share_turn(share_id, None);
                }
                // The Session's sandbox follows its shares.
                for session_id in &share.session_ids {
                    self.host.reconcile_source_access(session_id);
                }
            }
        }
        self.host.access_changed();
    }

    /// One authoritative Relay read of a share, fenced against the generation it started in and
    /// the registration it was for.
    pub async fn read_relay_authority(&self, share: &OwnerShare) -> RelayAuthorityRead {
        let generation = self.generation_of(&share.share_id);
        let answer = relay_authority_read(share, &self.fetch).await;
        let current = self.host.share(&share.share_id);
        let stale = self.host.disposed()
            || generation != self.generation_of(&share.share_id)
            || current.as_ref().is_none_or(|current| {
                current.gateway_token != share.gateway_token || current.relay != share.relay
            });
        if stale {
            return RelayAuthorityRead::Failed;
        }
        match answer {
            RelayAuthorityAnswer::Missing => {
                self.invalidate_relay_access(&share.share_id, None);
                RelayAuthorityRead::Failed
            }
            RelayAuthorityAnswer::Refused => {
                // A refusal ends admission while the owner's turn keeps running. Calls and streams
                // already open are released now, rather than at their next poll.
                self.invalidate_relay_access(&share.share_id, Some(false));
                for child in self.host.forks_list_for_share(&share.share_id) {
                    self.host
                        .viewer_close_viewer_streams(&share.share_id, &child.creator);
                }
                RelayAuthorityRead::Failed
            }
            // An unavailable Relay read ends nothing here: the held statement stays.
            RelayAuthorityAnswer::Unavailable => RelayAuthorityRead::Failed,
            RelayAuthorityAnswer::State { access_state } => {
                self.apply_relay_access(&share.share_id, access_state.clone());
                RelayAuthorityRead::Ok { access_state }
            }
        }
    }

    /// Re-read one share's authority, failing loudly when the Relay cannot state it.
    pub async fn refresh_relay_access(&self, share_id: &str) -> Result<(), String> {
        let Some(share) = self.host.share(share_id) else {
            return Err("share-not-found".to_owned());
        };
        if self.host.disposed() {
            return Err("share-not-found".to_owned());
        }
        if matches!(
            self.read_relay_authority(&share).await,
            RelayAuthorityRead::Failed
        ) {
            return Err("Relay access state is unavailable".to_owned());
        }
        Ok(())
    }

    /// The tier this host may still drive one share with, or None when it may not.
    ///
    /// The answer is the narrower of two statements: what this host registered, and what the Relay
    /// reports for it. The Relay can lower a share and must never raise what the owner chose.
    pub fn drivable_mode_of(&self, share_id: &str) -> Option<ViewerSessionMode> {
        let share = self.host.share(share_id)?;
        if self.host.disposed() || is_expired(share.expires_at.as_deref(), now_ms()) {
            return None;
        }
        let reported = self.held_state(share_id)?.session_mode;
        Some(
            if reported == ProtocolViewerSessionMode::Write
                && share.session_mode == ViewerSessionMode::Write
            {
                ViewerSessionMode::Write
            } else {
                ViewerSessionMode::View
            },
        )
    }
}

/// Epoch milliseconds, the oracle's `Date.now()` clock source.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049d::AccessMode;

    struct TestHost {
        shares: Mutex<HashMap<String, OwnerShare>>,
        access_changed: Mutex<u32>,
        cancelled_turns: Mutex<Vec<String>>,
        closed_shares: Mutex<Vec<String>>,
    }

    impl TestHost {
        fn new(share: OwnerShare) -> Self {
            let mut shares = HashMap::new();
            shares.insert(share.share_id.clone(), share);
            Self {
                shares: Mutex::new(shares),
                access_changed: Mutex::new(0),
                cancelled_turns: Mutex::new(Vec::new()),
                closed_shares: Mutex::new(Vec::new()),
            }
        }
    }

    fn share() -> OwnerShare {
        OwnerShare {
            share_id: "share-1".to_owned(),
            session_ids: vec!["session-1".to_owned()],
            session_title: "title".to_owned(),
            access_mode: AccessMode::Open,
            link: "https://relay.example/s/share-1".to_owned(),
            relay: "https://relay.example".to_owned(),
            gateway_token: "token".to_owned(),
            allowed_subject_ids: Vec::new(),
            access: None,
            revision: 1,
            created_at: "2026-01-01T00:00:00.000Z".to_owned(),
            expires_at: None,
            allows_fork: true,
            session_mode: ViewerSessionMode::Write,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: true,
        }
    }

    impl RelayAuthorityHost for TestHost {
        fn share(&self, share_id: &str) -> Option<OwnerShare> {
            self.shares.lock().ok()?.get(share_id).cloned()
        }
        fn insert_share(&self, share_id: &str, share: OwnerShare) {
            if let Ok(mut shares) = self.shares.lock() {
                shares.insert(share_id.to_owned(), share);
            }
        }
        fn disposed(&self) -> bool {
            false
        }
        fn owner_identity(&self) -> Option<IdentityActor> {
            None
        }
        fn deployment_allowed_subject_ids(&self) -> Vec<String> {
            Vec::new()
        }
        fn access_changed(&self) {
            if let Ok(mut count) = self.access_changed.lock() {
                *count += 1;
            }
        }
        fn cancel_share_turn(&self, share_id: &str, _revoked_subject: Option<&str>) {
            if let Ok(mut turns) = self.cancelled_turns.lock() {
                turns.push(share_id.to_owned());
            }
        }
        fn cancel_child_turns(&self, _share_id: &str, _viewer: Option<&ForkCreator>) {}
        fn schedule_share_expiry(&self, _share: &OwnerShare) {}
        fn reconcile_source_access(&self, _session_id: &str) {}
        fn viewer_close_share(&self, share_id: &str) {
            if let Ok(mut closed) = self.closed_shares.lock() {
                closed.push(share_id.to_owned());
            }
        }
        fn viewer_cancel_pending_calls(&self, _share_id: &str) {}
        fn viewer_recheck_admission(&self, _share_id: &str) {}
        fn viewer_close_viewer_streams(&self, _share_id: &str, _viewer: &ForkCreator) {}
        fn forks_list_for_share(&self, _share_id: &str) -> Vec<ForkRecord> {
            Vec::new()
        }
    }

    fn frame(version: u64) -> ShareAccessStateFrame {
        ShareAccessStateFrame::new(
            version,
            ProtocolAccessMode::Open,
            Vec::new(),
            ProtocolViewerSessionMode::Write,
        )
    }

    #[test]
    fn apply_adopts_frames_in_version_order() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 502,
                    body: String::new(),
                }
            })
        });
        let authority = RelayAuthority::new(host.clone(), fetch);
        authority.apply_relay_access("share-1", frame(2));
        authority.apply_relay_access("share-1", frame(1));
        assert_eq!(authority.held_state("share-1").unwrap().version, 2);
        let adopted = host.share("share-1").unwrap();
        assert_eq!(adopted.revision, 2);
    }

    #[test]
    fn invalidation_fences_and_cancels() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 502,
                    body: String::new(),
                }
            })
        });
        let authority = RelayAuthority::new(host.clone(), fetch);
        authority.apply_relay_access("share-1", frame(1));
        authority.invalidate_relay_access("share-1", None);
        assert!(authority.held_state("share-1").is_none());
        assert_eq!(host.cancelled_turns.lock().unwrap().as_slice(), ["share-1"]);
        assert_eq!(host.closed_shares.lock().unwrap().as_slice(), ["share-1"]);
    }

    #[test]
    fn drivable_mode_is_the_narrower_statement() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 502,
                    body: String::new(),
                }
            })
        });
        let authority = RelayAuthority::new(host, fetch);
        assert_eq!(authority.drivable_mode_of("share-1"), None);
        authority.apply_relay_access("share-1", frame(1));
        assert_eq!(
            authority.drivable_mode_of("share-1"),
            Some(ViewerSessionMode::Write)
        );
        let mut narrowed = frame(2);
        narrowed.session_mode = ProtocolViewerSessionMode::View;
        authority.apply_relay_access("share-1", narrowed);
        assert_eq!(
            authority.drivable_mode_of("share-1"),
            Some(ViewerSessionMode::View)
        );
    }

    #[tokio::test]
    async fn missing_share_invalidates_authority() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 404,
                    body: String::new(),
                }
            })
        });
        let authority = RelayAuthority::new(host.clone(), fetch);
        authority.apply_relay_access("share-1", frame(1));
        let read = authority.read_relay_authority(&share()).await;
        assert!(matches!(read, RelayAuthorityRead::Failed));
        assert!(authority.held_state("share-1").is_none());
    }

    #[tokio::test]
    async fn state_answer_is_adopted_and_returned() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 200,
                    body: serde_json::json!({
                        "version": 3,
                        "accessMode": "open",
                        "allowedSubjectIds": [],
                        "sessionMode": "write",
                        "allowsFork": true,
                    })
                    .to_string(),
                }
            })
        });
        let authority = RelayAuthority::new(host, fetch);
        let read = authority.read_relay_authority(&share()).await;
        match read {
            RelayAuthorityRead::Ok { access_state } => assert_eq!(access_state.version, 3),
            other => panic!("expected adopted state, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn refresh_fails_loud_when_unavailable() {
        let host = Arc::new(TestHost::new(share()));
        let fetch: RelayFetch = Arc::new(|_, _| {
            Box::pin(async move {
                RelayHttpAnswer {
                    status: 502,
                    body: "{\"error\":\"relay-unavailable\"}".to_owned(),
                }
            })
        });
        let authority = RelayAuthority::new(host, fetch);
        assert_eq!(
            authority.refresh_relay_access("share-1").await,
            Err("Relay access state is unavailable".to_owned())
        );
        assert_eq!(
            authority.refresh_relay_access("missing").await,
            Err("share-not-found".to_owned())
        );
    }
}
