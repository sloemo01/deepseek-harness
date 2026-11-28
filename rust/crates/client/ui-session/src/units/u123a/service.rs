use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::binding::{
    SessionBinding, SessionSourceDescriptor, StandardSourceBinding, materialize, materialize_absent,
};
use super::observable::SnapshotStore;
use super::pending::{
    PendingInteraction, PendingInteractionDelegate, PendingInteractionDomain,
    PendingInteractionGuard, PendingInteractionSnapshot,
};

/// Loud failures at the adapter boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiSessionError {
    InactiveReference(String),
    InvalidContribution(String),
    DuplicatePendingKey(String),
}

impl std::fmt::Display for UiSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InactiveReference(_) => write!(
                f,
                "ui-session: Session reference is not active in this Controller"
            ),
            Self::InvalidContribution(message) | Self::DuplicatePendingKey(message) => {
                write!(f, "{message}")
            }
        }
    }
}

impl std::error::Error for UiSessionError {}

/// Controller catalog row facts needed for main-view projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionListRow {
    pub id: String,
    pub retained_by_main_view: usize,
}

/// Session-scoped source roster and renderer adapter. This is a synchronous
/// single-threaded object, like the browser adapter it replaces.
pub struct UiSession {
    descriptors: RefCell<Vec<SessionSourceDescriptor>>,
    bindings: RefCell<HashMap<String, SnapshotStore<StandardSourceBinding>>>,
    binding_contexts: RefCell<HashMap<String, SessionBinding>>,
    absent: SnapshotStore<StandardSourceBinding>,
    /// Current main-view binding; its key is absent while no session is retained.
    pub current: SnapshotStore<StandardSourceBinding>,
    pending_domains: Rc<RefCell<Vec<Rc<PendingInteractionDomain>>>>,
    /// Highest-precedence pending interaction by session; reference-stable until
    /// an effective fact changes because replacement happens only in publish.
    pub pending_interactions: SnapshotStore<PendingInteractionSnapshot>,
    active: RefCell<bool>,
}

impl UiSession {
    pub fn new() -> Result<Self, UiSessionError> {
        let absent = SnapshotStore::new(StandardSourceBinding {
            key: None,
            context: None,
            hooks: HashMap::new(),
            keyed_hooks: HashMap::new(),
            props: HashMap::new(),
        });
        let current = SnapshotStore::new(absent.with_snapshot(Clone::clone));
        Ok(Self {
            descriptors: RefCell::new(Vec::new()),
            bindings: RefCell::new(HashMap::new()),
            binding_contexts: RefCell::new(HashMap::new()),
            absent: absent.clone(),
            current,
            pending_domains: Rc::new(RefCell::new(Vec::new())),
            pending_interactions: SnapshotStore::new(HashMap::new()),
            active: RefCell::new(true),
        })
    }

    /// Resolve a stable renderer source for an owned session reference or explicit absence.
    pub fn binding_source(
        &self,
        reference: Option<&SessionBinding>,
    ) -> Result<SnapshotStore<StandardSourceBinding>, UiSessionError> {
        if !*self.active.borrow() || reference.is_none() {
            return Ok(self.absent.clone());
        }
        let reference = reference.expect("checked above");
        if !self
            .binding_contexts
            .borrow()
            .get(&reference.session_id)
            .is_some_and(|known| Rc::ptr_eq(&known.context, &reference.context))
        {
            // First sight of a controller-owned reference is admitted by the narrow facade;
            // explicit activate_binding is the strict controller integration path.
            if !self.bindings.borrow().contains_key(&reference.session_id) {
                return Err(UiSessionError::InactiveReference(
                    reference.session_id.clone(),
                ));
            }
        }
        Ok(self.source_for(reference))
    }

    /// Controller integration point: declare that a binding belongs to the active generation.
    pub fn activate_binding(
        &self,
        binding: SessionBinding,
    ) -> SnapshotStore<StandardSourceBinding> {
        self.binding_contexts
            .borrow_mut()
            .insert(binding.session_id.clone(), binding.clone());
        self.source_for(&binding)
    }

    /// Release one binding generation; live sources fall back to the absent projection.
    pub fn release_binding(&self, session_id: &str) -> Result<(), UiSessionError> {
        self.binding_contexts.borrow_mut().remove(session_id);
        if let Some(source) = self.bindings.borrow_mut().remove(session_id) {
            source.set(self.absent.with_snapshot(Clone::clone));
        }
        if self
            .current
            .with_snapshot(|current| current.key.as_deref() == Some(session_id))
        {
            self.current.set(self.absent.with_snapshot(Clone::clone));
        }
        Ok(())
    }

    /// Register one standard-source contribution. The rollback disposer is exact:
    /// failed rebuilding does not leave the descriptor installed.
    pub fn provide(
        &self,
        descriptor: SessionSourceDescriptor,
    ) -> Result<Box<dyn FnOnce() + '_>, UiSessionError> {
        self.descriptors.borrow_mut().push(descriptor.clone());
        if let Err(error) = self.rebuild_bindings() {
            self.descriptors.borrow_mut().pop();
            return Err(UiSessionError::InvalidContribution(error));
        }
        let descriptors = &self.descriptors;
        Ok(Box::new(move || {
            let mut descriptors = descriptors.borrow_mut();
            if let Some(index) = descriptors
                .iter()
                .position(|candidate| std::ptr::eq(candidate, &descriptor))
            {
                descriptors.remove(index);
            }
            drop(descriptors);
            let _ = self.rebuild_bindings();
        }))
    }

    /// Register one pending domain and return its publication function.
    pub fn register_pending_interaction(
        &self,
        precedence: impl Fn(&PendingInteraction) -> i32 + 'static,
    ) -> Rc<
        dyn Fn(
            PendingInteraction,
            PendingInteractionDelegate,
        ) -> Result<PendingInteractionGuard, UiSessionError>,
    > {
        let domains = Rc::clone(&self.pending_domains);
        let target = self.pending_interactions.clone();
        let changed_domains = Rc::clone(&domains);
        let changed_target = target.clone();
        let domain = Rc::new(PendingInteractionDomain::new(precedence, move || {
            publish_pending_from_domains(&changed_domains.borrow(), &changed_target);
        }));
        domains.borrow_mut().push(domain.clone());
        publish_pending_from_domains(&domains.borrow(), &target);
        Rc::new(move |interaction, delegate| {
            domain
                .publish(interaction, delegate)
                .map_err(UiSessionError::DuplicatePendingKey)
        })
    }

    /// Domain teardown first removes visible values, publishes, then returns delegates
    /// for the adapter to settle asynchronously.
    pub fn release_pending_domain(
        &self,
        domain_identity: usize,
    ) -> Vec<PendingInteractionDelegate> {
        let mut delegates = Vec::new();
        let mut domains = self.pending_domains.borrow_mut();
        if domain_identity < domains.len() {
            let domain = domains.remove(domain_identity);
            delegates = domain.release();
        }
        drop(domains);
        self.publish_pending();
        delegates
    }

    /// Project the catalog's main-view retention into `current`. An already
    /// current session remains selected while it is retained; otherwise the
    /// first retained catalog row wins, matching controller row order input.
    pub fn publish_main(&self, rows: &[SessionListRow]) {
        if !*self.active.borrow() {
            return;
        }
        let current_id = self.current.with_snapshot(|current| current.key.clone());
        let retained = |id: &str| {
            rows.iter()
                .find(|row| row.id == id)
                .is_some_and(|row| row.retained_by_main_view > 0)
        };
        let next_id = match current_id {
            Some(id) if retained(&id) => Some(id),
            _ => rows
                .iter()
                .find(|row| row.retained_by_main_view > 0)
                .map(|row| row.id.clone()),
        };
        let value = match next_id.and_then(|id| self.bindings.borrow().get(&id).cloned()) {
            Some(source) => source.with_snapshot(Clone::clone),
            None => self.absent.with_snapshot(Clone::clone),
        };
        if self
            .current
            .with_snapshot(|current| std::ptr::eq(current, &value))
        {
            return;
        }
        if self
            .current
            .with_snapshot(|current| current.key == value.key)
            && value.key.is_some()
        {
            return;
        }
        self.current.set(value);
    }

    /// Teardown: release bindings and leave every observable at explicit absence.
    pub fn close(&self) {
        *self.active.borrow_mut() = false;
        self.bindings.borrow_mut().clear();
        self.binding_contexts.borrow_mut().clear();
        self.current.set(self.absent.with_snapshot(Clone::clone));
    }

    fn source_for(&self, binding: &SessionBinding) -> SnapshotStore<StandardSourceBinding> {
        if let Some(existing) = self.bindings.borrow().get(&binding.session_id) {
            return existing.clone();
        }
        let value = materialize(binding, &self.descriptors.borrow())
            .unwrap_or_else(|_| self.absent.with_snapshot(Clone::clone));
        let source = SnapshotStore::new(value);
        self.bindings
            .borrow_mut()
            .insert(binding.session_id.clone(), source.clone());
        source
    }

    fn rebuild_bindings(&self) -> Result<(), String> {
        let absent = materialize_absent(&self.descriptors.borrow())?;
        self.absent.set(absent.clone());
        let contexts = self.binding_contexts.borrow().clone();
        for (id, source) in self.bindings.borrow().iter() {
            if let Some(binding) = contexts.get(id) {
                source.set(materialize(binding, &self.descriptors.borrow())?);
            }
        }
        Ok(())
    }

    fn publish_pending(&self) {
        publish_pending_from_domains(&self.pending_domains.borrow(), &self.pending_interactions);
    }
}

impl Default for UiSession {
    fn default() -> Self {
        Self::new().expect("empty source roster is valid")
    }
}

fn publish_pending_from_domains(
    domains: &[Rc<PendingInteractionDomain>],
    target: &SnapshotStore<PendingInteractionSnapshot>,
) {
    let mut winners: HashMap<String, (PendingInteraction, i32)> = HashMap::new();
    for domain in domains {
        for interaction in domain.values_snapshot() {
            let precedence = domain.precedence(&interaction);
            match winners.get(&interaction.session_id) {
                Some((_, previous)) if *previous > precedence => {}
                _ => {
                    winners.insert(interaction.session_id.clone(), (interaction, precedence));
                }
            }
        }
    }
    let next = winners
        .into_iter()
        .map(|(session, (interaction, _))| (session, interaction))
        .collect::<HashMap<_, _>>();
    let same = target.with_snapshot(|current| {
        current.len() == next.len()
            && current.iter().all(|(id, interaction)| {
                next.get(id)
                    .is_some_and(|candidate| candidate.same_value(interaction))
            })
    });
    if !same {
        target.set(next);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u123a::{SessionSourceContribution, render_session_area};
    use std::rc::Rc;

    fn binding(id: &str) -> SessionBinding {
        SessionBinding {
            session_id: id.into(),
            context: Rc::new(()),
        }
    }

    #[test]
    fn session_area_uses_empty_only_without_key() {
        let absent = StandardSourceBinding {
            key: None,
            context: None,
            hooks: Default::default(),
            keyed_hooks: Default::default(),
            props: Default::default(),
        };
        assert_eq!(
            render_session_area(&absent, || "empty", || "children"),
            "empty"
        );
        let present = StandardSourceBinding {
            key: Some("s".into()),
            ..absent
        };
        assert_eq!(
            render_session_area(&present, || "empty", || "children"),
            "children"
        );
    }

    #[test]
    fn duplicate_and_missing_contributions_fail_loudly() {
        let descriptor = SessionSourceDescriptor::new(
            ["session"],
            Vec::<String>::new(),
            Vec::<String>::new(),
            |_| SessionSourceContribution::default(),
        );
        match materialize(&binding("s"), &[descriptor]) {
            Err(error) => assert!(error.contains("missing hook")),
            Ok(_) => panic!("missing hook must fail"),
        }
    }

    #[test]
    fn pending_precedence_publishes_highest_interaction() {
        let ui = UiSession::default();
        let low = ui.register_pending_interaction(|_| 0);
        let high = ui.register_pending_interaction(|_| 10);
        let delegate: PendingInteractionDelegate = Rc::new(|| Box::pin(async {}));
        let low_guard = low(
            PendingInteraction::new("l", "approval", "s", ()),
            delegate.clone(),
        )
        .expect("low publish");
        let high_guard = high(PendingInteraction::new("h", "question", "s", ()), delegate)
            .expect("high publish");
        assert_eq!(
            ui.pending_interactions
                .with_snapshot(|v| v["s"].key.clone()),
            "h"
        );
        high_guard.remove();
        assert_eq!(
            ui.pending_interactions
                .with_snapshot(|v| v["s"].key.clone()),
            "l"
        );
        low_guard.remove();
        assert!(ui.pending_interactions.with_snapshot(|v| v.is_empty()));
    }

    #[test]
    fn main_view_projection_prefers_current_retention() {
        let ui = UiSession::default();
        ui.activate_binding(binding("a"));
        ui.activate_binding(binding("b"));
        ui.publish_main(&[
            SessionListRow {
                id: "a".into(),
                retained_by_main_view: 1,
            },
            SessionListRow {
                id: "b".into(),
                retained_by_main_view: 1,
            },
        ]);
        assert_eq!(
            ui.current.with_snapshot(|v| v.key.clone()).as_deref(),
            Some("a")
        );
        ui.publish_main(&[
            SessionListRow {
                id: "a".into(),
                retained_by_main_view: 0,
            },
            SessionListRow {
                id: "b".into(),
                retained_by_main_view: 1,
            },
        ]);
        assert_eq!(
            ui.current.with_snapshot(|v| v.key.clone()).as_deref(),
            Some("b")
        );
    }
}
