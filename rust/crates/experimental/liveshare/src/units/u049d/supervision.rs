//! Owner tunnel registration supervision: token discipline, replay, cancellation, and reconnect state.

use std::collections::{HashMap, HashSet};

use dsh_experimental_liveshare_protocol::units::u083a::{
    TunnelRegistrationToken, TunnelRequestToken, TunnelShareSpec, TunnelWorkerCommand,
    TunnelWorkerEvent,
};
use uuid::Uuid;

use super::owner::OwnerShare;
use super::util::{INITIAL_RETRY_BACKOFF, RetryBackoff, retry_backoff_next, retry_backoff_settled};

/// A registration intent the owner still holds, retained across process/socket replacement.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareRegistration {
    pub spec: TunnelShareSpec,
    pub registration_token: TunnelRegistrationToken,
    pub version: Option<u64>,
    pub connected: bool,
}

/// Effect the supervisor asks its transport/process owner to perform.
#[derive(Clone, Debug, PartialEq)]
pub enum TunnelSupervisionEffect {
    Send(TunnelWorkerCommand),
    Emit(TunnelWorkerEvent),
    Replay(Vec<TunnelWorkerCommand>),
}

/// Owner commands omit their registration identity: the supervisor mints and validates it.
#[derive(Clone, Debug, PartialEq)]
pub enum TunnelWorkerInput {
    AddShare {
        share: TunnelShareSpec,
    },
    RemoveShare {
        share_id: String,
    },
    ShareRpcResponse {
        token: TunnelRequestToken,
        share_id: String,
        id: u64,
        status: u16,
        body: Option<serde_json::Value>,
    },
    Shutdown,
}

/// Supervision of one long-lived owner gateway. It is deliberately transport-neutral: the
/// same decision order is used whether the transport is a supervised child process or a
/// native in-process WebSocket task.
pub struct RegistrationSupervisor {
    /// Ids the current connection is expected to carry.
    pub shares: HashSet<String>,
    /// Current add identity and latest committed Relay intent, retained across replacement.
    pub registrations: HashMap<String, ShareRegistration>,
    /// Requests currently owed an owner answer.
    pub requests: HashMap<TunnelRequestToken, TunnelWorkerEvent>,
    /// Queue held until the transport reports readiness.
    pub queue: Vec<TunnelWorkerCommand>,
    pub ready: bool,
    pub stopping: bool,
    pub backoff: RetryBackoff,
}

impl Default for RegistrationSupervisor {
    fn default() -> Self {
        Self {
            shares: HashSet::new(),
            registrations: HashMap::new(),
            requests: HashMap::new(),
            queue: Vec::new(),
            ready: false,
            stopping: false,
            backoff: INITIAL_RETRY_BACKOFF,
        }
    }
}

impl RegistrationSupervisor {
    fn cancel_requests(&mut self, share_id: Option<&str>) -> Vec<TunnelSupervisionEffect> {
        let keys: Vec<_> = self
            .requests
            .iter()
            .filter_map(|(token, event)| {
                let event_share = match event {
                    TunnelWorkerEvent::ShareRpcRequest {
                        share_id: share, ..
                    } => Some(share.as_str()),
                    _ => None,
                };
                (share_id.is_none_or(|wanted| event_share == Some(wanted))).then_some(token.clone())
            })
            .collect();
        for token in keys {
            self.requests.remove(&token);
        }
        Vec::new()
    }

    /// Queue or accept one owner command. Responses for stale, replacement, id-mismatched,
    /// or cross-share requests are dropped rather than delivered.
    pub fn send(&mut self, input: TunnelWorkerInput) -> Vec<TunnelSupervisionEffect> {
        if self.stopping {
            return Vec::new();
        }
        match input {
            TunnelWorkerInput::ShareRpcResponse {
                token,
                share_id,
                id,
                status,
                body,
            } => {
                let Some(request) = self.requests.get(&token).cloned() else {
                    return Vec::new();
                };
                let valid = match &request {
                    TunnelWorkerEvent::ShareRpcRequest {
                        share_id: request_share,
                        id: request_id,
                        registration_token,
                        ..
                    } => {
                        *request_id == id
                            && request_share == &share_id
                            && self
                                .registrations
                                .get(request_share)
                                .is_some_and(|registration| {
                                    registration.registration_token == *registration_token
                                })
                    }
                    _ => false,
                };
                if !valid {
                    return Vec::new();
                }
                self.requests.remove(&token);
                let registration_token = match request {
                    TunnelWorkerEvent::ShareRpcRequest {
                        registration_token, ..
                    } => registration_token,
                    _ => return Vec::new(),
                };
                let command = TunnelWorkerCommand::ShareRpcResponse {
                    registration_token,
                    token,
                    share_id,
                    id,
                    status,
                    body,
                };
                if self.ready {
                    vec![TunnelSupervisionEffect::Send(command)]
                } else {
                    self.queue.push(command);
                    Vec::new()
                }
            }
            TunnelWorkerInput::AddShare { share } => {
                self.cancel_requests(Some(&share.share_id));
                let registration_token = Uuid::new_v4().to_string();
                self.shares.insert(share.share_id.clone());
                self.registrations.insert(
                    share.share_id.clone(),
                    ShareRegistration {
                        spec: share.clone(),
                        registration_token: registration_token.clone(),
                        version: None,
                        connected: false,
                    },
                );
                let command = TunnelWorkerCommand::AddShare {
                    registration_token,
                    share,
                };
                if self.ready {
                    vec![TunnelSupervisionEffect::Send(command)]
                } else {
                    self.queue.push(command);
                    Vec::new()
                }
            }
            TunnelWorkerInput::RemoveShare { share_id } => {
                self.cancel_requests(Some(&share_id));
                self.shares.remove(&share_id);
                if self.registrations.remove(&share_id).is_none() {
                    return Vec::new();
                }
                let command = TunnelWorkerCommand::RemoveShare { share_id };
                if self.ready {
                    vec![TunnelSupervisionEffect::Send(command)]
                } else {
                    self.queue.push(command);
                    Vec::new()
                }
            }
            TunnelWorkerInput::Shutdown => {
                self.stopping = true;
                vec![TunnelSupervisionEffect::Send(TunnelWorkerCommand::Shutdown)]
            }
        }
    }

    fn registration_of(&mut self, share_id: &str) -> Option<&mut ShareRegistration> {
        self.registrations.get_mut(share_id)
    }

    /// Handle one worker event. Registration-token fencing runs before semantics, so a stale
    /// connection cannot mutate the intent or satisfy requests of its replacement.
    pub fn on_event(&mut self, event: TunnelWorkerEvent) -> Vec<TunnelSupervisionEffect> {
        let (share_id, registration_token) = match &event {
            TunnelWorkerEvent::Ready => {
                return {
                    self.ready = true;
                    let queued = std::mem::take(&mut self.queue);
                    queued
                        .into_iter()
                        .map(TunnelSupervisionEffect::Send)
                        .collect()
                };
            }
            TunnelWorkerEvent::ShareRpcRequest {
                share_id,
                registration_token,
                ..
            }
            | TunnelWorkerEvent::ShareRpcCancel {
                share_id,
                registration_token,
                ..
            }
            | TunnelWorkerEvent::ShareAccessState {
                share_id,
                registration_token,
                ..
            }
            | TunnelWorkerEvent::ShareConnected {
                share_id,
                registration_token,
            }
            | TunnelWorkerEvent::ShareError {
                share_id,
                registration_token,
                ..
            }
            | TunnelWorkerEvent::ShareClosed {
                share_id,
                registration_token,
                ..
            } => (share_id.clone(), registration_token.clone()),
        };
        if self
            .registrations
            .get(&share_id)
            .is_none_or(|registration| registration.registration_token != registration_token)
        {
            return Vec::new();
        }
        match &event {
            TunnelWorkerEvent::ShareAccessState {
                version,
                access_mode,
                allowed_subject_ids,
                session_mode,
                allows_fork,
                expires_at,
                ..
            } => {
                let Some(registration) = self.registration_of(&share_id) else {
                    return Vec::new();
                };
                if !registration.connected
                    || registration
                        .version
                        .is_some_and(|current| current >= *version)
                {
                    return Vec::new();
                }
                registration.spec.access_mode = *access_mode;
                registration.spec.allowed_subject_ids = allowed_subject_ids.clone();
                registration.spec.session_mode = Some(*session_mode);
                registration.spec.allows_fork = *allows_fork;
                registration.spec.expires_at = expires_at.clone();
                registration.version = Some(*version);
            }
            TunnelWorkerEvent::ShareRpcRequest { token, .. } => {
                self.requests.insert(token.clone(), event.clone());
            }
            TunnelWorkerEvent::ShareRpcCancel { token, id, .. } => {
                let remove = self
                    .requests
                    .get(token)
                    .is_some_and(|request| match request {
                        TunnelWorkerEvent::ShareRpcRequest {
                            share_id: request_share,
                            id: request_id,
                            registration_token: request_registration,
                            ..
                        } => {
                            request_share == &share_id
                                && request_id == id
                                && request_registration == &registration_token
                        }
                        _ => false,
                    });
                if remove {
                    self.requests.remove(token);
                }
            }
            TunnelWorkerEvent::ShareConnected { .. } => {
                self.shares.insert(share_id.clone());
                if let Some(registration) = self.registration_of(&share_id) {
                    registration.connected = true;
                    registration.version = None;
                }
            }
            TunnelWorkerEvent::ShareError { .. } | TunnelWorkerEvent::ShareClosed { .. } => {
                if let Some(registration) = self.registration_of(&share_id) {
                    registration.connected = false;
                    registration.version = None;
                }
                if matches!(event, TunnelWorkerEvent::ShareError { .. }) {
                    self.shares.remove(&share_id);
                }
            }
            TunnelWorkerEvent::Ready => unreachable!(),
        }
        vec![TunnelSupervisionEffect::Emit(event)]
    }

    /// Socket/process loss invalidates authority but never forgets retained registration intent.
    /// Every active share is reported offline in registration order before replay is scheduled.
    pub fn on_transport_exit(
        &mut self,
        message: &str,
        alive_ms: Option<u64>,
    ) -> Vec<TunnelSupervisionEffect> {
        self.ready = false;
        if alive_ms.is_some_and(|alive| alive >= 30_000) {
            self.backoff = retry_backoff_settled();
        }
        self.cancel_requests(None);
        if self.stopping {
            return Vec::new();
        }
        self.queue.clear();
        let mut effects = Vec::new();
        let mut replay = Vec::new();
        let mut ids: Vec<_> = self.registrations.keys().cloned().collect();
        ids.sort();
        for share_id in ids {
            let Some(registration) = self.registrations.get_mut(&share_id) else {
                continue;
            };
            registration.connected = false;
            registration.version = None;
            effects.push(TunnelSupervisionEffect::Emit(
                TunnelWorkerEvent::ShareError {
                    registration_token: registration.registration_token.clone(),
                    share_id: share_id.clone(),
                    message: message.to_owned(),
                },
            ));
            replay.push(TunnelWorkerCommand::AddShare {
                registration_token: registration.registration_token.clone(),
                share: registration.spec.clone(),
            });
        }
        if !replay.is_empty() {
            effects.push(TunnelSupervisionEffect::Replay(replay));
        }
        self.backoff = retry_backoff_next(self.backoff);
        effects
    }

    /// Commands the replacement must receive, in registration order. Retained Relay state is
    /// replayed, including adopted ACL/tier revisions; no share silently falls back to the older
    /// owner file while the Relay authority was newer.
    pub fn replay_registrations(&self) -> Vec<TunnelWorkerCommand> {
        let mut registrations: Vec<_> = self.registrations.values().collect();
        registrations.sort_by(|left, right| left.spec.share_id.cmp(&right.spec.share_id));
        registrations
            .into_iter()
            .map(|registration| TunnelWorkerCommand::AddShare {
                registration_token: registration.registration_token.clone(),
                share: registration.spec.clone(),
            })
            .collect()
    }
}

/// Fields one gateway registration needs from a share, before it is stored as an OwnerShare.
pub fn share_spec(
    share: &OwnerShare,
    credential: Option<String>,
    instance_id: &str,
    owner_identity: Option<dsh_experimental_liveshare_protocol::units::u083a::IdentityActor>,
) -> TunnelShareSpec {
    TunnelShareSpec {
        connection: Default::default(),
        share_id: share.share_id.clone(),
        session_id: share.primary_session_id().to_owned(),
        session_title: share.session_title.clone(),
        relay: share.relay.clone(),
        gateway_token: share.gateway_token.clone(),
        access_mode: match share.access_mode.stored() {
            super::types::AccessMode::Open => {
                dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Open
            }
            super::types::AccessMode::Selected | super::types::AccessMode::Approval => {
                dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Selected
            }
        },
        allowed_subject_ids: share.allowed_subject_ids.clone(),
        expires_at: share.expires_at.clone(),
        owner_provider_id: owner_identity
            .as_ref()
            .map(|owner| owner.identity.provider_id.clone()),
        owner_tenant_id: owner_identity
            .as_ref()
            .map(|owner| owner.identity.tenant_id.clone()),
        owner_display_name: owner_identity
            .as_ref()
            .map(|owner| owner.display_name.clone())
            .unwrap_or_default(),
        dsh_version: None,
        platform: None,
        owner_instance_id: Some(instance_id.to_owned()),
        owner_credential: credential,
        allows_fork: Some(share.allows_fork),
        session_mode: Some(share.session_mode),
    }
}

/// Expiry deadline arithmetic. A deadline beyond one timer's maximum is armed in bounded
/// steps by the owner; this helper reports the exact next wait.
pub const MAX_EXPIRY_TIMER_MS: i64 = i32::MAX as i64;
pub fn expiry_wait_ms(now_ms: i64, deadline_ms: i64) -> i64 {
    deadline_ms
        .saturating_sub(now_ms)
        .clamp(0, MAX_EXPIRY_TIMER_MS)
}

/// Pending-removal retry timing: first 30 seconds, geometrically widening to 30 minutes.
pub const PENDING_REMOVAL_RETRY_MS: u64 = 30_000;
pub const PENDING_REMOVAL_MAX_WAIT_MS: u64 = 30 * 60_000;

pub fn pending_removal_next_wait(attempt: u32) -> u64 {
    let shift = attempt.saturating_sub(1).min(10);
    (PENDING_REMOVAL_RETRY_MS << shift).min(PENDING_REMOVAL_MAX_WAIT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec(id: &str) -> TunnelShareSpec {
        TunnelShareSpec {
            connection: Default::default(),
            share_id: id.into(),
            session_id: "session".into(),
            session_title: "Session".into(),
            relay: "https://relay.example".into(),
            gateway_token: "token".into(),
            access_mode: dsh_experimental_liveshare_protocol::units::u083a::AccessMode::Open,
            owner_provider_id: None,
            owner_tenant_id: None,
            owner_display_name: String::new(),
            dsh_version: None,
            platform: None,
            owner_instance_id: Some("instance".into()),
            allows_fork: Some(false),
            session_mode: Some(
                dsh_experimental_liveshare_protocol::units::u083a::ViewerSessionMode::View,
            ),
            owner_credential: None,
            allowed_subject_ids: vec![],
            expires_at: None,
        }
    }

    #[test]
    fn registration_tokens_fence_replacement_events() {
        let mut supervisor = RegistrationSupervisor::default();
        supervisor.ready = true;
        let effects = supervisor.send(TunnelWorkerInput::AddShare { share: spec("s") });
        let TunnelSupervisionEffect::Send(TunnelWorkerCommand::AddShare {
            registration_token, ..
        }) = &effects[0]
        else {
            panic!()
        };
        let token = registration_token.clone();
        assert!(
            supervisor
                .on_event(TunnelWorkerEvent::ShareConnected {
                    registration_token: "stale".into(),
                    share_id: "s".into()
                })
                .is_empty()
        );
        assert!(!supervisor.registrations["s"].connected);
        assert!(
            !supervisor
                .on_event(TunnelWorkerEvent::ShareConnected {
                    registration_token: token,
                    share_id: "s".into()
                })
                .is_empty()
        );
        assert!(supervisor.registrations["s"].connected);
    }

    #[test]
    fn transport_loss_replays_intent_and_reports_offline() {
        let mut supervisor = RegistrationSupervisor::default();
        supervisor.ready = true;
        supervisor.send(TunnelWorkerInput::AddShare { share: spec("s") });
        let effects = supervisor.on_transport_exit("lost", Some(31_000));
        assert!(effects.iter().any(|effect| matches!(effect, TunnelSupervisionEffect::Emit(TunnelWorkerEvent::ShareError { message, .. }) if message == "lost")));
        assert!(effects.iter().any(|effect| matches!(effect, TunnelSupervisionEffect::Replay(commands) if commands.len() == 1)));
        assert_eq!(supervisor.backoff.delay_ms, 1_000);
    }
}
