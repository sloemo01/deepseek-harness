//! Owner share-management operations behind the `liveshareShares` facade.

use std::{collections::HashMap, io, path::PathBuf};

use chrono::{Duration, Utc};
use serde_json::{Value, json};

use crate::units::u049d::{
    AccessMode, AddShareSessionsRequest, CreateShareRequest, CreatedShare, ForkRegistry,
    LiveshareError, LiveshareResult, OwnerIdentityState, OwnerIdentityStatus, OwnerRelayState,
    OwnerShare, OwnerShareList, OwnerShareView, PendingRelayRemoval, SetRelayRequest,
    SetShareCapabilitiesRequest, ShareAccess, ShareCapabilities, ShareCapabilityGroup,
    ShareCapabilityOffers, SharePermissions, ShareSessions, StopShareRequest, StopShareResult,
    UpdateSharePermissionsRequest, ViewerPluginAccess, ViewerPluginPolicySelection,
    ViewerSessionMode, base64_url, iso_now, load_owner_state, normalize_relay_url,
    read_viewer_plugin_policies, write_owner_state,
};

/// Longest share lifetime an owner may set from the dialog; longer links need a fresh decision.
pub const MAX_SHARE_TTL_MINUTES: u64 = 7 * 24 * 60;

fn error(code: &str, message: impl Into<String>) -> LiveshareError {
    LiveshareError::new(code, message)
}

fn remote_error(code: &str, message: impl Into<String>) -> LiveshareError {
    LiveshareError::new(format!("liveshareShares/{code}"), message)
}

fn details_error(code: &str, message: impl Into<String>, details: Value) -> LiveshareError {
    LiveshareError::with_details(format!("liveshareShares/{code}"), message, details)
}

fn iso_after_minutes(minutes: u64) -> String {
    (Utc::now() + Duration::minutes(minutes as i64))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn random_id(bytes: usize) -> String {
    let mut material = Vec::new();
    while material.len() < bytes {
        material.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    base64_url(&material[..bytes])
}

/// Side effects the operations require but which belong to the supervising host. The
/// owner implementation returns them in exact operation order; the supervisor executes
/// them against worker IPC, source enforcement, remote-access invalidation, and turns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareHostEffect {
    RemoveShareRegistration {
        share_id: String,
    },
    AddShareRegistration {
        share_id: String,
    },
    CloseShare {
        share_id: String,
    },
    CancelShareTurn {
        share_id: String,
    },
    CancelChildTurns {
        share_id: String,
    },
    CancelPendingCalls {
        share_id: String,
    },
    ApplySourceAccess {
        share_id: String,
        session_id: String,
        reason: &'static str,
    },
    ReconcileSourceAccess {
        session_id: String,
    },
    ScheduleShareExpiry {
        share_id: String,
    },
    ClearShareExpiry {
        share_id: String,
    },
    AccessChanged,
    ArmPendingRemovalRetry,
}

/// Workspace placement fact needed to enforce the one-workspace share invariant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacePlacement {
    pub workspace_id: String,
    pub session_ids: Vec<String>,
}

/// Result of one operation: its wire value plus the exact host effects it committed to.
#[derive(Clone, Debug)]
pub struct ShareOperation<T> {
    pub value: T,
    pub effects: Vec<ShareHostEffect>,
}

impl<T> ShareOperation<T> {
    fn new(value: T) -> Self {
        Self {
            value,
            effects: Vec::new(),
        }
    }
}

/// Owner state and the twelve share-management operations. Durable state is written
/// before any externally visible registration update; failures restore the previous record.
pub struct OwnerShareService {
    pub owner_shares: HashMap<String, OwnerShare>,
    pub pending_removals: HashMap<String, PendingRelayRemoval>,
    pub relay_override: Option<String>,
    pub instance_id: String,
    pub owner_state_held: bool,
    pub deployment_allowed_subject_ids: Vec<String>,
    pub offered_capabilities: Vec<ShareCapabilityGroup>,
    pub workspaces: Vec<WorkspacePlacement>,
    pub state_file: Option<PathBuf>,
    pub online_registrations: bool,
}

impl OwnerShareService {
    pub fn new() -> Self {
        Self {
            owner_shares: HashMap::new(),
            pending_removals: HashMap::new(),
            relay_override: None,
            instance_id: random_id(9),
            owner_state_held: false,
            deployment_allowed_subject_ids: Vec::new(),
            offered_capabilities: Vec::new(),
            workspaces: Vec::new(),
            state_file: None,
            online_registrations: true,
        }
    }

    /// Restore one owner state file.
    pub fn load(state_file: PathBuf) -> io::Result<Self> {
        let loaded = load_owner_state(&state_file)?;
        Ok(Self {
            owner_shares: loaded.shares,
            pending_removals: loaded.pending_removals,
            relay_override: loaded.relay_url,
            instance_id: loaded.instance_id,
            state_file: Some(state_file),
            ..Self::new()
        })
    }

    pub fn persist_owner_state(&self) -> LiveshareResult<()> {
        let Some(file) = &self.state_file else {
            return Ok(());
        };
        write_owner_state(
            file,
            self.relay_override.as_deref(),
            &self.instance_id,
            &self.owner_shares,
            &self.pending_removals,
        )
        .map_err(|_| {
            remote_error(
                "owner-state-unavailable",
                "the owner state file could not be written",
            )
        })
    }

    fn assert_owner_state_free(&self) -> LiveshareResult<()> {
        if self.owner_state_held {
            return Err(remote_error(
                "owner-state-held",
                "another running host owns the LiveShare owner state",
            ));
        }
        Ok(())
    }

    pub fn relay_state(&self) -> OwnerRelayState {
        OwnerRelayState {
            configured: None,
            override_: self.relay_override.clone(),
            effective: self.relay_override.clone(),
        }
    }

    /// Choose the Liveshare server address later shares publish to. Existing shares
    /// stay bound to the Relay address they were published to.
    pub async fn set_relay(
        &mut self,
        request: SetRelayRequest,
    ) -> LiveshareResult<ShareOperation<OwnerRelayState>> {
        self.assert_owner_state_free()?;
        let normalized = match request.relay_url.as_deref().map(str::trim) {
            None => None,
            Some("") => {
                return Err(remote_error(
                    "invalid-relay-url",
                    "relayUrl must be null or an absolute http(s) URL",
                ));
            }
            Some(value) => Some(normalize_relay_url(value).map_err(|_| {
                details_error(
                    "invalid-relay-url",
                    "relayUrl must be an absolute http(s) URL without credentials",
                    json!({}),
                )
            })?),
        };
        let previous = self.relay_override.clone();
        self.relay_override = normalized;
        if let Err(error) = self.persist_owner_state() {
            self.relay_override = previous;
            return Err(error);
        }
        Ok(ShareOperation::new(self.relay_state()))
    }

    fn effective_relay(&self) -> LiveshareResult<String> {
        let Some(relay) = self.relay_override.clone() else {
            return Err(remote_error(
                "relay-url-required",
                "no Liveshare server address is saved; save one in the Share dialog first",
            ));
        };
        normalize_relay_url(&relay).map_err(|_| {
            details_error(
                "invalid-relay",
                "the saved relay address is invalid",
                json!({"relay": relay}),
            )
        })
    }

    /// Publish one Session and store the share. The service mints the same identifier
    /// shapes as the TypeScript host: 72-bit share ids and 256-bit gateway tokens.
    pub async fn create(
        &mut self,
        request: CreateShareRequest,
        identity: &OwnerIdentityStatus,
    ) -> LiveshareResult<ShareOperation<CreatedShare>> {
        self.assert_owner_state_free()?;
        if request.session_id.is_empty() {
            return Err(remote_error(
                "missing-session-id",
                "create requires a sessionId",
            ));
        }
        let relay = self.effective_relay()?;
        match identity.state {
            OwnerIdentityState::RelayUnsupported => {
                return Err(details_error(
                    "relay-upgrade-required",
                    format!("{relay} does not bind owner identity"),
                    json!({"identity": identity}),
                ));
            }
            OwnerIdentityState::Verified if identity.relay == relay => {}
            _ => {
                return Err(details_error(
                    "owner-login-required",
                    format!("no verified owner credential is stored for {relay}"),
                    json!({"identity": identity}),
                ));
            }
        }
        if let Some(ttl) = request.ttl_minutes {
            if ttl == 0 || ttl > MAX_SHARE_TTL_MINUTES {
                return Err(remote_error(
                    "invalid-ttl",
                    "ttlMinutes is outside the allowed range",
                ));
            }
        }
        let access_mode = request.access_mode.unwrap_or(AccessMode::Open).stored();
        let session_mode = request.session_mode.unwrap_or(ViewerSessionMode::View);
        let allows_fork = request.allows_fork == Some(true);
        let expires_at = request.ttl_minutes.map(iso_after_minutes);
        let mut allowed_subject_ids = self.deployment_allowed_subject_ids.clone();
        for subject in request.allowed_subject_ids.unwrap_or_default() {
            if !subject.is_empty() && !allowed_subject_ids.contains(&subject) {
                allowed_subject_ids.push(subject);
            }
        }
        let share_id = random_id(9);
        let gateway_token = random_id(32);
        let session_title = request
            .session_title
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| request.session_id.clone());
        let access = ShareAccess {
            mode: access_mode,
            selected: Vec::new(),
            deployment_allowed_subject_ids: self.deployment_allowed_subject_ids.clone(),
            share_allowed_subject_ids: allowed_subject_ids.clone(),
            broadened_by_deployment_subjects: !self.deployment_allowed_subject_ids.is_empty(),
            identity_key_acl: true,
        };
        if !self.online_registrations {
            return Err(details_error(
                "relay-unavailable",
                "relay-unavailable",
                json!({"relay": relay}),
            ));
        }
        let created_at = iso_now();
        let link = format!("{relay}/?shareId={share_id}");
        let share = OwnerShare {
            share_id: share_id.clone(),
            session_ids: vec![request.session_id.clone()],
            session_title,
            access_mode,
            link: link.clone(),
            relay,
            gateway_token,
            allowed_subject_ids,
            access: Some(access.clone()),
            revision: 1,
            created_at,
            expires_at,
            allows_fork,
            session_mode,
            viewer_plugins: None,
            viewer_plugin_access: Some(ViewerPluginAccess::None),
            online: true,
        };
        self.owner_shares.insert(share_id.clone(), share.clone());
        if let Err(error) = self.persist_owner_state() {
            self.owner_shares.remove(&share_id);
            return Err(error);
        }
        let mut operation = ShareOperation::new(CreatedShare {
            link,
            share_id: share_id.clone(),
            session_id: request.session_id.clone(),
            session_ids: vec![request.session_id.clone()],
            session_mode,
            access,
        });
        operation
            .effects
            .push(ShareHostEffect::AddShareRegistration {
                share_id: share_id.clone(),
            });
        operation
            .effects
            .push(ShareHostEffect::ScheduleShareExpiry {
                share_id: share_id.clone(),
            });
        operation.effects.push(ShareHostEffect::ApplySourceAccess {
            share_id,
            session_id: request.session_id,
            reason: "publish",
        });
        Ok(operation)
    }

    fn workspace_of(&self, session_id: &str) -> Option<&str> {
        self.workspaces
            .iter()
            .find(|workspace| workspace.session_ids.iter().any(|id| id == session_id))
            .map(|workspace| workspace.workspace_id.as_str())
    }

    fn assert_one_workspace(
        &self,
        share: &OwnerShare,
        additions: &[String],
    ) -> LiveshareResult<()> {
        if self.workspaces.is_empty() {
            return Err(remote_error(
                "workspace-unavailable",
                "this host cannot resolve workspaces, so it cannot add source Sessions",
            ));
        }
        let primary = share.session_ids.first().cloned().unwrap_or_default();
        let Some(required) = self.workspace_of(&primary).map(str::to_owned) else {
            return Err(details_error(
                "session-workspace-unknown",
                "the share has no workspace to place added Sessions in",
                json!({"sessionId": primary}),
            ));
        };
        for session_id in share.session_ids.iter().chain(additions.iter()) {
            let Some(actual) = self.workspace_of(session_id) else {
                return Err(details_error(
                    "session-workspace-unknown",
                    format!("session {session_id} is not in a workspace"),
                    json!({"sessionId": session_id}),
                ));
            };
            if actual != required {
                return Err(details_error(
                    "session-workspace-mismatch",
                    format!("session {session_id} is not in the share's workspace"),
                    json!({"sessionId": session_id, "workspaceId": required}),
                ));
            }
        }
        Ok(())
    }

    /// Add source Sessions to one share. Repeated additions are idempotent; every
    /// source must belong to the share's one Workspace.
    pub async fn add_sessions(
        &mut self,
        request: AddShareSessionsRequest,
    ) -> LiveshareResult<ShareOperation<ShareSessions>> {
        self.assert_owner_state_free()?;
        let mut additions: Vec<String> = request
            .session_ids
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect();
        additions.dedup();
        if additions.is_empty() {
            return Err(remote_error(
                "missing-session-ids",
                "addSessions requires at least one sessionId",
            ));
        }
        let current = self
            .owner_shares
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                details_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        additions.retain(|id| !current.session_ids.contains(id));
        self.assert_one_workspace(&current, &additions)?;
        let mut next = current.clone();
        next.session_ids.extend(additions.iter().cloned());
        next.revision += 1;
        self.owner_shares
            .insert(request.share_id.clone(), next.clone());
        if let Err(error) = self.persist_owner_state() {
            self.owner_shares.insert(request.share_id.clone(), current);
            return Err(error);
        }
        let mut operation = ShareOperation::new(ShareSessions {
            share_id: request.share_id.clone(),
            session_ids: next.session_ids.clone(),
        });
        for session_id in additions {
            operation.effects.push(ShareHostEffect::ApplySourceAccess {
                share_id: request.share_id.clone(),
                session_id,
                reason: "publish",
            });
        }
        operation.effects.push(ShareHostEffect::AccessChanged);
        Ok(operation)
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
            access: share.access.clone(),
        }
    }

    /// List this host's shares. Authority reconciliation is performed by the supervisor;
    /// this operation projects exactly the records committed locally.
    pub async fn list(&self) -> LiveshareResult<ShareOperation<OwnerShareList>> {
        let mut shares: Vec<_> = self
            .owner_shares
            .values()
            .map(Self::owner_share_view)
            .collect();
        shares.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.share_id.cmp(&right.share_id))
        });
        Ok(ShareOperation::new(OwnerShareList { shares }))
    }

    /// Stop one share locally, revoke its forks, and owe the Relay row deletion when unreachable.
    pub async fn stop(
        &mut self,
        request: StopShareRequest,
        forks: &ForkRegistry,
    ) -> LiveshareResult<ShareOperation<StopShareResult>> {
        self.assert_owner_state_free()?;
        let share = self
            .owner_shares
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                details_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let share_id = share.share_id.clone();
        let mut effects = vec![
            ShareHostEffect::RemoveShareRegistration {
                share_id: share_id.clone(),
            },
            ShareHostEffect::CloseShare {
                share_id: share_id.clone(),
            },
            ShareHostEffect::CancelShareTurn {
                share_id: share_id.clone(),
            },
            ShareHostEffect::CancelChildTurns {
                share_id: share_id.clone(),
            },
        ];
        forks
            .revoke_share(&share_id, &iso_now())
            .await
            .map_err(|_| {
                error(
                    "liveshareShares/owner-state-unavailable",
                    "the fork registry could not be written",
                )
            })?;
        self.owner_shares.remove(&share_id);
        for session_id in &share.session_ids {
            effects.push(ShareHostEffect::ReconcileSourceAccess {
                session_id: session_id.clone(),
            });
        }
        effects.push(ShareHostEffect::AccessChanged);
        effects.push(ShareHostEffect::ClearShareExpiry {
            share_id: share_id.clone(),
        });
        self.persist_owner_state()?;
        let relay_removed = self.online_registrations;
        if !relay_removed {
            self.pending_removals.insert(
                share_id.clone(),
                PendingRelayRemoval {
                    relay: share.relay,
                    share_id: share_id.clone(),
                    gateway_token: share.gateway_token,
                },
            );
            self.persist_owner_state()?;
            effects.push(ShareHostEffect::ArmPendingRemovalRetry);
        }
        let mut operation = ShareOperation::new(StopShareResult {
            ok: true,
            relay: (!relay_removed).then(|| "unreachable".to_owned()),
        });
        operation.effects = effects;
        Ok(operation)
    }

    /// Change one share's tier, fork switch, lifetime, or any combination.
    pub async fn update_permissions(
        &mut self,
        request: UpdateSharePermissionsRequest,
        forks: &ForkRegistry,
    ) -> LiveshareResult<ShareOperation<SharePermissions>> {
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
            .owner_shares
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                details_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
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
            let mut operation = ShareOperation::new(SharePermissions {
                share_id: request.share_id,
                session_mode: current.session_mode,
                allows_fork: current.allows_fork,
                expires_at: current.expires_at.clone(),
            });
            for session_id in current.session_ids {
                operation.effects.push(ShareHostEffect::ApplySourceAccess {
                    share_id: current.share_id.clone(),
                    session_id,
                    reason: "mode",
                });
            }
            return Ok(operation);
        }
        let mut next = current.clone();
        next.session_mode = next_mode;
        next.allows_fork = next_allows_fork;
        next.expires_at = next_expires_at.clone();
        next.revision += 1;
        self.owner_shares
            .insert(request.share_id.clone(), next.clone());
        if let Err(error) = self.persist_owner_state() {
            self.owner_shares
                .insert(request.share_id.clone(), current.clone());
            return Err(error);
        }
        let mut operation = ShareOperation::new(SharePermissions {
            share_id: request.share_id.clone(),
            session_mode: next.session_mode,
            allows_fork: next.allows_fork,
            expires_at: next.expires_at,
        });
        operation.effects.push(ShareHostEffect::AccessChanged);
        if current.session_mode == ViewerSessionMode::Write && next_mode != ViewerSessionMode::Write
        {
            operation.effects.push(ShareHostEffect::CancelPendingCalls {
                share_id: request.share_id.clone(),
            });
        }
        operation
            .effects
            .push(ShareHostEffect::RemoveShareRegistration {
                share_id: request.share_id.clone(),
            });
        operation
            .effects
            .push(ShareHostEffect::AddShareRegistration {
                share_id: request.share_id.clone(),
            });
        operation
            .effects
            .push(ShareHostEffect::ScheduleShareExpiry {
                share_id: request.share_id.clone(),
            });
        if !next_allows_fork {
            forks
                .revoke_share(&request.share_id, &iso_now())
                .await
                .map_err(|_| {
                    error(
                        "liveshareShares/owner-state-unavailable",
                        "the fork registry could not be written",
                    )
                })?;
            operation.effects.push(ShareHostEffect::AccessChanged);
        }
        for session_id in next.session_ids {
            operation.effects.push(ShareHostEffect::ApplySourceAccess {
                share_id: request.share_id.clone(),
                session_id,
                reason: "mode",
            });
        }
        Ok(operation)
    }

    /// Replace one share's exposed plugin endpoints after validating against the live catalog.
    pub async fn set_capabilities(
        &mut self,
        request: SetShareCapabilitiesRequest,
        raw_viewer_plugins: Option<Value>,
    ) -> LiveshareResult<ShareOperation<ShareCapabilities>> {
        self.assert_owner_state_free()?;
        if request.share_id.is_empty() {
            return Err(remote_error(
                "missing-share-id",
                "setCapabilities requires a shareId",
            ));
        }
        let current = self
            .owner_shares
            .get(&request.share_id)
            .cloned()
            .ok_or_else(|| {
                details_error(
                    "share-not-found",
                    format!("share {} is not published", request.share_id),
                    json!({"shareId": request.share_id}),
                )
            })?;
        let mut selection = current.viewer_plugins.clone();
        if let Some(raw) = raw_viewer_plugins {
            match read_viewer_plugin_policies(&self.offered_capabilities, &raw) {
                ViewerPluginPolicySelection::Accepted {
                    selection: accepted,
                } => selection = accepted,
                ViewerPluginPolicySelection::Refused { refusal } => {
                    return Err(match refusal {
                        crate::units::u049d::ViewerPluginPolicyRefusal::InvalidCapabilities => {
                            remote_error(
                                "invalid-capabilities",
                                "viewerPlugins is not a plugin policy list",
                            )
                        }
                        crate::units::u049d::ViewerPluginPolicyRefusal::UnknownPlugin {
                            plugin,
                        } => details_error(
                            "unknown-plugin",
                            format!("no installed plugin offers viewer methods under {plugin}"),
                            json!({"plugin": plugin}),
                        ),
                        crate::units::u049d::ViewerPluginPolicyRefusal::EndpointNotOffered {
                            plugin,
                            endpoint,
                        } => details_error(
                            "endpoint-not-offered",
                            format!("{plugin} does not offer {endpoint}"),
                            json!({"plugin": plugin, "endpoint": endpoint}),
                        ),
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
            } else {
                current
                    .viewer_plugin_access
                    .unwrap_or(ViewerPluginAccess::None)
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
        self.owner_shares.insert(request.share_id.clone(), next);
        if let Err(error) = self.persist_owner_state() {
            self.owner_shares.insert(request.share_id.clone(), current);
            return Err(error);
        }
        let mut operation = ShareOperation::new(ShareCapabilities {
            share_id: request.share_id,
            viewer_plugin_access: access,
            viewer_plugins: effective_selection,
        });
        operation.effects.push(ShareHostEffect::AccessChanged);
        Ok(operation)
    }

    /// Read the endpoints plugins currently offer.
    pub fn capabilities(&self) -> ShareCapabilityOffers {
        ShareCapabilityOffers {
            capabilities: self.offered_capabilities.clone(),
        }
    }
}

impl Default for OwnerShareService {
    fn default() -> Self {
        Self::new()
    }
}
