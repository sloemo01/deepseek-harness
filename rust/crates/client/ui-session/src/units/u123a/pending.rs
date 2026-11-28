use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

/// Type-erased domain value with the common session/pending identity. The
/// payload remains owned by its domain crate and can be downcast by narrow
/// cross-lane facades.
#[derive(Clone)]
pub struct PendingInteraction {
    pub key: String,
    pub kind: String,
    pub session_id: String,
    pub payload: Rc<dyn Any>,
}

impl PendingInteraction {
    pub fn new(
        key: impl Into<String>,
        kind: impl Into<String>,
        session_id: impl Into<String>,
        payload: impl Any,
    ) -> Self {
        Self {
            key: key.into(),
            kind: kind.into(),
            session_id: session_id.into(),
            payload: Rc::new(payload),
        }
    }

    pub fn payload<T: Any>(&self) -> Option<&T> {
        self.payload.downcast_ref::<T>()
    }

    pub fn same_value(&self, other: &Self) -> bool {
        self.key == other.key
            && self.kind == other.kind
            && self.session_id == other.session_id
            && Rc::ptr_eq(&self.payload, &other.payload)
    }
}

pub type PendingInteractionDelegate = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + 'static>>>;
pub type PendingInteractionSnapshot = HashMap<String, PendingInteraction>;

struct Entry {
    interaction: PendingInteraction,
    delegate: PendingInteractionDelegate,
}

/// One domain's pending values. Publication is idempotent; duplicate keys are
/// loud registration errors rather than silent replacement.
pub struct PendingInteractionDomain {
    precedence: Rc<dyn Fn(&PendingInteraction) -> i32>,
    changed: Rc<dyn Fn()>,
    values: Rc<RefCell<HashMap<String, Entry>>>,
}

impl PendingInteractionDomain {
    pub fn new(
        precedence: impl Fn(&PendingInteraction) -> i32 + 'static,
        changed: impl Fn() + 'static,
    ) -> Self {
        Self {
            precedence: Rc::new(precedence),
            changed: Rc::new(changed),
            values: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    pub fn precedence(&self, interaction: &PendingInteraction) -> i32 {
        (self.precedence)(interaction)
    }

    pub fn values_snapshot(&self) -> Vec<PendingInteraction> {
        self.values
            .borrow()
            .values()
            .map(|entry| entry.interaction.clone())
            .collect()
    }

    pub fn publish(
        &self,
        interaction: PendingInteraction,
        delegate: PendingInteractionDelegate,
    ) -> Result<PendingInteractionGuard, String> {
        if self.values.borrow().contains_key(&interaction.key) {
            return Err(format!(
                "ui-session: duplicate pending interaction key '{}'",
                interaction.key
            ));
        }
        self.values.borrow_mut().insert(
            interaction.key.clone(),
            Entry {
                interaction: interaction.clone(),
                delegate,
            },
        );
        (self.changed)();
        Ok(PendingInteractionGuard {
            key: interaction.key,
            values: Rc::clone(&self.values),
            changed: Rc::clone(&self.changed),
            active: Rc::new(RefCell::new(true)),
        })
    }

    /// Remove every pending value and return the operations that settle their owners.
    pub fn release(&self) -> Vec<PendingInteractionDelegate> {
        let entries = std::mem::take(&mut *self.values.borrow_mut());
        entries.into_values().map(|entry| entry.delegate).collect()
    }
}

/// Idempotent removal handle returned by publication.
pub struct PendingInteractionGuard {
    key: String,
    values: Rc<RefCell<HashMap<String, Entry>>>,
    changed: Rc<dyn Fn()>,
    active: Rc<RefCell<bool>>,
}

impl PendingInteractionGuard {
    pub fn remove(&self) {
        let mut active = self.active.borrow_mut();
        if !*active {
            return;
        }
        *active = false;
        drop(active);
        if self.values.borrow_mut().remove(&self.key).is_some() {
            (self.changed)();
        }
    }
}

impl Drop for PendingInteractionGuard {
    fn drop(&mut self) {
        self.remove();
    }
}

pub type PendingInteractionPublisher = Rc<
    dyn Fn(
        PendingInteraction,
        PendingInteractionDelegate,
    ) -> Result<PendingInteractionGuard, String>,
>;
