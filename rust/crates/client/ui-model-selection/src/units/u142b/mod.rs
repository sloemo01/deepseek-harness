//! Shared host catalog and per-session model picker.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effort {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reasoning {
    pub efforts: Vec<Effort>,
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model<Badge> {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub reasoning: Option<Reasoning>,
    pub badge: Option<Badge>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider<Badge> {
    pub id: String,
    pub name: String,
    pub models: Vec<Model<Badge>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderFailure {
    pub id: String,
    pub name: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog<Badge> {
    pub default: Selection,
    pub groups: Vec<Provider<Badge>>,
    pub failures: Vec<ProviderFailure>,
}

impl<Badge> Catalog<Badge> {
    pub fn ordered_groups(&self) -> Vec<&Provider<Badge>> {
        let mut groups: Vec<_> = self.groups.iter().collect();
        groups.sort_by_key(|provider| match provider.id.as_str() {
            "deepseek-account" => 0,
            "deepseek-official" => 1,
            _ => 2,
        });
        groups
    }

    fn routable(&self, selection: &Selection) -> bool {
        self.groups.iter().any(|group| {
            group.id == selection.provider
                && group.models.iter().any(|model| model.id == selection.model)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Ready,
    Waiting,
    Request(Ticket),
}

pub struct Directory<Badge, E> {
    value: Option<Catalog<Badge>>,
    error: Option<E>,
    epoch: u64,
    pending: Option<Ticket>,
    fresh: bool,
    reasoning: BTreeMap<(String, String), Option<Reasoning>>,
}

impl<Badge, E> Default for Directory<Badge, E> {
    fn default() -> Self {
        Self {
            value: None,
            error: None,
            epoch: 0,
            pending: None,
            fresh: false,
            reasoning: BTreeMap::new(),
        }
    }
}

impl<Badge, E> Directory<Badge, E> {
    pub fn catalog(&self) -> Option<&Catalog<Badge>> {
        self.value.as_ref()
    }
    pub fn error(&self) -> Option<&E> {
        self.error.as_ref()
    }

    pub fn load(&mut self) -> Load {
        if self.fresh {
            return Load::Ready;
        }
        if self.pending.is_some() {
            return Load::Waiting;
        }
        self.epoch += 1;
        let ticket = Ticket(self.epoch);
        self.pending = Some(ticket);
        self.error = None;
        Load::Request(ticket)
    }

    pub fn refresh(&mut self) -> Load {
        self.pending = None;
        self.fresh = false;
        self.load()
    }

    pub fn reset(&mut self) -> Load {
        self.value = None;
        self.reasoning.clear();
        self.refresh()
    }

    pub fn settle(&mut self, ticket: Ticket, reply: Result<Catalog<Badge>, E>) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.pending = None;
        match reply {
            Ok(catalog) => {
                for group in &catalog.groups {
                    for model in &group.models {
                        self.reasoning.insert(
                            (group.id.clone(), model.id.clone()),
                            model.reasoning.clone(),
                        );
                    }
                }
                self.value = Some(catalog);
                self.fresh = true;
            }
            Err(error) => self.error = Some(error),
        }
        true
    }

    pub fn resolve<'a>(
        &'a self,
        projected: Option<&'a Projection>,
        previous: Option<&'a Selection>,
    ) -> Resolved<'a> {
        let intended = projected
            .and_then(|value| value.next.as_ref())
            .or_else(|| self.value.as_ref().map(|catalog| &catalog.default));
        let reasoning = intended
            .and_then(|value| {
                self.reasoning
                    .get(&(value.provider.clone(), value.model.clone()))
            })
            .and_then(Option::as_ref);
        let effort = intended
            .and_then(|value| value.reasoning_effort.as_deref())
            .or_else(|| reasoning.and_then(|value| value.default_effort.as_deref()));
        let caption = effort.map(|id| {
            reasoning
                .and_then(|value| value.efforts.iter().find(|level| level.id == id))
                .map_or(id, |level| level.name.as_str())
        });
        let resolved = self.fresh && projected.is_some();
        let current = if resolved {
            intended
        } else {
            previous.filter(|_| self.value.is_some())
        };
        Resolved {
            current,
            retained_effort: caption,
            routable: intended
                .zip(self.value.as_ref())
                .filter(|_| resolved)
                .map(|(selection, catalog)| catalog.routable(selection)),
        }
    }
}

#[derive(Default)]
pub struct Projection {
    pub next: Option<Selection>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Resolved<'a> {
    pub current: Option<&'a Selection>,
    pub retained_effort: Option<&'a str>,
    pub routable: Option<bool>,
}

pub struct Picker<E> {
    epoch: u64,
    pending: Option<(Ticket, Selection)>,
    error: Option<E>,
}

impl<E> Default for Picker<E> {
    fn default() -> Self {
        Self {
            epoch: 0,
            pending: None,
            error: None,
        }
    }
}

impl<E> Picker<E> {
    pub fn pending(&self) -> Option<&Selection> {
        self.pending.as_ref().map(|(_, selection)| selection)
    }
    pub fn error(&self) -> Option<&E> {
        self.error.as_ref()
    }

    pub fn begin(&mut self, selection: Selection, available: bool) -> Option<Ticket> {
        if !available {
            return None;
        }
        self.epoch += 1;
        let ticket = Ticket(self.epoch);
        self.pending = Some((ticket, selection));
        self.error = None;
        Some(ticket)
    }

    pub fn settle(&mut self, ticket: Ticket, reply: Result<(), E>) -> bool {
        if !self.pending.as_ref().is_some_and(|(id, _)| *id == ticket) {
            return false;
        }
        self.pending = None;
        self.error = reply.err();
        true
    }

    pub fn invalidate(&mut self) {
        self.pending = None;
        self.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Selection {
        Selection {
            provider: "deepseek-account".into(),
            model: "next".into(),
            reasoning_effort: None,
        }
    }

    #[test]
    fn refresh_keeps_effort_caption_for_removed_model_but_reset_forgets_it() {
        let mut directory = Directory::<(), ()>::default();
        let Load::Request(first) = directory.load() else {
            panic!("first request");
        };
        assert_eq!(directory.load(), Load::Waiting);
        let mut catalog = Catalog {
            default: saved(),
            groups: vec![Provider {
                id: saved().provider,
                name: "DeepSeek".into(),
                models: vec![Model {
                    id: saved().model,
                    name: "Next".into(),
                    description: None,
                    badge: None,
                    reasoning: Some(Reasoning {
                        efforts: vec![Effort {
                            id: "high".into(),
                            name: "High".into(),
                            description: None,
                        }],
                        default_effort: Some("high".into()),
                    }),
                }],
            }],
            failures: vec![],
        };
        assert!(directory.settle(first, Ok(catalog.clone())));
        let projection = Projection {
            next: Some(saved()),
        };
        assert_eq!(
            directory.resolve(Some(&projection), None).routable,
            Some(true)
        );
        let Load::Request(refresh) = directory.refresh() else {
            panic!("refresh request");
        };
        let old = saved();
        let unresolved = directory.resolve(None, Some(&old));
        assert_eq!(unresolved.current, Some(&old));
        assert_eq!(unresolved.routable, None);
        assert!(!directory.settle(first, Err(())));
        catalog.groups.clear();
        assert!(directory.settle(refresh, Ok(catalog)));
        let view = directory.resolve(Some(&projection), Some(&old));
        assert_eq!(view.routable, Some(false));
        assert_eq!(view.retained_effort, Some("High"));
        directory.reset();
        assert_eq!(
            directory.resolve(Some(&projection), None).retained_effort,
            None
        );
    }

    #[test]
    fn only_latest_picker_settlement_applies_and_never_changes_projection() {
        let mut picker = Picker::<&str>::default();
        assert!(picker.begin(saved(), false).is_none());
        let first = picker.begin(saved(), true).unwrap();
        let latest = picker.begin(saved(), true).unwrap();
        assert!(!picker.settle(first, Err("stale")));
        assert!(picker.pending().is_some());
        assert!(picker.settle(latest, Err("rejected")));
        assert_eq!(picker.error(), Some(&"rejected"));
        assert!(picker.pending().is_none());
    }
}
