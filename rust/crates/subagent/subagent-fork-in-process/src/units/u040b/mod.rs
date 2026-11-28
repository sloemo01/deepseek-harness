//! Rust port of `packages/subagent/subagent-fork-in-process` (unit `u040b`).
//!
//! The in-process fork backend seeds each child with the balanced,
//! completed-turn prefix of its parent's Session log. The shared Agent,
//! Context, and subagent-registry implementations are cross-lane migration
//! surfaces, so this unit implements the provider's complete decision logic
//! behind narrow snapshot/registration facades while preserving the exact
//! externally visible provider contract.

use dsh_prelude::serde::{Deserialize, Deserializer, Serialize};
use dsh_prelude::serde_json::Value;

/// One immutable record in the Session log wire format.
///
/// This is the narrow event representation needed by the fork seed. The
/// cross-lane session crate owns validation and replay; copies made here must
/// preserve the exact durable field names and optional-field omission rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    crate = "dsh_prelude::serde"
)]
pub struct SessionEvent {
    /// Event discriminator (`type` on the wire).
    #[serde(rename = "type")]
    pub kind: String,
    /// Contiguous sequence number. In a live append-only log it equals the
    /// event's array index.
    pub seq: u64,
    /// Millisecond timestamp.
    pub time: i64,
    /// Unit-owned event payload.
    pub data: Value,
    /// Optional v4 informational-event marker.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub ignorable: Option<bool>,
    /// Optional surface operation for surface-carrying events.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub surface_op: Option<Value>,
    /// Optional source event sequence metadata.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_event_seqs: Option<Value>,
}

/// Deserialize optional durable fields with TypeScript optional-property
/// semantics: omission is accepted, but an explicit JSON null is not the same
/// as an absent property.
fn present<'de, D, T>(input: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(input).map(Some)
}

/// Namespace-plugin name exported by the TypeScript module.
pub const NAME: &str = "subagent-fork-in-process";

/// Cordis injection list exported by the TypeScript module. `tools` is
/// deliberately absent, matching the source backend.
pub const INJECT: [&str; 1] = ["subagents"];

/// Default provider registration name.
pub const DEFAULT_PROVIDER_NAME: &str = "fork";

fn default_provider_name() -> String {
    DEFAULT_PROVIDER_NAME.to_string()
}

/// Validated plugin configuration.
///
/// In the TypeScript schema `providerName` is a string defaulting to `fork`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct Config {
    /// Provider name on the subagent registry.
    #[serde(default = "default_provider_name")]
    pub provider_name: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: default_provider_name(),
        }
    }
}

/// Start-time capabilities advertised by the provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct SubagentCapabilities {
    /// The child accepts agent options merged over the parent route.
    pub agent_options: bool,
    /// The child cannot replace its parent's preset composition.
    pub agent_preset: bool,
    /// Structured output is supported by the shared in-process runtime.
    pub output_schema: bool,
    /// Delegation depth limits are enforced by the shared in-process runtime.
    pub depth_limit: bool,
}

/// Exact capability object of the fork backend.
pub const FORK_CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
    agent_options: true,
    agent_preset: false,
    output_schema: true,
    depth_limit: true,
};

/// The continuable-creation fields contributed by this provider.
///
/// An empty fork prefix is represented by omitting `seed`, not by publishing
/// an empty seed array; this makes a child created before the parent's first
/// completed turn start fresh.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContinuableCreateSpec {
    /// Captured parent events, contiguous from sequence zero and ending at
    /// the parent's last completed `turn/end`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<Vec<SessionEvent>>,
}

/// Narrow facade for the one Agent operation this backend needs.
///
/// The cross-lane Agent type owns the real session; implementing this trait
/// for it is the integration hook. The clone returned by the snapshot keeps
/// the seed immutable and independent of later parent turns.
pub trait SessionEventSnapshot {
    /// Return the live session events in append order.
    fn snapshot_events(&self) -> Vec<SessionEvent>;
}

/// The fork provider. A forked child inherits its parent's completed-turn
/// context, captured once when the child creation is prepared.
#[derive(Clone, Debug)]
pub struct ForkInProcessProvider {
    /// Name under which the provider is registered.
    pub name: String,
    /// Start-time capabilities advertised to the shared subagent runtime.
    pub capabilities: SubagentCapabilities,
    /// Fork children are seeded with parent context.
    pub inherits_parent_context: bool,
}

impl ForkInProcessProvider {
    /// Construct the provider under `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            capabilities: FORK_CAPABILITIES,
            inherits_parent_context: true,
        }
    }

    /// Capture the creation-time fork seed.
    ///
    /// The TypeScript method returns an already-resolved promise. This async
    /// method performs no suspension or asynchronous I/O, but preserves that
    /// awaitable public shape; its only operation is the immutable prefix
    /// capture, so later parent events are never re-read or appended to the
    /// child's durable seed.
    pub async fn prepare_continuable<P>(&self, parent: &P) -> ContinuableCreateSpec
    where
        P: SessionEventSnapshot + ?Sized,
    {
        let seed = completed_turn_prefix(parent);
        if seed.is_empty() {
            ContinuableCreateSpec::default()
        } else {
            ContinuableCreateSpec { seed: Some(seed) }
        }
    }
}

/// Extract the balanced completed-turn prefix from an event snapshot.
///
/// The append contract makes sequence numbers equal array indexes. The source
/// therefore slices through `lastEnd.seq + 1`; `take` preserves JavaScript
/// `slice`'s truncation behavior if a malformed in-memory snapshot is longer
/// than the advertised end.
pub fn completed_turn_prefix_from_events(events: &[SessionEvent]) -> Vec<SessionEvent> {
    let Some(last_end) = events.iter().rev().find(|event| event.kind == "turn/end") else {
        return Vec::new();
    };
    let end = usize::try_from(last_end.seq.saturating_add(1)).unwrap_or(usize::MAX);
    events.iter().take(end).cloned().collect()
}

/// The balanced completed-turn prefix of a parent Agent's live log.
///
/// Events after the last `turn/end` belong to an unbalanced in-flight turn
/// and are excluded. Before the first completed turn the result is empty.
pub fn completed_turn_prefix<P>(parent: &P) -> Vec<SessionEvent>
where
    P: SessionEventSnapshot + ?Sized,
{
    let events = parent.snapshot_events();
    completed_turn_prefix_from_events(&events)
}

/// Narrow registration seam for the injected subagent registry.
///
/// Cordis disposal is owned by the cross-lane registry implementation; this
/// trait only models the one registration operation performed by `apply`.
pub trait SubagentProviderRegistrar {
    /// Register one provider under its own configured name. The registry
    /// implementation owns effect scoping and disposal, as `ctx.subagents`
    /// does in the TypeScript runtime.
    fn register_provider(&mut self, provider: ForkInProcessProvider);
}

/// Plugin application: register the fork provider on the injected subagent
/// registry under the configured provider name. Like the TypeScript `apply`,
/// this returns `()`; the registry owns the effect-scoped registration.
pub fn apply<R>(registry: &mut R, config: Config)
where
    R: SubagentProviderRegistrar,
{
    registry.register_provider(ForkInProcessProvider::new(config.provider_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{Value, json};

    fn event(kind: &str, seq: u64) -> SessionEvent {
        SessionEvent {
            kind: kind.to_string(),
            seq,
            time: 0,
            data: Value::Null,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    struct Parent {
        events: Vec<SessionEvent>,
    }

    impl SessionEventSnapshot for Parent {
        fn snapshot_events(&self) -> Vec<SessionEvent> {
            self.events.clone()
        }
    }

    #[test]
    fn config_defaults_and_serializes_with_the_typescript_field_name() {
        let config: Config = dsh_prelude::serde_json::from_value(json!({})).unwrap();
        assert_eq!(config.provider_name, "fork");
        assert_eq!(
            dsh_prelude::serde_json::to_value(&config).unwrap(),
            json!({"providerName": "fork"})
        );
    }

    #[test]
    fn capabilities_match_the_advertised_start_time_contract() {
        let provider = ForkInProcessProvider::new("fork");
        assert_eq!(provider.name, "fork");
        assert!(provider.inherits_parent_context);
        assert_eq!(
            provider.capabilities,
            SubagentCapabilities {
                agent_options: true,
                agent_preset: false,
                output_schema: true,
                depth_limit: true,
            }
        );
        assert_eq!(
            dsh_prelude::serde_json::to_value(provider.capabilities).unwrap(),
            json!({
                "agentOptions": true,
                "agentPreset": false,
                "outputSchema": true,
                "depthLimit": true,
            })
        );
    }

    #[test]
    fn no_completed_turn_produces_an_omitted_seed() {
        let parent = Parent {
            events: vec![
                event("turn/start", 0),
                event("user/message", 1),
                event("step/start", 2),
            ],
        };
        let provider = ForkInProcessProvider::new("fork");
        assert!(completed_turn_prefix(&parent).is_empty());
        assert_eq!(
            dsh_prelude::futures::executor::block_on(provider.prepare_continuable(&parent)).seed,
            None
        );
    }

    #[test]
    fn the_seed_stops_at_the_last_turn_end_and_excludes_the_open_turn() {
        let events = vec![
            event("turn/start", 0),
            event("user/message", 1),
            event("assistant/message", 2),
            event("turn/end", 3),
            event("turn/start", 4),
            event("user/message", 5),
        ];
        let parent = Parent {
            events: events.clone(),
        };
        let prefix = completed_turn_prefix(&parent);
        assert_eq!(prefix, events[..4]);
        assert_eq!(prefix.last().unwrap().kind, "turn/end");
        assert_eq!(
            prefix.iter().map(|event| event.seq).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn the_last_completed_turn_is_used_when_multiple_turns_are_present() {
        let parent = Parent {
            events: vec![
                event("turn/start", 0),
                event("turn/end", 1),
                event("turn/start", 2),
                event("turn/end", 3),
            ],
        };
        assert_eq!(completed_turn_prefix(&parent).len(), 4);
    }

    #[test]
    fn slicing_uses_the_event_sequence_contract_without_overflowing() {
        let mut malformed = vec![event("turn/end", 0)];
        malformed[0].seq = (1_u64 << 53) - 1;
        assert_eq!(completed_turn_prefix_from_events(&malformed).len(), 1);
    }

    struct Registry {
        providers: Vec<ForkInProcessProvider>,
    }

    impl SubagentProviderRegistrar for Registry {
        fn register_provider(&mut self, provider: ForkInProcessProvider) {
            self.providers.push(provider);
        }
    }

    #[test]
    fn apply_registers_the_provider_under_the_configured_name() {
        let mut registry = Registry {
            providers: Vec::new(),
        };
        apply(
            &mut registry,
            Config {
                provider_name: "custom-fork".to_string(),
            },
        );
        assert_eq!(registry.providers[0].name, "custom-fork");
        assert_eq!(registry.providers[0].capabilities, FORK_CAPABILITIES);
    }

    #[test]
    fn plugin_metadata_exports_match_the_namespace_shape() {
        assert_eq!(NAME, "subagent-fork-in-process");
        assert_eq!(INJECT, ["subagents"]);
    }
}
