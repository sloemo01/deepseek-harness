//! Native installation of the Chat package's slot composition plan.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use dsh_client_ui_chat::units::u120a::slot_plan::{
    ChatSlotChildSpec, ChatSlotCompositionPlan, ChatSlotEntryContribution,
    ChatSlotFactoryContribution, ChatSlotKind, ChatSlotScope, chat_slot_composition_plan,
    validate_chat_slot_composition_plan,
};

use crate::composition::{BrowserPluginActivation, BrowserPluginModule, PluginActivationContext};
use crate::slots::{
    BrowserComponentKey, BrowserSlotChildSpec, BrowserSlotComposition, BrowserSlotEntrySpec,
    BrowserSlotFactoryLease, BrowserSlotFactorySpec, BrowserSlotInjection, BrowserSlotKind,
    BrowserSlotLease, BrowserSlotScope,
};
use dsh_ui_prelude::async_trait;

const CHAT_PACKAGE: &str = "@deepseek-ai/dsh-client-ui-chat";

fn slot_kind(kind: ChatSlotKind) -> BrowserSlotKind {
    match kind {
        ChatSlotKind::Single => BrowserSlotKind::Single,
        ChatSlotKind::Keyed => BrowserSlotKind::Keyed,
        ChatSlotKind::List => BrowserSlotKind::List,
        ChatSlotKind::Chain => BrowserSlotKind::Chain,
        ChatSlotKind::Hoc => BrowserSlotKind::Hoc,
    }
}

fn slot_scope(scope: ChatSlotScope) -> BrowserSlotScope {
    match scope {
        ChatSlotScope::Root => BrowserSlotScope::Root,
        ChatSlotScope::Session => BrowserSlotScope::Session,
    }
}

fn children(
    children: &[ChatSlotChildSpec],
) -> std::collections::BTreeMap<String, BrowserSlotChildSpec> {
    children
        .iter()
        .map(|child| {
            (
                child.name.to_owned(),
                BrowserSlotChildSpec::new(slot_kind(child.kind), slot_scope(child.scope)),
            )
        })
        .collect()
}

fn component(component: &str) -> Rc<dyn Any> {
    BrowserComponentKey::new(CHAT_PACKAGE, component).handle()
}

/// Convert one Chat entry contribution into the browser slot registration
/// contract without changing its target, key, metadata, children, or store.
pub fn browser_entry_spec(entry: &ChatSlotEntryContribution) -> BrowserSlotEntrySpec {
    let mut spec = BrowserSlotEntrySpec::new(entry.target, slot_scope(entry.scope));
    spec.key = entry.key.map(str::to_owned);
    spec.id = entry.id.map(str::to_owned);
    spec.order = entry.order;
    spec.priority = entry.priority;
    spec.label = entry.label.map(str::to_owned);
    spec.locale = entry.locale.map(str::to_owned);
    spec.registrant = Some(CHAT_PACKAGE.to_owned());
    spec.shared_store = entry.shared_store.map(str::to_owned);
    spec.children = children(&entry.children);
    spec
}

/// Convert one Chat reusable factory contribution into the browser factory
/// registration contract.
pub fn browser_factory_spec(factory: &ChatSlotFactoryContribution) -> BrowserSlotFactorySpec {
    let mut spec = BrowserSlotFactorySpec::new(factory.name, slot_scope(factory.scope));
    spec.locale = factory.locale.map(str::to_owned);
    spec.registrant = Some(CHAT_PACKAGE.to_owned());
    spec.shared_store = factory.shared_store.map(str::to_owned);
    spec.children = children(&factory.children);
    spec
}

enum ChatSlotPart {
    Factory(BrowserSlotFactoryLease),
    Injection(Rc<BrowserSlotInjection>),
}

/// Owned native installation of Chat's complete slot plan.
///
/// Dropping this object reverses installation order. Factory occupants collapse
/// first, then declaration-lifetime injections; each underlying lease still owns
/// its detailed cascading cleanup in the slot core.
pub struct ChatSlotInstallation {
    parts: RefCell<Vec<ChatSlotPart>>,
}

impl ChatSlotInstallation {
    pub fn part_count(&self) -> usize {
        self.parts.borrow().len()
    }
}

impl Drop for ChatSlotInstallation {
    fn drop(&mut self) {
        while let Some(part) = self.parts.borrow_mut().pop() {
            match part {
                ChatSlotPart::Factory(lease) => drop(lease),
                ChatSlotPart::Injection(injection) => drop(injection),
            }
        }
    }
}

/// Install the supplied platform-neutral Chat plan into the browser slot registry.
///
/// Ordinary contributions are registered through declaration-lifetime injections,
/// matching `ctx.slots.inject`; factories are direct plugin-lifetime registrations.
/// Registration errors are returned immediately rather than hidden in diagnostics.
pub fn install_chat_slot_plan(
    slots: &BrowserSlotComposition,
    plan: &ChatSlotCompositionPlan,
) -> Result<ChatSlotInstallation, String> {
    validate_chat_slot_composition_plan(plan)?;
    let installation = ChatSlotInstallation {
        parts: RefCell::new(Vec::with_capacity(
            plan.factories.len() + plan.entries.len(),
        )),
    };

    for factory in &plan.factories {
        let lease =
            slots.register_factory(browser_factory_spec(factory), component(factory.component))?;
        installation
            .parts
            .borrow_mut()
            .push(ChatSlotPart::Factory(lease));
    }

    for entry in &plan.entries {
        let registration_slots = slots.clone();
        let entry = entry.clone();
        let injection = slots.inject(
            entry.target,
            Rc::new(move || -> Result<Vec<BrowserSlotLease>, String> {
                registration_slots
                    .register_entry(browser_entry_spec(&entry), component(entry.component))
                    .map(|lease| vec![lease])
            }),
        );
        let errors = injection.errors();
        if let Some(error) = errors.first() {
            return Err(format!(
                "chat slot injection {} failed: {}",
                error.target, error.message
            ));
        }
        installation
            .parts
            .borrow_mut()
            .push(ChatSlotPart::Injection(injection));
    }

    Ok(installation)
}

/// Native Chat browser plugin module. Its activation owns no transcript or model
/// state; it installs only the static slot composition graph, so memory remains
/// proportional to the finite manifest plus live slot declarations.
pub struct ChatBrowserPlugin {
    plan: ChatSlotCompositionPlan,
}

impl Default for ChatBrowserPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatBrowserPlugin {
    pub fn new() -> Self {
        Self {
            plan: chat_slot_composition_plan(),
        }
    }

    pub fn plan(&self) -> &ChatSlotCompositionPlan {
        &self.plan
    }
}

#[async_trait(?Send)]
impl BrowserPluginModule for ChatBrowserPlugin {
    fn injected_services(&self) -> Vec<String> {
        vec!["slots".to_owned()]
    }

    async fn activate(
        &self,
        ctx: &PluginActivationContext,
        _config: Option<dsh_ui_prelude::serde_json::Value>,
    ) -> Result<BrowserPluginActivation, String> {
        let slots = ctx
            .service::<BrowserSlotComposition>("slots")
            .ok_or_else(|| "chat requires the browser slots service".to_owned())?;
        let installation = install_chat_slot_plan(&slots, &self.plan)?;
        let mut activation = BrowserPluginActivation::new();
        activation.effect(move || drop(installation));
        Ok(activation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_component() -> Rc<dyn Any> {
        BrowserComponentKey::new("@test/shell", "shell").handle()
    }

    #[test]
    fn installs_entries_only_when_their_slot_declarations_are_live() {
        let slots = BrowserSlotComposition::new();
        let plan = chat_slot_composition_plan();
        let installation = install_chat_slot_plan(&slots, &plan).unwrap();
        assert_eq!(
            installation.part_count(),
            plan.factories.len() + plan.entries.len()
        );
        assert_eq!(slots.occupant_count("conversation.chat.node"), 0);

        let shell = slots
            .register_entry(
                BrowserSlotEntrySpec::new("root", BrowserSlotScope::Root).child(
                    "conversation.chat.node",
                    BrowserSlotKind::Keyed,
                    BrowserSlotScope::Session,
                ),
                test_component(),
            )
            .unwrap();
        assert_eq!(slots.occupant_count("conversation.chat.node"), 16);
        drop(shell);
        assert_eq!(slots.occupant_count("conversation.chat.node"), 0);
        drop(installation);
    }

    #[test]
    fn entry_and_factory_specs_preserve_platform_neutral_metadata() {
        let plan = chat_slot_composition_plan();
        let turn_tail = plan
            .entries
            .iter()
            .find(|entry| entry.key == Some("turn-tail"))
            .unwrap();
        let spec = browser_entry_spec(turn_tail);
        assert_eq!(spec.name, "conversation.chat.node");
        assert_eq!(spec.key.as_deref(), Some("turn-tail"));
        assert!(spec.children.contains_key("conversation.chat.turnTail"));
        assert_eq!(spec.locale.as_deref(), Some("chat"));
        let reasoning = plan
            .factories
            .iter()
            .find(|factory| factory.name == "conversation.chat.reasoning.content")
            .unwrap();
        let factory_spec = browser_factory_spec(reasoning);
        assert_eq!(factory_spec.scope, BrowserSlotScope::Root);
    }
}
