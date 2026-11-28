//! Merged line annotations of one changes view.

use std::sync::{Arc, Mutex};

pub use crate::units::u048a::annotations::AnnotationPlace;
use crate::units::u067b::changes_address::ChangesTarget;

type Listener = Arc<Mutex<dyn FnMut() + Send>>;

/// Version of one annotation entry. The TypeScript contract is `string | number`; strict-equality
/// semantics mean text and numeric versions never compare equal even when their spellings match.
#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationVersion {
    Text(String),
    Number(f64),
}

impl From<String> for AnnotationVersion {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for AnnotationVersion {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<f64> for AnnotationVersion {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<u64> for AnnotationVersion {
    fn from(value: u64) -> Self {
        Self::Number(value as f64)
    }
}

/// One line annotation reported by a Client plugin source.
#[derive(Clone, Debug, PartialEq)]
pub struct ForgeLineAnnotation {
    pub key: String,
    pub place: AnnotationPlace,
    pub digest: Option<String>,
    pub version: AnnotationVersion,
}

/// One annotation with the source that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct SourcedAnnotation {
    pub source: String,
    pub annotation: ForgeLineAnnotation,
}

/// Whether two lists hold annotations of the same sources at the same versions in the same order.
pub fn same_list(left: &[SourcedAnnotation], right: &[SourcedAnnotation]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(item, other)| {
            item.source == other.source
                && item.annotation.key == other.annotation.key
                && item.annotation.version == other.annotation.version
        })
}

/// Small native observable facade used until the shared client-store lane publishes its Rust
/// observable. Identity and snapshot replacement semantics mirror `HostObservable`.
pub struct NativeObservable<T: Clone> {
    value: T,
    listeners: Arc<Mutex<Vec<Listener>>>,
}

impl<T: Clone> Clone for NativeObservable<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl<T: Clone> NativeObservable<T> {
    pub fn new(value: T) -> Self {
        Self {
            value,
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn snapshot(&self) -> T {
        self.value.clone()
    }

    pub fn set(&mut self, value: T) {
        self.value = value;
        let listeners = self.listeners.lock().expect("listeners poisoned").clone();
        for listener in listeners {
            if let Ok(mut listener) = listener.lock() {
                (listener)();
            }
        }
    }

    pub fn subscribe(&mut self, listener: Listener) -> impl FnOnce() + use<T> {
        let listeners = Arc::clone(&self.listeners);
        listeners
            .lock()
            .expect("listeners poisoned")
            .push(Arc::clone(&listener));
        move || {
            listeners
                .lock()
                .expect("listeners poisoned")
                .retain(|item| !Arc::ptr_eq(item, &listener));
        }
    }
}

/// Insertion-ordered annotation entries of one source. TypeScript `Map` iteration order is observable in stacking.
pub type AnnotationValues = Vec<(String, Vec<ForgeLineAnnotation>)>;

/// Insertion-ordered merged entries of one view.
pub type OrderedViewAnnotations = Vec<(String, Vec<SourcedAnnotation>)>;

/// Merge ordered source entries in stacking order, then each source's insertion order.
pub fn merge_annotations_ordered(sources: &[AnnotationSource]) -> OrderedViewAnnotations {
    let mut lists: OrderedViewAnnotations = Vec::new();
    for source in sources {
        let values = source.values.snapshot();
        for (path, annotations) in &values {
            let index = lists
                .iter()
                .position(|(existing, _)| existing == path)
                .unwrap_or_else(|| {
                    lists.push((path.clone(), Vec::new()));
                    lists.len() - 1
                });
            lists[index]
                .1
                .extend(
                    annotations
                        .iter()
                        .cloned()
                        .map(|annotation| SourcedAnnotation {
                            source: source.id.clone(),
                            annotation,
                        }),
                );
        }
    }
    lists
}

/// Merge into `previous`, reusing a file's previous vector value when keys and versions are unchanged.
pub fn merge_preserving_ordered(
    previous: &OrderedViewAnnotations,
    sources: &[AnnotationSource],
) -> OrderedViewAnnotations {
    let merged = merge_annotations_ordered(sources);
    merged
        .into_iter()
        .map(|(path, list)| {
            let reused = previous
                .iter()
                .find(|(old_path, _)| old_path == &path)
                .filter(|(_, old)| same_list(old, &list))
                .map(|(_, old)| old.clone());
            (path, reused.unwrap_or(list))
        })
        .collect()
}

/// One registered source followed in stacking order.
pub struct AnnotationSource {
    pub id: String,
    pub values: NativeObservable<AnnotationValues>,
}

/// Merge/follower state of one view. `sync` is explicitly invoked by native integration when its
/// registry observable changes; merge semantics and per-file vector preservation match the oracle.
pub struct AnnotationView {
    pub target: ChangesTarget,
    snapshot: OrderedViewAnnotations,
    followed: Vec<String>,
}

impl AnnotationView {
    pub fn new(target: ChangesTarget) -> Self {
        Self {
            target,
            snapshot: Vec::new(),
            followed: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> &OrderedViewAnnotations {
        &self.snapshot
    }

    /// Follow the sources registered now, release withdrawn ones, then merge in stacking order.
    pub fn sync(&mut self, sources: &[AnnotationSource]) {
        self.followed = sources.iter().map(|source| source.id.clone()).collect();
        self.snapshot = merge_preserving_ordered(&self.snapshot, sources);
    }
}
