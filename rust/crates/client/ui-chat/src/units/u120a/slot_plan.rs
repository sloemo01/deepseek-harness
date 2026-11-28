//! Platform-neutral Chat slot composition plan.
//!
//! This is the exact registration graph installed by `client/apply.ts` and
//! `register-node-renderers.ts`, expressed without GPUI, Cordis, or service
//! objects. The browser composition layer binds these declarations to a slot
//! registry; render adapters resolve the component names to host elements.

use std::collections::BTreeSet;

use crate::units::u116b::registry::{
    CHAT_NODE_RENDERER_REGISTRATIONS, REASONING_BODY_DEFAULT, REASONING_CONTENT_FACTORY,
    SlotChildKind, SlotChildRegistration, SlotChildScope,
};

use super::{
    LINK_OPENING_SETTINGS_ID, LOCALE_NAMESPACE, PERFORMANCE_USAGE_SETTINGS_ID,
    TRANSCRIPT_VIEW_SETTINGS_ID,
};

/// Slot cardinality in the composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChatSlotKind {
    Single,
    Keyed,
    List,
    Chain,
    Hoc,
}

impl ChatSlotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Keyed => "keyed",
            Self::List => "list",
            Self::Chain => "chain",
            Self::Hoc => "hoc",
        }
    }
}

/// Data scope in the composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChatSlotScope {
    Root,
    Session,
}

impl ChatSlotScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Session => "session",
        }
    }
}

/// One child declaration owned by an entry or factory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSlotChildSpec {
    pub name: &'static str,
    pub kind: ChatSlotKind,
    pub scope: ChatSlotScope,
    pub inject_face: Option<&'static str>,
}

fn child(name: &'static str, kind: ChatSlotKind, scope: ChatSlotScope) -> ChatSlotChildSpec {
    ChatSlotChildSpec {
        name,
        kind,
        scope,
        inject_face: None,
    }
}

fn injected_child(
    name: &'static str,
    kind: ChatSlotKind,
    scope: ChatSlotScope,
    inject_face: &'static str,
) -> ChatSlotChildSpec {
    ChatSlotChildSpec {
        inject_face: Some(inject_face),
        ..child(name, kind, scope)
    }
}

/// One entry registered through `slots.inject` whenever its target declaration is live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSlotEntryContribution {
    /// Slot whose declaration lifetime owns this contribution. In the shipped
    /// Chat graph this is also the registration target.
    pub target: &'static str,
    pub scope: ChatSlotScope,
    pub key: Option<&'static str>,
    pub id: Option<&'static str>,
    pub order: Option<i32>,
    pub priority: Option<i32>,
    /// Locale key used by entries whose visible row label is localized.
    pub label: Option<&'static str>,
    pub locale: Option<&'static str>,
    /// Platform-neutral component identity resolved by the render adapter.
    pub component: &'static str,
    pub children: Vec<ChatSlotChildSpec>,
    /// Named injection face documented by the composition contract.
    pub inject_face: Option<&'static str>,
    /// Live source names the renderer binding must materialize for this entry.
    pub injected_hooks: &'static [&'static str],
    /// Shared store identity declared by the entry. Instances remain scope-owned.
    pub shared_store: Option<&'static str>,
}

fn entry(target: &'static str, component: &'static str) -> ChatSlotEntryContribution {
    ChatSlotEntryContribution {
        target,
        scope: ChatSlotScope::Session,
        key: None,
        id: None,
        order: None,
        priority: None,
        label: None,
        locale: Some(LOCALE_NAMESPACE),
        component,
        children: Vec::new(),
        inject_face: None,
        injected_hooks: &[],
        shared_store: None,
    }
}

/// One reusable component factory registered for the plugin lifetime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSlotFactoryContribution {
    pub name: &'static str,
    pub scope: ChatSlotScope,
    pub locale: Option<&'static str>,
    pub component: &'static str,
    pub children: Vec<ChatSlotChildSpec>,
    pub shared_store: Option<&'static str>,
}

/// Complete Chat composition graph. Entry order is source registration order;
/// deferred target lifetimes, not this order, decide when occupants become live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSlotCompositionPlan {
    pub entries: Vec<ChatSlotEntryContribution>,
    pub factories: Vec<ChatSlotFactoryContribution>,
}

fn core_entries() -> Vec<ChatSlotEntryContribution> {
    let mut transcript = entry("settings.general.item", "TranscriptViewRow");
    transcript.scope = ChatSlotScope::Root;
    transcript.id = Some(TRANSCRIPT_VIEW_SETTINGS_ID);
    transcript.order = Some(12);
    transcript.inject_face = Some("TranscriptViewRowInjected");

    let mut link_opening = entry("settings.general.item", "LinkOpeningRow");
    link_opening.scope = ChatSlotScope::Root;
    link_opening.id = Some(LINK_OPENING_SETTINGS_ID);
    link_opening.order = Some(17);
    link_opening.inject_face = Some("LinkOpeningRowInjected");

    let mut performance = entry("settings.general.item", "PerformanceUsageRow");
    performance.scope = ChatSlotScope::Root;
    performance.id = Some(PERFORMANCE_USAGE_SETTINGS_ID);
    performance.order = Some(30);
    performance.inject_face = Some("PerformanceUsageRowInjected");

    let mut flow = entry("conversation.chat.flow", "ChatFlow");
    flow.children = vec![injected_child(
        "conversation.chat.node",
        ChatSlotKind::Keyed,
        ChatSlotScope::Session,
        "CHAT_NODE_INJECT",
    )];
    flow.inject_face = Some("ChatFlowDataInjected");
    flow.shared_store = Some("chat");

    let mut view = entry("conversation.view", "ChatView");
    view.id = Some("chat");
    view.order = Some(0);
    view.label = Some("view.chat");
    view.children = vec![
        injected_child(
            "conversation.chat.flow",
            ChatSlotKind::Single,
            ChatSlotScope::Session,
            "CHAT_FLOW_INJECT",
        ),
        child(
            "conversation.chat.text-interaction",
            ChatSlotKind::Keyed,
            ChatSlotScope::Session,
        ),
        child(
            "conversation.chat.markdown.fence",
            ChatSlotKind::Hoc,
            ChatSlotScope::Session,
        ),
        child(
            "conversation.chat.aside",
            ChatSlotKind::Single,
            ChatSlotScope::Session,
        ),
    ];
    view.inject_face = Some("ChatViewInjected");
    view.shared_store = Some("chat");

    let mut quota = entry("shell.overlay", "QuotaNoticeHost");
    quota.scope = ChatSlotScope::Root;
    quota.id = Some("chat.quota-notice");
    quota.children = vec![child(
        "shell.quota-notice",
        ChatSlotKind::Chain,
        ChatSlotScope::Root,
    )];
    quota.inject_face = Some("QuotaNoticeInjected");

    let mut activity = entry("conversation.composer.dock", "ActivityPill");
    activity.id = Some("activity");
    activity.order = Some(0);
    activity.inject_face = Some("PerformanceUsageInjected");

    let mut usage = entry("conversation.composer.dock", "UsagePill");
    usage.id = Some("usage");
    usage.order = Some(1);
    usage.inject_face = Some("PerformanceUsageInjected");

    let mut approval = entry("conversation.approval.detail", "ApprovalCommand");
    approval.locale = None;

    vec![
        link_opening,
        performance,
        transcript,
        flow,
        view,
        quota,
        activity,
        usage,
        approval,
    ]
}

fn registry_scope(scope: SlotChildScope) -> ChatSlotScope {
    match scope {
        SlotChildScope::Root => ChatSlotScope::Root,
        SlotChildScope::Session => ChatSlotScope::Session,
    }
}

fn registry_kind(kind: SlotChildKind) -> ChatSlotKind {
    match kind {
        SlotChildKind::Chain => ChatSlotKind::Chain,
        SlotChildKind::Single => ChatSlotKind::Single,
        SlotChildKind::Keyed => ChatSlotKind::Keyed,
        SlotChildKind::List => ChatSlotKind::List,
    }
}

fn registry_child(child: &SlotChildRegistration) -> ChatSlotChildSpec {
    ChatSlotChildSpec {
        name: child.name,
        kind: registry_kind(child.kind),
        scope: registry_scope(child.scope),
        inject_face: None,
    }
}

fn node_entries() -> Vec<ChatSlotEntryContribution> {
    let mut entries = Vec::new();
    let mut reasoning = entry("conversation.chat.reasoning.body", "DefaultReasoningBody");
    reasoning.priority = Some(REASONING_BODY_DEFAULT.priority);
    reasoning.locale = None;
    entries.push(reasoning);

    for registration in CHAT_NODE_RENDERER_REGISTRATIONS {
        let mut contribution = entry("conversation.chat.node", registration.renderer);
        contribution.key = Some(registration.key.as_str());
        contribution.children = registration.children.iter().map(registry_child).collect();
        contribution.injected_hooks = registration.injected_hooks;
        contribution.inject_face = if registration.compaction_injection {
            Some("compactionRows")
        } else if registration.steering_null_chain {
            Some("steeringNullChain")
        } else {
            None
        };
        entries.push(contribution);
    }
    entries
}

fn fence_entries() -> Vec<ChatSlotEntryContribution> {
    [
        (
            "math",
            "@deepseek-ai/dsh-client-ui-chat/fence/math",
            "MathFenceLayer",
            Some(LOCALE_NAMESPACE),
        ),
        (
            "diff",
            "@deepseek-ai/dsh-client-ui-chat/fence/diff",
            "DiffFenceLayer",
            Some(LOCALE_NAMESPACE),
        ),
        (
            "patch",
            "@deepseek-ai/dsh-client-ui-chat/fence/diff",
            "DiffFenceLayer",
            Some(LOCALE_NAMESPACE),
        ),
    ]
    .into_iter()
    .map(|(key, id, component, locale)| {
        let mut entry = entry("conversation.chat.markdown.fence", component);
        entry.key = Some(key);
        entry.id = Some(id);
        entry.locale = locale;
        entry
    })
    .collect()
}

fn factories() -> Vec<ChatSlotFactoryContribution> {
    vec![
        ChatSlotFactoryContribution {
            name: "conversation.chat.user.content",
            scope: ChatSlotScope::Session,
            locale: Some(LOCALE_NAMESPACE),
            component: "UserContent",
            children: vec![child(
                "conversation.chat.user.images",
                ChatSlotKind::Single,
                ChatSlotScope::Session,
            )],
            shared_store: None,
        },
        ChatSlotFactoryContribution {
            name: REASONING_CONTENT_FACTORY.name,
            scope: registry_scope(REASONING_CONTENT_FACTORY.scope),
            locale: Some(REASONING_CONTENT_FACTORY.locale),
            component: REASONING_CONTENT_FACTORY.renderer,
            children: Vec::new(),
            shared_store: None,
        },
    ]
}

/// Build the complete platform-neutral Chat composition plan.
pub fn chat_slot_composition_plan() -> ChatSlotCompositionPlan {
    let core = core_entries();
    let mut entries = Vec::with_capacity(29);
    // Source order: the Sidebar-dependent link-opening injection is created,
    // then node renderers, the two remaining settings rows, flow/view, fence
    // layers, quota overlay, dock pills, and the approval detail.
    entries.push(core[0].clone());
    entries.extend(node_entries());
    entries.extend(core[1..5].iter().cloned());
    entries.extend(fence_entries());
    entries.extend(core[5..].iter().cloned());
    ChatSlotCompositionPlan {
        entries,
        factories: factories(),
    }
}

/// Validate structural facts the slot loader would otherwise report piecemeal.
pub fn validate_chat_slot_composition_plan(plan: &ChatSlotCompositionPlan) -> Result<(), String> {
    let mut factories = BTreeSet::new();
    for factory in &plan.factories {
        if !factories.insert(factory.name) {
            return Err(format!("duplicate chat slot factory {}", factory.name));
        }
    }
    let mut cells = BTreeSet::new();
    for entry in &plan.entries {
        let cell = (
            entry.target,
            entry.key.unwrap_or(""),
            entry.id.unwrap_or(""),
            entry.priority.unwrap_or(0),
        );
        if !cells.insert(cell) {
            return Err(format!(
                "duplicate chat slot contribution cell {} key {:?} id {:?} priority {:?}",
                entry.target, entry.key, entry.id, entry.priority
            ));
        }
        for child in &entry.children {
            if child.name.is_empty() {
                return Err(format!(
                    "{} declares an empty child slot name",
                    entry.target
                ));
            }
        }
    }
    if plan.entries.len() != 29 {
        return Err(format!(
            "expected 29 chat slot entries, found {}",
            plan.entries.len()
        ));
    }
    if plan.factories.len() != 2 {
        return Err(format!(
            "expected 2 chat slot factories, found {}",
            plan.factories.len()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_plan_matches_source_shape() {
        let plan = chat_slot_composition_plan();
        validate_chat_slot_composition_plan(&plan).unwrap();
        assert_eq!(plan.entries.len(), 29);
        assert_eq!(plan.factories.len(), 2);
        assert_eq!(plan.entries[0].component, "LinkOpeningRow");
        assert_eq!(plan.entries[1].component, "DefaultReasoningBody");
        assert_eq!(plan.entries[18].component, "PerformanceUsageRow");
        assert_eq!(plan.entries[22].component, "MathFenceLayer");
        assert!(
            plan.entries
                .iter()
                .any(|entry| entry.target == "conversation.chat.node"
                    && entry.key == Some("turn-tail")
                    && entry.children.len() == 2)
        );
        assert!(
            plan.entries
                .iter()
                .any(|entry| entry.target == "conversation.chat.markdown.fence"
                    && entry.key == Some("patch")
                    && entry.id == Some("@deepseek-ai/dsh-client-ui-chat/fence/diff"))
        );
    }

    #[test]
    fn factories_are_not_entries() {
        let plan = chat_slot_composition_plan();
        assert!(
            !plan
                .entries
                .iter()
                .any(|entry| entry.target == "conversation.chat.user.content")
        );
        assert_eq!(plan.factories[0].name, "conversation.chat.user.content");
        assert_eq!(
            plan.factories[1].name,
            "conversation.chat.reasoning.content"
        );
    }
}
