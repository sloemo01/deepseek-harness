//! Native renderer's slot ownership and dispatch registry.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::{Rc, Weak},
};

pub const ROOT: &str = "root";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Single,
    List,
    Keyed,
    Chain,
    Hoc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Root,
    SessionMaybe,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub scope: Scope,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub id: Option<String>,
    pub key: Option<String>,
    pub order: i32,
    pub priority: i32,
    pub children: BTreeMap<String, Spec>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Undeclared(String),
    AlreadyDeclared(String),
    MissingId,
    MissingKey,
    Occupied,
    StaleAuthorization,
    NotOwned(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub struct Id(u64);

pub struct Registration<T> {
    registry: Weak<RefCell<State<T>>>,
    id: Id,
}

impl<T> Drop for Registration<T> {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            let mut dropped = Vec::new();
            registry.borrow_mut().remove(self.id, &mut dropped);
        }
    }
}

pub struct Entry<T> {
    pub id: Id,
    pub value: Rc<T>,
}

pub struct Dispatch<T> {
    pub spec: Spec,
    pub entries: Vec<Entry<T>>,
}

struct Stored<T> {
    slot: String,
    options: Options,
    abdicated: bool,
    value: Rc<T>,
}

struct Slot {
    spec: Spec,
    owner: Option<Id>,
    entries: Vec<Id>,
}

struct State<T> {
    slots: BTreeMap<String, Slot>,
    entries: BTreeMap<Id, Stored<T>>,
    next: u64,
    revision: u64,
}

impl<T> State<T> {
    fn remove(&mut self, id: Id, dropped: &mut Vec<Stored<T>>) {
        let Some(entry) = self.entries.remove(&id) else {
            return;
        };
        if let Some(slot) = self.slots.get_mut(&entry.slot) {
            slot.entries.retain(|candidate| *candidate != id);
        }
        for name in entry.options.children.keys() {
            if let Some(slot) = self.slots.remove(name) {
                for child in slot.entries {
                    self.remove(child, dropped);
                }
            }
        }
        dropped.push(entry);
        self.revision += 1;
    }

    fn dispatch(
        &self,
        name: &str,
        key: Option<&str>,
        session_bound: bool,
    ) -> Result<Dispatch<T>, Error> {
        let slot = self
            .slots
            .get(name)
            .ok_or_else(|| Error::Undeclared(name.into()))?;
        let spec = slot.spec;
        let mut result = Dispatch {
            spec,
            entries: Vec::new(),
        };
        if spec.scope == Scope::Session && !session_bound {
            return Ok(result);
        }
        let mut candidates: Vec<_> = slot
            .entries
            .iter()
            .copied()
            .filter_map(|id| {
                let stored = self.entries.get(&id)?;
                if stored.abdicated {
                    return None;
                }
                match spec.kind {
                    Kind::Keyed if stored.options.key.as_deref() != key => None,
                    Kind::Hoc
                        if stored.options.key.is_some() && stored.options.key.as_deref() != key =>
                    {
                        None
                    }
                    _ => Some((id, stored)),
                }
            })
            .collect();
        candidates.sort_by_key(|(id, stored)| (stored.options.priority, *id));
        match spec.kind {
            Kind::Single | Kind::Keyed => candidates.truncate(1),
            Kind::List => {
                let mut seen = BTreeSet::new();
                candidates.retain(|(_, stored)| seen.insert(stored.options.id.as_deref()));
                candidates.sort_by_key(|(id, stored)| {
                    (stored.options.order, stored.options.priority, *id)
                });
            }
            Kind::Hoc => {
                let mut seen = BTreeSet::new();
                candidates.retain(|(_, stored)| {
                    seen.insert((stored.options.key.as_deref(), stored.options.id.as_deref()))
                });
                let exact: BTreeSet<_> = candidates
                    .iter()
                    .filter(|(_, stored)| stored.options.key.is_some())
                    .map(|(_, stored)| stored.options.id.as_deref())
                    .collect();
                candidates.retain(|(_, stored)| {
                    stored.options.key.is_some() || !exact.contains(&stored.options.id.as_deref())
                });
                candidates.sort_by_key(|(id, stored)| {
                    (stored.options.order, stored.options.priority, *id)
                });
            }
            Kind::Chain => {}
        }
        result.entries = candidates
            .into_iter()
            .map(|(id, stored)| Entry {
                id,
                value: stored.value.clone(),
            })
            .collect();
        Ok(result)
    }
}

pub struct Registry<T>(Rc<RefCell<State<T>>>);

impl<T> Default for Registry<T> {
    fn default() -> Self {
        let root = Slot {
            spec: Spec {
                kind: Kind::Single,
                scope: Scope::Root,
            },
            owner: None,
            entries: Vec::new(),
        };
        Self(Rc::new(RefCell::new(State {
            slots: BTreeMap::from([(ROOT.into(), root)]),
            entries: BTreeMap::new(),
            next: 0,
            revision: 0,
        })))
    }
}

impl<T> Registry<T> {
    pub fn revision(&self) -> u64 {
        self.0.borrow().revision
    }

    pub fn spec(&self, name: &str) -> Option<Spec> {
        self.0.borrow().slots.get(name).map(|slot| slot.spec)
    }

    pub fn register(
        &self,
        name: &str,
        options: Options,
        value: T,
    ) -> Result<Registration<T>, Error> {
        let mut state = self.0.borrow_mut();
        let slot = state
            .slots
            .get(name)
            .ok_or_else(|| Error::Undeclared(name.into()))?;
        let kind = slot.spec.kind;
        if matches!(kind, Kind::List | Kind::Hoc) && options.id.is_none() {
            return Err(Error::MissingId);
        }
        if kind == Kind::Keyed && options.key.is_none() {
            return Err(Error::MissingKey);
        }
        let occupied = slot.entries.iter().any(|id| {
            let other = &state.entries[id].options;
            options.priority == other.priority
                && match kind {
                    Kind::Single => true,
                    Kind::List => options.id == other.id,
                    Kind::Keyed => options.key == other.key,
                    Kind::Hoc => options.key == other.key && options.id == other.id,
                    Kind::Chain => false,
                }
        });
        if occupied {
            return Err(Error::Occupied);
        }
        for child in options.children.keys() {
            if state.slots.contains_key(child) {
                return Err(Error::AlreadyDeclared(child.clone()));
            }
        }
        let id = Id(state.next);
        state.next += 1;
        for (child, spec) in &options.children {
            state.slots.insert(
                child.clone(),
                Slot {
                    spec: *spec,
                    owner: Some(id),
                    entries: Vec::new(),
                },
            );
        }
        state.slots.get_mut(name).unwrap().entries.push(id);
        state.entries.insert(
            id,
            Stored {
                slot: name.into(),
                options,
                abdicated: false,
                value: Rc::new(value),
            },
        );
        state.revision += 1;
        Ok(Registration {
            registry: Rc::downgrade(&self.0),
            id,
        })
    }

    pub fn root(&self) -> Dispatch<T> {
        self.0
            .borrow()
            .dispatch(ROOT, None, false)
            .expect("root is always declared")
    }

    pub fn child(
        &self,
        owner: &Entry<T>,
        name: &str,
        key: Option<&str>,
        session_bound: bool,
    ) -> Result<Dispatch<T>, Error> {
        let state = self.0.borrow();
        if !state
            .entries
            .get(&owner.id)
            .is_some_and(|entry| Rc::ptr_eq(&entry.value, &owner.value) && !entry.abdicated)
        {
            return Err(Error::StaleAuthorization);
        }
        if state.slots.get(name).and_then(|slot| slot.owner) != Some(owner.id) {
            return Err(Error::NotOwned(name.into()));
        }
        state.dispatch(name, key, session_bound)
    }

    pub fn report_crash(&self, crashed: &Entry<T>) -> bool {
        let mut state = self.0.borrow_mut();
        let Some(entry) = state.entries.get(&crashed.id) else {
            return false;
        };
        if entry.abdicated
            || !Rc::ptr_eq(&entry.value, &crashed.value)
            || matches!(state.slots[&entry.slot].spec.kind, Kind::Chain | Kind::Hoc)
        {
            return false;
        }
        state.entries.get_mut(&crashed.id).unwrap().abdicated = true;
        state.revision += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadowing_promotes_the_next_entry_and_disposal_collapses_children() {
        let registry = Registry::default();
        let fallback = registry
            .register(
                ROOT,
                Options {
                    priority: 10,
                    ..Options::default()
                },
                "fallback",
            )
            .unwrap();
        let main = registry
            .register(
                ROOT,
                Options {
                    children: BTreeMap::from([(
                        "owner.list".into(),
                        Spec {
                            kind: Kind::List,
                            scope: Scope::Session,
                        },
                    )]),
                    ..Options::default()
                },
                "root",
            )
            .unwrap();
        let owner = registry.root().entries.pop().unwrap();
        let a = registry
            .register(
                "owner.list",
                Options {
                    id: Some("a".into()),
                    order: 3,
                    ..Options::default()
                },
                "a",
            )
            .unwrap();
        let b = registry
            .register(
                "owner.list",
                Options {
                    id: Some("b".into()),
                    order: 2,
                    ..Options::default()
                },
                "b",
            )
            .unwrap();
        assert!(
            registry
                .child(&owner, "owner.list", None, false)
                .unwrap()
                .entries
                .is_empty()
        );
        let rendered = registry.child(&owner, "owner.list", None, true).unwrap();
        assert_eq!(
            rendered
                .entries
                .iter()
                .map(|entry| *entry.value)
                .collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert!(registry.report_crash(&owner));
        assert_eq!(*registry.root().entries[0].value, "fallback");
        drop(main);
        assert_eq!(registry.spec("owner.list"), None);
        assert!(matches!(
            registry.child(&owner, "owner.list", None, true),
            Err(Error::StaleAuthorization)
        ));
        let revision = registry.revision();
        drop((a, b));
        assert_eq!(registry.revision(), revision);
        drop(fallback);
        assert!(registry.root().entries.is_empty());
    }

    #[test]
    fn hoc_exact_rows_replace_wildcards_and_keep_layer_order() {
        let registry = Registry::default();
        let _owner = registry
            .register(
                ROOT,
                Options {
                    children: BTreeMap::from([(
                        "layer".into(),
                        Spec {
                            kind: Kind::Hoc,
                            scope: Scope::Root,
                        },
                    )]),
                    ..Options::default()
                },
                "root",
            )
            .unwrap();
        let owner = registry.root().entries.pop().unwrap();
        let register = |id: &str, key: Option<&str>, order, value| {
            registry
                .register(
                    "layer",
                    Options {
                        id: Some(id.into()),
                        key: key.map(str::to_owned),
                        order,
                        ..Options::default()
                    },
                    value,
                )
                .unwrap()
        };
        let _layers = (
            register("same", None, 0, "default"),
            register("same", Some("chat"), 5, "exact"),
            register("other", None, 2, "wildcard"),
        );
        let values = |key| {
            registry
                .child(&owner, "layer", key, false)
                .unwrap()
                .entries
                .into_iter()
                .map(|entry| *entry.value)
                .collect::<Vec<_>>()
        };
        assert_eq!(values(None), ["default", "wildcard"]);
        assert_eq!(values(Some("chat")), ["wildcard", "exact"]);
        let dispatch = registry
            .child(&owner, "layer", Some("chat"), false)
            .unwrap();
        assert!(!registry.report_crash(&dispatch.entries[1]));
        assert_eq!(values(Some("chat")), ["wildcard", "exact"]);
    }
}
