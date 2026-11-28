//! Client-facing changes service: lens descriptions, annotation sources,
//! resource addresses, and the right-sidebar opening contract.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::units::u044::types::{DiffSide, ForgeExtensionState, ForgeLensId, SessionId};
use crate::units::u048a::changes_address::{ChangesTarget, changes_address, parse_changes_address};

pub type Listener = Arc<dyn Fn() + Send + Sync>;
pub type Unsubscribe = Box<dyn FnOnce() + Send>;

/// Minimal native projection of the client observable contract. Snapshot reads
/// are synchronous and subscribers are notified after committed mutations.
#[derive(Clone)]
pub struct HostObservable<T> {
    snapshot: Arc<dyn Fn() -> T + Send + Sync>,
    subscribe: Arc<dyn Fn(Listener) -> Unsubscribe + Send + Sync>,
}

impl<T> HostObservable<T> {
    pub fn new(
        snapshot: impl Fn() -> T + Send + Sync + 'static,
        subscribe: impl Fn(Listener) -> Unsubscribe + Send + Sync + 'static,
    ) -> Self {
        Self {
            snapshot: Arc::new(snapshot),
            subscribe: Arc::new(subscribe),
        }
    }

    pub fn constant(value: T) -> Self
    where
        T: Clone + Send + Sync + 'static,
    {
        Self::new(move || value.clone(), |_| Box::new(|| {}))
    }

    pub fn snapshot(&self) -> T {
        (self.snapshot)()
    }

    pub fn subscribe(&self, listener: Listener) -> Unsubscribe {
        (self.subscribe)(listener)
    }
}

/// Navigation parameters accepted by a changes resource.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangesParams {
    pub path: Option<String>,
    pub lens: Option<String>,
}

/// Title of a Host lens, localized whenever the view draws it.
#[derive(Clone)]
pub struct ForgeLensDescription {
    pub id: ForgeLensId,
    pub title: Arc<dyn Fn() -> String + Send + Sync>,
    pub order: Option<f64>,
}

/// Inclusive line range on a diff side, or the whole file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeAnnotationPlace {
    Line {
        side: DiffSide,
        start_line: u32,
        end_line: u32,
    },
    File,
}

/// Version identity preserving the TypeScript `string | number` union.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ForgeAnnotationVersion {
    Text(String),
    Number(i64),
}

/// One keyed line annotation supplied by a client plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeLineAnnotation {
    pub key: String,
    pub place: ForgeAnnotationPlace,
    pub digest: Option<String>,
    pub version: ForgeAnnotationVersion,
}

pub type AnnotationMap = HashMap<String, Vec<ForgeLineAnnotation>>;

/// A client plugin's source of line annotations for one changes target.
#[derive(Clone)]
pub struct ForgeAnnotationSource {
    pub id: String,
    pub order: Option<f64>,
    pub observe: Arc<dyn Fn(ChangesTarget) -> HostObservable<AnnotationMap> + Send + Sync>,
}

/// Right-sidebar capability consumed by the service.
pub trait ForgeChangesSidebar: Send + Sync {
    fn mounted(&self) -> Option<SessionId>;
    fn open_resource(&self, address: &str, params: Option<ChangesParams>);
}

fn position_of(order: Option<f64>) -> f64 {
    order.unwrap_or(0.0)
}

pub trait OrderedEntry: Clone + Send + Sync + 'static {
    fn id(&self) -> &str;
    fn order(&self) -> Option<f64>;
}

impl OrderedEntry for ForgeLensDescription {
    fn id(&self) -> &str {
        &self.id
    }
    fn order(&self) -> Option<f64> {
        self.order
    }
}

impl OrderedEntry for ForgeAnnotationSource {
    fn id(&self) -> &str {
        &self.id
    }
    fn order(&self) -> Option<f64> {
        self.order
    }
}

struct Slot<T> {
    token: u64,
    entry: T,
}

struct OrderedState<T> {
    slots: Vec<Slot<T>>,
    listeners: Vec<Listener>,
    next_token: u64,
}

/// Entries retained by registration identity and published sorted by `order`.
/// Equal positions keep registration order because Rust's slice sort is stable.
pub struct OrderedEntries<T: OrderedEntry> {
    what: &'static str,
    state: Arc<Mutex<OrderedState<T>>>,
}

impl<T: OrderedEntry> Clone for OrderedEntries<T> {
    fn clone(&self) -> Self {
        Self {
            what: self.what,
            state: Arc::clone(&self.state),
        }
    }
}

impl<T: OrderedEntry> OrderedEntries<T> {
    pub fn new(what: &'static str) -> Self {
        Self {
            what,
            state: Arc::new(Mutex::new(OrderedState {
                slots: Vec::new(),
                listeners: Vec::new(),
                next_token: 0,
            })),
        }
    }

    pub fn snapshot(&self) -> Vec<T> {
        self.state
            .lock()
            .expect("ordered entries lock")
            .slots
            .iter()
            .map(|slot| slot.entry.clone())
            .collect()
    }

    pub fn observable(&self) -> HostObservable<Vec<T>> {
        let state = Arc::clone(&self.state);
        let subscribe_state = Arc::clone(&self.state);
        HostObservable::new(
            move || {
                state
                    .lock()
                    .expect("ordered entries lock")
                    .slots
                    .iter()
                    .map(|slot| slot.entry.clone())
                    .collect()
            },
            move |listener| {
                subscribe_state
                    .lock()
                    .expect("ordered entries lock")
                    .listeners
                    .push(listener.clone());
                let state = Arc::clone(&subscribe_state);
                Box::new(move || {
                    state
                        .lock()
                        .expect("ordered entries lock")
                        .listeners
                        .retain(|item| !Arc::ptr_eq(item, &listener));
                })
            },
        )
    }

    /// Add an entry and return the disposer that withdraws exactly this
    /// registration, even if another entry later reuses its identity.
    pub fn add(&self, entry: T) -> Result<Unsubscribe, String> {
        let (listeners, token) = {
            let mut state = self.state.lock().expect("ordered entries lock");
            if state.slots.iter().any(|slot| slot.entry.id() == entry.id()) {
                return Err(format!(
                    "forge-panel: a {} {:?} is already registered",
                    self.what,
                    entry.id()
                ));
            }
            let token = state.next_token;
            state.next_token += 1;
            state.slots.push(Slot { token, entry });
            state.slots.sort_by(|a, b| {
                position_of(a.entry.order()).total_cmp(&position_of(b.entry.order()))
            });
            (state.listeners.clone(), token)
        };
        for listener in listeners {
            listener();
        }
        let state = Arc::clone(&self.state);
        Ok(Box::new(move || {
            let listeners = {
                let mut state = state.lock().expect("ordered entries lock");
                let before = state.slots.len();
                state.slots.retain(|slot| slot.token != token);
                if state.slots.len() == before {
                    return;
                }
                state.listeners.clone()
            };
            for listener in listeners {
                listener();
            }
        }))
    }
}

/// Tab kinds needed by consumers of the changes face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeChangesKinds {
    pub changes: String,
}

/// Native equivalent of `ctx.forgeChanges`.
pub struct ForgeChangesService {
    sidebar: Arc<dyn ForgeChangesSidebar>,
    pub extensions: HostObservable<Option<ForgeExtensionState>>,
    pub kinds: ForgeChangesKinds,
    pub lenses: HostObservable<Vec<ForgeLensDescription>>,
    pub annotation_sources: HostObservable<Vec<ForgeAnnotationSource>>,
    lens_entries: OrderedEntries<ForgeLensDescription>,
    source_entries: OrderedEntries<ForgeAnnotationSource>,
}

impl ForgeChangesService {
    pub fn new(
        sidebar: Arc<dyn ForgeChangesSidebar>,
        extensions: HostObservable<Option<ForgeExtensionState>>,
        kinds: ForgeChangesKinds,
    ) -> Self {
        let lens_entries = OrderedEntries::new("lens description");
        let source_entries = OrderedEntries::new("annotation source");
        Self {
            sidebar,
            extensions,
            kinds,
            lenses: lens_entries.observable(),
            annotation_sources: source_entries.observable(),
            lens_entries,
            source_entries,
        }
    }

    /// Mint the address of a changes view.
    pub fn address(&self, target: &ChangesTarget) -> String {
        changes_address(target)
    }

    /// Read the Session and source back out of a changes address.
    pub fn parse(&self, address: &str) -> Option<ChangesTarget> {
        parse_changes_address(address)
    }

    /// Open or reveal a changes view in the shown Session's sidebar.
    pub fn open(
        &self,
        target: &ChangesTarget,
        params: Option<ChangesParams>,
    ) -> Result<(), String> {
        if self.sidebar.mounted() != Some(target.session_id.clone()) {
            return Err(format!(
                "forge-panel: Session {} is not the Session the sidebar shows",
                target.session_id
            ));
        }
        self.sidebar.open_resource(&changes_address(target), params);
        Ok(())
    }

    /// Describe the title of a Host lens.
    pub fn describe_lens(&self, description: ForgeLensDescription) -> Result<Unsubscribe, String> {
        self.lens_entries.add(description)
    }

    /// Register a line annotation source.
    pub fn register_annotations(
        &self,
        source: ForgeAnnotationSource,
    ) -> Result<Unsubscribe, String> {
        self.source_entries.add(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u048a::changes_address::ChangesSource;

    struct Sidebar {
        mounted: Option<String>,
        opened: Mutex<Vec<(String, Option<ChangesParams>)>>,
    }
    impl ForgeChangesSidebar for Sidebar {
        fn mounted(&self) -> Option<SessionId> {
            self.mounted.clone()
        }
        fn open_resource(&self, address: &str, params: Option<ChangesParams>) {
            self.opened
                .lock()
                .expect("opened lock")
                .push((address.to_string(), params));
        }
    }

    #[test]
    fn orders_entries_and_disposes_exact_registration() {
        let entries = OrderedEntries::<ForgeLensDescription>::new("lens description");
        let description = |id: &str, order| {
            let title = id.to_string();
            ForgeLensDescription {
                id: id.into(),
                title: Arc::new(move || title.clone()),
                order,
            }
        };
        let dispose = entries.add(description("z", Some(2.0))).expect("add z");
        entries.add(description("a", None)).expect("add a");
        assert_eq!(
            entries
                .snapshot()
                .iter()
                .map(|x| x.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "z"]
        );
        assert!(entries.add(description("a", None)).is_err());
        dispose();
        assert_eq!(entries.snapshot().len(), 1);
    }

    #[test]
    fn opens_only_the_mounted_session() {
        let sidebar = Arc::new(Sidebar {
            mounted: Some("s".into()),
            opened: Mutex::new(vec![]),
        });
        let service = ForgeChangesService::new(
            sidebar.clone(),
            HostObservable::constant(None),
            ForgeChangesKinds {
                changes: "forge-changes".into(),
            },
        );
        let target = ChangesTarget {
            session_id: "s".into(),
            source: ChangesSource::Local,
        };
        service.open(&target, None).expect("mounted session");
        assert_eq!(sidebar.opened.lock().expect("opened lock").len(), 1);
        let other = ChangesTarget {
            session_id: "other".into(),
            source: ChangesSource::Local,
        };
        assert!(service.open(&other, None).is_err());
    }
}
