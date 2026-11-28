//! Document body contract and extension registry.
//!
//! This module is the framework-neutral half of `document/contract.ts` and
//! `document/registry.ts`. GPUI bodies consume these values; slot composition
//! remains an integration responsibility outside this ownership unit.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

/// One loaded text window, retaining source line positions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DocumentTextPage {
    pub offset: usize,
    pub text: String,
    pub lines: usize,
}

pub type DocumentCallback = Arc<dyn Fn() + Send + Sync>;
pub type VersionCallback = Arc<dyn Fn(String) + Send + Sync>;
pub type ResourceCallback = Arc<dyn Fn(String) + Send + Sync>;
pub type ResourcesCallback = Arc<dyn Fn(Vec<String>) + Send + Sync>;
pub type ScrollportCallback = Arc<dyn Fn(bool) + Send + Sync>;

/// Ordinary file contents, or a request for the selected renderer to load its content.
#[derive(Clone)]
pub enum DocumentContent {
    Text {
        text: String,
        pages: Vec<DocumentTextPage>,
        eof: bool,
    },
    Bytes {
        data: Arc<Vec<u8>>,
    },
    Renderer {
        /// Changes on reload or implementation replacement; retained contents belong to one revision.
        revision: u64,
        /// Report the displayed source version; stale revisions cannot update the owner.
        loaded: VersionCallback,
        /// End a failed load; a later file change can start another revision.
        failed: DocumentCallback,
        /// Cancel the current load and start a new revision.
        reload: DocumentCallback,
    },
}

impl DocumentContent {
    pub fn bytes(data: impl Into<Vec<u8>>) -> Self {
        Self::Bytes {
            data: Arc::new(data.into()),
        }
    }

    pub fn text(text: impl Into<String>, pages: Vec<DocumentTextPage>, eof: bool) -> Self {
        Self::Text {
            text: text.into(),
            pages,
            eof,
        }
    }

    pub fn renderer(
        revision: u64,
        loaded: VersionCallback,
        failed: DocumentCallback,
        reload: DocumentCallback,
    ) -> Self {
        Self::Renderer {
            revision,
            loaded,
            failed,
            reload,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes { data } => Some(data.as_slice()),
            _ => None,
        }
    }
}

/// Content and viewing inputs shared by document bodies and nested PDF presentation.
#[derive(Clone)]
pub struct DocumentBodyOwner {
    /// Observe a file read by this renderer.
    pub add_resource: ResourceCallback,
    /// Replace this renderer's dependencies.
    pub set_resources: ResourcesCallback,
    /// Original file address, also readable through the resource hook.
    pub resource_address: String,
    /// Ordinary file content or a renderer-owned loading request; text accumulates until eof.
    pub content: DocumentContent,
    /// The document toolbar's current wrapping preference.
    pub wrap: bool,
    /// Report whether a renderer-owned scrollport replaced the shared body scrollport.
    pub scrollport_changed: ScrollportCallback,
}

/// Shared text or byte reads, or content loading owned by the renderer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum DocumentLoadMode {
    #[default]
    TextPages,
    BytesComplete,
    Renderer,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DocumentPriority {
    Builtin,
    #[default]
    Extension,
}

pub type TitleCallback = Arc<dyn Fn() -> String + Send + Sync>;

/// One renderer implementation, independent of its component registration.
#[derive(Clone)]
pub struct DocumentPreviewDefinition {
    /// Unique implementation name, also used as the document slot key.
    pub id: String,
    /// File suffixes without a leading dot; compound suffixes such as tar.gz are accepted.
    pub extensions: Vec<String>,
    /// Suffixes among `extensions` whose bytes are not readable text.
    pub binary_extensions: Vec<String>,
    /// External implementations win over product implementations.
    pub priority: DocumentPriority,
    /// Localized implementation label, evaluated when the toolbar renders.
    pub title: TitleCallback,
    /// Content delivery mode supplied by the document owner.
    pub loading: DocumentLoadMode,
    /// Whether the implementation consumes the document's wrap preference.
    pub wrap: bool,
    /// Whether a `text-pages` body exposes source-line anchors for line navigation.
    pub source_lines: bool,
}

impl std::fmt::Debug for DocumentPreviewDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentPreviewDefinition")
            .field("id", &self.id)
            .field("extensions", &self.extensions)
            .field("binary_extensions", &self.binary_extensions)
            .field("priority", &self.priority)
            .field("loading", &self.loading)
            .field("wrap", &self.wrap)
            .field("source_lines", &self.source_lines)
            .finish_non_exhaustive()
    }
}

impl PartialEq for DocumentPreviewDefinition {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.extensions == other.extensions
            && self.binary_extensions == other.binary_extensions
            && self.priority == other.priority
            && self.loading == other.loading
            && self.wrap == other.wrap
            && self.source_lines == other.source_lines
            && (self.title)() == (other.title)()
    }
}

impl DocumentPreviewDefinition {
    pub fn new(
        id: impl Into<String>,
        extensions: &[&str],
        title: impl Into<String>,
        loading: DocumentLoadMode,
    ) -> Self {
        let title = title.into();
        Self {
            id: id.into(),
            extensions: extensions
                .iter()
                .map(|extension| (*extension).to_owned())
                .collect(),
            binary_extensions: Vec::new(),
            priority: DocumentPriority::Extension,
            title: Arc::new(move || title.clone()),
            loading,
            wrap: false,
            source_lines: false,
        }
    }

    pub fn localized_title(&self) -> String {
        (self.title)()
    }
}

/// Normalize one declared suffix for comparison.
pub fn normalize_suffix(extension: &str) -> String {
    extension
        .strip_prefix('.')
        .unwrap_or(extension)
        .to_lowercase()
}

/// The filename a path's suffixes are matched against.
pub fn document_file_name(path: &str) -> String {
    let normalized = path.replace('\\', "/").to_lowercase();
    normalized
        .rsplit('/')
        .next()
        .unwrap_or(normalized.as_str())
        .to_owned()
}

/// The longest declared suffix ending the filename.
pub fn matched_suffix_length(name: &str, extensions: &[String]) -> usize {
    extensions
        .iter()
        .map(|extension| normalize_suffix(extension))
        .filter(|extension| !extension.is_empty() && name.ends_with(&format!(".{extension}")))
        .map(|extension| extension.len())
        .max()
        .unwrap_or(0)
}

/// Rank an observed definition snapshot without consulting mutable service state.
pub fn matching_document_previews(
    definitions: &[DocumentPreviewDefinition],
    path: &str,
) -> Vec<DocumentPreviewDefinition> {
    let name = document_file_name(path);
    let mut candidates: Vec<(DocumentPreviewDefinition, usize, usize, usize)> = definitions
        .iter()
        .enumerate()
        .filter_map(|(order, definition)| {
            let length = matched_suffix_length(&name, &definition.extensions);
            (length > 0).then(|| {
                (
                    definition.clone(),
                    order,
                    usize::from(definition.priority != DocumentPriority::Builtin),
                    length,
                )
            })
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .2
            .cmp(&left.2)
            .then(right.3.cmp(&left.3))
            .then(left.1.cmp(&right.1))
    });
    candidates
        .into_iter()
        .map(|(definition, _, _, _)| definition)
        .collect()
}

/// Whether any registered implementation declares the filename's suffix binary.
pub fn binary_document_path(definitions: &[DocumentPreviewDefinition], path: &str) -> bool {
    let name = document_file_name(path);
    definitions
        .iter()
        .any(|definition| matched_suffix_length(&name, &definition.binary_extensions) > 0)
}

type Listener = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct RegistryState {
    registered: Vec<DocumentPreviewDefinition>,
    ids: HashMap<String, usize>,
    listeners: HashMap<usize, Listener>,
    next_listener: usize,
    snapshot: Vec<DocumentPreviewDefinition>,
}

/// Observable registry of all live implementations, including lower-priority alternatives.
///
/// The handle is cloneable so a registration disposer can outlive the registry
/// object used at composition time, exactly like the TypeScript closure.
#[derive(Clone, Default)]
pub struct DocumentPreviewRegistry {
    state: Arc<Mutex<RegistryState>>,
}

impl std::fmt::Debug for DocumentPreviewRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentPreviewRegistry")
            .field("snapshot", &self.get_snapshot())
            .finish()
    }
}

impl DocumentPreviewRegistry {
    /// Read the current registrations. The vector is stable until a registration changes.
    pub fn get_snapshot(&self) -> Vec<DocumentPreviewDefinition> {
        self.state
            .lock()
            .expect("registry poisoned")
            .snapshot
            .clone()
    }

    /// Observe registration changes. Dropping the guard unsubscribes, matching disposer semantics.
    pub fn subscribe(&self, listener: Listener) -> RegistrySubscription {
        let mut state = self.state.lock().expect("registry poisoned");
        let id = state.next_listener;
        state.next_listener += 1;
        state.listeners.insert(id, listener);
        RegistrySubscription {
            state: Arc::downgrade(&self.state),
            id,
            active: true,
        }
    }

    /// Register metadata separately from the matching keyed slot component.
    pub fn register(
        &self,
        definition: DocumentPreviewDefinition,
    ) -> Result<DocumentRegistration, String> {
        let listeners = {
            let mut state = self.state.lock().expect("registry poisoned");
            if state.ids.contains_key(&definition.id) {
                return Err(format!(
                    "documentPreviews: duplicate implementation \"{}\"",
                    definition.id
                ));
            }
            let declared: HashSet<String> = definition
                .extensions
                .iter()
                .map(|extension| normalize_suffix(extension))
                .collect();
            for extension in &definition.binary_extensions {
                if !declared.contains(&normalize_suffix(extension)) {
                    return Err(format!(
                        "documentPreviews: \"{}\" declares binary suffix \"{extension}\" outside its extensions",
                        definition.id
                    ));
                }
            }
            let id = definition.id.clone();
            let index = state.registered.len();
            state.ids.insert(id.clone(), index);
            state.registered.push(definition);
            (publish_locked(&mut state), id)
        };
        let (listeners, id) = listeners;
        notify(listeners);
        Ok(DocumentRegistration {
            state: Arc::downgrade(&self.state),
            id,
            active: true,
        })
    }

    /// List every matching implementation in automatic-selection order.
    pub fn candidates(&self, path: &str) -> Vec<DocumentPreviewDefinition> {
        matching_document_previews(&self.get_snapshot(), path)
    }
}

fn publish_locked(state: &mut RegistryState) -> Vec<Listener> {
    state.snapshot = state.registered.clone();
    state.listeners.values().cloned().collect()
}

fn notify(listeners: Vec<Listener>) {
    for listener in listeners {
        listener();
    }
}

fn unregister(state: &Arc<Mutex<RegistryState>>, id: &str) {
    let listeners = {
        let mut state = state.lock().expect("registry poisoned");
        let Some(index) = state.ids.remove(id) else {
            return;
        };
        state.registered.remove(index);
        state.ids = state
            .registered
            .iter()
            .enumerate()
            .map(|(index, definition)| (definition.id.clone(), index))
            .collect();
        publish_locked(&mut state)
    };
    notify(listeners);
}

/// Idempotent registration disposer.
pub struct DocumentRegistration {
    state: Weak<Mutex<RegistryState>>,
    id: String,
    active: bool,
}

impl DocumentRegistration {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Some(state) = self.state.upgrade() {
            unregister(&state, &self.id);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

/// Idempotent subscription disposer.
pub struct RegistrySubscription {
    state: Weak<Mutex<RegistryState>>,
    id: usize,
    active: bool,
}

impl RegistrySubscription {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("registry poisoned")
                .listeners
                .remove(&self.id);
        }
    }
}

impl Drop for RegistrySubscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn definition(
        id: &str,
        extensions: &[&str],
        priority: DocumentPriority,
    ) -> DocumentPreviewDefinition {
        let mut definition =
            DocumentPreviewDefinition::new(id, extensions, id, DocumentLoadMode::BytesComplete);
        definition.priority = priority;
        definition
    }

    #[test]
    fn suffix_matching_normalizes_case_separators_and_compound_suffixes() {
        assert_eq!(normalize_suffix(".TAR.GZ"), "tar.gz");
        assert_eq!(document_file_name(r"C:\Docs\Report.TXT"), "report.txt");
        assert_eq!(
            matched_suffix_length("archive.tar.gz", &["gz".into(), "tar.gz".into()]),
            6
        );
    }

    #[test]
    fn matching_uses_extension_band_length_then_registration_order() {
        let definitions = vec![
            definition("builtin-long", &["tar.gz"], DocumentPriority::Builtin),
            definition("extension-short", &["gz"], DocumentPriority::Extension),
            definition("extension-long", &["tar.gz"], DocumentPriority::Extension),
        ];
        let matches = matching_document_previews(&definitions, "/tmp/a.TAR.GZ");
        assert_eq!(
            matches
                .iter()
                .map(|definition| definition.id.as_str())
                .collect::<Vec<_>>(),
            vec!["extension-long", "extension-short", "builtin-long"]
        );
    }

    #[test]
    fn registry_publishes_snapshots_and_disposes_idempotently() {
        let registry = DocumentPreviewRegistry::default();
        let count = Arc::new(AtomicUsize::new(0));
        let listener_count = count.clone();
        let mut subscription = registry.subscribe(Arc::new(move || {
            listener_count.fetch_add(1, Ordering::SeqCst);
        }));
        let mut registration = registry
            .register(definition("x", &["bin"], DocumentPriority::Extension))
            .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(registry.candidates("/a.bin")[0].id, "x");
        registration.dispose();
        registration.dispose();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert!(registry.get_snapshot().is_empty());
        subscription.dispose();
    }

    #[test]
    fn binary_suffixes_must_be_declared_extensions() {
        let registry = DocumentPreviewRegistry::default();
        let mut definition = definition("x", &["bin"], DocumentPriority::Extension);
        definition.binary_extensions = vec!["dat".into()];
        assert!(registry.register(definition).is_err());
    }
}
