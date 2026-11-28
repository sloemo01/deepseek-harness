//! Owner share-management operations behind the `liveshareShares` Remote.
//!
//! This is a direct Rust port of `host/owner-share-operations.ts`. Host services that are owned by
//! other migration units are represented by narrow ports; the operation order, refusal codes,
//! messages, persistence rollback, and worker-message sequencing are kept here.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use dsh_experimental_liveshare_protocol::units::u083a::{ShareRpcActor, TunnelShareSpec};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::units::u049d::{
    AccessMode, AddShareSessionsRequest, CreateShareRequest, CreatedShare, ForkRegistry,
    LiveshareError, LiveshareResult, OwnerIdentityRequest, OwnerIdentityState, OwnerIdentityStatus,
    OwnerRelayState, OwnerShare, OwnerShareList, OwnerShareView, PendingRelayRemoval,
    RelayConnectivityView, RelayPublishView, SetRelayRequest, SetShareCapabilitiesRequest,
    ShareAudit, ShareAuditEntryView, ShareAuditRequest, ShareCapabilities, ShareCapabilityGroup,
    ShareCapabilityOffers, SharePermissions, ShareSessions, StopShareRequest, StopShareResult,
    StoredOwnerCredential, TestPublishRequest, UpdateSharePermissionsRequest, ViewerPluginAccess,
    ViewerPluginPolicyRefusal, ViewerPluginPolicySelection, ViewerSessionMode, base64_url,
    normalize_relay_url, read_viewer_plugin_policies,
};

/// Longest share lifetime an owner may set from the dialog; longer links need a fresh decision.
pub const MAX_SHARE_TTL_MINUTES: u64 = 7 * 24 * 60;
/// Media type an answer carries when the Relay states none, and the unavailable answer's own.
pub const DEFAULT_CONTENT_TYPE: &str = "application/json; charset=utf-8";

fn remote_error(code: &str, message: impl Into<String>) -> LiveshareError {
    LiveshareError::new(format!("liveshareShares/{code}"), message)
}

fn detailed_remote_error(code: &str, message: impl Into<String>, details: Value) -> LiveshareError {
    LiveshareError::with_details(format!("liveshareShares/{code}"), message, details)
}

fn iso_now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn iso_after_minutes(minutes: u64) -> String {
    (Utc::now() + Duration::minutes(minutes as i64))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Cryptographically random base64url text in the same sizes as the TypeScript host.
///
/// UUIDv4 is used as the operating-system randomness source already available to this crate; the
/// concatenated bytes are truncated, so the visible alphabet and entropy size match `randomBytes`.
pub(crate) fn random_base64url(bytes: usize) -> String {
    let mut material = Vec::with_capacity(bytes + 16);
    while material.len() < bytes {
        material.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    base64_url(&material[..bytes])
}

fn dedupe(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    for value in values {
        if !result.contains(&value) {
            result.push(value);
        }
    }
    result
}

/// One forwarded Relay answer, detached from the transport response so its fields are stated once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayRead {
    pub ok: bool,
    pub status: u16,
    pub content_type: String,
    pub text: String,
}

/// Raw HTTP response one Relay fetch implementation returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayHttpResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub text: String,
}

/// Relay HTTP transport used for owner audit reads.
#[async_trait]
pub trait RelayFetchPort: Send + Sync {
    async fn get_bearer(
        &self,
        url: reqwest::Url,
        bearer: &str,
    ) -> Result<RelayHttpResponse, String>;
}

/// Production Relay fetch implementation backed by reqwest.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReqwestRelayFetch;

#[async_trait]
impl RelayFetchPort for ReqwestRelayFetch {
    async fn get_bearer(
        &self,
        url: reqwest::Url,
        bearer: &str,
    ) -> Result<RelayHttpResponse, String> {
        let response = reqwest::Client::new()
            .get(url)
            .bearer_auth(bearer)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let text = response.text().await.map_err(|error| error.to_string())?;
        Ok(RelayHttpResponse {
            status,
            content_type,
            text,
        })
    }
}

/// Forward one audit read to the Relay that carries a share, preserving status and media type.
pub async fn relay_read_through_share(
    share: &OwnerShare,
    relay_path: &str,
    fetch_relay: &Arc<dyn RelayFetchPort>,
) -> RelayRead {
    let mut relay_url = match reqwest::Url::parse(&format!("{}/{relay_path}", share.relay)) {
        Ok(url) => url,
        Err(_) => {
            return RelayRead {
                ok: false,
                status: 502,
                content_type: DEFAULT_CONTENT_TYPE.to_owned(),
                text: json!({"error":"relay-unavailable"}).to_string(),
            };
        }
    };
    relay_url
        .query_pairs_mut()
        .append_pair("shareId", &share.share_id);
    match fetch_relay
        .get_bearer(relay_url, &share.gateway_token)
        .await
    {
        Ok(response) => RelayRead {
            ok: (200..300).contains(&response.status),
            status: response.status,
            content_type: response
                .content_type
                .unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned()),
            text: response.text,
        },
        Err(_) => RelayRead {
            ok: false,
            status: 502,
            content_type: DEFAULT_CONTENT_TYPE.to_owned(),
            text: json!({"error":"relay-unavailable"}).to_string(),
        },
    }
}

/// Parse one Relay audit answer into the owner-facing record.
pub fn read_share_audit(body: &str) -> Option<ShareAudit> {
    if body.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(body).ok()?;
    let object = parsed.as_object()?;
    let entries = object.get("events")?.as_array()?;
    let mut events = Vec::with_capacity(entries.len());
    for entry in entries {
        let entry = entry.as_object()?;
        let id = entry.get("id")?.as_str()?.to_owned();
        let action = entry.get("action")?.as_str()?.to_owned();
        let created_at = entry.get("createdAt")?.as_str()?.to_owned();
        let actor = entry
            .get("actor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let detail = entry.get("detail").cloned();
        events.push(ShareAuditEntryView {
            id,
            action,
            created_at,
            actor,
            detail,
        });
    }
    Some(ShareAudit { events })
}

/// Workspace placement fact needed to enforce the one-workspace share invariant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacePlacement {
    pub id: String,
    pub session_ids: Vec<String>,
}

/// Refuse source Sessions the host cannot place in the share's one workspace.
pub fn assert_one_workspace(
    share: &OwnerShare,
    additions: &[String],
    workspaces: Option<&[WorkspacePlacement]>,
) -> LiveshareResult<()> {
    let Some(workspaces) = workspaces else {
        return Err(remote_error(
            "workspace-unavailable",
            "this host cannot resolve workspaces, so it cannot add source Sessions",
        ));
    };
    let workspace_of = |session_id: &str| {
        workspaces
            .iter()
            .find(|workspace| workspace.session_ids.iter().any(|id| id == session_id))
            .map(|workspace| workspace.id.as_str())
    };
    let primary = share.session_ids.first().cloned();
    let required = primary.as_deref().and_then(|session| workspace_of(session));
    let Some(required) = required.map(str::to_owned) else {
        return Err(detailed_remote_error(
            "session-workspace-unknown",
            "the share has no workspace to place added Sessions in",
            json!({"sessionId": primary.unwrap_or_default()}),
        ));
    };
    for session_id in share.session_ids.iter().chain(additions.iter()) {
        let Some(actual) = workspace_of(session_id) else {
            return Err(detailed_remote_error(
                "session-workspace-unknown",
                format!("session {session_id} is not in a workspace"),
                json!({"sessionId": session_id}),
            ));
        };
        if actual != required {
            return Err(detailed_remote_error(
                "session-workspace-mismatch",
                format!("session {session_id} is not in the share's workspace"),
                json!({"sessionId": session_id, "workspaceId": required}),
            ));
        }
    }
    Ok(())
}

/// Project one stored share onto the owner list's wire record.
pub fn owner_share_view(share: &OwnerShare) -> OwnerShareView {
    OwnerShareView {
        share_id: share.share_id.clone(),
        session_id: share.primary_session_id().to_owned(),
        session_ids: share.session_ids.clone(),
        session_title: share.session_title.clone(),
        link: share.link.clone(),
        created_at: share.created_at.clone(),
        expires_at: share.expires_at.clone(),
        allows_fork: share.allows_fork,
        session_mode: share.session_mode,
        viewer_plugin_access: share.viewer_plugin_access,
        viewer_plugins: share.viewer_plugins.clone().unwrap_or_default(),
        online: share.online,
        access: share.access.clone().map(|mut access| {
            access.mode = access.mode.stored();
            access
        }),
    }
}

/// Whether one string is a usable Relay base URL.
pub fn is_relay_address(value: &str) -> bool {
    normalize_relay_url(value).is_ok()
}

/// Result the worker registration wait produces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareWaitResult {
    pub ok: bool,
    pub error: Option<String>,
}

/// Cached facts about one Relay address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayFacts {
    pub supports_credentials: Option<bool>,
}

/// Worker registration, expiry timers, and persistence channels used by owner operations.
#[async_trait]
pub trait TunnelSupervisionPort: Send + Sync {
    fn credential_for_relay(
        &self,
        relay: &str,
        credential: Option<&StoredOwnerCredential>,
    ) -> Option<String>;
    fn owner_identity_status(
        &self,
        relay: &str,
        credential: Option<&StoredOwnerCredential>,
    ) -> OwnerIdentityStatus;
    async fn wait_for_share(&self, share_id: &str, timeout_ms: u64) -> ShareWaitResult;
    fn send_add_share(&self, share: TunnelShareSpec);
    fn send_remove_share(&self, share_id: &str);
    fn share_spec(
        &self,
        share: &OwnerShare,
        credential: Option<&StoredOwnerCredential>,
    ) -> TunnelShareSpec;
    fn clear_share_expiry(&self, share_id: &str);
    fn schedule_share_expiry(&self, share: &OwnerShare);
    async fn reconcile_share_titles(&self);
    fn flush_pending_removals(&self);
    async fn delete_relay_row(&self, relay: &str, share_id: &str, gateway_token: &str) -> bool;
    fn arm_pending_removal_retry(&self);
    fn facts_for(&self, relay: &str) -> RelayFacts;
    async fn probe_relay_credential_support(&self, relay: &str);
    async fn probe_relay_connectivity(&self, relay: &str) -> RelayConnectivityView;
    async fn probe_relay_publish(&self, relay: &str, share: TunnelShareSpec) -> RelayPublishView;
    /// Credential token a claim should present for this Relay, whether or not it is expired locally.
    fn claimable_credential_for_relay(&self, relay: &str) -> Option<String>;
    /// Claim every surviving share at one Relay under the presented owner credential.
    async fn claim_owned_shares(
        &self,
        relay: &str,
        credential: Option<&str>,
    ) -> crate::units::u049d::ClaimOutcome;
    /// Stop the tunnel worker and every registration it supervises.
    async fn dispose(&self) {}
}

/// Relay authority facade owned by the relay-authority migration unit.
#[async_trait]
pub trait RelayAuthorityOperationsPort: Send + Sync {
    async fn read_relay_authority(&self, share: &OwnerShare);
}

/// Viewer-reader lifecycle facade.
pub trait ViewerReadOperationsPort: Send + Sync {
    /// Close every viewer resource owned by this host.
    fn close(&self) {}
    fn close_share(&self, share_id: &str);
    fn cancel_pending_calls(&self, share_id: &str);
}

/// Durable fork-registry facade.
#[async_trait]
pub trait ForkRegistryOperationsPort: Send + Sync {
    async fn revoke_share(&self, share_id: &str, revoked_at: &str) -> Result<(), String>;
}

#[async_trait]
impl ForkRegistryOperationsPort for ForkRegistry {
    async fn revoke_share(&self, share_id: &str, revoked_at: &str) -> Result<(), String> {
        ForkRegistry::revoke_share(self, share_id, revoked_at)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Source-access lifecycle facade.
#[async_trait]
pub trait SourceAccessOperationsPort: Send + Sync {
    async fn apply_source_access(
        &self,
        share: &OwnerShare,
        session_id: &str,
        trigger: &'static str,
    );
    fn source_confined(&self, share_id: &str, session_id: &str) -> bool;
    fn cancel_share_turn(&self, share_id: &str);
    fn cancel_child_turns(&self, share_id: &str, viewer: Option<&ShareRpcActor>);
    fn reconcile_source_access(&self, session_id: &str);
}

/// Owner-local state and host callbacks the twelve operations read and change.
#[async_trait]
pub trait OwnerOperationHostPort: Send + Sync {
    fn owner_state_held(&self) -> bool;
    fn offered_capabilities(&self) -> Vec<ShareCapabilityGroup>;
    fn workspaces(&self) -> Option<Vec<WorkspacePlacement>>;
    fn effective_relay(&self) -> Option<String>;
    fn relay_state(&self) -> OwnerRelayState;
    fn select_relay_address(&self, override_: Option<String>);
    fn bump_relay_revision(&self);
    fn stored_credential(&self) -> Option<StoredOwnerCredential>;
    async fn persist_owner_state(&self) -> Result<(), String>;
    fn access_changed(&self);
}

/// Dependency bundle for the exact owner operations.
#[derive(Clone)]
pub struct OwnerShareOperationDeps {
    pub owner_shares: Arc<RwLock<HashMap<String, OwnerShare>>>,
    pub pending_removals: Arc<RwLock<HashMap<String, PendingRelayRemoval>>>,
    pub relay_fetch: Arc<dyn RelayFetchPort>,
    pub allowed_subject_ids: Arc<Vec<String>>,
    pub forks: Arc<dyn ForkRegistryOperationsPort>,
    pub viewer_read: Arc<dyn ViewerReadOperationsPort>,
    pub relay: Arc<dyn RelayAuthorityOperationsPort>,
    pub tunnel: Arc<dyn TunnelSupervisionPort>,
    pub source_access: Arc<dyn SourceAccessOperationsPort>,
    pub host: Arc<dyn OwnerOperationHostPort>,
}

/// The twelve owner share-management operations.
pub struct OwnerShareOperations {
    deps: OwnerShareOperationDeps,
}

impl OwnerShareOperations {
    pub fn new(deps: OwnerShareOperationDeps) -> Self {
        Self { deps }
    }

    fn assert_owner_state_free(&self) -> LiveshareResult<()> {
        if !self.deps.host.owner_state_held() {
            return Ok(());
        }
        Err(remote_error(
            "owner-state-held",
            "another running dsh instance owns the LiveShare share state; stop it or manage the shares there",
        ))
    }

    async fn persist_owner_state(&self) -> LiveshareResult<()> {
        self.deps.host.persist_owner_state().await.map_err(|_| {
            remote_error(
                "owner-state-unavailable",
                "the owner state file could not be written",
            )
        })
    }

    /// Create, register, durably store, and expose one share.
    pub async fn create(&self, request: CreateShareRequest) -> LiveshareResult<CreatedShare> {
        self.assert_owner_state_free()?;
        if request.session_id.is_empty() {
            return Err(remote_error(
                "missing-session-id",
                "create requires a sessionId",
            ));
        }
        let session_title = request
            .session_title
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(&request.session_id)
            .to_owned();
        let access_mode = request.access_mode.unwrap_or(AccessMode::Open);
        let Some(relay_address) = self.deps.host.effective_relay() else {
            return Err(remote_error(
                "relay-url-required",
                "no Liveshare server address is saved; save one in the Share dialog first",
            ));
        };
        let relay = normalize_relay_url(&relay_address).map_err(|_| {
            detailed_remote_error(
                "invalid-relay",
                format!("{relay_address} is not a usable Relay address"),
                json!({"relay": relay_address}),
            )
        })?;
        let credential = self.deps.host.stored_credential();
        if self
            .deps
            .tunnel
            .credential_for_relay(&relay, credential.as_ref())
            .is_none()
        {
            let identity = self
                .deps
                .tunnel
                .owner_identity_status(&relay, credential.as_ref());
            if identity.state == OwnerIdentityState::RelayUnsupported {
                return Err(detailed_remote_error(
                    "relay-upgrade-required",
                    format!("{relay} does not bind owner identity"),
                    json!({"identity": identity}),
                ));
            }
            return Err(detailed_remote_error(
                "owner-login-required",
                format!("no verified owner credential is stored for {relay}"),
                json!({"identity": identity}),
            ));
        }
        if let Some(ttl_minutes) = request.ttl_minutes {
            if ttl_minutes == 0 || ttl_minutes > MAX_SHARE_TTL_MINUTES {
                return Err(remote_error(
                    "invalid-ttl",
                    "ttlMinutes is outside the allowed range",
                ));
            }
        }
        let expires_at = request.ttl_minutes.map(iso_after_minutes);
        let requested_subjects = request.allowed_subject_ids.unwrap_or_default();
        let session_mode = request.session_mode.unwrap_or(ViewerSessionMode::View);
        let allows_fork = request.allows_fork == Some(true);
        let share_allowed_subject_ids = dedupe(
            self.deps
                .allowed_subject_ids
                .iter()
                .cloned()
                .chain(requested_subjects),
        );
        let share_id = random_base64url(9);
        let gateway_token = random_base64url(32);
        let access = crate::units::u049d::ShareAccess {
            mode: access_mode,
            selected: Vec::new(),
            deployment_allowed_subject_ids: self.deps.allowed_subject_ids.as_ref().clone(),
            share_allowed_subject_ids: share_allowed_subject_ids.clone(),
            broadened_by_deployment_subjects: !self.deps.allowed_subject_ids.is_empty(),
            identity_key_acl: true,
        };
        let mut unpublished = OwnerShare {
            share_id: share_id.clone(),
            session_ids: vec![request.session_id.clone()],
            session_title: session_title.clone(),
            access_mode,
            link: String::new(),
            relay: relay.clone(),
            gateway_token: gateway_token.clone(),
            allowed_subject_ids: share_allowed_subject_ids.clone(),
            access: None,
            revision: 0,
            created_at: String::new(),
            expires_at: expires_at.clone(),
            allows_fork,
            session_mode,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: false,
        };
        let spec = self
            .deps
            .tunnel
            .share_spec(&unpublished, credential.as_ref());
        let connected = self.deps.tunnel.wait_for_share(&share_id, 15_000);
        self.deps.tunnel.send_add_share(spec);
        let result = connected.await;
        if !result.ok {
            self.deps.tunnel.send_remove_share(&share_id);
            let message = result
                .error
                .clone()
                .unwrap_or_else(|| "relay-unavailable".to_owned());
            let mut details = json!({"relay": relay});
            if let Some(reason) = result.error {
                details["reason"] = Value::String(reason);
            }
            return Err(detailed_remote_error("relay-unavailable", message, details));
        }
        let created_at = iso_now();
        let link = format!("{relay}/?shareId={}", percent_encode_query(&share_id));
        unpublished.link = link.clone();
        unpublished.access = Some(access.clone());
        unpublished.revision = 1;
        unpublished.created_at = created_at;
        unpublished.online = true;
        let stored = unpublished;
        self.deps
            .owner_shares
            .write()
            .await
            .insert(share_id.clone(), stored.clone());
        if let Err(error) = self.persist_owner_state().await {
            self.deps.owner_shares.write().await.remove(&share_id);
            self.deps.tunnel.clear_share_expiry(&share_id);
            self.deps.tunnel.send_remove_share(&share_id);
            return Err(error);
        }
        self.deps.tunnel.schedule_share_expiry(&stored);
        self.deps
            .source_access
            .apply_source_access(&stored, &request.session_id, "publish")
            .await;
        Ok(CreatedShare {
            link,
            share_id,
            session_id: request.session_id.clone(),
            session_ids: vec![request.session_id],
            session_mode,
            access,
        })
    }

    /// Add source Sessions to one share, idempotently and inside one workspace.
    pub async fn add_sessions(
        &self,
        request: AddShareSessionsRequest,
    ) -> LiveshareResult<ShareSessions> {
        self.assert_owner_state_free()?;
        if request.share_id.is_empty() {
            return Err(remote_error(
                "missing-share-id",
                "addSessions requires a shareId",
            ));
        }
        let requested = dedupe(request.session_ids);
        if requested.is_empty() || requested.iter().any(String::is_empty) {
            return Err(remote_error(
                "missing-session-ids",
                "addSessions requires at least one non-empty sessionId",
            ));
        }
        let current = self
            .deps
            .owner_shares
            .read()
            .await
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                detailed_remote_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let additions: Vec<String> = requested
            .into_iter()
            .filter(|session_id| !current.session_ids.contains(session_id))
            .collect();
        if additions.is_empty() {
            return Ok(ShareSessions {
                share_id: current.share_id,
                session_ids: current.session_ids,
            });
        }
        let workspaces = self.deps.host.workspaces();
        assert_one_workspace(&current, &additions, workspaces.as_deref())?;
        let mut next = current.clone();
        next.session_ids.extend(additions.clone());
        next.revision += 1;
        self.deps
            .owner_shares
            .write()
            .await
            .insert(current.share_id.clone(), next.clone());
        if let Err(error) = self.persist_owner_state().await {
            self.deps
                .owner_shares
                .write()
                .await
                .insert(current.share_id.clone(), current);
            return Err(error);
        }
        for session_id in &additions {
            self.deps
                .source_access
                .apply_source_access(&next, session_id, "publish")
                .await;
        }
        self.deps.host.access_changed();
        Ok(ShareSessions {
            share_id: next.share_id,
            session_ids: next.session_ids,
        })
    }

    /// List this host's shares after reconciling titles and Relay authority when this host owns state.
    pub async fn list(&self) -> LiveshareResult<OwnerShareList> {
        let owns_state = !self.deps.host.owner_state_held();
        if owns_state {
            self.deps.tunnel.reconcile_share_titles().await;
            self.deps.tunnel.flush_pending_removals();
        }
        let snapshot: Vec<OwnerShare> = self
            .deps
            .owner_shares
            .read()
            .await
            .values()
            .cloned()
            .collect();
        let mut live = Vec::new();
        for share in snapshot {
            if owns_state {
                self.deps.relay.read_relay_authority(&share).await;
            }
            let next = self
                .deps
                .owner_shares
                .read()
                .await
                .get(&share.share_id)
                .cloned();
            let Some(next) = next else { continue };
            live.push((next != share, owner_share_view(&next)));
        }
        if owns_state && live.iter().any(|(changed, _)| *changed) {
            self.persist_owner_state().await?;
        }
        Ok(OwnerShareList {
            shares: live.into_iter().map(|(_, share)| share).collect(),
        })
    }

    /// Stop one share locally before owing or delivering its Relay row deletion.
    pub async fn stop(&self, request: StopShareRequest) -> LiveshareResult<StopShareResult> {
        self.assert_owner_state_free()?;
        let share = self
            .deps
            .owner_shares
            .read()
            .await
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                detailed_remote_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let share_id = share.share_id.clone();
        self.deps.tunnel.send_remove_share(&share_id);
        self.deps.viewer_read.close_share(&share_id);
        self.deps.source_access.cancel_share_turn(&share_id);
        self.deps.source_access.cancel_child_turns(&share_id, None);
        self.deps
            .forks
            .revoke_share(&share_id, &iso_now())
            .await
            .map_err(|_| {
                remote_error(
                    "owner-state-unavailable",
                    "the owner state file could not be written",
                )
            })?;
        self.deps.owner_shares.write().await.remove(&share_id);
        for session_id in &share.session_ids {
            self.deps.source_access.reconcile_source_access(session_id);
        }
        self.deps.host.access_changed();
        self.deps.tunnel.clear_share_expiry(&share_id);
        self.persist_owner_state().await?;
        let relay_removed = self
            .deps
            .tunnel
            .delete_relay_row(&share.relay, &share_id, &share.gateway_token)
            .await;
        if !relay_removed {
            self.deps.pending_removals.write().await.insert(
                share_id.clone(),
                PendingRelayRemoval {
                    relay: share.relay,
                    share_id: share_id.clone(),
                    gateway_token: share.gateway_token,
                },
            );
            self.persist_owner_state().await?;
            self.deps.tunnel.arm_pending_removal_retry();
        }
        Ok(StopShareResult {
            ok: true,
            relay: (!relay_removed).then(|| "unreachable".to_owned()),
        })
    }

    /// Change one share's tier, fork switch, lifetime, or any combination.
    pub async fn update_permissions(
        &self,
        request: UpdateSharePermissionsRequest,
    ) -> LiveshareResult<SharePermissions> {
        self.assert_owner_state_free()?;
        if request.share_id.is_empty() {
            return Err(remote_error(
                "missing-share-id",
                "updatePermissions requires a shareId",
            ));
        }
        let has_ttl = request.ttl_minutes.is_some();
        if request.session_mode.is_none() && request.allows_fork.is_none() && !has_ttl {
            return Err(remote_error(
                "missing-permission",
                "updatePermissions requires a permission or lifetime change",
            ));
        }
        if let Some(Some(ttl)) = request.ttl_minutes {
            if ttl == 0 || ttl > MAX_SHARE_TTL_MINUTES {
                return Err(remote_error(
                    "invalid-ttl",
                    "ttlMinutes is outside the allowed range",
                ));
            }
        }
        let current = self
            .deps
            .owner_shares
            .read()
            .await
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                detailed_remote_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let share_id = request.share_id.clone();
        let next_mode = request.session_mode.unwrap_or(current.session_mode);
        let next_allows_fork = request.allows_fork.unwrap_or(current.allows_fork);
        let next_expires_at = match request.ttl_minutes {
            None => current.expires_at.clone(),
            Some(None) => None,
            Some(Some(ttl)) => Some(iso_after_minutes(ttl)),
        };
        let changed = next_mode != current.session_mode
            || next_allows_fork != current.allows_fork
            || next_expires_at != current.expires_at;
        if !changed {
            for session_id in &current.session_ids {
                if !self
                    .deps
                    .source_access
                    .source_confined(&share_id, session_id)
                {
                    self.deps
                        .source_access
                        .apply_source_access(&current, session_id, "mode")
                        .await;
                }
            }
            return Ok(SharePermissions {
                share_id,
                session_mode: current.session_mode,
                allows_fork: current.allows_fork,
                expires_at: current.expires_at,
            });
        }
        let mut next = current.clone();
        next.session_mode = next_mode;
        next.allows_fork = next_allows_fork;
        next.expires_at = next_expires_at;
        next.revision += 1;
        self.deps
            .owner_shares
            .write()
            .await
            .insert(share_id.clone(), next.clone());
        self.deps.host.access_changed();
        if current.session_mode == ViewerSessionMode::Write && next_mode != ViewerSessionMode::Write
        {
            self.deps.viewer_read.cancel_pending_calls(&share_id);
        }
        if let Err(error) = self.persist_owner_state().await {
            self.deps
                .owner_shares
                .write()
                .await
                .insert(share_id.clone(), current);
            return Err(error);
        }
        self.deps.tunnel.send_remove_share(&share_id);
        let credential = self.deps.host.stored_credential();
        let spec = self.deps.tunnel.share_spec(&next, credential.as_ref());
        self.deps.tunnel.send_add_share(spec);
        self.deps.tunnel.schedule_share_expiry(&next);
        if !next_allows_fork {
            self.deps
                .forks
                .revoke_share(&share_id, &iso_now())
                .await
                .map_err(|_| {
                    remote_error(
                        "owner-state-unavailable",
                        "the owner state file could not be written",
                    )
                })?;
            self.deps.host.access_changed();
        }
        for session_id in &next.session_ids {
            self.deps
                .source_access
                .apply_source_access(&next, session_id, "mode")
                .await;
        }
        Ok(SharePermissions {
            share_id,
            session_mode: next.session_mode,
            allows_fork: next.allows_fork,
            expires_at: next.expires_at,
        })
    }

    /// Replace one share's exposed plugin endpoints after validating against the live catalog.
    pub async fn set_capabilities(
        &self,
        request: SetShareCapabilitiesRequest,
    ) -> LiveshareResult<ShareCapabilities> {
        self.assert_owner_state_free()?;
        if request.share_id.is_empty() {
            return Err(remote_error(
                "missing-share-id",
                "setCapabilities requires a shareId",
            ));
        }
        let current = self
            .deps
            .owner_shares
            .read()
            .await
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                detailed_remote_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let mut selection = current.viewer_plugins.clone();
        if let Some(policies) = request.viewer_plugins {
            let raw = serde_json::to_value(policies).unwrap_or(Value::Null);
            match read_viewer_plugin_policies(&self.deps.host.offered_capabilities(), &raw) {
                ViewerPluginPolicySelection::Accepted {
                    selection: accepted,
                } => {
                    selection = accepted;
                }
                ViewerPluginPolicySelection::Refused { refusal } => {
                    return Err(match refusal {
                        ViewerPluginPolicyRefusal::InvalidCapabilities => remote_error(
                            "invalid-capabilities",
                            "viewerPlugins is not a plugin policy list",
                        ),
                        ViewerPluginPolicyRefusal::UnknownPlugin { plugin } => {
                            detailed_remote_error(
                                "unknown-plugin",
                                format!("no installed plugin offers viewer methods under {plugin}"),
                                json!({"plugin": plugin}),
                            )
                        }
                        ViewerPluginPolicyRefusal::EndpointNotOffered { plugin, endpoint } => {
                            detailed_remote_error(
                                "endpoint-not-offered",
                                format!("{plugin} does not offer {endpoint}"),
                                json!({"plugin": plugin, "endpoint": endpoint}),
                            )
                        }
                    });
                }
            }
        }
        let access = request.viewer_plugin_access.unwrap_or_else(|| {
            if selection
                .as_ref()
                .is_some_and(|plugins| !plugins.is_empty())
            {
                ViewerPluginAccess::Custom
            } else if selection.is_some() {
                ViewerPluginAccess::None
            } else {
                current.viewer_plugin_access.unwrap_or_else(|| {
                    if current
                        .viewer_plugins
                        .as_ref()
                        .is_some_and(|plugins| !plugins.is_empty())
                    {
                        ViewerPluginAccess::Custom
                    } else {
                        ViewerPluginAccess::None
                    }
                })
            }
        });
        let effective_selection = if access == ViewerPluginAccess::Custom {
            selection.unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut next = current.clone();
        next.viewer_plugins =
            (!effective_selection.is_empty()).then_some(effective_selection.clone());
        next.viewer_plugin_access = Some(access);
        next.revision += 1;
        self.deps
            .owner_shares
            .write()
            .await
            .insert(request.share_id.clone(), next.clone());
        if let Err(error) = self.persist_owner_state().await {
            self.deps
                .owner_shares
                .write()
                .await
                .insert(request.share_id.clone(), current);
            return Err(error);
        }
        self.deps.host.access_changed();
        Ok(ShareCapabilities {
            share_id: request.share_id,
            viewer_plugin_access: access,
            viewer_plugins: next.viewer_plugins.unwrap_or_default(),
        })
    }

    /// Read the installed-plugin catalog. The catalog is an offer, not a grant.
    pub fn capabilities(&self) -> ShareCapabilityOffers {
        ShareCapabilityOffers {
            capabilities: self.deps.host.offered_capabilities(),
        }
    }

    /// Read the address the owner saved, which is also the address new shares publish to.
    pub fn relay(&self) -> OwnerRelayState {
        self.deps.host.relay_state()
    }

    /// Save or clear the owner-selected Relay address.
    pub async fn set_relay(&self, request: SetRelayRequest) -> LiveshareResult<OwnerRelayState> {
        self.assert_owner_state_free()?;
        let previous_relay = self.deps.host.effective_relay();
        match request.relay_url.as_deref().map(str::trim) {
            None => self.deps.host.select_relay_address(None),
            Some("") => self.deps.host.select_relay_address(None),
            Some(value) => {
                let normalized = normalize_relay_url(value).map_err(|_| {
                    remote_error("invalid-relay-url", "relayUrl is not a usable base URL")
                })?;
                self.deps.host.select_relay_address(Some(normalized));
            }
        }
        if self.deps.host.effective_relay() != previous_relay {
            self.deps.host.bump_relay_revision();
        }
        self.persist_owner_state().await?;
        Ok(self.deps.host.relay_state())
    }

    /// Report owner identity at one Relay, probing credential support when needed.
    pub async fn identity(
        &self,
        request: OwnerIdentityRequest,
    ) -> LiveshareResult<OwnerIdentityStatus> {
        let relay = match request.relay.as_deref().filter(|relay| !relay.is_empty()) {
            Some(relay) => relay.to_owned(),
            None => self.deps.host.effective_relay().ok_or_else(|| {
                remote_error(
                    "relay-url-required",
                    "no Liveshare server address is saved; save one in the Share dialog first",
                )
            })?,
        };
        if !is_relay_address(&relay) {
            return Err(detailed_remote_error(
                "invalid-relay",
                format!("{relay} is not a usable Relay address"),
                json!({"relay": relay}),
            ));
        }
        let credential = self.deps.host.stored_credential();
        let status = self
            .deps
            .tunnel
            .owner_identity_status(&relay, credential.as_ref());
        if !self.deps.host.owner_state_held()
            && (self
                .deps
                .tunnel
                .facts_for(&relay)
                .supports_credentials
                .is_none()
                || status.state != OwnerIdentityState::Verified)
        {
            self.deps
                .tunnel
                .probe_relay_credential_support(&relay)
                .await;
        }
        Ok(self
            .deps
            .tunnel
            .owner_identity_status(&relay, credential.as_ref()))
    }

    /// Read one share's durable Relay audit trail.
    pub async fn audit(&self, request: ShareAuditRequest) -> LiveshareResult<ShareAudit> {
        self.assert_owner_state_free()?;
        let share = self
            .deps
            .owner_shares
            .read()
            .await
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                detailed_remote_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let response =
            relay_read_through_share(&share, "__liveshare/audit", &self.deps.relay_fetch).await;
        if response.ok {
            if let Some(audit) = read_share_audit(&response.text) {
                return Ok(audit);
            }
        }
        let mut details = json!({
            "relay": share.relay,
            "status": response.status,
            "contentType": response.content_type,
        });
        if !response.text.is_empty() {
            details["body"] = Value::String(response.text);
        }
        Err(detailed_remote_error(
            "audit-unavailable",
            format!("audit is unavailable for {}", share.relay),
            details,
        ))
    }

    /// Run the anonymous connectivity check for the effective Relay.
    pub async fn test_relay(&self) -> LiveshareResult<RelayConnectivityView> {
        self.assert_owner_state_free()?;
        self.deps.tunnel.flush_pending_removals();
        let Some(relay) = self.deps.host.effective_relay() else {
            return Ok(RelayConnectivityView {
                ok: false,
                http_reachable: false,
                blocking: true,
                error: Some("no Liveshare server address is saved".to_owned()),
            });
        };
        let normalized = normalize_relay_url(&relay).map_err(|_| {
            detailed_remote_error(
                "invalid-relay",
                format!("{relay} is not a usable Relay address"),
                json!({"relay": relay}),
            )
        })?;
        Ok(self.deps.tunnel.probe_relay_connectivity(&normalized).await)
    }

    /// Register and remove one throwaway share to test publish permission.
    pub async fn test_publish(
        &self,
        request: TestPublishRequest,
    ) -> LiveshareResult<RelayPublishView> {
        self.assert_owner_state_free()?;
        if request.session_id.is_empty() {
            return Err(remote_error(
                "missing-session-id",
                "testPublish requires a sessionId",
            ));
        }
        let Some(relay_address) = self.deps.host.effective_relay() else {
            return Ok(RelayPublishView {
                ok: false,
                blocking: true,
                error: Some("no Liveshare server address is saved".to_owned()),
            });
        };
        let relay = normalize_relay_url(&relay_address).map_err(|_| {
            detailed_remote_error(
                "invalid-relay",
                format!("{relay_address} is not a usable Relay address"),
                json!({"relay": relay_address}),
            )
        })?;
        let credential = self.deps.host.stored_credential();
        if self
            .deps
            .tunnel
            .credential_for_relay(&relay, credential.as_ref())
            .is_none()
        {
            return Ok(RelayPublishView {
                ok: false,
                blocking: true,
                error: Some(format!(
                    "{relay}: no verified owner credential is stored for this address"
                )),
            });
        }
        let probe = OwnerShare {
            share_id: String::new(),
            session_ids: vec![request.session_id.clone()],
            session_title: request.session_id,
            access_mode: AccessMode::Open,
            link: String::new(),
            relay: relay.clone(),
            gateway_token: random_base64url(32),
            allowed_subject_ids: Vec::new(),
            access: None,
            revision: 0,
            created_at: String::new(),
            expires_at: None,
            allows_fork: false,
            session_mode: ViewerSessionMode::View,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: false,
        };
        let spec = self.deps.tunnel.share_spec(&probe, credential.as_ref());
        Ok(self.deps.tunnel.probe_relay_publish(&relay, spec).await)
    }
}

fn percent_encode_query(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// Build the operations object. This free function mirrors the TypeScript factory name.
pub fn create_owner_share_operations(deps: OwnerShareOperationDeps) -> OwnerShareOperations {
    OwnerShareOperations::new(deps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audit_answer_shape_is_exact() {
        let audit = read_share_audit(
            &json!({"events":[{"id":"1","action":"open","createdAt":"2026-01-01T00:00:00.000Z","actor":"alice","detail":{"x":1}}]}).to_string(),
        )
        .expect("valid audit");
        assert_eq!(audit.events.len(), 1);
        assert_eq!(audit.events[0].actor.as_deref(), Some("alice"));
        assert!(read_share_audit("").is_none());
        assert!(read_share_audit("not json").is_none());
        assert!(
            read_share_audit(&json!({"events":[{"id":"1","action":"open"}]}).to_string()).is_none()
        );
    }

    #[test]
    fn relay_addresses_follow_normalization_rules() {
        assert!(is_relay_address("https://relay.example/base/?x=1#fragment"));
        assert!(!is_relay_address("relay.example/base"));
        assert!(!is_relay_address("https://user@relay.example"));
    }

    fn workspace_share() -> OwnerShare {
        OwnerShare {
            share_id: "share".into(),
            session_ids: vec!["source".into()],
            session_title: "source".into(),
            access_mode: AccessMode::Open,
            link: String::new(),
            relay: "https://relay.example".into(),
            gateway_token: "token".into(),
            allowed_subject_ids: Vec::new(),
            access: None,
            revision: 1,
            created_at: "2026-01-01T00:00:00.000Z".into(),
            expires_at: None,
            allows_fork: false,
            session_mode: ViewerSessionMode::View,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: true,
        }
    }

    #[test]
    fn one_workspace_rule_reports_unknown_mismatch_and_accepts_same_workspace() {
        let share = workspace_share();
        let workspaces = vec![
            WorkspacePlacement {
                id: "workspace-a".into(),
                session_ids: vec!["source".into(), "added".into()],
            },
            WorkspacePlacement {
                id: "workspace-b".into(),
                session_ids: vec!["foreign".into()],
            },
        ];
        assert!(
            assert_one_workspace(&share, &["added".into()], Some(&workspaces)).is_ok(),
            "same-workspace additions are accepted"
        );
        let mismatch = assert_one_workspace(&share, &["foreign".into()], Some(&workspaces))
            .expect_err("foreign workspace is refused");
        assert_eq!(mismatch.code, "liveshareShares/session-workspace-mismatch");
        let unknown = assert_one_workspace(&share, &["missing".into()], Some(&workspaces))
            .expect_err("unplaced session is refused");
        assert_eq!(unknown.code, "liveshareShares/session-workspace-unknown");
        let unavailable = assert_one_workspace(&share, &["added".into()], None)
            .expect_err("missing workspace service is refused");
        assert_eq!(unavailable.code, "liveshareShares/workspace-unavailable");
    }

    #[test]
    fn random_ids_have_base64url_shape() {
        let id = random_base64url(9);
        assert_eq!(id.len(), 12);
        assert!(
            id.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        );
    }
}
