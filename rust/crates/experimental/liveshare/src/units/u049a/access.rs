//! Share-viewer access policy, source-session confinement, and path containment.

use std::path::{Component, Path, PathBuf};

use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use serde_json::Value;

use crate::units::u049d::types::ViewerPluginAccess;
use crate::units::u049d::{
    ForkCreator, ForkPromptDecision, ForkRecord, ForkRegistry, ForkShareState, SharedToolTier,
    ViewerSessionMode, describe_shared_tool, exposed_endpoints, is_expired, shared_tool_profile,
    with_default_search_root,
};

/// Viewer principal trusted by the owner because the Relay asserted it outside the opaque body.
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
}

/// Actions a reader role can write with.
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

/// Why the source Session may not be driven.
pub fn source_write_refusal(
    mode: Option<ViewerSessionMode>,
    confined: bool,
) -> Option<&'static str> {
    (mode.is_none() || !confined).then_some("source-write-unavailable")
}

/// Why one of the reader's own forks may not be driven.
pub fn child_write_refusal(
    child: &ForkRecord,
    action: ReaderWriteAction,
    concrete: bool,
    prompt_decision: ForkPromptDecision,
) -> Option<String> {
    if child.revoked_at.is_some() {
        return Some("fork-source-revoked".to_owned());
    }
    if action != ReaderWriteAction::Prompt || !concrete {
        return None;
    }
    match prompt_decision {
        ForkPromptDecision::Allowed => None,
        ForkPromptDecision::Refused { code, .. } => Some(code.as_str().to_owned()),
    }
}

/// Serving share state after lifecycle and admission checks, in viewer-visible order.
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

pub fn serving_share_refusal(
    share: Option<&ForkShareState>,
    share_id: &str,
    viewer_admitted: bool,
    now_ms: i64,
) -> Option<ViewerShareRefusal> {
    let Some(share) = share.filter(|share| share.share_id == share_id) else {
        return Some(ViewerShareRefusal::ShareNotFound);
    };
    if share.stopped {
        return Some(ViewerShareRefusal::ShareStopped);
    }
    if is_expired(share.expires_at.as_deref(), now_ms) {
        return Some(ViewerShareRefusal::ShareExpired);
    }
    if !viewer_admitted {
        return Some(ViewerShareRefusal::ViewerNotAuthorized);
    }
    None
}

/// Decide the policy refusal for one reader prompt/cancel before dispatch. The Gateway
/// must repeat this decision at execution time; this projection exists so no work is prepared.
pub fn reader_write_refusal(
    share: Option<&ForkShareState>,
    viewer: &ShareViewerPrincipal,
    action: ReaderWriteAction,
    session_id: &str,
    concrete: bool,
    forks: &ForkRegistry,
    viewer_admitted: bool,
    source_confined: bool,
    now_ms: i64,
) -> Option<String> {
    if let Some(refusal) = serving_share_refusal(share, &viewer.share_id, viewer_admitted, now_ms) {
        return Some(refusal.as_str().to_owned());
    }
    let share = share?;
    if share.session_ids.iter().any(|id| id == session_id) {
        return source_write_refusal(share.session_mode, source_confined).map(str::to_owned);
    }
    let child = forks
        .find(session_id)
        .filter(|child| child.share_id == viewer.share_id && child.creator == viewer.creator());
    let Some(child) = child else {
        return Some(
            if forks
                .find(session_id)
                .is_some_and(|child| child.share_id == viewer.share_id)
            {
                "fork-viewer-mismatch"
            } else {
                "fork-unknown-child"
            }
            .to_owned(),
        );
    };
    child_write_refusal(
        &child,
        action,
        concrete,
        forks.allows_prompt(session_id, &viewer.creator()),
    )
}

/// Normalize a path without requiring it to exist. Symlink-aware canonicalization is
/// performed by the owning filesystem layer immediately before mutation; this lexical
/// normalization is the deterministic containment input every caller shares.
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Whether `candidate` is inside `root`, inclusive of the root itself.
pub fn path_within(root: &Path, candidate: &Path) -> bool {
    let root = normalize_lexical_path(root);
    let candidate = normalize_lexical_path(candidate);
    candidate == root || candidate.starts_with(root)
}

/// Resolve one declared path against the workspace and refuse every escape.
pub fn resolve_confined_path(workspace: &Path, declared: &Path) -> Result<PathBuf, String> {
    let candidate = if declared.is_absolute() {
        declared.to_path_buf()
    } else {
        workspace.join(declared)
    };
    let normalized = normalize_lexical_path(&candidate);
    if path_within(workspace, &normalized) {
        Ok(normalized)
    } else {
        Err(format!(
            "path {} is outside the shared workspace",
            declared.display()
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SharedToolGateDecision {
    Allow {
        paths: Vec<String>,
        no_file_effect: bool,
    },
    Deny {
        code: String,
        reason: String,
    },
}

/// Decide one shared-tool call against the granted workspace. The returned paths are in
/// the exact order the tool rewrite consumes. Unknown path effects are default-denied.
pub fn gate_shared_tool(
    tool: &str,
    args: &Value,
    workspace: &Path,
    tier: SharedToolTier,
) -> SharedToolGateDecision {
    let Some(profile) = shared_tool_profile(tool) else {
        return SharedToolGateDecision::Deny {
            code: "FORK_TOOL_NOT_PERMITTED".to_owned(),
            reason: format!("a fork may not use {tool}"),
        };
    };
    if profile.tier == SharedToolTier::Write && tier != SharedToolTier::Write {
        return SharedToolGateDecision::Deny {
            code: "FORK_TOOL_NOT_PERMITTED".to_owned(),
            reason: format!("a fork may not use {tool}"),
        };
    }
    let described = describe_shared_tool(tool, args);
    let described = with_default_search_root(described, tool, &workspace.to_string_lossy());
    if described.no_file_effect {
        return SharedToolGateDecision::Allow {
            paths: Vec::new(),
            no_file_effect: true,
        };
    }
    let Some(paths) = described.paths else {
        return SharedToolGateDecision::Deny {
            code: "FORK_PATHS_UNKNOWN".to_owned(),
            reason: format!("the workspace paths of {tool} could not be established"),
        };
    };
    let mut confined = Vec::with_capacity(paths.len());
    for path in paths {
        match resolve_confined_path(workspace, Path::new(&path)) {
            Ok(path) => confined.push(path.to_string_lossy().into_owned()),
            Err(reason) => {
                return SharedToolGateDecision::Deny {
                    code: "FS_SANDBOX_DENIED".to_owned(),
                    reason,
                };
            }
        }
    }
    SharedToolGateDecision::Allow {
        paths: confined,
        no_file_effect: false,
    }
}

/// Resource kind an exposed endpoint is bound over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViewerResourceKind {
    Global,
    Session,
    Workspace,
}

/// One access binding the share-viewer principal receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerAccessBinding {
    pub role: String,
    pub resource_kind: ViewerResourceKind,
    pub resource_id: Option<String>,
    pub actions: Vec<String>,
    pub condition_refusal: Option<String>,
}

/// Compute the share-viewer policy bindings. Binding order is externally visible and
/// deliberately stable: global first, sources in share order, the reader's children in
/// registry order, workspaces, then plugin endpoint declarations appended last.
pub fn viewer_access_bindings(
    share: &ForkShareState,
    viewer: &ShareViewerPrincipal,
    forks: &ForkRegistry,
    workspaces: &[(String, Vec<String>)],
    offered_plugins: &[crate::units::u049d::ShareCapabilityGroup],
    source_confined: impl Fn(&str) -> bool,
) -> Vec<ViewerAccessBinding> {
    let mut bindings = vec![ViewerAccessBinding {
        role: "liveshare:viewer-global-read".to_owned(),
        resource_kind: ViewerResourceKind::Global,
        resource_id: None,
        actions: crate::units::u049d::reader_policy_endpoints()
            .into_iter()
            .filter(|endpoint| {
                crate::units::u049d::viewer_endpoint_class(endpoint)
                    == crate::units::u049d::ViewerEndpointClass::ReaderGlobalRead
            })
            .map(str::to_owned)
            .collect(),
        condition_refusal: None,
    }];
    let children: Vec<_> = forks
        .list_for_share(&viewer.share_id)
        .into_iter()
        .filter(|child| child.creator == viewer.creator())
        .collect();
    let mut visible: Vec<String> = share.session_ids.clone();
    visible.extend(children.iter().map(|child| child.child_session_id.clone()));
    for source in &share.session_ids {
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-session-read".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(source.clone()),
            actions: vec![
                "session/follow".into(),
                "session/page".into(),
                "session/state".into(),
            ],
            condition_refusal: None,
        });
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-fork".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(source.clone()),
            actions: vec!["session/fork".into()],
            condition_refusal: (!share.allows_fork).then_some("fork-not-permitted".to_owned()),
        });
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-source-write".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(source.clone()),
            actions: vec!["session/prompt".into(), "session/cancel".into()],
            condition_refusal: source_write_refusal(share.session_mode, source_confined(source))
                .map(str::to_owned),
        });
    }
    for child in &children {
        let refusal = if child.revoked_at.is_some() {
            Some("fork-source-revoked".to_owned())
        } else if !share.allows_fork {
            Some("fork-not-permitted".to_owned())
        } else {
            None
        };
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-session-read".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(child.child_session_id.clone()),
            actions: vec![
                "session/follow".into(),
                "session/page".into(),
                "session/state".into(),
            ],
            condition_refusal: None,
        });
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-fork".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(child.child_session_id.clone()),
            actions: vec!["session/fork".into()],
            condition_refusal: refusal,
        });
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-child".to_owned(),
            resource_kind: ViewerResourceKind::Session,
            resource_id: Some(child.child_session_id.clone()),
            actions: vec![
                "session/prompt".into(),
                "session/cancel".into(),
                "session/rename".into(),
            ],
            condition_refusal: child
                .revoked_at
                .is_some()
                .then_some("fork-source-revoked".to_owned()),
        });
    }
    let mut member_workspaces = Vec::new();
    for (workspace_id, session_ids) in workspaces {
        if session_ids.iter().any(|session| visible.contains(session)) {
            member_workspaces.push(workspace_id.clone());
            bindings.push(ViewerAccessBinding {
                role: "liveshare:viewer-workspace-read".to_owned(),
                resource_kind: ViewerResourceKind::Workspace,
                resource_id: Some(workspace_id.clone()),
                actions: vec!["workspace/follow".into()],
                condition_refusal: None,
            });
        }
    }
    let exposed = exposed_endpoints(
        offered_plugins,
        share
            .viewer_plugin_access
            .unwrap_or(ViewerPluginAccess::None),
        share.viewer_plugins.as_deref().unwrap_or(&[]),
    );
    if !exposed.is_empty() {
        bindings.push(ViewerAccessBinding {
            role: "liveshare:viewer-method-global".to_owned(),
            resource_kind: ViewerResourceKind::Global,
            resource_id: None,
            actions: exposed.clone(),
            condition_refusal: None,
        });
        for session_id in &visible {
            bindings.push(ViewerAccessBinding {
                role: "liveshare:viewer-method-session".to_owned(),
                resource_kind: ViewerResourceKind::Session,
                resource_id: Some(session_id.clone()),
                actions: exposed.clone(),
                condition_refusal: None,
            });
        }
        for workspace_id in member_workspaces {
            bindings.push(ViewerAccessBinding {
                role: "liveshare:viewer-method-workspace".to_owned(),
                resource_kind: ViewerResourceKind::Workspace,
                resource_id: Some(workspace_id),
                actions: exposed.clone(),
                condition_refusal: None,
            });
        }
    }
    bindings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lexical_containment_is_inclusive_and_blocks_parent_escape() {
        assert!(path_within(Path::new("/work"), Path::new("/work")));
        assert!(path_within(Path::new("/work"), Path::new("/work/a/../b")));
        assert!(!path_within(Path::new("/work"), Path::new("/work/../else")));
        assert!(resolve_confined_path(Path::new("/work"), Path::new("../else")).is_err());
    }

    #[test]
    fn pathless_grep_is_confined_to_workspace_and_write_requires_write_tier() {
        let allowed = gate_shared_tool(
            "grep",
            &json!({"pattern":"x"}),
            Path::new("/work"),
            SharedToolTier::View,
        );
        assert_eq!(
            allowed,
            SharedToolGateDecision::Allow {
                paths: vec!["/work".into()],
                no_file_effect: false,
            }
        );
        assert!(matches!(
            gate_shared_tool("write", &json!({"file_path":"a"}), Path::new("/work"), SharedToolTier::View),
            SharedToolGateDecision::Deny { code, .. } if code == "FORK_TOOL_NOT_PERMITTED"
        ));
    }
}
