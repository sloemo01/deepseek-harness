//! Unit tests of the mounting contract, mirroring
//! `browser-plugin.client.spec.ts`: the contribution's registration metadata,
//! the Host invalidation wiring, and the withdrawal with the fiber.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    task::{Wake, Waker},
};

use super::integration::{
    self, DICTIONARY_LANGUAGES, Disposer, HostEvents, INJECT, LOCALE_NAMESPACE, LocaleRegistry,
    PluginMarketMount, TabRegistry, dictionary_rows,
};
use crate::units::u157a::{
    keys, locales,
    model::{MarketIndexSummary, MarketQuery, MarketSearchResult, PluginDetail, RemoteFailure},
    store::{DiscoverController, DiscoverStatus, NpmFileSource, PluginMarketRemote, RegistryProbe},
};

// ---------------------------------------------------------------------------
// In-memory Remote and executor (the u157a test pattern).
// ---------------------------------------------------------------------------

struct FakeRemote {
    list_calls: Rc<Cell<u32>>,
}

#[dsh_prelude::async_trait(?Send)]
impl PluginMarketRemote for FakeRemote {
    async fn list_indexes(&self) -> Result<Vec<MarketIndexSummary>, RemoteFailure> {
        self.list_calls.set(self.list_calls.get() + 1);
        Ok(Vec::new())
    }

    async fn search(
        &self,
        _url: &str,
        _query: MarketQuery,
    ) -> Result<MarketSearchResult, RemoteFailure> {
        Err(RemoteFailure::new("test/unused", "unused"))
    }

    async fn set_indexes(&self, _urls: Vec<String>) -> Result<(), RemoteFailure> {
        Ok(())
    }

    async fn read_entry_detail(
        &self,
        _url: &str,
        _name: &str,
        _version: &str,
        _language: &str,
        _refresh: bool,
        _npm_file_sources: &[NpmFileSource],
    ) -> Result<PluginDetail, RemoteFailure> {
        Ok(PluginDetail::None)
    }
}

struct FakeProbe;

#[dsh_prelude::async_trait(?Send)]
impl RegistryProbe for FakeProbe {
    async fn fastest(&self) -> Result<String, RemoteFailure> {
        Ok("https://registry.npmjs.org/".to_owned())
    }
}

struct TestSpawn {
    queue: RefCell<Vec<std::pin::Pin<Box<dyn Future<Output = ()>>>>>,
}

impl TestSpawn {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            queue: RefCell::new(Vec::new()),
        })
    }

    fn spawn_slot(self: &Rc<Self>) -> crate::units::u157a::store::Spawn {
        let this = Rc::clone(self);
        Rc::new(move |future| this.queue.borrow_mut().push(future))
    }

    fn run(&self) {
        struct Noop;
        impl Wake for Noop {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(Noop));
        let mut context = std::task::Context::from_waker(&waker);
        for _ in 0..1024 {
            let task = self.queue.borrow_mut().pop();
            let Some(mut task) = task else { return };
            if task.as_mut().poll(&mut context).is_pending() {
                panic!("test read pended without settling");
            }
        }
        panic!("test reads did not settle within the poll bound");
    }
}

// ---------------------------------------------------------------------------
// Facade fakes.
// ---------------------------------------------------------------------------

struct FakeLocale {
    registrations: Rc<RefCell<Vec<(&'static str, usize)>>>,
    withdrawn: Rc<Cell<u32>>,
}

impl LocaleRegistry for FakeLocale {
    fn register(
        &self,
        namespace: &'static str,
        rows: Vec<(&'static str, &'static str, &'static str)>,
    ) -> Disposer {
        self.registrations
            .borrow_mut()
            .push((namespace, rows.len()));
        let withdrawn = self.withdrawn.clone();
        Box::new(move || withdrawn.set(withdrawn.get() + 1))
    }
}

struct FakeTabs {
    entries: Rc<RefCell<Vec<TabEntry>>>,
}

struct TabEntry {
    slot: &'static str,
    id: &'static str,
    label: Rc<dyn Fn() -> String>,
    locale: &'static str,
}

impl TabRegistry for FakeTabs {
    fn register_tab(
        &self,
        slot: &'static str,
        id: &'static str,
        label: Rc<dyn Fn() -> String>,
        locale: &'static str,
    ) -> Disposer {
        self.entries.borrow_mut().push(TabEntry {
            slot,
            id,
            label,
            locale,
        });
        let entries = self.entries.clone();
        Box::new(move || {
            entries.borrow_mut().clear();
        })
    }
}

struct FakeEvents {
    handlers: Rc<RefCell<Vec<(&'static str, Rc<dyn Fn()>)>>>,
    active: Rc<Cell<u32>>,
}

impl HostEvents for FakeEvents {
    fn on(&self, event: &'static str, handler: Box<dyn Fn()>) -> Disposer {
        self.handlers.borrow_mut().push((event, Rc::from(handler)));
        self.active.set(self.active.get() + 1);
        let active = self.active.clone();
        Box::new(move || active.set(active.get() - 1))
    }
}

impl FakeEvents {
    fn emit(&self, event: &str) {
        let handlers = self.handlers.borrow();
        for (name, handler) in handlers.iter() {
            if *name == event {
                handler();
            }
        }
    }
}

fn assembly() -> (
    Rc<DiscoverController<FakeRemote, FakeProbe>>,
    Rc<TestSpawn>,
    Rc<Cell<u32>>,
    FakeLocale,
    FakeTabs,
    FakeEvents,
) {
    let spawn = TestSpawn::new();
    let list_calls = Rc::new(Cell::new(0));
    let controller = DiscoverController::new(
        FakeRemote {
            list_calls: list_calls.clone(),
        },
        FakeProbe,
        || "https://app.example/".to_owned(),
        spawn.spawn_slot(),
        || {},
    );
    let locale = FakeLocale {
        registrations: Rc::new(RefCell::new(Vec::new())),
        withdrawn: Rc::new(Cell::new(0)),
    };
    let tabs = FakeTabs {
        entries: Rc::new(RefCell::new(Vec::new())),
    };
    let events = FakeEvents {
        handlers: Rc::new(RefCell::new(Vec::new())),
        active: Rc::new(Cell::new(0)),
    };
    (controller, spawn, list_calls, locale, tabs, events)
}

// ---------------------------------------------------------------------------
// The contract, mirroring browser-plugin.client.spec.ts.
// ---------------------------------------------------------------------------

#[test]
fn declares_the_injection_list_and_registration_names() {
    assert_eq!(
        INJECT,
        [
            "slots",
            "locale",
            "remote",
            "remote.pluginMarket",
            "remote.pluginRegistryProbe"
        ]
    );
    assert_eq!(LOCALE_NAMESPACE, "pluginMarket");
    assert_eq!(integration::slots::PLUGINS_TAB, "plugins.tab");
    assert_eq!(integration::slots::DISCOVER_ID, "discover");
    assert_eq!(
        DICTIONARY_LANGUAGES,
        ["zh", "en", "ja", "es", "fr", "de", "ru", "pt"],
        "the oracle's dictionary registration order"
    );
}

#[test]
fn dictionary_rows_cover_every_key_of_every_language() {
    let rows = dictionary_rows();
    for language in DICTIONARY_LANGUAGES {
        for &key in keys::KEYS {
            assert!(
                rows.iter()
                    .any(|(row_language, row_key, _)| *row_language == language && *row_key == key),
                "{language}/{key} registered"
            );
        }
    }
    // Messages are the dictionaries' own, with the English fallback inside
    // the resolution tables.
    let title = rows
        .iter()
        .find(|(language, key, _)| *language == "en" && *key == "title")
        .expect("en title");
    assert_eq!(title.2, locales::template("en", "title").expect("en title"));
    // Language order follows the oracle's registration literal.
    let first_zh = rows.iter().position(|(language, _, _)| *language == "zh");
    let first_en = rows.iter().position(|(language, _, _)| *language == "en");
    assert!(first_zh < first_en, "zh registers before en");
}

#[test]
fn contributes_discover_and_follows_host_changes_until_withdrawn() {
    let (controller, spawn, list_calls, locale, tabs, events) = assembly();
    let entries = tabs.entries.clone();
    let withdrawn = locale.withdrawn.clone();
    let active = events.active.clone();
    let mount = PluginMarketMount::mount(
        controller.clone(),
        Rc::new(|| "en".to_owned()),
        &locale,
        &tabs,
        &events,
    );

    // The tab registration carries the oracle's metadata.
    assert_eq!(entries.borrow().len(), 1);
    {
        let borrowed = entries.borrow();
        let entry = &borrowed[0];
        assert_eq!(entry.slot, "plugins.tab");
        assert_eq!(entry.id, "discover");
        assert_eq!(entry.locale, "pluginMarket");
        assert_eq!((entry.label)(), "Discover");
    }
    // Dictionaries register once under the plugin's namespace.
    assert_eq!(
        locale.registrations.borrow().as_slice(),
        &[("pluginMarket", dictionary_rows().len())]
    );
    // Events subscribe in the oracle's order.
    assert_eq!(
        events
            .handlers
            .borrow()
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>(),
        [
            "plugin-market/changed",
            "plugin-manager/changed",
            "connection/reset"
        ]
    );

    // Before the tab first renders, invalidations do not read the sources.
    events.emit("plugin-market/changed");
    events.emit("plugin-manager/changed");
    events.emit("connection/reset");
    spawn.run();
    assert_eq!(list_calls.get(), 0);

    // Once the tab ensures, invalidations re-read the sources: the ensure
    // read, plus one per market change and connection reset.
    controller.ensure();
    spawn.run();
    assert_eq!(list_calls.get(), 1);
    assert_eq!(controller.state().status, DiscoverStatus::Ready);
    events.emit("plugin-market/changed");
    spawn.run();
    events.emit("connection/reset");
    spawn.run();
    assert_eq!(list_calls.get(), 3);

    // The fiber's disposal withdraws the tab, the subscriptions, and the
    // dictionaries.
    mount.dispose();
    assert!(entries.borrow().is_empty());
    assert_eq!(active.get(), 0);
    assert_eq!(withdrawn.get(), 1);
}

#[test]
fn connection_reset_forgets_detail_reads() {
    let (controller, spawn, _calls, locale, tabs, events) = assembly();
    let mount = PluginMarketMount::mount(
        controller.clone(),
        Rc::new(|| "en".to_owned()),
        &locale,
        &tabs,
        &events,
    );
    // A settled detail read is published.
    controller.details_reset();
    assert!(controller.details().is_empty());
    events.emit("connection/reset");
    spawn.run();
    assert!(controller.details().is_empty());
    mount.dispose();
}
