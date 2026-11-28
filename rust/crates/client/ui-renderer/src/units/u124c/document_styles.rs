use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::Subscription;

fn json(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "\"<unrepresentable>\"".into())
}

fn style_key(owner: &str, path: &str) -> String {
    format!("{owner}\0{path}")
}

/// One stylesheet requested by an active module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestedStyle {
    pub owner: String,
    pub path: String,
    pub css: String,
}

/// Stylesheet descriptor produced by module metadata.
#[derive(Clone)]
pub struct StylesheetDescriptor {
    pub text: Rc<dyn Fn(&dyn Fn(&str) -> String) -> Result<String, String>>,
}

/// Browser-module metadata relevant to document styles.
#[derive(Clone, Default)]
pub struct ClientModuleMeta {
    pub stylesheets: BTreeMap<String, StylesheetDescriptor>,
}

/// Native facade of one materialized client module record. Record identity is
/// the Rc allocation identity; invalidation/replacement therefore re-evaluates
/// descriptors exactly like the browser WeakMap cache.
pub struct ClientModuleRecord {
    pub id: String,
    pub owner_id: String,
    pub edges: BTreeSet<String>,
    pub meta: Option<Rc<dyn Fn() -> Result<ClientModuleMeta, String>>>,
}

fn record_identity(record: &Rc<ClientModuleRecord>) -> usize {
    Rc::as_ptr(record) as *const () as usize
}

/// Module-loader face consumed by DocumentStyles.
pub trait ClientModuleLoader {
    fn subscribe_modules(&self, listener: Rc<dyn Fn()>) -> Subscription;
    fn active_records(&self) -> Vec<Rc<ClientModuleRecord>>;
    fn resolve_asset(&self, reference: &str) -> String;
}

/// Ordered style-document destination. This mirrors the DOM operations
/// DocumentStyles uses; native presenters implement it over their style
/// resource pipeline while tests use [`MemoryStyleDocument`].
pub trait StyleDocument {
    fn create_style(&mut self) -> usize;
    fn set_style_text(&mut self, node: usize, css: &str);
    fn set_style_attributes(&mut self, node: usize, owner: &str, path: &str);
    fn remove_node(&mut self, node: usize);
    fn child_nodes(&self) -> Vec<usize>;
    fn insert_before(&mut self, node: usize, anchor: Option<usize>);
    fn next_sibling(&self, node: usize) -> Option<usize>;
}

struct StyleRecord {
    element: usize,
    css: String,
}

type ModuleStyles = BTreeMap<String, String>;

struct DocumentStylesCore {
    records: HashMap<String, StyleRecord>,
    produced: HashMap<usize, ModuleStyles>,
    conflicts: HashSet<String>,
    disposed: bool,
    container: Rc<RefCell<dyn StyleDocument>>,
    modules: Rc<dyn ClientModuleLoader>,
    report_error: Rc<dyn Fn(String)>,
}

impl DocumentStylesCore {
    fn styles_of(&mut self, record: &Rc<ClientModuleRecord>) -> ModuleStyles {
        if record.meta.is_none() {
            return BTreeMap::new();
        }
        let identity = record_identity(record);
        if let Some(cached) = self.produced.get(&identity) {
            return cached.clone();
        }
        let mut styles = BTreeMap::new();
        self.produced.insert(identity, styles.clone());
        let meta = match record.meta.as_ref().expect("checked above")() {
            Ok(meta) => meta,
            Err(error) => {
                (self.report_error)(format!(
                    "module styles: metadata of {} failed; its styles are not installed {error}",
                    json(&record.id)
                ));
                return styles;
            }
        };
        for (path, descriptor) in meta.stylesheets {
            let modules = self.modules.clone();
            let asset = move |reference: &str| modules.resolve_asset(reference);
            match (descriptor.text)(&asset) {
                Ok(css) => {
                    styles.insert(path, css);
                }
                Err(error) => {
                    (self.report_error)(format!(
                        "module styles: {} of {} failed and is not installed {error}",
                        json(&path),
                        json(&record.id)
                    ));
                }
            }
        }
        self.produced.insert(identity, styles.clone());
        styles
    }

    fn collect_styles(&mut self) -> Vec<(String, RequestedStyle)> {
        let active = self.modules.active_records();
        let mut by_id = HashMap::<String, Rc<ClientModuleRecord>>::new();
        let mut groups = BTreeMap::<String, Vec<Rc<ClientModuleRecord>>>::new();
        for record in active {
            by_id
                .entry(record.id.clone())
                .or_insert_with(|| record.clone());
            let group = groups.entry(record.owner_id.clone()).or_default();
            if record.id == record.owner_id {
                group.insert(0, record.clone());
            } else {
                group.push(record.clone());
            }
        }

        let mut requested = HashMap::<String, RequestedStyle>::new();
        let mut insertion_order = Vec::<String>::new();
        let mut providers = HashMap::<String, String>::new();
        let mut conflicting = HashSet::<String>::new();
        let mut visited = HashSet::<String>::new();

        fn visit(
            core: &mut DocumentStylesCore,
            owner_id: &str,
            groups: &BTreeMap<String, Vec<Rc<ClientModuleRecord>>>,
            by_id: &HashMap<String, Rc<ClientModuleRecord>>,
            visited: &mut HashSet<String>,
            requested: &mut HashMap<String, RequestedStyle>,
            insertion_order: &mut Vec<String>,
            providers: &mut HashMap<String, String>,
            conflicting: &mut HashSet<String>,
        ) {
            if !visited.insert(owner_id.to_owned()) {
                return;
            }
            let Some(records) = groups.get(owner_id).cloned() else {
                return;
            };
            for record in &records {
                for specifier in &record.edges {
                    if specifier.starts_with("./") {
                        continue;
                    }
                    let dependency = by_id.get(specifier).or_else(|| {
                        specifier
                            .strip_suffix("/client")
                            .and_then(|stripped| by_id.get(stripped))
                    });
                    if let Some(dependency) = dependency {
                        let dependency_owner = dependency.owner_id.clone();
                        visit(
                            core,
                            &dependency_owner,
                            groups,
                            by_id,
                            visited,
                            requested,
                            insertion_order,
                            providers,
                            conflicting,
                        );
                    }
                }
            }
            for record in records {
                for (path, css) in core.styles_of(&record) {
                    let key = style_key(&record.owner_id, &path);
                    match requested.get_mut(&key) {
                        None => {
                            requested.insert(
                                key.clone(),
                                RequestedStyle {
                                    owner: record.owner_id.clone(),
                                    path: path.clone(),
                                    css: css.clone(),
                                },
                            );
                            insertion_order.push(key.clone());
                            providers.insert(key.clone(), record.id.clone());
                        }
                        Some(previous) if previous.css == css => {}
                        Some(previous) => {
                            conflicting.insert(key.clone());
                            let mut rejected = record.id.clone();
                            // The installed text keeps its path: a later module cannot
                            // restyle a running sheet merely by sorting earlier.
                            if core
                                .records
                                .get(&key)
                                .is_some_and(|installed| installed.css == css)
                            {
                                rejected = providers.get(&key).cloned().unwrap_or(rejected);
                                previous.css = css.clone();
                                providers.insert(key.clone(), record.id.clone());
                            }
                            if !core.conflicts.contains(&key) {
                                core.conflicts.insert(key.clone());
                                (core.report_error)(format!(
                                    "module styles: {} of {} is not installed; another module of {} provides different CSS for the same path",
                                    json(&path),
                                    json(&rejected),
                                    json(&record.owner_id)
                                ));
                            }
                        }
                    }
                }
            }
        }

        let owners = groups.keys().cloned().collect::<Vec<_>>();
        for owner in owners {
            visit(
                self,
                &owner,
                &groups,
                &by_id,
                &mut visited,
                &mut requested,
                &mut insertion_order,
                &mut providers,
                &mut conflicting,
            );
        }
        self.conflicts.retain(|key| conflicting.contains(key));
        insertion_order
            .into_iter()
            .filter_map(|key| requested.get(&key).cloned().map(|style| (key, style)))
            .collect()
    }

    fn refresh(&mut self) {
        let requested = self.collect_styles();
        let requested_keys = requested
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<HashSet<_>>();
        let stale = self
            .records
            .keys()
            .filter(|key| !requested_keys.contains(*key))
            .cloned()
            .collect::<Vec<_>>();
        for key in stale {
            if let Some(record) = self.records.remove(&key) {
                self.container.borrow_mut().remove_node(record.element);
            }
        }

        let mut elements = Vec::<usize>::new();
        for (key, requested_style) in &requested {
            let element = match self.records.get_mut(key) {
                None => {
                    let mut container = self.container.borrow_mut();
                    let element = container.create_style();
                    container.set_style_attributes(
                        element,
                        &requested_style.owner,
                        &requested_style.path,
                    );
                    container.set_style_text(element, &requested_style.css);
                    drop(container);
                    self.records.insert(
                        key.clone(),
                        StyleRecord {
                            element,
                            css: requested_style.css.clone(),
                        },
                    );
                    element
                }
                Some(record) => {
                    if record.css != requested_style.css {
                        self.container
                            .borrow_mut()
                            .set_style_text(record.element, &requested_style.css);
                        record.css = requested_style.css.clone();
                    }
                    record.element
                }
            };
            elements.push(element);
        }

        let owned = elements.iter().copied().collect::<HashSet<_>>();
        let mut ordered = self
            .container
            .borrow()
            .child_nodes()
            .into_iter()
            .filter(|node| owned.contains(node))
            .collect::<Vec<_>>();
        for (index, element) in elements.iter().copied().enumerate() {
            if ordered.get(index).copied() == Some(element) {
                continue;
            }
            let anchor = ordered.get(index).copied().or_else(|| {
                ordered
                    .last()
                    .and_then(|last| self.container.borrow().next_sibling(*last))
            });
            self.container.borrow_mut().insert_before(element, anchor);
            if let Some(previous) = ordered.iter().position(|candidate| *candidate == element) {
                ordered.remove(previous);
            }
            ordered.insert(index.min(ordered.len()), element);
        }
    }

    fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        let elements = self
            .records
            .values()
            .map(|record| record.element)
            .collect::<Vec<_>>();
        let mut container = self.container.borrow_mut();
        for element in elements {
            container.remove_node(element);
        }
        drop(container);
        self.records.clear();
    }
}

/// Materialized module styles installed synchronously in dependency order.
/// Metadata or stylesheet producer failures are contained to their own sheet;
/// conflict reports fire once while the conflict persists.
pub struct DocumentStyles {
    core: Rc<RefCell<DocumentStylesCore>>,
    unsubscribe: Option<Subscription>,
    mounted: bool,
    disposed: bool,
}

impl DocumentStyles {
    pub fn new(
        container: Rc<RefCell<dyn StyleDocument>>,
        modules: Rc<dyn ClientModuleLoader>,
    ) -> Self {
        Self::with_error_reporter(
            container,
            modules,
            Rc::new(|message| eprintln!("{message}")),
        )
    }

    pub fn with_error_reporter(
        container: Rc<RefCell<dyn StyleDocument>>,
        modules: Rc<dyn ClientModuleLoader>,
        report_error: Rc<dyn Fn(String)>,
    ) -> Self {
        Self {
            core: Rc::new(RefCell::new(DocumentStylesCore {
                records: HashMap::new(),
                produced: HashMap::new(),
                conflicts: HashSet::new(),
                disposed: false,
                container,
                modules,
                report_error,
            })),
            unsubscribe: None,
            mounted: false,
            disposed: false,
        }
    }

    /// Subscribe and synchronously install module styles. Each instance mounts once.
    pub fn mount(&mut self) -> Result<(), String> {
        if self.disposed {
            return Err("renderer: document styles are disposed".into());
        }
        if self.mounted {
            return Err("renderer: document styles are already mounted".into());
        }
        self.mounted = true;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let weak = Rc::downgrade(&self.core);
            self.unsubscribe = Some(self.core.borrow().modules.subscribe_modules(Rc::new(
                move || {
                    if let Some(core) = weak.upgrade() {
                        let mut core = core.borrow_mut();
                        if !core.disposed {
                            core.refresh();
                        }
                    }
                },
            )));
            self.core.borrow_mut().refresh();
        }));
        if result.is_err() {
            self.dispose();
            return Err("renderer: document styles mount failed".into());
        }
        Ok(())
    }

    /// Unsubscribe and remove every installed style node. Idempotent.
    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.unsubscribe.take();
        self.core.borrow_mut().dispose();
    }

    /// Ordered materialized styles, primarily for tests and native presenters.
    pub fn installed(&self) -> Vec<RequestedStyle> {
        let core = self.core.borrow();
        let mut out = core
            .records
            .iter()
            .map(|(key, record)| {
                let mut split = key.split('\0');
                RequestedStyle {
                    owner: split.next().unwrap_or_default().to_owned(),
                    path: split.next().unwrap_or_default().to_owned(),
                    css: record.css.clone(),
                }
            })
            .collect::<Vec<_>>();
        out.sort_by(|left, right| {
            (left.owner.clone(), left.path.clone()).cmp(&(right.owner.clone(), right.path.clone()))
        });
        out
    }
}

/// In-memory ordered document used by behavior tests. Foreign nodes model the
/// non-style children that DOM ordering must skip without losing their anchors.
#[derive(Default)]
pub struct MemoryStyleDocument {
    nodes: Vec<MemoryNode>,
    next_id: usize,
}

struct MemoryNode {
    id: usize,
    style: bool,
    text: String,
    owner: Option<String>,
    path: Option<String>,
}

impl MemoryStyleDocument {
    pub fn insert_foreign(&mut self) -> usize {
        self.next_id += 1;
        let id = self.next_id;
        self.nodes.push(MemoryNode {
            id,
            style: false,
            text: String::new(),
            owner: None,
            path: None,
        });
        id
    }

    pub fn styles(&self) -> Vec<(String, String, String)> {
        self.nodes
            .iter()
            .filter(|node| node.style)
            .map(|node| {
                (
                    node.owner.clone().unwrap_or_default(),
                    node.path.clone().unwrap_or_default(),
                    node.text.clone(),
                )
            })
            .collect()
    }
}

impl StyleDocument for MemoryStyleDocument {
    fn create_style(&mut self) -> usize {
        self.next_id += 1;
        let id = self.next_id;
        self.nodes.push(MemoryNode {
            id,
            style: true,
            text: String::new(),
            owner: None,
            path: None,
        });
        id
    }

    fn set_style_text(&mut self, node: usize, css: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|candidate| candidate.id == node) {
            node.text = css.to_owned();
        }
    }

    fn set_style_attributes(&mut self, node: usize, owner: &str, path: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|candidate| candidate.id == node) {
            node.owner = Some(owner.to_owned());
            node.path = Some(path.to_owned());
        }
    }

    fn remove_node(&mut self, node: usize) {
        self.nodes.retain(|candidate| candidate.id != node);
    }

    fn child_nodes(&self) -> Vec<usize> {
        self.nodes.iter().map(|node| node.id).collect()
    }

    fn insert_before(&mut self, node: usize, anchor: Option<usize>) {
        let Some(index) = self.nodes.iter().position(|candidate| candidate.id == node) else {
            return;
        };
        let value = self.nodes.remove(index);
        let anchor_index = anchor
            .and_then(|anchor| {
                self.nodes
                    .iter()
                    .position(|candidate| candidate.id == anchor)
            })
            .unwrap_or(self.nodes.len());
        self.nodes.insert(anchor_index, value);
    }

    fn next_sibling(&self, node: usize) -> Option<usize> {
        let index = self
            .nodes
            .iter()
            .position(|candidate| candidate.id == node)?;
        self.nodes.get(index + 1).map(|node| node.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Loader {
        records: RefCell<Vec<Rc<ClientModuleRecord>>>,
        listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    }

    impl Loader {
        fn set_records(&self, records: Vec<Rc<ClientModuleRecord>>) {
            *self.records.borrow_mut() = records;
            for listener in self.listeners.borrow().iter() {
                listener();
            }
        }
    }

    impl ClientModuleLoader for Loader {
        fn subscribe_modules(&self, listener: Rc<dyn Fn()>) -> Subscription {
            self.listeners.borrow_mut().push(listener);
            Subscription::new(|| {})
        }
        fn active_records(&self) -> Vec<Rc<ClientModuleRecord>> {
            self.records.borrow().clone()
        }
        fn resolve_asset(&self, reference: &str) -> String {
            format!("/{reference}")
        }
    }

    fn module(id: &str, path: &str, css: &'static str, edges: &[&str]) -> Rc<ClientModuleRecord> {
        let path = path.to_owned();
        Rc::new(ClientModuleRecord {
            id: id.into(),
            owner_id: id.split('/').next().unwrap_or(id).into(),
            edges: edges.iter().map(|edge| (*edge).to_owned()).collect(),
            meta: Some(Rc::new(move || {
                let mut stylesheets = BTreeMap::new();
                stylesheets.insert(
                    path.clone(),
                    StylesheetDescriptor {
                        text: Rc::new(move |_asset| Ok(css.to_owned())),
                    },
                );
                Ok(ClientModuleMeta { stylesheets })
            })),
        })
    }

    #[test]
    fn dependencies_install_before_consumers_and_dispose_removes() {
        let base = module("base", "base.css", ".base{}", &[]);
        let consumer = module("consumer", "consumer.css", ".consumer{}", &["base"]);
        let document = Rc::new(RefCell::new(MemoryStyleDocument::default()));
        let loader = Rc::new(Loader {
            records: RefCell::new(vec![consumer, base]),
            listeners: RefCell::new(vec![]),
        });
        let mut styles = DocumentStyles::new(document.clone(), loader);
        styles.mount().unwrap();
        assert_eq!(
            document.borrow().styles(),
            vec![
                ("base".into(), "base.css".into(), ".base{}".into()),
                (
                    "consumer".into(),
                    "consumer.css".into(),
                    ".consumer{}".into()
                ),
            ]
        );
        styles.dispose();
        assert!(document.borrow().styles().is_empty());
    }

    #[test]
    fn module_subscription_refreshes_styles_synchronously() {
        let first = module("a", "a.css", ".a{}", &[]);
        let second = module("b", "b.css", ".b{}", &[]);
        let document = Rc::new(RefCell::new(MemoryStyleDocument::default()));
        let loader = Rc::new(Loader {
            records: RefCell::new(vec![first.clone()]),
            listeners: RefCell::new(vec![]),
        });
        let mut styles = DocumentStyles::new(document.clone(), loader.clone());
        styles.mount().unwrap();
        loader.set_records(vec![first, second]);
        assert_eq!(
            document
                .borrow()
                .styles()
                .iter()
                .map(|(_, path, _)| path.clone())
                .collect::<Vec<_>>(),
            vec!["a.css", "b.css"]
        );
    }

    #[test]
    fn mount_is_once_and_dispose_is_idempotent() {
        let document = Rc::new(RefCell::new(MemoryStyleDocument::default()));
        let loader = Rc::new(Loader {
            records: RefCell::new(vec![]),
            listeners: RefCell::new(vec![]),
        });
        let mut styles = DocumentStyles::new(document, loader);
        styles.mount().unwrap();
        assert!(styles.mount().unwrap_err().contains("already mounted"));
        styles.dispose();
        styles.dispose();
        assert!(styles.mount().unwrap_err().contains("disposed"));
    }
}
