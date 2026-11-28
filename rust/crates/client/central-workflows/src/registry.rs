//! Conversation event Definition registry, ported from the TypeScript
//! `ConversationDefinitionRegistry` / `ConversationEventRegistry` pair.
//!
//! Registrations are owned by disposal handles exactly as Cordis effects own
//! them in the oracle: dropping without disposing keeps the registration
//! live, `dispose` is idempotent, and entries publish in registration order.
//! The duplicate-kind and duplicate-fallback failures are loud, matching the
//! oracle errors verbatim.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::definition::CentralNodeDefinition;

struct Core {
    definitions: Vec<(String, Rc<dyn CentralNodeDefinition>)>,
    fallback: Option<Rc<dyn CentralNodeDefinition>>,
    revision: u64,
}

/// Idempotent registration/disposal handle for one contributed Definition.
pub struct DefinitionRegistration {
    // `Debug` is manual because the erased Definition carries no `Debug`.
    kind: String,
    definition: Rc<dyn CentralNodeDefinition>,
    fallback: bool,
    registry: Weak<RefCell<Core>>,
    live: Rc<RefCell<bool>>,
}

impl std::fmt::Debug for DefinitionRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefinitionRegistration")
            .field("kind", &self.kind)
            .field("fallback", &self.fallback)
            .finish_non_exhaustive()
    }
}

impl DefinitionRegistration {
    /// Remove the contribution. Idempotent, mirroring the oracle disposer.
    /// Identity comparison preserves a newer same-kind registration exactly
    /// as the oracle's `definitions.get(key) !== definition` check does.
    pub fn dispose(&mut self) {
        if !*self.live.borrow() {
            return;
        }
        *self.live.borrow_mut() = false;
        let Some(core) = self.registry.upgrade() else {
            return;
        };
        let mut core = core.borrow_mut();
        if self.fallback {
            if core
                .fallback
                .as_ref()
                .is_some_and(|f| Rc::ptr_eq(f, &self.definition))
            {
                core.fallback = None;
                core.revision += 1;
            }
        } else {
            let position = core.definitions.iter().position(|(kind, definition)| {
                kind == &self.kind && Rc::ptr_eq(definition, &self.definition)
            });
            if let Some(position) = position {
                core.definitions.remove(position);
                core.revision += 1;
            }
        }
    }

    /// Whether the contribution is still installed.
    pub fn is_live(&self) -> bool {
        *self.live.borrow()
    }
}

/// Registry failure surfaced at registration time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The kind is already owned by a live registration.
    DuplicateKind(String),
    /// A fallback is already installed.
    DuplicateFallback,
    /// The fallback omits its target, which the oracle rejects because
    /// target-less Definitions never receive unmatched events.
    FallbackWithoutTarget,
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKind(kind) => {
                write!(
                    f,
                    "conversation Definition \"{kind}\" is already registered"
                )
            }
            Self::DuplicateFallback => {
                f.write_str("conversation fallback Definition is already registered")
            }
            Self::FallbackWithoutTarget => {
                f.write_str("conversation fallback Definition must declare a target")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

/// Runtime registry of independently owned Conversation business Definitions.
#[derive(Clone)]
pub struct DefinitionRegistry {
    core: Rc<RefCell<Core>>,
}

impl Default for DefinitionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DefinitionRegistry {
    /// Empty registry.
    pub fn new() -> Self {
        Self {
            core: Rc::new(RefCell::new(Core {
                definitions: Vec::new(),
                fallback: None,
                revision: 0,
            })),
        }
    }

    /// Register one uniquely keyed business Definition.
    ///
    /// # Errors
    /// `RegistryError::DuplicateKind` when a live registration owns the kind.
    pub fn register(
        &self,
        definition: Rc<dyn CentralNodeDefinition>,
    ) -> Result<DefinitionRegistration, RegistryError> {
        let kind = definition.kind().to_owned();
        {
            let core = self.core.borrow();
            if core
                .definitions
                .iter()
                .any(|(existing, _)| existing == &kind)
            {
                return Err(RegistryError::DuplicateKind(kind));
            }
        }
        let mut core = self.core.borrow_mut();
        core.definitions.push((kind.clone(), definition.clone()));
        core.revision += 1;
        Ok(DefinitionRegistration {
            kind,
            definition,
            fallback: false,
            registry: Rc::downgrade(&self.core),
            live: Rc::new(RefCell::new(true)),
        })
    }

    /// Register the sole fallback used only when no ordinary Definition of
    /// its target matched an event.
    ///
    /// # Errors
    /// `RegistryError::DuplicateFallback` when a fallback is installed, or
    /// `RegistryError::FallbackWithoutTarget` when it omits the target.
    pub fn register_fallback(
        &self,
        definition: Rc<dyn CentralNodeDefinition>,
    ) -> Result<DefinitionRegistration, RegistryError> {
        if definition.target().is_none() {
            return Err(RegistryError::FallbackWithoutTarget);
        }
        {
            let core = self.core.borrow();
            if core.fallback.is_some() {
                return Err(RegistryError::DuplicateFallback);
            }
        }
        let kind = definition.kind().to_owned();
        let mut core = self.core.borrow_mut();
        core.fallback = Some(definition.clone());
        core.revision += 1;
        Ok(DefinitionRegistration {
            kind,
            definition,
            fallback: true,
            registry: Rc::downgrade(&self.core),
            live: Rc::new(RefCell::new(true)),
        })
    }

    /// Reference-stable ordinary Definitions in registration order.
    pub fn entries(&self) -> Vec<Rc<dyn CentralNodeDefinition>> {
        self.core
            .borrow()
            .definitions
            .iter()
            .map(|(_, definition)| definition.clone())
            .collect()
    }

    /// Installed unmatched-event fallback, when present.
    pub fn fallback(&self) -> Option<Rc<dyn CentralNodeDefinition>> {
        self.core.borrow().fallback.clone()
    }

    /// Monotonic registry revision; engines compare it to decide rebuilds.
    pub fn revision(&self) -> u64 {
        self.core.borrow().revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::{
        CentralLocationFacts, CentralMatch, CentralNodeContextSnapshot, CentralViewNode,
        DefinitionError,
    };
    use crate::event::CentralEvent;
    use std::any::Any;

    struct Dummy {
        kind: &'static str,
        target: Option<&'static str>,
    }

    impl CentralNodeDefinition for Dummy {
        fn kind(&self) -> &str {
            self.kind
        }
        fn target(&self) -> Option<&str> {
            self.target
        }
        fn matches(&self, _: &CentralEvent) -> Option<crate::definition::CentralMatchResult> {
            None
        }
        fn start(
            &self,
            _: &CentralNodeContextSnapshot<'_>,
            _: &CentralMatch,
        ) -> Result<Box<dyn Any>, DefinitionError> {
            Ok(Box::new(()))
        }
        fn update(
            &self,
            _: &CentralNodeContextSnapshot<'_>,
            state: Box<dyn Any>,
            _: &CentralMatch,
        ) -> Result<Box<dyn Any>, DefinitionError> {
            Ok(state)
        }
        fn build_view_node(
            &self,
            _: &CentralNodeContextSnapshot<'_>,
            _: &dyn Any,
            _: &dyn CentralLocationFacts,
        ) -> Option<CentralViewNode> {
            None
        }
    }

    #[test]
    fn duplicate_kinds_are_rejected() {
        let registry = DefinitionRegistry::new();
        registry
            .register(Rc::new(Dummy {
                kind: "workflow-run",
                target: Some("chat"),
            }))
            .expect("first registration");
        let error = registry
            .register(Rc::new(Dummy {
                kind: "workflow-run",
                target: Some("chat"),
            }))
            .expect_err("duplicate rejected");
        assert_eq!(
            error,
            RegistryError::DuplicateKind("workflow-run".to_owned())
        );
    }

    #[test]
    fn disposal_removes_the_entry_and_is_idempotent() {
        let registry = DefinitionRegistry::new();
        let mut handle = registry
            .register(Rc::new(Dummy {
                kind: "deliverables",
                target: None,
            }))
            .expect("registration");
        assert_eq!(registry.entries().len(), 1);
        handle.dispose();
        assert!(registry.entries().is_empty());
        handle.dispose();
        assert!(!handle.is_live());
        // The kind is free after disposal.
        registry
            .register(Rc::new(Dummy {
                kind: "deliverables",
                target: None,
            }))
            .expect("re-registration after dispose");
    }
}
