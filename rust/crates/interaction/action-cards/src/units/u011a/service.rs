//! Kind registry, Session projection reads, user actions and status notices.
//! Port of `packages/interaction/action-cards/src/index.ts`.
//!
//! Cross-lane facades: the TypeScript original is a cordis `Service` reading
//! `ctx.agents`, `ctx.sessionProjections`, `ctx.remoteAccess` and
//! `ctx.sandboxPolicy`. Until those land in Rust, the service core depends on
//! the narrow [`CardAgent`] facade (agent liveness, decision append, card
//! state snapshot, sandbox mode and remote access for the card's Session) and
//! a stopping check closure standing in for the plugin fiber chain.
//! Integration wires both to the real runtime without changing the decision
//! logic ported here.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::future::{BoxFuture, FutureExt, Shared};

use crate::units::u011a::projection::ActionCardState;
use crate::units::u011a::types::{
    ActionCardDecision, ActionCardFields, ActionCardProposal, ActionCardResult, ActionCardVerb,
    DISMISS, OrderedMap,
};

const STATUS_PREAMBLE: &str = "Latest status of action cards from user actions and background work. \
These are status facts, not a request to start or retry work. Use these receipts instead of the earlier proposal when describing progress.";
/// Recorded phase of a dismissed card.
const DISMISSED: &str = "dismissed";

const STATUS_CLOSING: &str = "Continue with the user’s current request.";

/// One fiber of the owner-to-root chain the stopping check reads.
#[derive(Clone, Copy, Debug)]
pub struct FiberSnapshot {
    /// The fiber's uid is null: it is disposed.
    pub disposed: bool,
    /// The fiber is unloading.
    pub unloading: bool,
}

/// Whether a plugin must refuse new work: its fiber or an ancestor is disposed
/// or unloading, since a parent's disposal begins before the plugin's own
/// effects run, or the plugin's own drain has begun.
/// `chain` lists fiber snapshots from the owner towards the root, inclusive.
pub fn is_plugin_stopping(chain: &[FiberSnapshot], draining: bool) -> bool {
    for (index, fiber) in chain.iter().enumerate() {
        if fiber.disposed || fiber.unloading {
            return true;
        }
        // The root fiber's parent is itself in the TypeScript original, which
        // ends the walk there.
        if index + 1 == chain.len() {
            return draining;
        }
    }
    draining
}

/// Narrow facade over the Agent/Session services one user action reads.
/// Implementations must reflect live state: each method is consulted more
/// than once during one action, as the TypeScript service re-reads the
/// projection after reconciliation.
pub trait CardAgent: Send + Sync {
    /// Stable id of the agent, used in the coalescing key.
    fn id(&self) -> &str;
    /// The agent is registered and its Session is not a subagent's.
    fn is_live_root(&self) -> bool;
    /// Record a card decision in the Session log (`action-cards/decision`).
    fn append_decision(&self, decision: &ActionCardDecision);
    /// Snapshot of the Session's current card projection state.
    fn card_state(&self) -> ActionCardState;
    /// The Session's sandbox mode is read-only.
    fn sandbox_read_only(&self) -> bool;
    /// The connection holds global Remote access.
    fn allows_global_remote_access(&self) -> bool;
}

/// Host half of one action kind: its fields and its user actions. The kind's
/// skill tells the model how to offer the card. Mirrors `ActionCardKind` in
/// the TypeScript reference with the zod-validated details type erased behind
/// [`ActionCardKind::validate_details`].
#[async_trait]
pub trait ActionCardKind: Send + Sync {
    /// Value of the card's `action` field.
    fn action(&self) -> &str;
    /// Validates `details` before each user action; a card that fails it
    /// offers only `dismiss`.
    fn validate_details(&self, details: &ActionCardFields) -> bool;
    /// One user action besides `dismiss`, with the shared checks it requires,
    /// or none when the verb is not the kind's.
    fn verb(&self, verb: &str) -> Option<ActionCardVerb>;
    /// Recorded phases that still offer the action; dismissal is recorded for
    /// these and for an unstarted card.
    fn open_phases(&self) -> &[String] {
        &[]
    }
    /// Sentences the status notice adds when it reports this kind's decisions.
    fn status_guidance(&self) -> Option<&str> {
        None
    }
    /// Decision data fields the status notice reports; omitted reports every
    /// field.
    fn status_fields(&self) -> Option<&[String]> {
        None
    }
    /// Fields recorded with a dismissal. Called only when the proposal's
    /// details validate.
    fn dismissal(
        &self,
        _proposal: &ActionCardProposal,
        _payload: Option<&ActionCardFields>,
    ) -> Option<ActionCardFields> {
        None
    }
    /// Whether the kind keeps state outside the Session to reconcile.
    fn reconciles(&self) -> bool {
        false
    }
    /// Bring the card's recorded decision up to date with state outside the
    /// Session. Awaited before every user action, including `dismiss`; an
    /// error refuses the action as unavailable.
    async fn reconcile(
        &self,
        _agent: &Arc<dyn CardAgent>,
        _proposal: &ActionCardProposal,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Handle one user action other than `dismiss` after the shared checks
    /// passed. Called only when the proposal's details validate.
    async fn act(
        &self,
        agent: &Arc<dyn CardAgent>,
        proposal: &ActionCardProposal,
        verb: &str,
        payload: Option<&ActionCardFields>,
    ) -> ActionCardResult;
}

/// One entry of the status notice's JSON update list. Field order matches the
/// TypeScript object literal; a missing proposal drops `title` exactly as
/// `JSON.stringify` drops undefined values.
#[derive(serde::Serialize)]
struct StatusUpdate<'a> {
    action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    phase: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<serde_json::Value>,
}

/// The status notice one pre-step prepends for undelivered decisions, or none
/// when no decision is pending. Returns the notice text and the `through` seq
/// the notice source carries.
pub fn status_notice(
    state: &ActionCardState,
    kinds: &HashMap<String, Arc<dyn ActionCardKind>>,
) -> Option<(u64, String)> {
    if state.pending_status.is_empty() {
        return None;
    }
    let through = state.pending_status.values().copied().max()?;
    let receipts: Vec<&ActionCardDecision> = state
        .view
        .decisions
        .iter()
        .filter(|(key, _)| state.pending_status.contains_key(key))
        .map(|(_, decision)| decision)
        .collect();
    let mut guidance: Vec<&str> = Vec::new();
    for receipt in &receipts {
        if let Some(sentence) = kinds
            .get(&receipt.action)
            .and_then(|kind| kind.status_guidance())
            && !guidance.contains(&sentence)
        {
            guidance.push(sentence);
        }
    }
    let updates: Vec<StatusUpdate> = receipts
        .iter()
        .map(|receipt| {
            let kind = kinds.get(&receipt.action);
            let fields = kind.and_then(|kind| kind.status_fields());
            let data = receipt.data.as_ref().map(|data| match fields {
                None => serde_json::to_value(data).unwrap_or(serde_json::Value::Null),
                Some(fields) => {
                    let filtered: OrderedMap<serde_json::Value> = data
                        .iter()
                        .filter(|(key, _)| fields.iter().any(|field| field == key))
                        .map(|(key, value)| (key.to_string(), value.clone()))
                        .collect();
                    serde_json::to_value(filtered).unwrap_or(serde_json::Value::Null)
                }
            });
            StatusUpdate {
                action: &receipt.action,
                title: state
                    .view
                    .proposals
                    .get(&receipt.card_id.0)
                    .map(|proposal| proposal.title.as_str()),
                phase: &receipt.phase,
                data,
            }
        })
        .collect();
    let mut sentences = vec![STATUS_PREAMBLE.to_string()];
    sentences.extend(guidance.iter().map(|sentence| sentence.to_string()));
    sentences.push(STATUS_CLOSING.to_string());
    let text = format!(
        "{}\n{}",
        sentences.join(" "),
        serde_json::to_string(&updates).unwrap_or_else(|_| "[]".to_string())
    );
    Some((through, text))
}

impl FromIterator<(String, serde_json::Value)> for OrderedMap<serde_json::Value> {
    fn from_iter<I: IntoIterator<Item = (String, serde_json::Value)>>(iter: I) -> Self {
        let mut map = OrderedMap::new();
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

fn refused(reason: &str) -> ActionCardResult {
    ActionCardResult::refused(reason)
}

type SharedOperation = Shared<BoxFuture<'static, ActionCardResult>>;

/// Kind registry, user actions and status notices. Behavior mirrors the
/// `ActionCards` service of the TypeScript reference; runtime wiring is the
/// integration layer's.
pub struct ActionCards {
    kinds: Mutex<HashMap<String, Arc<dyn ActionCardKind>>>,
    /// Actions whose kind unregistered. Cordis disposes a plugin's effects
    /// concurrently, so a kind's unload drain can still record the outcome of
    /// its in-flight work after its registration is gone.
    retired: Mutex<HashSet<String>>,
    actions: Mutex<HashMap<String, SharedOperation>>,
    closing: Mutex<bool>,
    /// Stopping check over the plugin's fiber chain; integration supplies the
    /// live read.
    stopping: Box<dyn Fn() -> bool + Send + Sync>,
}

impl ActionCards {
    pub fn new(stopping: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            kinds: Mutex::new(HashMap::new()),
            retired: Mutex::new(HashSet::new()),
            actions: Mutex::new(HashMap::new()),
            closing: Mutex::new(false),
            stopping: Box::new(stopping),
        }
    }

    /// The plugin's drain effect: refuse new work while in-flight actions settle.
    pub fn begin_close(&self) {
        *self.closing.lock().unwrap() = true;
    }

    fn is_stopping(&self) -> bool {
        (self.stopping)() || *self.closing.lock().unwrap()
    }

    /// Registered kinds by action, for the status notice.
    pub fn kinds_snapshot(&self) -> HashMap<String, Arc<dyn ActionCardKind>> {
        self.kinds.lock().unwrap().clone()
    }

    /// Register one action kind for the caller's lifetime. The returned
    /// disposer removes the kind; actions on its cards are then unavailable.
    /// Fails when another kind already registered the same action.
    pub fn register(&self, kind: Arc<dyn ActionCardKind>) -> Result<impl Fn() + '_, String> {
        let action = kind.action().to_string();
        {
            let mut kinds = self.kinds.lock().unwrap();
            if kinds.contains_key(&action) {
                return Err(format!(
                    "action-cards: action \"{action}\" is already registered"
                ));
            }
            kinds.insert(action.clone(), kind);
        }
        Ok(move || {
            self.kinds.lock().unwrap().remove(&action);
            self.retired.lock().unwrap().insert(action.clone());
        })
    }

    /// Record a card decision in the Session log; the next model request
    /// reports it. Fails when no kind ever registered the decision's action
    /// with this service.
    pub fn record(
        &self,
        agent: &Arc<dyn CardAgent>,
        decision: &ActionCardDecision,
    ) -> Result<(), String> {
        let known = self.kinds.lock().unwrap().contains_key(&decision.action)
            || self.retired.lock().unwrap().contains(&decision.action);
        if !known {
            return Err(format!(
                "action-cards: cannot record a decision for unregistered action \"{}\"",
                decision.action
            ));
        }
        agent.append_decision(decision);
        Ok(())
    }

    /// Apply a user action to a logged card. Shared checks run first, then the
    /// kind reconciles the card; `dismiss` is recorded here and every other
    /// verb goes to the card's kind. `dismiss` also works on an unstarted card
    /// whose kind is no longer registered. Concurrent actions on one card
    /// share one operation.
    pub async fn act(
        self: &Arc<Self>,
        agent: Arc<dyn CardAgent>,
        card_id: &str,
        verb: &str,
        payload: Option<ActionCardFields>,
    ) -> ActionCardResult {
        if self.is_stopping() {
            return refused("closing");
        }
        if !agent.is_live_root() {
            return refused("not-live-root");
        }
        let state = agent.card_state();
        let Some(proposal) = state.view.proposals.get(card_id).cloned() else {
            return refused("unknown");
        };
        let kind = self.kinds.lock().unwrap().get(&proposal.action).cloned();
        if verb == DISMISS {
            return self
                .coalesce(&agent, card_id, {
                    let service = Arc::clone(self);
                    let agent = Arc::clone(&agent);
                    move || {
                        async move { service.dismiss(agent, kind, proposal, payload).await }.boxed()
                    }
                })
                .await;
        }
        let policy = kind.as_ref().and_then(|kind| kind.verb(verb));
        let (Some(kind), Some(policy)) = (kind, policy) else {
            return refused("unavailable");
        };
        if policy.global && !agent.allows_global_remote_access() {
            return refused("access-denied");
        }
        self.coalesce(&agent, card_id, {
            let service = Arc::clone(self);
            let agent = Arc::clone(&agent);
            let verb = verb.to_string();
            move || {
                async move {
                    service
                        .perform(agent, kind, proposal, &verb, &policy, payload)
                        .await
                }
                .boxed()
            }
        })
        .await
    }

    /// Share one operation per card until it settles.
    async fn coalesce(
        self: &Arc<Self>,
        agent: &Arc<dyn CardAgent>,
        card_id: &str,
        run: impl FnOnce() -> BoxFuture<'static, ActionCardResult>,
    ) -> ActionCardResult {
        let key = serde_json::to_string(&(agent.id(), card_id))
            .unwrap_or_else(|_| format!("{}:{}", agent.id(), card_id));
        let mut owned = false;
        let operation = {
            let mut actions = self.actions.lock().unwrap();
            match actions.get(&key) {
                Some(existing) => existing.clone(),
                None => {
                    let operation = run().shared();
                    actions.insert(key.clone(), operation.clone());
                    owned = true;
                    operation
                }
            }
        };
        let result = operation.await;
        if owned {
            self.actions.lock().unwrap().remove(&key);
        }
        result
    }

    /// Await the kind's reconciliation. Returns a refusal when reconciliation
    /// failed or the root closed meanwhile; none to continue.
    async fn reconciled(
        &self,
        agent: &Arc<dyn CardAgent>,
        kind: &Arc<dyn ActionCardKind>,
        proposal: &ActionCardProposal,
        verb: &str,
    ) -> Option<ActionCardResult> {
        if kind.reconciles() {
            if let Err(error) = kind.reconcile(agent, proposal).await {
                tracing::warn!(
                    "Cannot reconcile action card {} before {}: {}",
                    proposal.card_id,
                    verb,
                    error
                );
                return Some(refused("unavailable"));
            }
        }
        if agent.is_live_root() {
            None
        } else {
            Some(refused("not-live-root"))
        }
    }

    async fn dismiss(
        &self,
        agent: Arc<dyn CardAgent>,
        kind: Option<Arc<dyn ActionCardKind>>,
        proposal: ActionCardProposal,
        payload: Option<ActionCardFields>,
    ) -> ActionCardResult {
        if let Some(kind) = &kind
            && let Some(refusal) = self.reconciled(&agent, kind, &proposal, DISMISS).await
        {
            return refusal;
        }
        let state = agent.card_state();
        let decision = state.view.decisions.get(&proposal.card_id.0).cloned();
        // Without its kind no recorded phase is known to be open, and the kind
        // may return to act on it.
        if let Some(decision) = &decision {
            let open = kind.as_ref().is_some_and(|kind| {
                kind.open_phases()
                    .iter()
                    .any(|phase| phase == &decision.phase)
            });
            if decision.phase == DISMISSED || !open {
                return ActionCardResult::Settled {
                    decision: decision.clone(),
                };
            }
        }
        let data = kind.as_ref().and_then(|kind| {
            if kind.validate_details(&proposal.details) {
                kind.dismissal(&proposal, payload.as_ref())
            } else {
                // A card whose details do not validate never reaches the kind.
                None
            }
        });
        let dismissed = ActionCardDecision {
            card_id: proposal.card_id,
            action: proposal.action,
            phase: DISMISSED.to_string(),
            data,
        };
        agent.append_decision(&dismissed);
        ActionCardResult::Settled {
            decision: dismissed,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn perform(
        &self,
        agent: Arc<dyn CardAgent>,
        kind: Arc<dyn ActionCardKind>,
        proposal: ActionCardProposal,
        verb: &str,
        policy: &ActionCardVerb,
        payload: Option<ActionCardFields>,
    ) -> ActionCardResult {
        if let Some(refusal) = self.reconciled(&agent, &kind, &proposal, verb).await {
            return refusal;
        }
        let state = agent.card_state();
        if let Some(decision) = state.view.decisions.get(&proposal.card_id.0)
            && decision.phase == DISMISSED
        {
            return ActionCardResult::Settled {
                decision: decision.clone(),
            };
        }
        if policy.writes && agent.sandbox_read_only() {
            return refused("read-only");
        }
        if !kind.validate_details(&proposal.details) {
            return refused("unavailable");
        }
        kind.act(&agent, &proposal, verb, payload.as_ref()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u011a::types::ActionCardView;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn fields(pairs: &[(&str, serde_json::Value)]) -> ActionCardFields {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    fn proposal(card_id: &str) -> ActionCardProposal {
        ActionCardProposal {
            card_id: crate::units::u011a::types::ActionCardId::new(card_id),
            turn: 1,
            action: "test_action".to_string(),
            title: "Counter".to_string(),
            brief: "Keep count visible".to_string(),
            details: fields(&[("value", serde_json::json!("a"))]),
        }
    }

    struct TestAgent {
        live: Mutex<bool>,
        state: Mutex<ActionCardState>,
        read_only: bool,
        global_access: bool,
    }

    impl TestAgent {
        fn new(proposal: ActionCardProposal) -> Arc<Self> {
            let mut view = ActionCardView::default();
            view.proposals.insert(proposal.card_id.0.clone(), proposal);
            Arc::new(Self {
                live: Mutex::new(true),
                state: Mutex::new(ActionCardState {
                    view,
                    ..ActionCardState::init(0, false)
                }),
                read_only: false,
                global_access: true,
            })
        }
    }

    impl CardAgent for TestAgent {
        fn id(&self) -> &str {
            "agent-1"
        }
        fn is_live_root(&self) -> bool {
            *self.live.lock().unwrap()
        }
        fn append_decision(&self, decision: &ActionCardDecision) {
            let mut state = self.state.lock().unwrap();
            let key = decision.card_id.0.clone();
            state.view.decisions.insert(key.clone(), decision.clone());
            state.pending_status.insert(key, 1);
        }
        fn card_state(&self) -> ActionCardState {
            self.state.lock().unwrap().clone()
        }
        fn sandbox_read_only(&self) -> bool {
            self.read_only
        }
        fn allows_global_remote_access(&self) -> bool {
            self.global_access
        }
    }

    struct TestKind {
        verbs: HashMap<String, ActionCardVerb>,
        open_phases: Vec<String>,
        acts: AtomicUsize,
        result: ActionCardResult,
    }

    #[async_trait]
    impl ActionCardKind for TestKind {
        fn action(&self) -> &str {
            "test_action"
        }
        fn validate_details(&self, details: &ActionCardFields) -> bool {
            details.contains_key("value")
        }
        fn verb(&self, verb: &str) -> Option<ActionCardVerb> {
            self.verbs.get(verb).cloned()
        }
        fn open_phases(&self) -> &[String] {
            &self.open_phases
        }
        async fn act(
            &self,
            _agent: &Arc<dyn CardAgent>,
            _proposal: &ActionCardProposal,
            _verb: &str,
            _payload: Option<&ActionCardFields>,
        ) -> ActionCardResult {
            self.acts.fetch_add(1, Ordering::SeqCst);
            self.result.clone()
        }
    }

    fn service() -> Arc<ActionCards> {
        Arc::new(ActionCards::new(|| false))
    }

    #[tokio::test]
    async fn refuses_unknown_card_and_dead_root() {
        let service = service();
        let agent = TestAgent::new(proposal("c1"));
        assert_eq!(
            service.act(agent.clone(), "missing", DISMISS, None).await,
            refused("unknown")
        );
        *agent.live.lock().unwrap() = false;
        assert_eq!(
            service.act(agent.clone(), "c1", DISMISS, None).await,
            refused("not-live-root")
        );
    }

    #[tokio::test]
    async fn refuses_when_closing() {
        let service = service();
        let agent = TestAgent::new(proposal("c1"));
        service.begin_close();
        assert_eq!(
            service.act(agent, "c1", DISMISS, None).await,
            refused("closing")
        );
    }

    #[tokio::test]
    async fn dismiss_records_decision_for_unstarted_card() {
        let service = service();
        let kind = Arc::new(TestKind {
            verbs: HashMap::new(),
            open_phases: vec![],
            acts: AtomicUsize::new(0),
            result: ActionCardResult::Accepted,
        });
        service.register(kind).unwrap();
        let agent = TestAgent::new(proposal("c1"));
        let result = service.act(agent.clone(), "c1", DISMISS, None).await;
        match result {
            ActionCardResult::Settled { decision } => {
                assert_eq!(decision.phase, "dismissed");
                assert_eq!(decision.action, "test_action");
            }
            other => panic!("expected settled, got {other:?}"),
        }
        assert!(agent.card_state().view.decisions.contains_key("c1"));
        // A second dismissal settles with the recorded decision.
        let again = service.act(agent, "c1", DISMISS, None).await;
        assert!(matches!(again, ActionCardResult::Settled { .. }));
    }

    #[tokio::test]
    async fn dismiss_settles_closed_phases_without_recording() {
        let service = service();
        let kind = Arc::new(TestKind {
            verbs: HashMap::new(),
            open_phases: vec!["creating".to_string()],
            acts: AtomicUsize::new(0),
            result: ActionCardResult::Accepted,
        });
        service.register(kind).unwrap();
        let agent = TestAgent::new(proposal("c1"));
        service
            .record(
                &as_dyn(agent.clone()),
                &ActionCardDecision {
                    card_id: crate::units::u011a::types::ActionCardId::new("c1"),
                    action: "test_action".to_string(),
                    phase: "done".to_string(),
                    data: None,
                },
            )
            .unwrap();
        let decisions_before = agent.card_state().view.decisions.len();
        let result = service.act(agent.clone(), "c1", DISMISS, None).await;
        assert!(
            matches!(result, ActionCardResult::Settled { ref decision } if decision.phase == "done")
        );
        assert_eq!(agent.card_state().view.decisions.len(), decisions_before);
        // An open phase is dismissed with a fresh record.
        service
            .record(
                &as_dyn(agent.clone()),
                &ActionCardDecision {
                    card_id: crate::units::u011a::types::ActionCardId::new("c1"),
                    action: "test_action".to_string(),
                    phase: "creating".to_string(),
                    data: None,
                },
            )
            .unwrap();
        let result = service.act(agent, "c1", DISMISS, None).await;
        assert!(
            matches!(result, ActionCardResult::Settled { ref decision } if decision.phase == "dismissed")
        );
    }

    #[tokio::test]
    async fn unknown_verbs_and_unregistered_kinds_are_unavailable() {
        let service = service();
        let agent = TestAgent::new(proposal("c1"));
        assert_eq!(
            service.act(agent.clone(), "c1", "apply", None).await,
            refused("unavailable")
        );
        let kind = Arc::new(TestKind {
            verbs: HashMap::from([("apply".to_string(), ActionCardVerb::default())]),
            open_phases: vec![],
            acts: AtomicUsize::new(0),
            result: ActionCardResult::Accepted,
        });
        service.register(kind).unwrap();
        let result = service.act(agent.clone(), "c1", "apply", None).await;
        assert_eq!(result, ActionCardResult::Accepted);
    }

    #[tokio::test]
    async fn global_and_write_policies_are_enforced() {
        let service = service();
        let kind = Arc::new(TestKind {
            verbs: HashMap::from([
                (
                    "global".to_string(),
                    ActionCardVerb {
                        global: true,
                        writes: false,
                    },
                ),
                (
                    "write".to_string(),
                    ActionCardVerb {
                        global: false,
                        writes: true,
                    },
                ),
            ]),
            open_phases: vec![],
            acts: AtomicUsize::new(0),
            result: ActionCardResult::Accepted,
        });
        service.register(kind).unwrap();
        let proposal = proposal("c1");
        let mut view = ActionCardView::default();
        view.proposals.insert("c1".to_string(), proposal);
        let agent = Arc::new(TestAgent {
            live: Mutex::new(true),
            state: Mutex::new(ActionCardState {
                view,
                ..ActionCardState::init(0, false)
            }),
            read_only: true,
            global_access: false,
        });
        assert_eq!(
            service.act(agent.clone(), "c1", "global", None).await,
            refused("access-denied")
        );
        assert_eq!(
            service.act(agent.clone(), "c1", "write", None).await,
            refused("read-only")
        );
    }

    #[tokio::test]
    async fn record_rejects_never_registered_actions() {
        let service = service();
        let agent = TestAgent::new(proposal("c1"));
        let decision = ActionCardDecision {
            card_id: crate::units::u011a::types::ActionCardId::new("c1"),
            action: "never".to_string(),
            phase: "x".to_string(),
            data: None,
        };
        assert!(service.record(&as_dyn(agent.clone()), &decision).is_err());
        let kind = Arc::new(TestKind {
            verbs: HashMap::new(),
            open_phases: vec![],
            acts: AtomicUsize::new(0),
            result: ActionCardResult::Accepted,
        });
        let dispose = service.register(kind).unwrap();
        assert!(
            service
                .record(
                    &as_dyn(agent.clone()),
                    &ActionCardDecision {
                        card_id: crate::units::u011a::types::ActionCardId::new("c1"),
                        action: "test_action".to_string(),
                        phase: "x".to_string(),
                        data: None,
                    }
                )
                .is_ok()
        );
        // A retired kind can still record its drain outcome.
        dispose();
        assert!(
            service
                .record(
                    &as_dyn(agent.clone()),
                    &ActionCardDecision {
                        card_id: crate::units::u011a::types::ActionCardId::new("c1"),
                        action: "test_action".to_string(),
                        phase: "y".to_string(),
                        data: None,
                    }
                )
                .is_ok()
        );
    }

    #[tokio::test]
    async fn duplicate_registration_fails() {
        let service = service();
        let make = || {
            Arc::new(TestKind {
                verbs: HashMap::new(),
                open_phases: vec![],
                acts: AtomicUsize::new(0),
                result: ActionCardResult::Accepted,
            })
        };
        service.register(make()).unwrap();
        assert!(service.register(make()).is_err());
    }

    fn as_dyn(agent: Arc<TestAgent>) -> Arc<dyn CardAgent> {
        agent
    }

    struct GuidedKind {
        fields: Vec<String>,
    }

    #[async_trait]
    impl ActionCardKind for GuidedKind {
        fn action(&self) -> &str {
            "test_action"
        }
        fn validate_details(&self, _details: &ActionCardFields) -> bool {
            true
        }
        fn verb(&self, _verb: &str) -> Option<ActionCardVerb> {
            None
        }
        fn status_guidance(&self) -> Option<&str> {
            Some("Failed runs can be retried from their card.")
        }
        fn status_fields(&self) -> Option<&[String]> {
            Some(&self.fields)
        }
        async fn act(
            &self,
            _a: &Arc<dyn CardAgent>,
            _p: &ActionCardProposal,
            _v: &str,
            _pl: Option<&ActionCardFields>,
        ) -> ActionCardResult {
            ActionCardResult::Accepted
        }
    }

    #[test]
    fn status_notice_reports_pending_once_with_guidance_and_filtered_data() {
        let mut state = ActionCardState::init(0, false);
        let proposal = proposal("c1");
        state.view.proposals.insert("c1".to_string(), proposal);
        state.view.decisions.insert(
            "c1".to_string(),
            ActionCardDecision {
                card_id: crate::units::u011a::types::ActionCardId::new("c1"),
                action: "test_action".to_string(),
                phase: "failed".to_string(),
                data: Some(fields(&[
                    ("reason", serde_json::json!("timeout")),
                    ("internal", serde_json::json!("x")),
                ])),
            },
        );
        state.view.decisions.insert(
            "orphan".to_string(),
            ActionCardDecision {
                card_id: crate::units::u011a::types::ActionCardId::new("orphan"),
                action: "retired_action".to_string(),
                phase: "done".to_string(),
                data: None,
            },
        );
        state.pending_status.insert("c1".to_string(), 3);
        state.pending_status.insert("orphan".to_string(), 5);

        // No kinds registered: data is reported unfiltered, no guidance.
        let (through, text) = status_notice(&state, &HashMap::new()).unwrap();
        assert_eq!(through, 5);
        assert!(text.starts_with(STATUS_PREAMBLE));
        assert!(text.contains("Continue with the user’s current request.\n"));
        assert!(text.contains("internal"));
        assert!(text.contains("\"title\":\"Counter\""));
        // The orphan has no proposal, so its update drops the title key.
        assert!(text.contains("{\"action\":\"retired_action\",\"phase\":\"done\"}"));

        // With the kind: guidance once and data filtered to status fields.
        let kinds: HashMap<String, Arc<dyn ActionCardKind>> = HashMap::from([(
            "test_action".to_string(),
            Arc::new(GuidedKind {
                fields: vec!["reason".to_string()],
            }) as Arc<dyn ActionCardKind>,
        )]);
        let (_, text) = status_notice(&state, &kinds).unwrap();
        assert!(text.contains("Failed runs can be retried from their card."));
        assert!(text.contains("\"reason\":\"timeout\""));
        assert!(!text.contains("internal"));

        // Nothing pending, no notice.
        let mut acknowledged = state.clone();
        acknowledged.pending_status = OrderedMap::new();
        assert!(status_notice(&acknowledged, &kinds).is_none());
    }

    #[test]
    fn plugin_stopping_walks_owner_chain_to_root() {
        let running = FiberSnapshot {
            disposed: false,
            unloading: false,
        };
        assert!(!is_plugin_stopping(&[running, running], false));
        assert!(is_plugin_stopping(&[running, running], true));
        assert!(is_plugin_stopping(
            &[
                running,
                FiberSnapshot {
                    disposed: true,
                    unloading: false
                }
            ],
            false
        ));
        assert!(is_plugin_stopping(
            &[
                FiberSnapshot {
                    disposed: false,
                    unloading: true
                },
                running
            ],
            false
        ));
    }
}
