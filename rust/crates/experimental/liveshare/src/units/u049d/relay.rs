//! Relay authority snapshots, admission reads, and exact request correlation.

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareAccessStateFrame, ShareRpcActor,
    ViewerSessionMode as ProtocolViewerSessionMode, identity_from_key, identity_key_of,
    parse_share_access_state,
};
use serde_json::{Value, json};

use super::fork::is_expired;
use super::owner::OwnerShare;
use super::owner::ShareAccessSummary;
use super::types::{AccessMode, ShareAccessSelection, ViewerSessionMode};

/// What one authoritative Relay read of a share produced.
#[derive(Clone, Debug, PartialEq)]
pub enum RelayAuthorityRead {
    Ok { access_state: ShareAccessStateFrame },
    Failed,
}

/// Whether one requester still holds access to one share this host publishes.
///
/// The rule is the Relay's own admission rule: an open share admits the whole
/// organization once its ACL is empty, and every share admits subjects it names
/// either by bare subject id or by canonical identity key.
pub fn requester_still_admitted(
    access_mode: AccessMode,
    allowed_subject_ids: &[String],
    requester: &IdentityTriple,
) -> bool {
    if allowed_subject_ids.is_empty() {
        return access_mode == AccessMode::Open;
    }
    allowed_subject_ids
        .iter()
        .any(|subject| subject == &requester.subject_id)
        || allowed_subject_ids
            .iter()
            .any(|subject| subject == &identity_key_of(requester))
}

fn state_access_mode(
    mode: dsh_experimental_liveshare_protocol::units::u083a::AccessMode,
) -> AccessMode {
    match mode {
        dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Open => AccessMode::Open,
        dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Selected => {
            AccessMode::Selected
        }
    }
}

/// Whether one adopted frame can have ended access some viewer held under the previous one.
pub fn admission_narrowed(previous: &ShareAccessStateFrame, next: &ShareAccessStateFrame) -> bool {
    let was_open = previous.allowed_subject_ids.is_empty()
        && previous.access_mode
            == dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Open;
    let is_open = next.allowed_subject_ids.is_empty()
        && next.access_mode == dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Open;
    if was_open && !is_open {
        return true;
    }
    previous
        .allowed_subject_ids
        .iter()
        .any(|subject| !next.allowed_subject_ids.contains(subject))
}

/// Read one granted subject as an identity, using the owner's provider and tenant for bare ids.
pub fn identity_for_granted_subject(
    subject_id: &str,
    owner_identity: Option<&dsh_experimental_liveshare_protocol::units::u083a::IdentityActor>,
) -> Option<IdentityTriple> {
    if let Some(parsed) = identity_from_key(subject_id) {
        return Some(parsed);
    }
    owner_identity.map(|owner| IdentityTriple {
        provider_id: owner.identity.provider_id.clone(),
        tenant_id: owner.identity.tenant_id.clone(),
        subject_id: subject_id.to_owned(),
    })
}

/// Build the ACL summary a share carries for one stated set of subjects.
pub fn access_summary_for_acl(
    share: &OwnerShare,
    acl: &[String],
    deployment_allowed_subject_ids: &[String],
    owner_identity: Option<&dsh_experimental_liveshare_protocol::units::u083a::IdentityActor>,
) -> ShareAccessSummary {
    let mut selected: HashMap<String, ShareAccessSelection> = HashMap::new();
    if let Some(access) = &share.access {
        for person in &access.selected {
            if acl.contains(&person.identity_key) {
                selected.insert(person.identity_key.clone(), person.clone());
            }
        }
    }
    for key in acl {
        if let Some(identity) = identity_from_key(key) {
            selected.insert(
                key.clone(),
                ShareAccessSelection {
                    provider_id: identity.provider_id,
                    tenant_id: identity.tenant_id,
                    subject_id: identity.subject_id,
                    identity_key: key.clone(),
                },
            );
            continue;
        }
        if deployment_allowed_subject_ids.contains(key) {
            continue;
        }
        if let Some(fallback) = identity_for_granted_subject(key, owner_identity) {
            let fallback_key = identity_key_of(&fallback);
            selected.insert(
                fallback_key.clone(),
                ShareAccessSelection {
                    provider_id: fallback.provider_id,
                    tenant_id: fallback.tenant_id,
                    subject_id: fallback.subject_id,
                    identity_key: fallback_key,
                },
            );
        }
    }
    let mut selected: Vec<_> = selected.into_values().collect();
    selected.sort_by(|left, right| left.identity_key.cmp(&right.identity_key));
    ShareAccessSummary {
        mode: share.access_mode,
        selected,
        deployment_allowed_subject_ids: deployment_allowed_subject_ids.to_vec(),
        share_allowed_subject_ids: acl.to_vec(),
        broadened_by_deployment_subjects: deployment_allowed_subject_ids
            .iter()
            .any(|subject| acl.contains(subject)),
        identity_key_acl: true,
    }
}

/// Effects the host must perform after authority changes. Returning them keeps this
/// module independent of the session controller and viewer stream registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthorityEffect {
    CancelShareTurn {
        share_id: String,
    },
    CancelChildTurns {
        share_id: String,
        viewer_subject: Option<String>,
    },
    CloseShare {
        share_id: String,
    },
    CloseViewerStreams {
        share_id: String,
        viewer_subject: String,
    },
    CancelPendingCalls {
        share_id: String,
    },
    RecheckAdmission {
        share_id: String,
    },
    ReconcileSourceAccess {
        session_id: String,
    },
    ScheduleShareExpiry {
        share_id: String,
    },
    AccessChanged,
}

/// Reads and adopted states of the Relay's authority over this host's shares.
pub struct RelayAuthority {
    relay_access: Arc<Mutex<HashMap<String, ShareAccessStateFrame>>>,
    relay_generations: Arc<Mutex<HashMap<String, u64>>>,
}

impl Default for RelayAuthority {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayAuthority {
    pub fn new() -> Self {
        Self {
            relay_access: Arc::new(Mutex::new(HashMap::new())),
            relay_generations: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn generation_of(&self, share_id: &str) -> u64 {
        self.relay_generations
            .lock()
            .ok()
            .and_then(|generations| generations.get(share_id).copied())
            .unwrap_or(0)
    }

    pub fn held_state(&self, share_id: &str) -> Option<ShareAccessStateFrame> {
        self.relay_access.lock().ok()?.get(share_id).cloned()
    }

    /// Whether one Relay admission still stands for one viewer.
    pub fn viewer_admitted(
        &self,
        share_id: &str,
        viewer: &ShareRpcActor,
        now_ms: i64,
        disposed: bool,
    ) -> bool {
        if disposed {
            return false;
        }
        let Some(state) = self.held_state(share_id) else {
            return false;
        };
        if is_expired(state.expires_at.as_deref(), now_ms) {
            return false;
        }
        requester_still_admitted(
            state_access_mode(state.access_mode),
            &state.allowed_subject_ids,
            &IdentityTriple {
                provider_id: viewer.provider_id.clone(),
                tenant_id: viewer.tenant_id.clone(),
                subject_id: viewer.subject_id.clone(),
            },
        )
    }

    /// Forget one share's held authority after the worker reconnected it.
    pub fn forget_relay_access(&self, share_id: &str) -> Vec<AuthorityEffect> {
        if let Ok(mut access) = self.relay_access.lock() {
            access.remove(share_id);
        }
        vec![AuthorityEffect::AccessChanged]
    }

    /// Fence off one share's held authority and release work admitted against it.
    pub fn invalidate_relay_access(
        &self,
        share_id: &str,
        stop_turn: bool,
        share_online: bool,
    ) -> Vec<AuthorityEffect> {
        if let Ok(mut generations) = self.relay_generations.lock() {
            let generation = generations.get(share_id).copied().unwrap_or(0);
            generations.insert(share_id.to_owned(), generation + 1);
        }
        let held = self
            .relay_access
            .lock()
            .ok()
            .and_then(|mut access| access.remove(share_id));
        let mut effects = Vec::new();
        if stop_turn && (held.is_some() || share_online) {
            effects.push(AuthorityEffect::CancelShareTurn {
                share_id: share_id.to_owned(),
            });
            effects.push(AuthorityEffect::CancelChildTurns {
                share_id: share_id.to_owned(),
                viewer_subject: None,
            });
        }
        effects.push(AuthorityEffect::CloseShare {
            share_id: share_id.to_owned(),
        });
        effects.push(AuthorityEffect::AccessChanged);
        effects
    }

    /// Adopt one Relay statement of a share's access. Stale revisions within the
    /// same generation are ignored. The fork switch is replaced only when stated.
    pub fn apply_relay_access(
        &self,
        share_id: &str,
        state: ShareAccessStateFrame,
        share: Option<&OwnerShare>,
        deployment_allowed_subject_ids: &[String],
        owner_identity: Option<&dsh_experimental_liveshare_protocol::units::u083a::IdentityActor>,
        disposed: bool,
    ) -> (Vec<AuthorityEffect>, Option<OwnerShare>) {
        if disposed {
            return (Vec::new(), None);
        }
        let previous = self.held_state(share_id);
        if previous
            .as_ref()
            .is_some_and(|previous| previous.version >= state.version)
        {
            return (Vec::new(), share.cloned());
        }
        if let Ok(mut access) = self.relay_access.lock() {
            access.insert(share_id.to_owned(), state.clone());
        }
        let Some(share) = share else {
            return (vec![AuthorityEffect::AccessChanged], None);
        };
        let next_allows_fork = state.allows_fork.unwrap_or(share.allows_fork);
        let access_mode = state_access_mode(state.access_mode);
        let mut next = share.clone();
        next.access_mode = access_mode;
        next.allowed_subject_ids = state.allowed_subject_ids.clone();
        next.allows_fork = next_allows_fork;
        next.access = Some(access_summary_for_acl(
            &next,
            &state.allowed_subject_ids,
            deployment_allowed_subject_ids,
            owner_identity,
        ));
        next.revision += 1;
        if let Some(expires_at) = &state.expires_at {
            next.expires_at = Some(expires_at.clone());
        }
        let mut effects = vec![AuthorityEffect::ScheduleShareExpiry {
            share_id: share_id.to_owned(),
        }];
        if let Some(previous) = previous {
            let changed = previous.session_mode != state.session_mode
                || previous.allows_fork != Some(next_allows_fork)
                || previous.access_mode != state.access_mode
                || previous.allowed_subject_ids != state.allowed_subject_ids
                || previous.expires_at != state.expires_at;
            if changed {
                if previous.session_mode == ProtocolViewerSessionMode::Write
                    && state.session_mode != ProtocolViewerSessionMode::Write
                {
                    effects.push(AuthorityEffect::CancelPendingCalls {
                        share_id: share_id.to_owned(),
                    });
                }
                effects.push(AuthorityEffect::RecheckAdmission {
                    share_id: share_id.to_owned(),
                });
                if admission_narrowed(&previous, &state) {
                    effects.push(AuthorityEffect::CancelShareTurn {
                        share_id: share_id.to_owned(),
                    });
                }
                for session_id in &share.session_ids {
                    effects.push(AuthorityEffect::ReconcileSourceAccess {
                        session_id: session_id.clone(),
                    });
                }
            }
        }
        effects.push(AuthorityEffect::AccessChanged);
        (effects, Some(next))
    }

    /// Read one share's authority from its Relay and adopt what it states.
    pub async fn read_relay_authority(&self, share: &OwnerShare) -> RelayAuthorityRead {
        let generation = self.generation_of(&share.share_id);
        let answer = relay_authority_read_http(share).await;
        if generation != self.generation_of(&share.share_id) {
            return RelayAuthorityRead::Failed;
        }
        match answer {
            RelayAuthorityAnswer::Missing
            | RelayAuthorityAnswer::Refused
            | RelayAuthorityAnswer::Unavailable => RelayAuthorityRead::Failed,
            RelayAuthorityAnswer::State(access_state) => RelayAuthorityRead::Ok { access_state },
        }
    }

    /// The tier this host may still drive one share with: the narrower of the owner's
    /// record and the Relay report, never a widening and never past expiry.
    pub fn drivable_mode_of(
        &self,
        share: Option<&OwnerShare>,
        now_ms: i64,
        disposed: bool,
    ) -> Option<ViewerSessionMode> {
        if disposed {
            return None;
        }
        let share = share?;
        if is_expired(share.expires_at.as_deref(), now_ms) {
            return None;
        }
        let reported = self.held_state(&share.share_id)?.session_mode;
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

#[derive(Clone, Debug)]
enum RelayAuthorityAnswer {
    State(ShareAccessStateFrame),
    Missing,
    Refused,
    Unavailable,
}

/// Perform the authenticated HTTP authority read. Transport failure and deadline are
/// unavailable; only 404/410 are a missing share, and only 401/403 are refusal.
async fn relay_authority_read_http(share: &OwnerShare) -> RelayAuthorityAnswer {
    let endpoint = format!(
        "{}/__liveshare/requests?shareId={}",
        share.relay, share.share_id
    );
    let response = match reqwest::Client::new()
        .get(endpoint)
        .bearer_auth(&share.gateway_token)
        .timeout(Duration::from_secs(5))
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return RelayAuthorityAnswer::Unavailable,
    };
    let status = response.status().as_u16();
    if status == 404 || status == 410 {
        return RelayAuthorityAnswer::Missing;
    }
    if status == 401 || status == 403 {
        return RelayAuthorityAnswer::Refused;
    }
    if !(200..300).contains(&status) {
        return RelayAuthorityAnswer::Unavailable;
    }
    let Ok(mut data) = response.json::<Value>().await else {
        return RelayAuthorityAnswer::Unavailable;
    };
    if !data.is_object() {
        return RelayAuthorityAnswer::Unavailable;
    }
    data.as_object_mut()
        .map(|object| object.insert("type".to_owned(), json!("share-access-state")));
    match parse_share_access_state(&data) {
        Some(state) => RelayAuthorityAnswer::State(state),
        None => RelayAuthorityAnswer::Unavailable,
    }
}

/// One request and the exact Relay connection that may receive its response.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRequest<T> {
    pub token: String,
    pub share_id: String,
    pub id: u64,
    pub owner: T,
    pub since: Instant,
}

/// Request identities remain distinct when a Relay reconnects and reuses numeric ids.
pub struct PendingRpc<T>
where
    T: Eq + Hash + Copy,
{
    tokens: HashMap<String, PendingRequest<T>>,
    owners: HashMap<T, HashMap<u64, String>>,
}

impl<T> Default for PendingRpc<T>
where
    T: Eq + Hash + Copy,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<T> PendingRpc<T>
where
    T: Eq + Hash + Copy,
{
    pub fn new() -> Self {
        Self {
            tokens: HashMap::new(),
            owners: HashMap::new(),
        }
    }

    /// Register a request with a new IPC token.
    pub fn add(
        &mut self,
        share_id: String,
        id: u64,
        owner: T,
    ) -> Result<PendingRequest<T>, String> {
        let by_id = self.owners.entry(owner).or_default();
        if by_id.contains_key(&id) {
            return Err("Relay request id is already pending on this socket".to_owned());
        }
        let request = PendingRequest {
            token: uuid::Uuid::new_v4().to_string(),
            share_id,
            id,
            owner,
            since: Instant::now(),
        };
        by_id.insert(id, request.token.clone());
        self.tokens.insert(request.token.clone(), request.clone());
        Ok(request)
    }

    /// Claim an answer only when all IPC correlation fields match.
    pub fn take(&mut self, token: &str, share_id: &str, id: u64) -> Option<PendingRequest<T>> {
        let request = self.tokens.get(token)?;
        if request.share_id != share_id || request.id != id {
            return None;
        }
        let (owner, id) = (request.owner, request.id);
        self.cancel(owner, id)
    }

    /// Remove one socket-local request.
    pub fn cancel(&mut self, owner: T, id: u64) -> Option<PendingRequest<T>> {
        let token = self.owners.get(&owner)?.get(&id)?.clone();
        let request = self.tokens.remove(&token)?;
        if let Some(requests) = self.owners.get_mut(&owner) {
            requests.remove(&id);
            if requests.is_empty() {
                self.owners.remove(&owner);
            }
        }
        Some(request)
    }

    /// Remove all requests on a closed socket.
    pub fn clear(&mut self, owner: T) -> Vec<PendingRequest<T>> {
        let Some(requests) = self.owners.remove(&owner) else {
            return Vec::new();
        };
        let mut removed = Vec::with_capacity(requests.len());
        for (_, token) in requests {
            if let Some(request) = self.tokens.remove(&token) {
                removed.push(request);
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_experimental_liveshare_protocol::units::u083a::AccessMode as ProtocolAccessMode;

    fn actor(subject: &str) -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "p".into(),
            tenant_id: "t".into(),
            subject_id: subject.into(),
            display_name: None,
            credential: None,
        }
    }

    #[test]
    fn admission_uses_subject_or_canonical_identity_key() {
        let identity = IdentityTriple {
            provider_id: "p".into(),
            tenant_id: "t".into(),
            subject_id: "s".into(),
        };
        assert!(requester_still_admitted(AccessMode::Open, &[], &identity));
        assert!(!requester_still_admitted(
            AccessMode::Selected,
            &[],
            &identity
        ));
        assert!(requester_still_admitted(
            AccessMode::Selected,
            &["s".into()],
            &identity
        ));
        assert!(requester_still_admitted(
            AccessMode::Selected,
            &[identity_key_of(&identity)],
            &identity
        ));
    }

    #[test]
    fn narrowed_admission_detects_open_to_selected_and_removed_subjects() {
        let mut previous = ShareAccessStateFrame::new(
            1,
            ProtocolAccessMode::Open,
            vec![],
            ProtocolViewerSessionMode::View,
        );
        let mut next = previous.clone();
        next.access_mode = ProtocolAccessMode::Selected;
        assert!(admission_narrowed(&previous, &next));
        previous.allowed_subject_ids = vec!["a".into(), "b".into()];
        next = previous.clone();
        next.allowed_subject_ids = vec!["a".into()];
        assert!(admission_narrowed(&previous, &next));
    }

    #[test]
    fn pending_rpc_requires_token_share_id_and_socket_local_id() {
        let mut pending = PendingRpc::new();
        let request = pending.add("share".into(), 7, 1u64).unwrap();
        assert!(pending.take(&request.token, "other", 7).is_none());
        assert!(pending.take(&request.token, "share", 8).is_none());
        assert_eq!(pending.take(&request.token, "share", 7).unwrap().id, 7);
        assert!(pending.cancel(1, 7).is_none());
    }
}
