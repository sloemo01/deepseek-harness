//! Migration unit `u009a` for `packages/api/remote-access`.
//!
//! Implements method-level access decisions, per-principal policies and
//! conditions, snapshot grant computation and invalidation, reconnect-safe
//! access frames, injected-baseline validation, and the React-free client
//! access projection behind narrow protocol facades.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use futures::Stream;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

/// `globalThis` property carrying a page's opening access baseline.
pub const REMOTE_ACCESS_SNAPSHOT_KEY: &str = "__DSH_REMOTE_ACCESS__";
/// The snapshot endpoint every Peer may read for itself.
pub const FOLLOW_ACTION: &str = "remoteAccess/follow";

/// Extensible caller identity. `kind` is the discriminator; all other fields
/// remain protocol-owned data and participate in canonical identity comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub kind: String,
    #[serde(flatten)]
    pub data: Map<String, Value>,
}

impl Principal {
    pub fn owner() -> Self {
        Self {
            kind: "owner".into(),
            data: Map::new(),
        }
    }
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            data: Map::new(),
        }
    }
    fn canonical(&self) -> String {
        dsh_prelude::serde_json::to_string(self).expect("principal is JSON serializable")
    }
}

/// One resource a call or forwarded event touches: global, or one identity of a declared kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteAccessResource {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl RemoteAccessResource {
    pub fn global() -> Self {
        Self {
            kind: "global".into(),
            id: None,
        }
    }
    pub fn typed(kind: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            id: Some(id.into()),
        }
    }
}

/// Answer of `decide()` and of a condition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RemoteAccessDecision {
    Allow,
    Deny { reason: String },
}

impl RemoteAccessDecision {
    pub fn allow() -> Self {
        Self::Allow
    }
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
        }
    }
    pub fn is_allow(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// A named action set over one resource kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAccessRole {
    pub name: String,
    pub resource: String,
    pub actions: Vec<String>,
}

/// Binding condition request.
pub type RemoteAccessCondition = Arc<
    dyn Fn(
            &str,
            &RemoteAccessResource,
            Option<&Map<String, Value>>,
        ) -> Result<RemoteAccessDecision, String>
        + Send
        + Sync,
>;

/// One role on one resource. The condition is synchronous exactly as in the
/// oracle; an `Err` is a policy failure, not a business denial.
#[derive(Clone)]
pub struct RemoteAccessBinding {
    pub role: Arc<RemoteAccessRole>,
    pub resource: RemoteAccessResource,
    pub condition: Option<RemoteAccessCondition>,
}

/// One access question: may principal take action on every listed resource.
pub struct RemoteAccessRequest<'a> {
    pub principal: &'a Principal,
    pub action: &'a str,
    pub resources: &'a [RemoteAccessResource],
    pub args: Option<&'a Map<String, Value>>,
}

/// Business rules for one non-owner principal kind. Methods are synchronous
/// and must answer from memory; failures are contained as `policy-failed`.
pub trait RemoteAccessPolicy: Send + Sync {
    fn bindings(&self, principal: &Principal) -> Result<Vec<RemoteAccessBinding>, String>;
    fn explain(&self, _request: &RemoteAccessRequest<'_>) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// The endpoint actions one principal may call on one resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessGrant {
    pub resource: RemoteAccessResource,
    pub actions: Vec<String>,
}

/// One frame of `remoteAccess/follow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RemoteAccessFrame {
    Baseline {
        owner: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grants: Option<Vec<RemoteAccessGrant>>,
    },
    Upsert {
        grant: RemoteAccessGrant,
    },
    Remove {
        resource: RemoteAccessResource,
    },
}

/// Opening baseline convenience type.
pub type RemoteAccessBaseline = RemoteAccessFrame;

struct RegisteredPolicy {
    kind: String,
    policy: Arc<dyn RemoteAccessPolicy>,
}

struct State {
    policies: HashMap<String, RegisteredPolicy>,
}

/// Registration disposer; dropping removes the policy and invalidates snapshots.
pub struct RemoteAccessPolicyGuard {
    state: Weak<Mutex<State>>,
    kind: String,
    sender: broadcast::Sender<()>,
}

impl Drop for RemoteAccessPolicyGuard {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade()
            && let Ok(mut state) = state.lock()
            && state.policies.remove(&self.kind).is_some()
        {
            let _ = self.sender.send(());
        }
    }
}

/// Registry of access policies, access decisions, list filtering, and snapshot generation.
pub struct RemoteAccessService {
    state: Arc<Mutex<State>>,
    invalidations: broadcast::Sender<()>,
    lifetime: CancellationToken,
}

impl RemoteAccessService {
    pub fn new() -> Arc<Self> {
        let (invalidations, _) = broadcast::channel(64);
        Arc::new(Self {
            state: Arc::new(Mutex::new(State {
                policies: HashMap::new(),
            })),
            invalidations,
            lifetime: CancellationToken::new(),
        })
    }

    /// Register one non-owner principal-kind policy. Duplicate kinds fail loud.
    pub fn register_policy(
        self: &Arc<Self>,
        kind: impl Into<String>,
        policy: Arc<dyn RemoteAccessPolicy>,
    ) -> Result<RemoteAccessPolicyGuard, String> {
        let kind = kind.into();
        if kind == "owner" {
            return Err("remote access: the owner never has a policy".into());
        }
        let mut state = self.state.lock().expect("remote access state poisoned");
        if state.policies.contains_key(&kind) {
            return Err(format!(
                "remote access: principal kind {kind:?} already has a policy"
            ));
        }
        state.policies.insert(
            kind.clone(),
            RegisteredPolicy {
                kind: kind.clone(),
                policy,
            },
        );
        drop(state);
        let _ = self.invalidations.send(());
        Ok(RemoteAccessPolicyGuard {
            state: Arc::downgrade(&self.state),
            kind,
            sender: self.invalidations.clone(),
        })
    }

    /// Report that bindings or condition answers may have changed.
    pub fn invalidate(&self, _principal: Option<&Principal>) {
        // The broadcast stream recomputes grants per follower, so a principal
        // filter is an optimization rather than correctness-critical state.
        let _ = self.invalidations.send(());
    }

    /// End every open generation when the service unloads.
    pub fn dispose(&self) {
        self.lifetime.cancel();
        let _ = self.invalidations.send(());
    }

    fn policy(&self, kind: &str) -> Option<Arc<dyn RemoteAccessPolicy>> {
        self.state
            .lock()
            .expect("remote access state poisoned")
            .policies
            .get(kind)
            .map(|entry| entry.policy.clone())
    }

    /// Decide one gateway request. Owner and `remoteAccess/follow` are always allowed.
    pub fn decide(&self, request: RemoteAccessRequest<'_>) -> RemoteAccessDecision {
        if request.principal.kind == "owner" || request.action == FOLLOW_ACTION {
            return RemoteAccessDecision::allow();
        }
        let Some(policy) = self.policy(&request.principal.kind) else {
            return RemoteAccessDecision::deny("no-allow");
        };
        let bindings = match policy.bindings(request.principal) {
            Ok(bindings) => bindings,
            Err(_) => return RemoteAccessDecision::deny("policy-failed"),
        };
        for resource in request.resources {
            match evaluate(bindings.as_slice(), request.action, resource, request.args) {
                Evaluation::Allow => {}
                Evaluation::Failed => return RemoteAccessDecision::deny("policy-failed"),
                Evaluation::Refuse(reason) => {
                    if let Some(reason) = reason {
                        return RemoteAccessDecision::deny(reason);
                    }
                    return match policy.explain(&request) {
                        Ok(Some(reason)) => RemoteAccessDecision::deny(reason),
                        Ok(None) => RemoteAccessDecision::deny("no-allow"),
                        Err(_) => RemoteAccessDecision::deny("policy-failed"),
                    };
                }
            }
        }
        RemoteAccessDecision::allow()
    }

    /// Direct list filtering primitive: whether the endpoint action is allowed
    /// on one resource without call arguments.
    pub fn allows(
        &self,
        principal: Option<&Principal>,
        action: &str,
        resource: &RemoteAccessResource,
    ) -> bool {
        let Some(principal) = principal else {
            return true;
        };
        if principal.kind == "owner" {
            return true;
        }
        self.decide(RemoteAccessRequest {
            principal,
            action,
            resources: std::slice::from_ref(resource),
            args: None,
        })
        .is_allow()
    }

    /// The baseline a page opens with before its snapshot stream connects.
    pub fn snapshot_for(&self, principal: &Principal) -> RemoteAccessFrame {
        if principal.kind == "owner" {
            return RemoteAccessFrame::Baseline {
                owner: true,
                grants: None,
            };
        }
        RemoteAccessFrame::Baseline {
            owner: false,
            grants: Some(self.grants_for(principal)),
        }
    }

    /// One grant per bound resource, in first-binding order. Event actions are excluded.
    pub fn grants_for(&self, principal: &Principal) -> Vec<RemoteAccessGrant> {
        if principal.kind == "owner" {
            return Vec::new();
        }
        let Some(policy) = self.policy(&principal.kind) else {
            return Vec::new();
        };
        let Ok(bindings) = policy.bindings(principal) else {
            return Vec::new();
        };
        let mut order: Vec<RemoteAccessResource> = Vec::new();
        let mut actions: HashMap<RemoteAccessResource, Vec<String>> = HashMap::new();
        for binding in &bindings {
            if !actions.contains_key(&binding.resource) {
                order.push(binding.resource.clone());
                actions.insert(binding.resource.clone(), Vec::new());
            }
            for action in &binding.role.actions {
                if action.starts_with("event:") {
                    continue;
                }
                let evaluation = evaluate(
                    std::slice::from_ref(binding),
                    action,
                    &binding.resource,
                    None,
                );
                if evaluation != Evaluation::Allow {
                    continue;
                }
                let list = actions
                    .get_mut(&binding.resource)
                    .expect("resource inserted");
                if !list.contains(action) {
                    list.push(action.clone());
                }
            }
        }
        let mut grants = Vec::new();
        for resource in order {
            let mut list = actions.remove(&resource).unwrap_or_default();
            list.sort();
            if !list.is_empty() {
                grants.push(RemoteAccessGrant {
                    resource,
                    actions: list,
                });
            }
        }
        grants
    }

    /// Stream one generation: one baseline, then upsert/remove after invalidation.
    /// Principal is explicit because Rust has no Cordis invocation scope; the
    /// gateway adapter supplies exactly the calling Peer's principal.
    pub fn follow(
        self: &Arc<Self>,
        principal: Principal,
        signal: CancellationToken,
    ) -> impl Stream<Item = RemoteAccessFrame> + Send + 'static {
        let service = Arc::clone(self);
        let mut changes = self.invalidations.subscribe();
        let lifetime = self.lifetime.clone();
        async_stream::stream! {
            if signal.is_cancelled() || lifetime.is_cancelled() {
                return;
            }
            if principal.kind == "owner" {
                yield RemoteAccessFrame::Baseline { owner: true, grants: None };
                loop {
                    tokio::select! {
                        _ = signal.cancelled() => break,
                        _ = lifetime.cancelled() => break,
                        _ = changes.recv() => {},
                    }
                }
            }
            let mut sent = service.grants_for(&principal);
            yield RemoteAccessFrame::Baseline { owner: false, grants: Some(sent.clone()) };
            loop {
                let changed = tokio::select! {
                    _ = signal.cancelled() => break,
                    _ = lifetime.cancelled() => break,
                    received = changes.recv() => received.is_ok(),
                };
                if !changed { break; }
                let next = service.grants_for(&principal);
                let previous = std::mem::replace(&mut sent, next.clone());
                for grant in &next {
                    let before = previous.iter().find(|other| other.resource == grant.resource);
                    if before.is_none_or(|before| before.actions != grant.actions) {
                        yield RemoteAccessFrame::Upsert { grant: grant.clone() };
                    }
                }
                for grant in previous {
                    if !next.iter().any(|other| other.resource == grant.resource) {
                        yield RemoteAccessFrame::Remove { resource: grant.resource };
                    }
                }
            }
        }
    }
}

enum Evaluation {
    Allow,
    Refuse(Option<String>),
    Failed,
}

impl PartialEq for Evaluation {
    fn eq(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Allow, Self::Allow) | (Self::Failed, Self::Failed)
        ) || matches!((self, other), (Self::Refuse(a), Self::Refuse(b)) if a == b)
    }
}

fn evaluate(
    bindings: &[RemoteAccessBinding],
    action: &str,
    resource: &RemoteAccessResource,
    args: Option<&Map<String, Value>>,
) -> Evaluation {
    let mut refusal = None;
    for binding in bindings {
        if binding.resource != *resource
            || !binding
                .role
                .actions
                .iter()
                .any(|candidate| candidate == action)
        {
            continue;
        }
        let Some(condition) = &binding.condition else {
            return Evaluation::Allow;
        };
        match condition(action, resource, args) {
            Ok(RemoteAccessDecision::Allow) => return Evaluation::Allow,
            Ok(RemoteAccessDecision::Deny { reason }) => {
                refusal.get_or_insert(reason);
            }
            Err(_) => return Evaluation::Failed,
        }
    }
    Evaluation::Refuse(refusal)
}

/// Validate the opening baseline assigned to a page by the index injection row.
pub fn parse_injected_baseline(value: Option<&Value>) -> Result<Option<RemoteAccessFrame>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let frame: RemoteAccessFrame =
        dsh_prelude::serde_json::from_value(value.clone()).map_err(|_| {
            "remote access: the injected access snapshot is not a baseline frame".to_owned()
        })?;
    match frame {
        RemoteAccessFrame::Baseline { .. } => Ok(Some(frame)),
        _ => Err("remote access: the injected access snapshot is not a baseline frame".into()),
    }
}

/// Identity-stable boolean source facade used by GPUI slots.
pub struct AccessSource {
    state: Weak<Mutex<ClientAccessStateInner>>,
    kind: String,
    id: String,
    action: String,
}

impl AccessSource {
    pub fn get(&self) -> bool {
        let Some(state) = self.state.upgrade() else {
            return false;
        };
        let state = state.lock().expect("client access state poisoned");
        answer(&state.snapshot, &self.kind, &self.id, &self.action)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AccessSnapshot {
    Closed,
    Owner,
    Granted {
        global: HashSet<String>,
        resources: HashMap<String, HashMap<String, HashSet<String>>>,
    },
}

struct ClientAccessStateInner {
    snapshot: AccessSnapshot,
    listeners: Vec<Arc<dyn Fn() + Send + Sync>>,
}

/// Snapshot owner for one Client generation. Sources are cached per triple so
/// GPUI bindings keep identity.
pub struct ClientAccessState {
    inner: Arc<Mutex<ClientAccessStateInner>>,
    sources: Mutex<HashMap<String, Arc<AccessSource>>>,
}

impl ClientAccessState {
    pub fn new(initial: Option<RemoteAccessFrame>) -> Arc<Self> {
        let state = Arc::new(Self {
            inner: Arc::new(Mutex::new(ClientAccessStateInner {
                snapshot: AccessSnapshot::Closed,
                listeners: Vec::new(),
            })),
            sources: Mutex::new(HashMap::new()),
        });
        if let Some(initial) = initial {
            state.replace(initial);
        }
        state
    }

    pub fn global(self: &Arc<Self>, action: &str) -> Arc<AccessSource> {
        self.cached("\0global", "", action)
    }

    pub fn resource(self: &Arc<Self>, kind: &str, id: &str, action: &str) -> Arc<AccessSource> {
        self.cached(kind, id, action)
    }

    fn cached(self: &Arc<Self>, kind: &str, id: &str, action: &str) -> Arc<AccessSource> {
        let key = format!("{kind}\0{id}\0{action}");
        let mut sources = self.sources.lock().expect("client access sources poisoned");
        sources
            .entry(key)
            .or_insert_with(|| {
                Arc::new(AccessSource {
                    state: Arc::downgrade(&self.inner),
                    kind: kind.into(),
                    id: id.into(),
                    action: action.into(),
                })
            })
            .clone()
    }

    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.inner
            .lock()
            .expect("client access state poisoned")
            .listeners
            .push(listener);
    }

    pub fn replace(&self, frame: RemoteAccessFrame) {
        match frame {
            RemoteAccessFrame::Baseline { owner: true, .. } => self.publish(AccessSnapshot::Owner),
            RemoteAccessFrame::Baseline {
                owner: false,
                grants,
            } => {
                let mut global = HashSet::new();
                let mut resources: HashMap<String, HashMap<String, HashSet<String>>> =
                    HashMap::new();
                for grant in grants.unwrap_or_default() {
                    if grant.resource.kind == "global" {
                        global = grant.actions.into_iter().collect();
                    } else if let Some(id) = grant.resource.id {
                        resources
                            .entry(grant.resource.kind)
                            .or_default()
                            .insert(id, grant.actions.into_iter().collect());
                    }
                }
                self.publish(AccessSnapshot::Granted { global, resources });
            }
            _ => self.update(frame),
        }
    }

    pub fn update(&self, frame: RemoteAccessFrame) {
        let next = {
            let state = self.inner.lock().expect("client access state poisoned");
            let AccessSnapshot::Granted { global, resources } = &state.snapshot else {
                return;
            };
            let mut global = global.clone();
            let mut resources = resources.clone();
            match frame {
                RemoteAccessFrame::Upsert { grant } => {
                    apply_grant(&mut global, &mut resources, grant, false)
                }
                RemoteAccessFrame::Remove { resource } => apply_grant(
                    &mut global,
                    &mut resources,
                    RemoteAccessGrant {
                        resource,
                        actions: Vec::new(),
                    },
                    true,
                ),
                RemoteAccessFrame::Baseline { .. } => return,
            }
            AccessSnapshot::Granted { global, resources }
        };
        self.publish(next);
    }

    pub fn owner(&self) -> bool {
        self.inner
            .lock()
            .expect("client access state poisoned")
            .snapshot
            == AccessSnapshot::Owner
    }

    /// Terminal stream failure: the owner keeps every answer; non-owner answers become false.
    pub fn unavailable(&self) {
        if !self.owner() {
            self.publish(AccessSnapshot::Closed);
        }
    }

    fn publish(&self, snapshot: AccessSnapshot) {
        let listeners = {
            let mut state = self.inner.lock().expect("client access state poisoned");
            state.snapshot = snapshot;
            state.listeners.clone()
        };
        for listener in listeners {
            listener();
        }
    }
}

fn apply_grant(
    global: &mut HashSet<String>,
    resources: &mut HashMap<String, HashMap<String, HashSet<String>>>,
    grant: RemoteAccessGrant,
    remove: bool,
) {
    if grant.resource.kind == "global" {
        *global = grant.actions.into_iter().collect();
        return;
    }
    let Some(id) = grant.resource.id else {
        return;
    };
    let kind = resources.entry(grant.resource.kind).or_default();
    if remove {
        kind.remove(&id);
    } else {
        kind.insert(id, grant.actions.into_iter().collect());
    }
}

fn answer(snapshot: &AccessSnapshot, kind: &str, id: &str, action: &str) -> bool {
    match snapshot {
        AccessSnapshot::Closed => false,
        AccessSnapshot::Owner => true,
        AccessSnapshot::Granted { global, resources } => {
            if kind == "\0global" {
                global.contains(action)
            } else {
                resources
                    .get(kind)
                    .and_then(|by_id| by_id.get(id))
                    .is_some_and(|set| set.contains(action))
            }
        }
    }
}

/// Install `callback` while an access source is true. Rust ownership makes the
/// transaction explicit: disposers returned by one installation run in reverse
/// order when the answer becomes false or the controller is disposed.
pub struct WhenAllowedController {
    dispose: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl WhenAllowedController {
    pub fn new(
        source: Arc<AccessSource>,
        subscription: Arc<ClientAccessState>,
        callback: impl Fn() -> Vec<Box<dyn FnOnce() + Send>> + Send + Sync + 'static,
    ) -> Arc<Self> {
        let controller = Arc::new(Self {
            dispose: Mutex::new(None),
        });
        let weak = Arc::downgrade(&controller);
        let active = Arc::new(Mutex::new(Vec::<Box<dyn FnOnce() + Send>>::new()));
        let active_for_listener = Arc::clone(&active);
        let callback = Arc::new(callback);
        let callback_for_listener = Arc::clone(&callback);
        let source_for_listener = Arc::clone(&source);
        subscription.subscribe(Arc::new(move || {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            if controller
                .dispose
                .lock()
                .expect("whenAllowed poisoned")
                .is_none()
            {
                return;
            }
            let mut active = active_for_listener
                .lock()
                .expect("whenAllowed effects poisoned");
            if source_for_listener.get() && active.is_empty() {
                let mut installed = callback_for_listener();
                installed.reverse();
                *active = installed;
            } else if !source_for_listener.get() {
                while let Some(dispose) = active.pop() {
                    dispose();
                }
            }
        }));
        if source.get() {
            let mut installed = callback();
            installed.reverse();
            *active.lock().expect("whenAllowed effects poisoned") = installed;
        }
        *controller.dispose.lock().expect("whenAllowed poisoned") = Some(Box::new(move || {
            while let Some(dispose) = active.lock().expect("whenAllowed effects poisoned").pop() {
                dispose();
            }
        }));
        controller
    }

    pub fn dispose(self: Arc<Self>) {
        if let Some(dispose) = self.dispose.lock().expect("whenAllowed poisoned").take() {
            dispose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Policy;
    impl RemoteAccessPolicy for Policy {
        fn bindings(&self, _principal: &Principal) -> Result<Vec<RemoteAccessBinding>, String> {
            Ok(vec![RemoteAccessBinding {
                role: Arc::new(RemoteAccessRole {
                    name: "reader".into(),
                    resource: "session".into(),
                    actions: vec!["session/read".into()],
                }),
                resource: RemoteAccessResource::typed("session", "s1"),
                condition: None,
            }])
        }
    }

    #[test]
    fn decision_requires_every_resource() {
        let service = RemoteAccessService::new();
        let _guard = service.register_policy("share", Arc::new(Policy)).unwrap();
        let principal = Principal::new("share");
        assert!(
            service
                .decide(RemoteAccessRequest {
                    principal: &principal,
                    action: "session/read",
                    resources: &[RemoteAccessResource::typed("session", "s1")],
                    args: None,
                })
                .is_allow()
        );
        assert_eq!(
            service.decide(RemoteAccessRequest {
                principal: &principal,
                action: "session/read",
                resources: &[RemoteAccessResource::typed("session", "s2")],
                args: None,
            }),
            RemoteAccessDecision::deny("no-allow")
        );
    }

    #[test]
    fn client_state_applies_frames() {
        let baseline = RemoteAccessFrame::Baseline {
            owner: false,
            grants: Some(vec![RemoteAccessGrant {
                resource: RemoteAccessResource::global(),
                actions: vec!["workspace/create".into()],
            }]),
        };
        let state = ClientAccessState::new(Some(baseline));
        assert!(state.global("workspace/create").get());
        state.unavailable();
        assert!(!state.global("workspace/create").get());
    }
}
