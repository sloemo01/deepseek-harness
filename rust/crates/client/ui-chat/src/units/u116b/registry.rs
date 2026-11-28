//! Declarative native equivalent of `register-node-renderers.ts`.
//!
//! The Rust slot runtime is outside this ownership unit. This module therefore
//! publishes the exact registration graph as data so integration can perform
//! one mechanical binding without rediscovering keys, child scopes, or inject
//! ownership from TypeScript.

/// Slot child cardinality and lifetime from the TypeScript registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotChildKind {
    Chain,
    Single,
    Keyed,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotChildScope {
    Session,
    Root,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotChildRegistration {
    pub name: &'static str,
    pub kind: SlotChildKind,
    pub scope: SlotChildScope,
}

/// Renderer keys registered at `conversation.chat.node`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatNodeRendererKey {
    User,
    Steering,
    Context,
    TurnTrigger,
    SystemPrompt,
    AssistantStep,
    Command,
    ManualCompaction,
    Compaction,
    InheritedHistory,
    ModelRetry,
    TurnError,
    TurnMaxTokens,
    TurnProcess,
    TurnTail,
    Unknown,
}

impl ChatNodeRendererKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Steering => "steering",
            Self::Context => "context",
            Self::TurnTrigger => "turn-trigger",
            Self::SystemPrompt => "system-prompt",
            Self::AssistantStep => "assistant-step",
            Self::Command => "command",
            Self::ManualCompaction => "manual-compaction",
            Self::Compaction => "compaction",
            Self::InheritedHistory => "inherited-history",
            Self::ModelRetry => "model-retry",
            Self::TurnError => "turn-error",
            Self::TurnMaxTokens => "turn-max-tokens",
            Self::TurnProcess => "turn-process",
            Self::TurnTail => "turn-tail",
            Self::Unknown => "unknown",
        }
    }
}

/// One keyed node registration. `injected_hooks` names the live snapshots the
/// integration must bind, using the source names rather than inventing state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatNodeRendererRegistration {
    pub key: ChatNodeRendererKey,
    pub renderer: &'static str,
    pub children: &'static [SlotChildRegistration],
    pub injected_hooks: &'static [&'static str],
    pub compaction_injection: bool,
    pub steering_null_chain: bool,
}

const ASSISTANT_CHILDREN: &[SlotChildRegistration] = &[
    SlotChildRegistration {
        name: "conversation.chat.reasoning.body",
        kind: SlotChildKind::Single,
        scope: SlotChildScope::Session,
    },
    SlotChildRegistration {
        name: "conversation.chat.message.images",
        kind: SlotChildKind::Single,
        scope: SlotChildScope::Session,
    },
];
const COMMAND_CHILDREN: &[SlotChildRegistration] = &[SlotChildRegistration {
    name: "conversation.chat.commandview",
    kind: SlotChildKind::Keyed,
    scope: SlotChildScope::Session,
}];
const TURN_TAIL_CHILDREN: &[SlotChildRegistration] = &[
    SlotChildRegistration {
        name: "conversation.chat.turnTail",
        kind: SlotChildKind::List,
        scope: SlotChildScope::Session,
    },
    SlotChildRegistration {
        name: "conversation.chat.assistant-actions",
        kind: SlotChildKind::List,
        scope: SlotChildScope::Session,
    },
];
const USER_CHILDREN: &[SlotChildRegistration] = &[SlotChildRegistration {
    name: "conversation.chat.user.before",
    kind: SlotChildKind::Chain,
    scope: SlotChildScope::Session,
}];

/// Registration order is significant because it is the order effects acquire
/// and dispose their keyed seats in the source plugin.
pub const CHAT_NODE_RENDERER_REGISTRATIONS: &[ChatNodeRendererRegistration] = &[
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::User,
        renderer: "UserMessageNodeView",
        children: USER_CHILDREN,
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::Steering,
        renderer: "UserMessageNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: true,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::Context,
        renderer: "ContextMessageNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::TurnTrigger,
        renderer: "TurnTriggerNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::SystemPrompt,
        renderer: "SystemPromptNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::AssistantStep,
        renderer: "AssistantNodeView",
        children: ASSISTANT_CHILDREN,
        injected_hooks: &["presentation"],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::Command,
        renderer: "CommandNodeView",
        children: COMMAND_CHILDREN,
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::ManualCompaction,
        renderer: "ManualCompactionNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: true,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::Compaction,
        renderer: "CompactionNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: true,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::InheritedHistory,
        renderer: "InheritedHistoryNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::ModelRetry,
        renderer: "RetryNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::TurnError,
        renderer: "TurnErrorNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::TurnMaxTokens,
        renderer: "TurnMaxTokensNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::TurnProcess,
        renderer: "TurnProcessNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::TurnTail,
        renderer: "TurnTailNodeView",
        children: TURN_TAIL_CHILDREN,
        injected_hooks: &["performanceUsage"],
        compaction_injection: false,
        steering_null_chain: false,
    },
    ChatNodeRendererRegistration {
        key: ChatNodeRendererKey::Unknown,
        renderer: "UnknownNodeView",
        children: &[],
        injected_hooks: &[],
        compaction_injection: false,
        steering_null_chain: false,
    },
];

/// Root-scoped reasoning content factory registered before the node keyed seats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReasoningContentFactoryRegistration {
    pub name: &'static str,
    pub scope: SlotChildScope,
    pub locale: &'static str,
    pub renderer: &'static str,
}

pub const REASONING_CONTENT_FACTORY: ReasoningContentFactoryRegistration =
    ReasoningContentFactoryRegistration {
        name: "conversation.chat.reasoning.content",
        scope: SlotChildScope::Root,
        locale: "chat",
        renderer: "ReasoningContent",
    };

/// Default body renderer injected into `conversation.chat.reasoning.body` at
/// priority 100. Feature plugins may still contribute additional bodies under
/// the ordinary keyed-slot ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReasoningBodyDefaultRegistration {
    pub name: &'static str,
    pub priority: i32,
    pub renderer: &'static str,
}

pub const REASONING_BODY_DEFAULT: ReasoningBodyDefaultRegistration =
    ReasoningBodyDefaultRegistration {
        name: "conversation.chat.reasoning.body",
        priority: 100,
        renderer: "DefaultReasoningBody",
    };

/// Validate structural facts the slot loader would otherwise only catch when
/// the integration seam exists.
pub fn validate_chat_node_renderer_registrations() -> Result<(), String> {
    let mut keys = std::collections::BTreeSet::new();
    for registration in CHAT_NODE_RENDERER_REGISTRATIONS {
        if !keys.insert(registration.key.as_str()) {
            return Err(format!(
                "duplicate chat node renderer key {}",
                registration.key.as_str()
            ));
        }
        for child in registration.children {
            if !child.name.starts_with("conversation.chat.") {
                return Err(format!("child slot outside chat namespace: {}", child.name));
            }
        }
    }
    if keys.len() != 16 {
        return Err(format!("expected 16 node renderers, found {}", keys.len()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_graph_is_complete_and_unique() {
        validate_chat_node_renderer_registrations().unwrap();
        assert_eq!(CHAT_NODE_RENDERER_REGISTRATIONS.len(), 16);
        assert!(
            CHAT_NODE_RENDERER_REGISTRATIONS
                .iter()
                .any(|r| r.key == ChatNodeRendererKey::TurnTail)
        );
        assert!(
            CHAT_NODE_RENDERER_REGISTRATIONS
                .iter()
                .filter(|r| r.compaction_injection)
                .count()
                == 2
        );
    }

    #[test]
    fn assistant_and_turn_tail_inject_the_source_hooks() {
        let assistant = CHAT_NODE_RENDERER_REGISTRATIONS
            .iter()
            .find(|r| r.key == ChatNodeRendererKey::AssistantStep)
            .unwrap();
        assert_eq!(assistant.injected_hooks, &["presentation"]);
        let tail = CHAT_NODE_RENDERER_REGISTRATIONS
            .iter()
            .find(|r| r.key == ChatNodeRendererKey::TurnTail)
            .unwrap();
        assert_eq!(tail.injected_hooks, &["performanceUsage"]);
    }
}
