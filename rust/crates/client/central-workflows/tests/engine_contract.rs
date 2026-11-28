//! Oracle-dispatch contract tests for the central engine: exclusive claims,
//! fallback routing, key reuse, lifecycle failures, and registry rebuilds.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use dsh_client_central_workflows::{
    CentralConversationEngine, CentralEvent, CentralLocationFacts, CentralMatch,
    CentralMatchResult, CentralNodeContextSnapshot, CentralNodeDefinition, CentralViewNode,
    DefinitionError, DefinitionRegistry, EngineError, MatchRole,
};
use dsh_prelude::serde_json::json;

/// Recording definition with configurable match/target behavior.
struct Probe {
    kind: &'static str,
    target: Option<&'static str>,
    /// Event types this probe matches, with the role and exclusivity.
    table: Vec<(&'static str, MatchRole, bool)>,
    log: Rc<RefCell<Vec<String>>>,
}

impl Probe {
    fn new(
        kind: &'static str,
        target: Option<&'static str>,
        table: Vec<(&'static str, MatchRole, bool)>,
    ) -> (Rc<Self>, Rc<RefCell<Vec<String>>>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let probe = Rc::new(Self {
            kind,
            target,
            table,
            log: log.clone(),
        });
        (probe, log)
    }
}

impl CentralNodeDefinition for Probe {
    fn kind(&self) -> &str {
        self.kind
    }
    fn target(&self) -> Option<&str> {
        self.target
    }
    fn matches(&self, event: &CentralEvent) -> Option<CentralMatchResult> {
        self.table
            .iter()
            .find(|(type_name, _, _)| *type_name == event.type_name)
            .map(|(_, role, exclusive)| CentralMatchResult {
                id: event
                    .data
                    .get("id")
                    .and_then(|id| id.as_str())
                    .unwrap_or("x")
                    .to_owned(),
                role: *role,
                exclusive: *exclusive,
            })
    }
    fn start(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        start_match: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        self.log
            .borrow_mut()
            .push(format!("{}:start@{}", self.kind, start_match.event.seq));
        Ok(Box::new(Vec::<u64>::new()))
    }
    fn update(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        mut state: Box<dyn Any>,
        match_: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError> {
        self.log
            .borrow_mut()
            .push(format!("{}:update@{}", self.kind, match_.event.seq));
        if let Some(events) = state.downcast_mut::<Vec<u64>>() {
            events.push(match_.event.seq);
        }
        Ok(state)
    }
    fn build_view_node(
        &self,
        _context: &CentralNodeContextSnapshot<'_>,
        _state: &dyn Any,
        _facts: &dyn CentralLocationFacts,
    ) -> Option<CentralViewNode> {
        None
    }
}

fn ev(type_name: &str, seq: u64) -> CentralEvent {
    CentralEvent::durable(type_name, seq, seq as i64, json!({ "id": "x" }))
}

#[test]
fn exclusive_claim_blocks_non_exclusive_same_target_definitions() {
    let registry = DefinitionRegistry::new();
    let (claimant, claimant_log) = Probe::new(
        "claimant",
        Some("chat"),
        vec![("probe/event", MatchRole::Start, true)],
    );
    let (plain, plain_log) = Probe::new(
        "plain",
        Some("chat"),
        vec![("probe/event", MatchRole::Start, false)],
    );
    registry
        .register(claimant as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    registry
        .register(plain as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    engine.replace_window(vec![ev("probe/event", 1)]).unwrap();
    assert_eq!(claimant_log.borrow().as_slice(), ["claimant:start@1"]);
    // The claimed target blocks the non-exclusive same-target definition.
    assert!(plain_log.borrow().is_empty());
}

#[test]
fn exclusive_claim_does_not_block_other_targets() {
    let registry = DefinitionRegistry::new();
    let (claimant, _) = Probe::new(
        "claimant",
        Some("chat"),
        vec![("probe/event", MatchRole::Start, true)],
    );
    let (other, other_log) = Probe::new(
        "other",
        Some("trajectory"),
        vec![("probe/event", MatchRole::Start, false)],
    );
    let (stateless, stateless_log) = Probe::new(
        "stateless",
        None,
        vec![("probe/event", MatchRole::Start, false)],
    );
    registry
        .register(claimant as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    registry
        .register(other as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    registry
        .register(stateless as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    engine.replace_window(vec![ev("probe/event", 1)]).unwrap();
    // Oracle: definitions of other targets and target-less definitions still
    // receive a claimed event.
    assert_eq!(other_log.borrow().as_slice(), ["other:start@1"]);
    assert_eq!(stateless_log.borrow().as_slice(), ["stateless:start@1"]);
}

#[test]
fn double_claim_fails_with_oracle_message() {
    let registry = DefinitionRegistry::new();
    let (first, _) = Probe::new(
        "first",
        Some("chat"),
        vec![("probe/event", MatchRole::Start, true)],
    );
    let (second, _) = Probe::new(
        "second",
        Some("chat"),
        vec![("probe/event", MatchRole::Start, true)],
    );
    registry
        .register(first as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    registry
        .register(second as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    let error = engine
        .replace_window(vec![ev("probe/event", 7)])
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "conversation Definitions \"first\" and \"second\" both claim probe/event at seq 7 on target \"chat\""
    );
}

#[test]
fn targetless_claim_fails_with_oracle_message() {
    let registry = DefinitionRegistry::new();
    let (probe, _) = Probe::new("rogue", None, vec![("probe/event", MatchRole::Start, true)]);
    registry
        .register(probe as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    let error = engine
        .replace_window(vec![ev("probe/event", 3)])
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "conversation Definition \"rogue\" claims probe/event at seq 3 without a target"
    );
}

#[test]
fn fallback_runs_only_when_no_target_matched() {
    let registry = DefinitionRegistry::new();
    let (ordinary, _) = Probe::new(
        "ordinary",
        Some("chat"),
        vec![("probe/owned", MatchRole::Start, false)],
    );
    let (fallback, fallback_log) = Probe::new(
        "fallback",
        Some("chat"),
        vec![
            ("probe/owned", MatchRole::Update, false),
            ("probe/foreign", MatchRole::Start, false),
        ],
    );
    registry
        .register(ordinary as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    registry
        .register_fallback(fallback as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    engine
        .replace_window(vec![ev("probe/owned", 1), ev("probe/foreign", 2)])
        .unwrap();
    // The fallback sees only the event no chat-target definition matched.
    assert_eq!(fallback_log.borrow().as_slice(), ["fallback:start@2"]);
}

#[test]
fn start_after_updates_fails_with_oracle_message() {
    let registry = DefinitionRegistry::new();
    let (probe, _) = Probe::new(
        "probe",
        Some("chat"),
        vec![
            ("probe/update", MatchRole::Update, false),
            ("probe/start", MatchRole::Start, false),
        ],
    );
    registry
        .register(probe as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    let error = engine
        .replace_window(vec![ev("probe/update", 1), ev("probe/start", 2)])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("received an update before its start Match"),
        "unexpected error: {error}"
    );
}

#[test]
fn updates_before_start_are_collected_without_state() {
    let registry = DefinitionRegistry::new();
    let (probe, log) = Probe::new(
        "probe",
        Some("chat"),
        vec![("probe/update", MatchRole::Update, false)],
    );
    registry
        .register(probe as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    engine.replace_window(vec![ev("probe/update", 1)]).unwrap();
    // No start ever arrives: matches are collected but neither start nor
    // update evaluates, exactly as the oracle leaves the Context unstarted.
    assert!(log.borrow().is_empty());
    assert_eq!(engine.context_count(), 1);
}

#[test]
fn registry_change_rebuilds_the_window() {
    let registry = DefinitionRegistry::new();
    let (probe, log) = Probe::new(
        "probe",
        Some("chat"),
        vec![("probe/start", MatchRole::Start, false)],
    );
    let mut registration = registry
        .register(probe as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry.clone());
    engine.replace_window(vec![ev("probe/start", 1)]).unwrap();
    assert_eq!(engine.context_count(), 1);
    registration.dispose();
    assert!(engine.rebuild_if_registry_changed().unwrap());
    assert_eq!(engine.context_count(), 0);
    // No change means no rebuild.
    assert!(!engine.rebuild_if_registry_changed().unwrap());
    let _ = log;
}

#[test]
fn restarted_business_id_reuses_the_latest_context() {
    let registry = DefinitionRegistry::new();
    let (probe, log) = Probe::new(
        "probe",
        Some("chat"),
        vec![
            ("probe/start", MatchRole::Start, false),
            ("probe/update", MatchRole::Update, false),
        ],
    );
    registry
        .register(probe as Rc<dyn CentralNodeDefinition>)
        .unwrap();
    let mut engine = CentralConversationEngine::new(registry);
    engine
        .replace_window(vec![
            ev("probe/start", 1),
            ev("probe/update", 2),
            // A second start of the same id continues the latest Context of
            // the kind rather than forking identity (oracle key reuse).
            ev("probe/start", 3),
        ])
        .unwrap();
    assert_eq!(engine.context_count(), 1);
    // Oracle acceptMatch: a later start-role match of an already-started
    // Context is applied through `update` ("Apply a later Match, including
    // another event marked start"), and identity stays with the one Context
    // keyed by kind+id.
    assert_eq!(
        log.borrow().as_slice(),
        ["probe:start@1", "probe:update@2", "probe:update@3"]
    );
}
