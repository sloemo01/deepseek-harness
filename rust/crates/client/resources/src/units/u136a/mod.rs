//! Resource provider lifetimes and stable per-address snapshots.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, btree_map::Entry},
    rc::{Rc, Weak},
};

use dsh_prelude::tracing;
use dsh_ui_prelude::gpui::http_client::Url;

mod stream;
pub use stream::LocalProvider;

pub const RESOURCE_SCHEME: &str = "dsh-resource";

pub fn protocol_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    if url.scheme() != RESOURCE_SCHEME {
        return None;
    }
    url.host_str()
        .filter(|host| !host.is_empty())
        .map(str::to_lowercase)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Snapshot<V, E> {
    None,
    Loading,
    Live(Rc<V>),
    Failed { last: Option<Rc<V>>, failure: E },
}

pub struct Lease(Option<Box<dyn FnOnce()>>);

impl Lease {
    pub fn new(dispose: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(dispose)))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

pub trait Provider<V, E> {
    fn open(&self, address: &str, sink: StreamSink<V, E>) -> Lease;
}

pub struct StreamSink<V, E> {
    source: Weak<Source<V, E>>,
    stream: Weak<Stream>,
}

struct Stream {
    provider_id: u64,
    finished: Cell<bool>,
    lease: RefCell<Option<Lease>>,
}

impl<V, E> StreamSink<V, E> {
    pub fn send(&self, frame: Result<V, E>) {
        let Some(stream) = self
            .stream
            .upgrade()
            .filter(|stream| !stream.finished.get())
        else {
            return;
        };
        let Some(source) = self.source.upgrade() else {
            return;
        };
        if !source
            .stream
            .borrow()
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, &stream))
        {
            return;
        }
        let next = match frame {
            Ok(value) => Snapshot::Live(Rc::new(value)),
            Err(failure) => {
                let snapshot = source.snapshot();
                let last = match snapshot.as_ref() {
                    Snapshot::Live(value) => Some(value.clone()),
                    Snapshot::Failed { last, .. } => last.clone(),
                    _ => None,
                };
                Snapshot::Failed { last, failure }
            }
        };
        source.publish(next);
    }

    pub fn finish(&self) {
        if let Some(stream) = self.stream.upgrade() {
            stream.finished.set(true);
        }
    }
}

type Providers<V, E> = BTreeMap<String, (u64, Rc<dyn Provider<V, E>>)>;
type Records<V, E> = BTreeMap<String, Rc<Source<V, E>>>;

struct RegistryInner<V, E> {
    next_provider: Cell<u64>,
    providers: RefCell<Providers<V, E>>,
    records: RefCell<Records<V, E>>,
}

pub struct Registry<V, E>(Rc<RegistryInner<V, E>>);

impl<V, E> Default for Registry<V, E> {
    fn default() -> Self {
        Self(Rc::new(RegistryInner {
            next_provider: Cell::new(0),
            providers: RefCell::default(),
            records: RefCell::default(),
        }))
    }
}

impl<V: 'static, E: 'static> Registry<V, E> {
    pub fn register(
        &self,
        protocol: String,
        provider: Rc<dyn Provider<V, E>>,
    ) -> Result<Lease, String> {
        let id = self.0.next_provider.get();
        match self.0.providers.borrow_mut().entry(protocol.clone()) {
            Entry::Occupied(_) => {
                return Err(format!(
                    "resources: protocol \"{protocol}\" already has a provider"
                ));
            }
            Entry::Vacant(slot) => {
                slot.insert((id, provider));
            }
        }
        self.0.next_provider.set(id + 1);
        for record in self.0.records_of(&protocol) {
            record.reconcile();
        }
        let registry = Rc::downgrade(&self.0);
        Ok(Lease::new(move || {
            if let Some(registry) = registry.upgrade() {
                let provider = registry.providers.borrow_mut().remove(&protocol);
                for record in registry.records_of(&protocol) {
                    if record
                        .stream
                        .borrow()
                        .as_ref()
                        .is_some_and(|stream| stream.provider_id == id)
                    {
                        record.stop();
                    }
                    record.reconcile();
                }
                drop(provider);
            }
        }))
    }

    pub fn source(&self, address: &str) -> Rc<Source<V, E>> {
        let mut records = self.0.records.borrow_mut();
        if let Some(source) = records.get(address) {
            return source.clone();
        }
        let protocol = protocol_of(address);
        let initial = if protocol
            .as_ref()
            .is_some_and(|key| self.0.providers.borrow().contains_key(key))
        {
            Snapshot::Loading
        } else {
            Snapshot::None
        };
        let source = Rc::new(Source {
            registry: Rc::downgrade(&self.0),
            address: address.into(),
            protocol,
            snapshot: RefCell::new(Rc::new(initial)),
            holders: Cell::new(0),
            stream: RefCell::new(None),
            next_id: Cell::new(0),
            observers: RefCell::default(),
        });
        records.insert(address.into(), source.clone());
        source
    }

    pub fn pin(&self, address: &str) -> Lease {
        self.source(address).hold(None)
    }
}

impl<V, E> RegistryInner<V, E> {
    fn records_of(&self, protocol: &str) -> Vec<Rc<Source<V, E>>> {
        self.records
            .borrow()
            .values()
            .filter(|record| record.protocol.as_deref() == Some(protocol))
            .cloned()
            .collect()
    }
}

impl<V, E> Drop for RegistryInner<V, E> {
    fn drop(&mut self) {
        for record in self.records.get_mut().values() {
            record.stop();
            record.idle(false);
        }
    }
}

pub struct Source<V, E> {
    registry: Weak<RegistryInner<V, E>>,
    address: String,
    protocol: Option<String>,
    snapshot: RefCell<Rc<Snapshot<V, E>>>,
    holders: Cell<usize>,
    stream: RefCell<Option<Rc<Stream>>>,
    next_id: Cell<u64>,
    observers: RefCell<BTreeMap<u64, Rc<dyn Fn()>>>,
}

impl<V, E> Source<V, E> {
    pub fn snapshot(&self) -> Rc<Snapshot<V, E>> {
        self.snapshot.borrow().clone()
    }

    fn publish(&self, snapshot: Snapshot<V, E>) {
        self.snapshot.replace(Rc::new(snapshot));
        let ids: Vec<_> = self.observers.borrow().keys().copied().collect();
        for id in ids {
            let observer = self.observers.borrow().get(&id).cloned();
            if let Some(observer) = observer
                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| observer())).is_err()
            {
                tracing::error!("resource snapshot observer panicked");
            }
        }
    }

    fn idle(&self, available: bool) {
        match (&*self.snapshot(), available) {
            (Snapshot::Loading, true) | (Snapshot::None, false) => {}
            (_, true) => self.publish(Snapshot::Loading),
            (_, false) => self.publish(Snapshot::None),
        }
    }

    fn stop(&self) {
        let stream = self.stream.borrow_mut().take();
        if let Some(stream) = stream {
            stream.finished.set(true);
            let lease = stream.lease.borrow_mut().take();
            drop(lease);
        }
    }
}

impl<V: 'static, E: 'static> Source<V, E> {
    pub fn subscribe(self: &Rc<Self>, observer: impl Fn() + 'static) -> Lease {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.observers.borrow_mut().insert(id, Rc::new(observer));
        self.hold(Some(id))
    }

    fn hold(self: &Rc<Self>, observer: Option<u64>) -> Lease {
        let holders = self.holders.get();
        self.holders.set(holders + 1);
        if holders == 0 {
            self.reconcile();
        }
        let source = self.clone();
        Lease::new(move || {
            if let Some(id) = observer {
                source.observers.borrow_mut().remove(&id);
            }
            let holders = source.holders.get() - 1;
            source.holders.set(holders);
            if holders == 0 {
                source.stop();
                source.reconcile();
            }
        })
    }

    fn provider(&self) -> Option<(u64, Rc<dyn Provider<V, E>>)> {
        let registry = self.registry.upgrade()?;
        registry
            .providers
            .borrow()
            .get(self.protocol.as_ref()?)
            .cloned()
    }

    fn reconcile(self: &Rc<Self>) {
        let provider = self.provider();
        let Some((id, provider)) = provider else {
            self.idle(false);
            return;
        };
        if self.holders.get() == 0 {
            self.idle(true);
        } else if self.stream.borrow().is_none() {
            let stream = Rc::new(Stream {
                provider_id: id,
                finished: Cell::new(false),
                lease: RefCell::new(None),
            });
            self.stream.replace(Some(stream.clone()));
            self.idle(true);
            if !stream.finished.get() {
                let lease = provider.open(
                    &self.address,
                    StreamSink {
                        source: Rc::downgrade(self),
                        stream: Rc::downgrade(&stream),
                    },
                );
                if self
                    .stream
                    .borrow()
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &stream))
                {
                    stream.lease.replace(Some(lease));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Feed = StreamSink<String, &'static str>;
    const ADDRESS: &str = "dsh-resource://feed/item";

    #[derive(Default)]
    struct Script {
        opened: RefCell<Vec<Feed>>,
        closed: Rc<Cell<usize>>,
    }

    impl Provider<String, &'static str> for Script {
        fn open(&self, _: &str, sink: Feed) -> Lease {
            self.opened.borrow_mut().push(sink);
            let closed = self.closed.clone();
            Lease::new(move || closed.set(closed.get() + 1))
        }
    }

    #[test]
    fn addresses_use_the_parsed_host_and_ignore_other_schemes() {
        assert_eq!(
            protocol_of("DSH-RESOURCE://File/session/s1/a").as_deref(),
            Some("file")
        );
        for address in [
            "",
            "/a",
            "dsh-resource:///no-host",
            "sidebar://guide",
            "dsh-resource://foo bar/path",
        ] {
            assert_eq!(protocol_of(address), None);
        }
    }

    #[test]
    fn provider_changes_reuse_the_same_source_and_discard_late_frames() {
        let registry = Registry::default();
        let source = registry.source(ADDRESS);
        let pin = registry.pin(ADDRESS);
        let provider = Rc::new(Script::default());
        assert_eq!(*source.snapshot(), Snapshot::None);
        let registration = registry.register("feed".into(), provider.clone()).unwrap();
        assert_eq!(*source.snapshot(), Snapshot::Loading);
        {
            let feeds = provider.opened.borrow();
            feeds[0].send(Ok("first".into()));
            feeds[0].send(Err("failed"));
        }
        assert_eq!(
            *source.snapshot(),
            Snapshot::Failed {
                last: Some(Rc::new("first".into())),
                failure: "failed"
            }
        );
        let subscriber = source.subscribe(|| {});
        drop(pin);
        assert_eq!(provider.closed.get(), 0);
        drop(registration);
        assert_eq!(provider.closed.get(), 1);
        provider.opened.borrow()[0].send(Ok("late".into()));
        assert_eq!(*source.snapshot(), Snapshot::None);
        let _registration = registry.register("feed".into(), provider.clone()).unwrap();
        assert!(Rc::ptr_eq(&registry.source(ADDRESS), &source));
        provider.opened.borrow()[1].send(Ok("second".into()));
        provider.opened.borrow()[1].finish();
        assert_eq!(*source.snapshot(), Snapshot::Live(Rc::new("second".into())));
        drop(subscriber);
        assert_eq!(*source.snapshot(), Snapshot::Loading);
        assert_eq!(provider.closed.get(), 2);
    }
}
