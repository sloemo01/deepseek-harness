//! Definition-driven incremental Conversation engine, ported from the
//! TypeScript `ConversationNodeAssembler` event-dispatch layer.
//!
//! Scope boundary: the oracle assembler additionally owns view builders,
//! grouping, publication cadences, transient settlement, window prepending,
//! and Location-data publication. Those are conversation-engine lanes. This
//! engine implements the complete event-definition layer the central
//! workflow/subagent surfaces consume, with oracle-exact dispatch semantics:
//!
//! - registration-order matching with type-erased Definition state,
//! - exclusive claims resolved before any acceptance, independent of
//!   registration order, including the double-claim and targetless-claim
//!   failures,
//! - the fallback running only when no Definition of its target matched,
//! - context identity through `conversationContextKey` with the latest-key
//!   reuse rule,
//! - append-order validation failures (`non-appended Match`, update before
//!   start),
//! - start replay semantics: `start` evaluates first, then every later
//!   match applies through `update` in ascending event order.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use crate::definition::{
    CentralLocationFacts, CentralMatch, CentralNodeContextSnapshot, CentralNodeDefinition,
    CentralViewNode, DefinitionError, MatchRole, conversation_context_key,
};
use crate::event::CentralEvent;
use crate::location::{CentralLocation, EndReasonKind, LocationIndex};
use crate::registry::DefinitionRegistry;

struct InternalContext {
    key: String,
    kind: String,
    id: String,
    definition: Rc<dyn CentralNodeDefinition>,
    start_seq: Option<u64>,
    start: Option<CentralMatch>,
    matches: Vec<CentralMatch>,
    state: Option<Box<dyn Any>>,
    /// Insertion order for kinds with several contexts; oracle orders final
    /// nodes by start seq, and unstarted contexts never materialize.
    insertion: u64,
}

impl InternalContext {
    fn snapshot(&self) -> CentralNodeContextSnapshot<'_> {
        CentralNodeContextSnapshot {
            key: &self.key,
            kind: &self.kind,
            id: &self.id,
            start: self.start.as_ref(),
            matches: &self.matches,
        }
    }
}

/// Engine dispatch or lifecycle failure. Messages mirror the oracle errors
/// verbatim so behavior-diff tooling can compare failure surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    /// Two Definitions claimed one event on one target.
    DoubleClaim(String),
    /// A Definition without a target claimed an event.
    ClaimWithoutTarget(String),
    /// A Context received matches out of append order.
    NonAppendedMatch(String),
    /// A Context received an update before its start match.
    UpdateBeforeStart(String),
    /// A Definition lifecycle function failed.
    Definition(DefinitionError),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DoubleClaim(message)
            | Self::ClaimWithoutTarget(message)
            | Self::NonAppendedMatch(message)
            | Self::UpdateBeforeStart(message) => f.write_str(message),
            Self::Definition(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Live location-fact access implemented over the engine's location index.
pub struct EngineLocationFacts<'a> {
    index: &'a LocationIndex,
}

impl CentralLocationFacts for EngineLocationFacts<'_> {
    fn turn_end_reason(&self, turn: u64) -> Option<EndReasonKind> {
        self.index
            .turn_facts(turn)
            .and_then(|facts| facts.end_reason_kind)
    }

    fn turn_loaded(&self, turn: u64) -> bool {
        self.index.turn_facts(turn).is_some()
    }
}

/// Session-owned incremental engine assembling business Contexts from a
/// contiguous event window.
pub struct CentralConversationEngine {
    registry: DefinitionRegistry,
    contexts: HashMap<String, InternalContext>,
    /// kind → context keys in creation order, for the latest-key reuse rule.
    keys_by_kind: HashMap<String, Vec<String>>,
    inputs: HashMap<u64, CentralEvent>,
    locations: LocationIndex,
    insertion_counter: u64,
    /// Registry revision the folded window was built against. A change means
    /// the oracle rebuilds the complete window; callers use
    /// [`Self::rebuild_if_registry_changed`].
    registry_revision: u64,
}

impl CentralConversationEngine {
    /// Engine dispatching through one shared registry.
    pub fn new(registry: DefinitionRegistry) -> Self {
        let revision = registry.revision();
        Self {
            registry,
            contexts: HashMap::new(),
            keys_by_kind: HashMap::new(),
            inputs: HashMap::new(),
            locations: LocationIndex::default(),
            insertion_counter: 0,
            registry_revision: revision,
        }
    }

    /// Location-fact access over the current window.
    pub fn location_facts(&self) -> EngineLocationFacts<'_> {
        EngineLocationFacts {
            index: &self.locations,
        }
    }

    /// Resolved location of one event, exposed for surface wiring.
    pub fn location_of(&self, seq: u64) -> CentralLocation {
        self.locations.location_of(seq)
    }

    /// Replace the complete loaded window, mirroring `replaceWindow` for the
    /// initial load and resync paths.
    ///
    /// # Errors
    /// The first dispatch or lifecycle failure, exactly as the oracle's
    /// complete-replacement path propagates it.
    pub fn replace_window(
        &mut self,
        events: impl IntoIterator<Item = CentralEvent>,
    ) -> Result<(), EngineError> {
        self.contexts.clear();
        self.keys_by_kind.clear();
        self.inputs.clear();
        self.locations = LocationIndex::default();
        self.insertion_counter = 0;
        self.registry_revision = self.registry.revision();
        let mut sorted: Vec<CentralEvent> = events.into_iter().collect();
        sorted.sort_by_key(|event| event.seq);
        for event in sorted {
            self.locations.apply(&event);
            self.inputs.insert(event.seq, event.clone());
            self.dispatch(&event)?;
        }
        Ok(())
    }

    /// Add one contiguous live tail event.
    ///
    /// # Errors
    /// Dispatch or lifecycle failures propagate as in the oracle; the caller
    /// owns rebuilding the window when a Definition rejects incremental
    /// updates.
    pub fn append(&mut self, event: CentralEvent) -> Result<bool, EngineError> {
        if self.inputs.contains_key(&event.seq) {
            return Ok(false);
        }
        self.locations.apply(&event);
        self.inputs.insert(event.seq, event.clone());
        self.dispatch(&event)?;
        Ok(true)
    }

    /// Rebuild the complete window when plugin registrations changed, as the
    /// oracle's `rebuildRegistry` does. Returns whether a rebuild ran.
    ///
    /// # Errors
    /// Propagates the replacement-path failure.
    pub fn rebuild_if_registry_changed(&mut self) -> Result<bool, EngineError> {
        if self.registry.revision() == self.registry_revision {
            return Ok(false);
        }
        let mut events: Vec<CentralEvent> = self.inputs.values().cloned().collect();
        events.sort_by_key(|event| event.seq);
        self.replace_window(events)?;
        Ok(true)
    }

    fn create_context(
        &mut self,
        definition: &Rc<dyn CentralNodeDefinition>,
        id: &str,
        key: String,
    ) {
        self.insertion_counter += 1;
        let context = InternalContext {
            key: key.clone(),
            kind: definition.kind().to_owned(),
            id: id.to_owned(),
            definition: definition.clone(),
            start_seq: None,
            start: None,
            matches: Vec::new(),
            state: None,
            insertion: self.insertion_counter,
        };
        self.contexts.insert(key.clone(), context);
        self.keys_by_kind
            .entry(definition.kind().to_owned())
            .or_default()
            .push(key);
    }

    /// One accepted match, ported from the oracle `acceptMatch`.
    fn accept(
        &mut self,
        definition: &Rc<dyn CentralNodeDefinition>,
        result_id: &str,
        match_: CentralMatch,
    ) -> Result<(), EngineError> {
        // Latest-key reuse: re-starting the same business id continues the
        // most recent Context of this kind instead of forking identity.
        let key = match self
            .keys_by_kind
            .get(definition.kind())
            .and_then(|keys| keys.last())
        {
            Some(latest_key)
                if self
                    .contexts
                    .get(latest_key)
                    .is_some_and(|latest| latest.id == result_id) =>
            {
                latest_key.clone()
            }
            _ => conversation_context_key(definition.kind(), result_id),
        };
        if !self.contexts.contains_key(&key) {
            self.create_context(definition, result_id, key.clone());
        }
        let seq = match_.event.seq;
        let role = match_.role;
        let context = self
            .contexts
            .get_mut(&key)
            .unwrap_or_else(|| unreachable!("context created above"));
        let starting = role == MatchRole::Start && context.start.is_none();
        if let Some(previous) = context.matches.last()
            && previous.event.seq >= seq
        {
            return Err(EngineError::NonAppendedMatch(format!(
                "conversation Context {key} received non-appended Match {seq}"
            )));
        }
        if starting && !context.matches.is_empty() {
            return Err(EngineError::UpdateBeforeStart(format!(
                "conversation Context {key} received an update before its start Match"
            )));
        }
        context.matches.push(match_);
        if starting {
            context.start_seq = Some(seq);
            context.start = context.matches.first().cloned();
        }

        if starting {
            self.replay_context(&key)?;
        } else if context.state.is_some() {
            let state = context
                .state
                .take()
                .unwrap_or_else(|| unreachable!("checked"));
            let snapshot = context.snapshot();
            let definition = context.definition.clone();
            let applied = definition
                .update(
                    &snapshot,
                    state,
                    context
                        .matches
                        .last()
                        .unwrap_or_else(|| unreachable!("pushed")),
                )
                .map_err(EngineError::Definition)?;
            let context = self
                .contexts
                .get_mut(&key)
                .unwrap_or_else(|| unreachable!("context alive"));
            context.state = Some(applied);
        }
        Ok(())
    }

    /// Oracle `replayContext`: evaluate `start` against the earliest start
    /// match, then apply every later match in ascending order.
    fn replay_context(&mut self, key: &str) -> Result<(), EngineError> {
        let context = self
            .contexts
            .get_mut(key)
            .unwrap_or_else(|| unreachable!("caller checked"));
        let Some(start) = context.start.clone() else {
            context.state = None;
            return Ok(());
        };
        if context
            .matches
            .first()
            .is_some_and(|first| first.event.seq != start.event.seq)
        {
            return Err(EngineError::UpdateBeforeStart(format!(
                "conversation Context {key} received an update before its start Match"
            )));
        }
        context.state = None;
        let definition = context.definition.clone();
        let snapshot = context.snapshot();
        let mut state = definition
            .start(&snapshot, &start)
            .map_err(EngineError::Definition)?;
        let matches = context.matches.clone();
        for match_ in matches.iter().skip(1) {
            let context = self
                .contexts
                .get(key)
                .unwrap_or_else(|| unreachable!("context alive"));
            let snapshot = CentralNodeContextSnapshot {
                key: &context.key,
                kind: &context.kind,
                id: &context.id,
                start: context.start.as_ref(),
                matches: &context.matches,
            };
            state = definition
                .update(&snapshot, state, match_)
                .map_err(EngineError::Definition)?;
        }
        let context = self
            .contexts
            .get_mut(key)
            .unwrap_or_else(|| unreachable!("context alive"));
        context.state = Some(state);
        Ok(())
    }

    /// Oracle `dispatchInput`: route one event to every matching Definition
    /// in registration order, honoring exclusive claims and the fallback.
    fn dispatch(&mut self, event: &CentralEvent) -> Result<(), EngineError> {
        let entries = self.registry.entries();
        let mut matched: Vec<(
            Rc<dyn CentralNodeDefinition>,
            crate::definition::CentralMatchResult,
        )> = Vec::new();
        for definition in &entries {
            if let Some(result) = definition.matches(event) {
                matched.push((definition.clone(), result));
            }
        }

        // Claims resolve before any acceptance, so the outcome does not
        // depend on registration order.
        let mut claims: HashMap<String, String> = HashMap::new();
        for (definition, result) in &matched {
            if !result.exclusive {
                continue;
            }
            let Some(target) = definition.target() else {
                return Err(EngineError::ClaimWithoutTarget(format!(
                    "conversation Definition \"{}\" claims {} at seq {} without a target",
                    definition.kind(),
                    event.type_name,
                    event.seq
                )));
            };
            if let Some(claimant) = claims.get(target) {
                return Err(EngineError::DoubleClaim(format!(
                    "conversation Definitions \"{claimant}\" and \"{}\" both claim {} at seq {} on target \"{target}\"",
                    definition.kind(),
                    event.type_name,
                    event.seq
                )));
            }
            claims.insert(target.to_owned(), definition.kind().to_owned());
        }

        let mut matched_targets: Vec<String> = Vec::new();
        for (definition, result) in &matched {
            let target = definition.target();
            if let Some(target) = target
                && !result.exclusive
                && claims.contains_key(target)
            {
                continue;
            }
            if let Some(target) = target
                && !matched_targets.iter().any(|existing| existing == target)
            {
                matched_targets.push(target.to_owned());
            }
            let location = self.locations.location_of(event.seq);
            let match_ = CentralMatch {
                event: event.clone(),
                role: result.role,
                location,
            };
            self.accept(definition, &result.id.clone(), match_)?;
        }

        if let Some(fallback) = self.registry.fallback()
            && let Some(target) = fallback.target()
            && !matched_targets.iter().any(|existing| existing == target)
            && let Some(result) = fallback.matches(event)
        {
            let location = self.locations.location_of(event.seq);
            let match_ = CentralMatch {
                event: event.clone(),
                role: result.role,
                location,
            };
            self.accept(&fallback, &result.id, match_)?;
        }
        Ok(())
    }

    /// Materialize the current view nodes of one target in oracle render
    /// order (ascending start seq). Contexts without a start, without state,
    /// or materializing to `None` are absent, matching `buildViewNode`
    /// returning null.
    pub fn view_nodes(&self, target: &str) -> Vec<CentralViewNode> {
        let facts = self.location_facts();
        let mut started: Vec<&InternalContext> = self
            .contexts
            .values()
            .filter(|context| {
                context.start.is_some()
                    && context.state.is_some()
                    && context.definition.target() == Some(target)
            })
            .collect();
        started.sort_by_key(|context| context.start_seq.unwrap_or(u64::MAX));
        let mut nodes = Vec::new();
        for context in started {
            let snapshot = context.snapshot();
            let state = context
                .state
                .as_ref()
                .unwrap_or_else(|| unreachable!("filtered above"));
            if let Some(mut node) =
                context
                    .definition
                    .build_view_node(&snapshot, state.as_ref(), &facts)
            {
                node.target = target.to_owned();
                nodes.push(node);
            }
        }
        nodes
    }

    /// Typed read access to one assembled Context's state, keyed by
    /// Definition kind and Definition-local id. State-only Definitions
    /// (deliverables, schedule-created) publish their turn data through this
    /// seam until the conversation-engine lane owns the Location-data store
    /// materialization.
    pub fn context_state<T: 'static>(&self, kind: &str, id: &str) -> Option<&T> {
        let key = conversation_context_key(kind, id);
        self.contexts
            .get(&key)
            .and_then(|context| context.state.as_ref())
            .and_then(|state| state.downcast_ref::<T>())
    }

    /// Number of currently assembled Contexts, for wiring diagnostics.
    pub fn context_count(&self) -> usize {
        self.contexts.len()
    }

    /// Insertion-order diagnostic for tests.
    #[doc(hidden)]
    pub fn context_insertion(&self, key: &str) -> Option<u64> {
        self.contexts.get(key).map(|context| context.insertion)
    }
}
