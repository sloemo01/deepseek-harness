//! Conversation Node Definition contract, ported from the TypeScript
//! `ui-conversation` contract surface to object-safe Rust traits.
//!
//! TypeScript carries `State = unknown` through the engine and hands each
//! Definition its own typed state back. Rust makes the type erasure explicit:
//! states travel as `Box<dyn Any>` and each Definition downcasts to its own
//! concrete state type. A mismatched downcast is an engine bug, so it fails
//! loud rather than silently dropping state.

use std::any::Any;
use std::rc::Rc;

use crate::event::CentralEvent;
use crate::location::CentralLocation;

/// Lifecycle role extracted by one Definition match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchRole {
    /// This event may initialize its Context when no earlier start is present.
    Start,
    /// This event updates an existing Context.
    Update,
}

/// Definition-local identity result, mirroring `ConversationMatchResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CentralMatchResult {
    /// Stable business identity inside the Definition kind.
    pub id: String,
    /// Lifecycle role of this event for the Context.
    pub role: MatchRole,
    /// Claim this event on the Definition's target. See the oracle contract:
    /// no other Definition of the same target receives it, and the target's
    /// unmatched-event fallback does not run.
    pub exclusive: bool,
}

/// One event accepted by a Definition, with its lifecycle role and the
/// resolved Location at dispatch time.
#[derive(Clone, Debug)]
pub struct CentralMatch {
    /// The accepted event.
    pub event: CentralEvent,
    /// Lifecycle role assigned by the Definition's match.
    pub role: MatchRole,
    /// Engine-owned placement of the event in the Session hierarchy.
    pub location: CentralLocation,
}

/// Read-only immutable snapshot of one assembled Context handed to the
/// Definition lifecycle functions.
pub struct CentralNodeContextSnapshot<'a> {
    /// Engine-assigned Context key (`conversationContextKey` shape).
    pub key: &'a str,
    /// Definition kind.
    pub kind: &'a str,
    /// Definition-local identity.
    pub id: &'a str,
    /// The start match, when the Context has been started.
    pub start: Option<&'a CentralMatch>,
    /// Every accepted match in ascending event order.
    pub matches: &'a [CentralMatch],
}

/// Read access to Turn lifecycle facts at view-build time. The engine
/// implements this over its location index so projections that depend on how
/// the owning Turn ended (workflow abandonment) re-evaluate correctly as
/// boundary events arrive.
pub trait CentralLocationFacts {
    /// Classify the turn location of one matched start location exactly as
    /// the workflow-run unit's `WorkflowTurnLocation` union requires.
    fn turn_end_reason(&self, turn: u64) -> Option<crate::location::EndReasonKind>;

    /// Whether the Turn is present in the loaded timeline at all.
    fn turn_loaded(&self, turn: u64) -> bool;
}

/// Final keyed view node materialized for one target. `data` carries the
/// type-erased keyed payload; central wiring knows the concrete type per
/// `kind` and downcasts at the panel boundary.
#[derive(Clone)]
pub struct CentralViewNode {
    /// Context key, stable for the Context lifetime.
    pub key: String,
    /// Definition kind, for example `workflow-run`.
    pub kind: String,
    /// Definition-local identity.
    pub id: String,
    /// Sole view target owning this node, for example `chat`.
    pub target: String,
    /// Sequence number of the start event anchoring render order.
    pub anchor_seq: u64,
    /// Start location, resolved at start dispatch time.
    pub location: CentralLocation,
    /// Oracle visibility discriminator; central surfaces emit `visible` nodes
    /// only, and hidden nodes are simply absent.
    pub visibility: &'static str,
    /// Type-erased keyed Chat payload.
    pub data: Rc<dyn Any>,
}

impl std::fmt::Debug for CentralViewNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CentralViewNode")
            .field("key", &self.key)
            .field("kind", &self.kind)
            .field("id", &self.id)
            .field("target", &self.target)
            .field("anchor_seq", &self.anchor_seq)
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

/// Coded definition lifecycle failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefinitionError {
    /// `start` or `update` declined the state transition; the engine rebuilds
    /// or propagates exactly as the oracle does.
    Lifecycle(String),
    /// A state downcast failed, which means the engine handed a Definition
    /// foreign state.
    StateTypeMismatch(String),
}

impl std::fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lifecycle(message) | Self::StateTypeMismatch(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for DefinitionError {}

/// One independently registered business event-to-node state machine.
///
/// Object-safe counterpart of `ConversationNodeDefinition`. The publication
/// cadence, Location-data publication, grouping, and the `previous` reader
/// are conversation-engine lanes outside the central workflow wiring; the
/// oracle surfaces wired here do not consume them.
pub trait CentralNodeDefinition {
    /// Definition kind, unique inside the registry.
    fn kind(&self) -> &str;

    /// Sole view target owned by this Definition. Definitions without a
    /// target never materialize view nodes but may not claim events
    /// exclusively.
    fn target(&self) -> Option<&str>;

    /// Extract this Definition's stable business identity from one event.
    fn matches(&self, event: &CentralEvent) -> Option<CentralMatchResult>;

    /// Create State from the earliest currently loaded start match.
    fn start(
        &self,
        context: &CentralNodeContextSnapshot<'_>,
        start_match: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError>;

    /// Apply a later match, including another event marked start.
    fn update(
        &self,
        context: &CentralNodeContextSnapshot<'_>,
        state: Box<dyn Any>,
        match_: &CentralMatch,
    ) -> Result<Box<dyn Any>, DefinitionError>;

    /// Materialize the final node for this Definition's declared view target,
    /// or `None` when the Context is not currently visible. The location
    /// facts are live at build time, so Turn-end dependent projections
    /// re-evaluate as boundaries arrive.
    fn build_view_node(
        &self,
        context: &CentralNodeContextSnapshot<'_>,
        state: &dyn Any,
        facts: &dyn CentralLocationFacts,
    ) -> Option<CentralViewNode>;
}

/// Oracle `conversationContextKey`: length-prefixed kind followed by the id,
/// collision-free across kind boundaries.
pub fn conversation_context_key(kind: &str, id: &str) -> String {
    format!("{}:{kind}{id}", kind.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_keys_are_collision_free() {
        // "ab" + "c" and "a" + "bc" must differ, as in the oracle.
        assert_ne!(
            conversation_context_key("ab", "c"),
            conversation_context_key("a", "bc")
        );
        assert_eq!(
            conversation_context_key("workflow-run", "7"),
            "12:workflow-run7"
        );
    }
}
