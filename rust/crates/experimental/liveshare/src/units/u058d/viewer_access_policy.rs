//! Oracle-exact port of `packages/experimental/liveshare/src/host/viewer-access-policy.ts`.
//!
//! Remote access policy deciding what one share reader may call on this owner host. Every rule
//! reads in-memory share state synchronously; work that needs an await stays in the viewer reader
//! before dispatch. Unlike the flattened sibling approximation in `u049a`, this port carries the
//! oracle's exact roles, exact action lists, per-call condition closures, and the `explain` refusal
//! ordering against the `dsh-api-remote-access` contract.

use std::sync::Arc;

use dsh_api_remote_access::units::u009a::{
    Principal, RemoteAccessBinding, RemoteAccessCondition, RemoteAccessDecision,
    RemoteAccessPolicy, RemoteAccessRequest, RemoteAccessResource, RemoteAccessRole,
};
use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};

use crate::units::u049d::endpoint_classification::VIEWER_FORWARDED_EVENTS;
use crate::units::u049d::{
    ForkCreator, ForkPromptDecision, ForkRecord, ForkShareState, ShareablePluginCatalog,
    ViewerPluginAccess, ViewerSessionMode, exposed_endpoints, is_expired, reader_policy_endpoints,
};

/// Refusal code the reader page classifies for a read-only denial.
pub const VIEWER_READ_ONLY_CODE: &str = "liveshare-read-only";

/// The two write actions a reader may take on a Session.
pub const READER_WRITE_ACTIONS: [&str; 2] = ["session/prompt", "session/cancel"];

/// Trusted viewer identity the Relay asserted for one request, plus the share it arrived through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareViewerPrincipal {
    pub share_id: String,
    pub actor: ShareRpcActor,
}

impl ShareViewerPrincipal {
    pub fn creator(&self) -> ForkCreator {
        ForkCreator {
            provider_id: self.actor.provider_id.clone(),
            tenant_id: self.actor.tenant_id.clone(),
            subject_id: self.actor.subject_id.clone(),
        }
    }

    pub fn identity_key(&self) -> String {
        identity_key_of(&IdentityTriple {
            provider_id: self.actor.provider_id.clone(),
            tenant_id: self.actor.tenant_id.clone(),
            subject_id: self.actor.subject_id.clone(),
        })
    }

    /// Encode into the generic principal carrier the remote-access registry routes on.
    pub fn to_principal(&self) -> Principal {
        let mut data = serde_json::Map::new();
        data.insert(
            "shareId".to_owned(),
            serde_json::Value::String(self.share_id.clone()),
        );
        if let Ok(actor) = serde_json::to_value(&self.actor) {
            data.insert("actor".to_owned(), actor);
        }
        Principal {
            kind: "share-viewer".to_owned(),
            data,
        }
    }

    /// Read the trusted viewer back out of its carrier.
    pub fn from_principal(principal: &Principal) -> Option<Self> {
        if principal.kind != "share-viewer" {
            return None;
        }
        let share_id = principal.data.get("shareId")?.as_str()?.to_owned();
        let actor: ShareRpcActor =
            serde_json::from_value(principal.data.get("actor")?.clone()).ok()?;
        Some(Self { share_id, actor })
    }
}

/// Share state this policy reads, all synchronous and held in memory by the share host.
pub trait ViewerAccessFacts: Send + Sync {
    /// Share state as the owner host holds it, with `session_mode` already narrowed to what may
    /// still be driven; None when this host publishes no such share.
    fn share(&self, share_id: &str) -> Option<ForkShareState>;
    /// Whether the Relay authority this host holds still admits one reader.
    fn viewer_admitted(&self, share_id: &str, actor: &ShareRpcActor) -> bool;
    /// Whether one source Session of the share carries a usable confined access layer.
    fn source_confined(&self, share_id: &str, session_id: &str) -> bool;
    /// Forks this host created, and the per-child prompt decision.
    fn find_fork(&self, child_session_id: &str) -> Option<ForkRecord>;
    fn list_forks_for_share(&self, share_id: &str) -> Vec<ForkRecord>;
    fn allows_prompt(&self, child_session_id: &str, viewer: &ForkCreator) -> ForkPromptDecision;
    /// Workspaces this host holds, as (id, session ids) pairs in registry order.
    fn workspaces(&self) -> Vec<(String, Vec<String>)>;
    /// The endpoints plugins currently offer for share viewers, grouped by declaring plugin.
    fn offered_plugins(&self) -> Vec<ShareablePluginCatalog>;
}

fn role(name: &str, resource: &str, actions: &[&str]) -> Arc<RemoteAccessRole> {
    Arc::new(RemoteAccessRole {
        name: name.to_owned(),
        resource: resource.to_owned(),
        actions: actions.iter().map(|action| action.to_string()).collect(),
    })
}

fn declaration_role(name: &str, resource: &str, actions: &[String]) -> Arc<RemoteAccessRole> {
    Arc::new(RemoteAccessRole {
        name: name.to_owned(),
        resource: resource.to_owned(),
        actions: actions.to_vec(),
    })
}

/// Global reads every served reader may call.
pub fn viewer_global_role() -> Arc<RemoteAccessRole> {
    role(
        "liveshare:viewer-global",
        "global",
        &[
            "commands/list",
            "llm/listConfigurableProviders",
            "llm/listProviders",
            "session/canOpenWorkspacePath",
            "session/control",
            "session/list",
            "session/modelCatalog",
            "pluginEvents/follow",
            "productAnalytics/enabled",
            "productAnalytics/report",
            "productAnalytics/watchPolicy",
            "speech/cancelPreparation",
            "speech/catalog",
            "speech/follow",
            "speech/prepare",
            "speech/transcribe",
            "workspace/follow",
        ],
    )
}

/// Reads of one Session the reader can see, its goal and background jobs, the @ reference
/// candidates, the Session notifications forwarded about it, and attachment upload.
pub fn viewer_session_read_role() -> Arc<RemoteAccessRole> {
    role(
        "liveshare:viewer-session-read",
        "session",
        &[
            "commands/list",
            "fileReferences/list",
            "fileUploads/upload",
            "goals/get",
            "goals/edit",
            "goals/clear",
            "goals/complete",
            "goals/create",
            "goals/pause",
            "goals/resume",
            "job/list",
            "job/follow",
            "session/attachment",
            "session/control",
            "session/events",
            "session/follow",
            "session/list",
            "session/observeEvent",
            "session/observeProjections",
            "session/observeState",
            "session/page",
            "session/projections",
            "session/state",
            "sessionReferenceResolver/candidates",
            "userQuestions/answer",
            "userQuestions/attachWait",
            "session/wait",
            "skills/list",
            "toolResults/watch",
            "workspace/follow",
            "event:api-session/activity",
            "event:api-session/added",
            "event:api-session/error",
            "event:api-session/removed",
            "event:api-session/status",
        ],
    )
}

/// Forking the shared Session and every fork the reader can see.
pub fn viewer_fork_role() -> Arc<RemoteAccessRole> {
    role("liveshare:viewer-fork", "session", &["session/fork"])
}

/// Prompting and stopping the shared Session.
pub fn viewer_source_write_role() -> Arc<RemoteAccessRole> {
    role(
        "liveshare:viewer-source-write",
        "session",
        &["session/prompt", "session/cancel"],
    )
}

/// Prompting, stopping, and renaming one of the reader's own visible forks.
pub fn viewer_child_role() -> Arc<RemoteAccessRole> {
    role(
        "liveshare:viewer-child",
        "session",
        &["session/prompt", "session/cancel", "session/rename"],
    )
}

/// Following one Workspace that holds a Session the reader can see.
pub fn viewer_workspace_role() -> Arc<RemoteAccessRole> {
    role(
        "liveshare:viewer-workspace",
        "workspace",
        &["workspace/follow"],
    )
}

/// Every action this policy's own roles decide, derived from the endpoint classification table.
pub fn policy_decided_actions() -> Vec<&'static str> {
    let mut actions = reader_policy_endpoints();
    for event in VIEWER_FORWARDED_EVENTS {
        if !actions.contains(&event) {
            actions.push(event);
        }
    }
    actions
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// Why a share no longer serves one reader; the codes the reader page already classifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerShareRefusal {
    ShareNotFound,
    ShareStopped,
    ShareExpired,
    ViewerNotAuthorized,
}

impl ViewerShareRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShareNotFound => "share-not-found",
            Self::ShareStopped => "share-stopped",
            Self::ShareExpired => "share-expired",
            Self::ViewerNotAuthorized => "viewer-not-authorized",
        }
    }
}

enum Serving {
    Share(ForkShareState),
    Refusal(ViewerShareRefusal),
}

/// The share one reader's call is decided against, or why it no longer serves that reader,
/// checked in the order the reader page reports them.
fn serving_share(facts: &dyn ViewerAccessFacts, share_id: &str, actor: &ShareRpcActor) -> Serving {
    let Some(share) = facts.share(share_id) else {
        return Serving::Refusal(ViewerShareRefusal::ShareNotFound);
    };
    if share.stopped {
        return Serving::Refusal(ViewerShareRefusal::ShareStopped);
    }
    if is_expired(share.expires_at.as_deref(), now_ms()) {
        return Serving::Refusal(ViewerShareRefusal::ShareExpired);
    }
    if facts.viewer_admitted(share_id, actor) {
        Serving::Share(share)
    } else {
        Serving::Refusal(ViewerShareRefusal::ViewerNotAuthorized)
    }
}

/// Why a reader may not prompt or stop the shared Session: prompt and cancel share the rule
/// because both are dispatched to the owner's own Session controller.
fn source_write_refusal(mode: Option<ViewerSessionMode>, confined: bool) -> Option<&'static str> {
    if mode.is_none() || !confined {
        Some("source-write-unavailable")
    } else {
        None
    }
}

/// Why a reader may not prompt or stop one of its own forks. Only a concrete prompt needs the
/// child's installed ceiling; the share's tier decides nothing here.
fn child_write_refusal(
    child: &ForkRecord,
    action: &str,
    concrete: bool,
    allows_prompt: impl FnOnce() -> ForkPromptDecision,
) -> Option<String> {
    if child.revoked_at.is_some() {
        return Some("fork-source-revoked".to_owned());
    }
    if action != "session/prompt" || !concrete {
        return None;
    }
    match allows_prompt() {
        ForkPromptDecision::Allowed => None,
        ForkPromptDecision::Refused { code, .. } => Some(code.as_str().to_owned()),
    }
}

/// The tier a share may be driven with, absent while this host cannot establish one. An absent
/// tier is not `view`: a share this host cannot place is not driven at all.
fn drivable_mode(share: &ForkShareState) -> Option<ViewerSessionMode> {
    share.session_mode
}

/// The reader's own fork of this share one Session is, revoked or not.
fn own_fork(
    facts: &dyn ViewerAccessFacts,
    viewer: &ShareViewerPrincipal,
    session_id: &str,
) -> Option<ForkRecord> {
    let child = facts.find_fork(session_id)?;
    let viewer_key = identity_key_of(&IdentityTriple {
        provider_id: viewer.actor.provider_id.clone(),
        tenant_id: viewer.actor.tenant_id.clone(),
        subject_id: viewer.actor.subject_id.clone(),
    });
    let child_key = identity_key_of(&IdentityTriple {
        provider_id: child.creator.provider_id.clone(),
        tenant_id: child.creator.tenant_id.clone(),
        subject_id: child.creator.subject_id.clone(),
    });
    (child.share_id == viewer.share_id && child_key == viewer_key).then_some(child)
}

/// Why a write names a Session that is neither the shared one nor one of the reader's own forks.
fn foreign_write_refusal(
    facts: &dyn ViewerAccessFacts,
    viewer: &ShareViewerPrincipal,
    session_id: &str,
) -> &'static str {
    if facts
        .find_fork(session_id)
        .is_some_and(|child| child.share_id == viewer.share_id)
    {
        "fork-viewer-mismatch"
    } else {
        "fork-unknown-child"
    }
}

fn answer(reason: Option<String>) -> RemoteAccessDecision {
    match reason {
        None => RemoteAccessDecision::Allow,
        Some(reason) => RemoteAccessDecision::Deny { reason },
    }
}

/// The refusal code of one reader prompt or cancel, by the rules the policy's write bindings
/// apply. The viewer reader reads this before it prepares or dispatches a write; the gateway
/// decides every dispatched call again from the policy.
pub fn reader_write_refusal(
    facts: &dyn ViewerAccessFacts,
    viewer: &ShareViewerPrincipal,
    action: &str,
    session_id: &str,
    concrete: bool,
) -> Option<String> {
    let serving = serving_share(facts, &viewer.share_id, &viewer.actor);
    let share = match serving {
        Serving::Refusal(refusal) => return Some(refusal.as_str().to_owned()),
        Serving::Share(share) => share,
    };
    let mode = drivable_mode(&share);
    if share.session_ids.iter().any(|id| id == session_id) {
        return source_write_refusal(mode, facts.source_confined(&viewer.share_id, session_id))
            .map(str::to_owned);
    }
    let Some(child) = own_fork(facts, viewer, session_id) else {
        return Some(foreign_write_refusal(facts, viewer, session_id).to_owned());
    };
    child_write_refusal(&child, action, concrete, || {
        facts.allows_prompt(session_id, &viewer.creator())
    })
}

/// Why no binding allows one reader request: the share's refusal, the fork or write target's
/// refusal, or read-only.
fn explain_reader_refusal(
    facts: &dyn ViewerAccessFacts,
    request: &RemoteAccessRequest<'_>,
) -> String {
    let Some(viewer) = ShareViewerPrincipal::from_principal(request.principal) else {
        return ViewerShareRefusal::ShareNotFound.as_str().to_owned();
    };
    let serving = serving_share(facts, &viewer.share_id, &viewer.actor);
    let share = match serving {
        Serving::Refusal(refusal) => return refusal.as_str().to_owned(),
        Serving::Share(share) => share,
    };
    for resource in request.resources {
        if resource.kind != "session" {
            continue;
        }
        let Some(id) = resource.id.as_deref() else {
            continue;
        };
        if share.session_ids.iter().any(|session| session == id) {
            continue;
        }
        if request.action == "session/fork" {
            return "source-session-mismatch".to_owned();
        }
        if request.action == "session/prompt" || request.action == "session/cancel" {
            return foreign_write_refusal(facts, &viewer, id).to_owned();
        }
    }
    VIEWER_READ_ONLY_CODE.to_owned()
}

/// Build the `share-viewer` policy for this host's shares.
pub struct ViewerAccessPolicy {
    facts: Arc<dyn ViewerAccessFacts>,
}

impl ViewerAccessPolicy {
    pub fn new(facts: Arc<dyn ViewerAccessFacts>) -> Self {
        Self { facts }
    }
}

impl RemoteAccessPolicy for ViewerAccessPolicy {
    fn bindings(&self, principal: &Principal) -> Result<Vec<RemoteAccessBinding>, String> {
        let Some(viewer) = ShareViewerPrincipal::from_principal(principal) else {
            return Ok(Vec::new());
        };
        let facts: &dyn ViewerAccessFacts = self.facts.as_ref();
        let serving = serving_share(facts, &viewer.share_id, &viewer.actor);
        let share = match serving {
            Serving::Refusal(_) => return Ok(Vec::new()),
            Serving::Share(share) => share,
        };
        let mode = drivable_mode(&share);
        let sources = share.session_ids.clone();
        // Revoked forks stay bound for reading, so the reader's snapshot states them as read-only.
        let viewer_key = viewer.identity_key();
        let children: Vec<ForkRecord> = facts
            .list_forks_for_share(&viewer.share_id)
            .into_iter()
            .filter(|child| {
                identity_key_of(&IdentityTriple {
                    provider_id: child.creator.provider_id.clone(),
                    tenant_id: child.creator.tenant_id.clone(),
                    subject_id: child.creator.subject_id.clone(),
                }) == viewer_key
            })
            .collect();
        let mut visible: Vec<String> = sources.clone();
        for child in &children {
            visible.push(child.child_session_id.clone());
        }
        let mut bindings: Vec<RemoteAccessBinding> = vec![RemoteAccessBinding {
            role: viewer_global_role(),
            resource: RemoteAccessResource::global(),
            condition: None,
        }];
        for source in &sources {
            bindings.push(RemoteAccessBinding {
                role: viewer_session_read_role(),
                resource: RemoteAccessResource::typed("session", source.clone()),
                condition: None,
            });
            let allows_fork = share.allows_fork;
            bindings.push(RemoteAccessBinding {
                role: viewer_fork_role(),
                resource: RemoteAccessResource::typed("session", source.clone()),
                condition: Some(conditions::static_refusal(if allows_fork {
                    None
                } else {
                    Some("fork-not-permitted".to_owned())
                })),
            });
            let confined = facts.source_confined(&viewer.share_id, source);
            bindings.push(RemoteAccessBinding {
                role: viewer_source_write_role(),
                resource: RemoteAccessResource::typed("session", source.clone()),
                condition: Some(conditions::static_refusal(
                    source_write_refusal(mode, confined).map(str::to_owned),
                )),
            });
        }
        for child in &children {
            let id = child.child_session_id.clone();
            bindings.push(RemoteAccessBinding {
                role: viewer_session_read_role(),
                resource: RemoteAccessResource::typed("session", id.clone()),
                condition: None,
            });
            let revoked = child.revoked_at.is_some();
            let allows_fork = share.allows_fork;
            bindings.push(RemoteAccessBinding {
                role: viewer_fork_role(),
                resource: RemoteAccessResource::typed("session", id.clone()),
                // A revoked fork stays readable and nothing else, and a child's fork verb follows
                // the same owner switch the shared Session's fork does.
                condition: Some(conditions::static_refusal(if revoked {
                    Some("fork-source-revoked".to_owned())
                } else if allows_fork {
                    None
                } else {
                    Some("fork-not-permitted".to_owned())
                })),
            });
            let child_record = child.clone();
            let facts_for_condition = Arc::clone(&self.facts);
            let actor = viewer.actor.clone();
            bindings.push(RemoteAccessBinding {
                role: viewer_child_role(),
                resource: RemoteAccessResource::typed("session", id.clone()),
                condition: Some(Arc::new(
                    move |action: &str,
                          _resource: &RemoteAccessResource,
                          args: Option<&serde_json::Map<String, serde_json::Value>>| {
                        let viewer_creator = ForkCreator {
                            provider_id: actor.provider_id.clone(),
                            tenant_id: actor.tenant_id.clone(),
                            subject_id: actor.subject_id.clone(),
                        };
                        let child_id = child_record.child_session_id.clone();
                        let facts = Arc::clone(&facts_for_condition);
                        Ok(answer(child_write_refusal(
                            &child_record,
                            action,
                            args.is_some(),
                            move || facts.allows_prompt(&child_id, &viewer_creator),
                        )))
                    },
                ) as RemoteAccessCondition),
            });
        }
        let mut member_workspaces: Vec<String> = Vec::new();
        for (workspace_id, session_ids) in facts.workspaces() {
            if session_ids.iter().any(|id| visible.contains(id)) {
                member_workspaces.push(workspace_id.clone());
                bindings.push(RemoteAccessBinding {
                    role: viewer_workspace_role(),
                    resource: RemoteAccessResource::typed("workspace", workspace_id),
                    condition: None,
                });
            }
        }
        // Exposed endpoints ride the resources the reader can already see. Both sides are read on
        // every computation: the platform catalog and this share's own policies.
        let offered = facts.offered_plugins();
        let access = share
            .viewer_plugin_access
            .unwrap_or(ViewerPluginAccess::None);
        let selected = share.viewer_plugins.clone().unwrap_or_default();
        let exposed = exposed_endpoints(&offered, access, &selected);
        if !exposed.is_empty() {
            bindings.push(RemoteAccessBinding {
                role: declaration_role("liveshare:viewer-method-global", "global", &exposed),
                resource: RemoteAccessResource::global(),
                condition: None,
            });
            let mut session_ids: Vec<String> = sources.clone();
            for child in &children {
                session_ids.push(child.child_session_id.clone());
            }
            for id in session_ids {
                bindings.push(RemoteAccessBinding {
                    role: declaration_role("liveshare:viewer-method-session", "session", &exposed),
                    resource: RemoteAccessResource::typed("session", id),
                    condition: None,
                });
            }
            for id in member_workspaces {
                bindings.push(RemoteAccessBinding {
                    role: declaration_role(
                        "liveshare:viewer-method-workspace",
                        "workspace",
                        &exposed,
                    ),
                    resource: RemoteAccessResource::typed("workspace", id),
                    condition: None,
                });
            }
        }
        Ok(bindings)
    }

    fn explain(&self, request: &RemoteAccessRequest<'_>) -> Result<Option<String>, String> {
        Ok(Some(explain_reader_refusal(self.facts.as_ref(), request)))
    }
}

mod conditions {
    use std::sync::Arc;

    use dsh_api_remote_access::units::u009a::{
        RemoteAccessCondition, RemoteAccessDecision, RemoteAccessResource,
    };

    /// One binding condition whose answer never depends on the call: the oracle's `() => answer(x)`.
    pub fn static_refusal(reason: Option<String>) -> RemoteAccessCondition {
        Arc::new(
            move |_action: &str,
                  _resource: &RemoteAccessResource,
                  _args: Option<&serde_json::Map<String, serde_json::Value>>| {
                Ok(match &reason {
                    None => RemoteAccessDecision::Allow,
                    Some(reason) => RemoteAccessDecision::Deny {
                        reason: reason.clone(),
                    },
                })
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049d::{ForkPromptRefusal, ViewerPluginAccess};

    struct Facts {
        share: Option<ForkShareState>,
        admitted: bool,
        confined: bool,
        forks: Vec<ForkRecord>,
    }

    impl ViewerAccessFacts for Facts {
        fn share(&self, _share_id: &str) -> Option<ForkShareState> {
            self.share.clone()
        }
        fn viewer_admitted(&self, _share_id: &str, _actor: &ShareRpcActor) -> bool {
            self.admitted
        }
        fn source_confined(&self, _share_id: &str, _session_id: &str) -> bool {
            self.confined
        }
        fn find_fork(&self, child_session_id: &str) -> Option<ForkRecord> {
            self.forks
                .iter()
                .find(|fork| fork.child_session_id == child_session_id)
                .cloned()
        }
        fn list_forks_for_share(&self, share_id: &str) -> Vec<ForkRecord> {
            self.forks
                .iter()
                .filter(|fork| fork.share_id == share_id)
                .cloned()
                .collect()
        }
        fn allows_prompt(
            &self,
            _child_session_id: &str,
            _viewer: &ForkCreator,
        ) -> ForkPromptDecision {
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                message: "read-only execution limits are not installed on this host".to_owned(),
            }
        }
        fn workspaces(&self) -> Vec<(String, Vec<String>)> {
            vec![("ws-1".to_owned(), vec!["session-1".to_owned()])]
        }
        fn offered_plugins(&self) -> Vec<ShareablePluginCatalog> {
            Vec::new()
        }
    }

    fn share() -> ForkShareState {
        ForkShareState {
            share_id: "share-1".to_owned(),
            session_ids: vec!["session-1".to_owned()],
            allows_fork: true,
            viewer_admitted: true,
            session_mode: Some(ViewerSessionMode::Write),
            stopped: false,
            expires_at: None,
            viewer_plugins: None,
            viewer_plugin_access: None,
        }
    }

    fn actor() -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "deepseek".to_owned(),
            tenant_id: "tenant".to_owned(),
            subject_id: "subject".to_owned(),
            display_name: None,
            credential: None,
        }
    }

    fn viewer() -> ShareViewerPrincipal {
        ShareViewerPrincipal {
            share_id: "share-1".to_owned(),
            actor: actor(),
        }
    }

    #[test]
    fn principal_round_trips_through_carrier() {
        let principal = viewer().to_principal();
        assert_eq!(
            ShareViewerPrincipal::from_principal(&principal),
            Some(viewer())
        );
    }

    #[test]
    fn unserved_share_refuses_in_order() {
        let facts = Facts {
            share: None,
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "session-1", true),
            Some("share-not-found".to_owned())
        );
        let mut stopped = share();
        stopped.stopped = true;
        let facts = Facts {
            share: Some(stopped),
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "session-1", true),
            Some("share-stopped".to_owned())
        );
        let facts = Facts {
            share: Some(share()),
            admitted: false,
            confined: true,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "session-1", true),
            Some("viewer-not-authorized".to_owned())
        );
    }

    #[test]
    fn source_write_needs_mode_and_confinement() {
        let facts = Facts {
            share: Some(share()),
            admitted: true,
            confined: false,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "session-1", true),
            Some("source-write-unavailable".to_owned())
        );
        let facts = Facts {
            share: Some(share()),
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "session-1", true),
            None
        );
    }

    #[test]
    fn foreign_sessions_refuse_by_ownership() {
        let facts = Facts {
            share: Some(share()),
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        assert_eq!(
            reader_write_refusal(&facts, &viewer(), "session/prompt", "other-session", true),
            Some("fork-unknown-child".to_owned())
        );
    }

    #[test]
    fn policy_decided_actions_cover_forwarded_events() {
        let actions = policy_decided_actions();
        for event in VIEWER_FORWARDED_EVENTS {
            assert!(actions.contains(&event), "missing {event}");
        }
        assert!(actions.contains(&"session/prompt"));
    }

    #[test]
    fn bindings_follow_visibility() {
        let facts = Facts {
            share: Some(share()),
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        let policy = ViewerAccessPolicy::new(Arc::new(facts));
        let bindings = policy.bindings(&viewer().to_principal()).unwrap();
        let roles: Vec<&str> = bindings
            .iter()
            .map(|binding| binding.role.name.as_str())
            .collect();
        assert!(roles.contains(&"liveshare:viewer-global"));
        assert!(roles.contains(&"liveshare:viewer-session-read"));
        assert!(roles.contains(&"liveshare:viewer-fork"));
        assert!(roles.contains(&"liveshare:viewer-source-write"));
        assert!(roles.contains(&"liveshare:viewer-workspace"));
    }

    #[test]
    fn refused_share_binds_nothing() {
        let facts = Facts {
            share: None,
            admitted: true,
            confined: true,
            forks: Vec::new(),
        };
        let policy = ViewerAccessPolicy::new(Arc::new(facts));
        assert!(
            policy
                .bindings(&viewer().to_principal())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn viewer_plugin_access_default_is_none() {
        assert_eq!(
            share()
                .viewer_plugin_access
                .unwrap_or(ViewerPluginAccess::None),
            ViewerPluginAccess::None
        );
    }
}
