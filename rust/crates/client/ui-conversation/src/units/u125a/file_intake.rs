//! Document-level paste routing across mounted composers.
//!
//! The browser oracle reads DOM relationships directly. Native GPUI instead
//! receives those relationships as capabilities from the render adapter; this
//! module keeps the exact routing policy platform-neutral and testable.

use std::collections::BTreeSet;
use std::sync::Arc;

/// One clipboard file. `directory` mirrors `webkitGetAsEntry()?.isDirectory`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClipboardFile {
    pub id: String,
    pub name: String,
    pub directory: bool,
}

/// Clipboard files in clipboard order plus directory member identities.
pub fn clipboard_files(items: &[ClipboardFile]) -> (Vec<ClipboardFile>, BTreeSet<String>) {
    let files = items.to_vec();
    let directories = items
        .iter()
        .filter(|item| item.directory)
        .map(|item| item.id.clone())
        .collect();
    (files, directories)
}

/// Composer paste destination fact/capability facade supplied by a native adapter.
pub trait ComposerFileIntakeTarget {
    /// Stable target identity.
    fn id(&self) -> usize;
    /// Whether the target's card is connected, outside hidden/inert subtrees,
    /// and inside the foreground modal when one exists.
    fn addressable(&self) -> bool;
    /// Whether this composer can currently accept files.
    fn accepts(&self) -> bool;
    /// Whether this is the main Conversation occurrence.
    fn main_occurrence(&self) -> bool;
    /// Whether focus is inside this composer's card.
    fn contains_focus(&self) -> bool;
    /// Receive files and directory identities.
    fn add(&self, files: Vec<ClipboardFile>, directories: Option<BTreeSet<String>>);
}

/// Paste payload after the native event adapter has applied browser-equivalent
/// early-outs (`defaultPrevented`, editable-origin ownership, no file items).
pub struct PasteEvent {
    pub default_prevented: bool,
    pub origin_is_editable: bool,
    pub files: Vec<ClipboardFile>,
}

/// Registration callback shared by composers of one plugin instance.
#[derive(Clone, Default)]
pub struct ComposerFileIntake {
    inner: Arc<Mutex<Inner>>,
}

use std::sync::Mutex;

#[derive(Default)]
struct Inner {
    targets: Vec<Arc<dyn ComposerFileIntakeTarget>>,
    focused: Option<usize>,
}

impl ComposerFileIntake {
    /// Register one composer target. The returned closure is idempotent and
    /// performs the same removal as the browser effect cleanup.
    pub fn register(&mut self, target: Arc<dyn ComposerFileIntakeTarget>) -> impl FnMut() + use<> {
        let id = target.id();
        {
            let mut inner = self.inner.lock().expect("file intake poisoned");
            if target.contains_focus() {
                inner.focused = Some(id);
            }
            inner.targets.push(target);
        }
        let inner = Arc::clone(&self.inner);
        let mut disposed = false;
        move || {
            if disposed {
                return;
            }
            disposed = true;
            let mut inner = inner.lock().expect("file intake poisoned");
            inner.targets.retain(|target| target.id() != id);
            if inner.focused == Some(id) {
                inner.focused = None;
            }
        }
    }

    /// Owner-side removal, equivalent to invoking the registration disposer.
    pub fn unregister(&mut self, id: usize) {
        let mut inner = self.inner.lock().expect("file intake poisoned");
        inner.targets.retain(|target| target.id() != id);
        if inner.focused == Some(id) {
            inner.focused = None;
        }
    }

    /// Document focus-in notification.
    pub fn focus_in(&mut self) {
        let mut inner = self.inner.lock().expect("file intake poisoned");
        inner.focused = inner
            .targets
            .iter()
            .find(|target| target.contains_focus())
            .map(|target| target.id());
    }

    fn addressable<'a>(
        inner: &'a Inner,
    ) -> impl Iterator<Item = &'a Arc<dyn ComposerFileIntakeTarget>> {
        inner.targets.iter().filter(|target| target.addressable())
    }

    /// Most recently focused accepting composer, otherwise the main composer.
    pub fn paste_target(&self) -> Option<Arc<dyn ComposerFileIntakeTarget>> {
        let inner = self.inner.lock().expect("file intake poisoned");
        let candidates: Vec<_> = Self::addressable(&inner)
            .filter(|target| target.accepts())
            .cloned()
            .collect();
        if let Some(focused) = inner.focused {
            if let Some(target) = candidates.iter().find(|target| target.id() == focused) {
                return Some(Arc::clone(target));
            }
        }
        candidates
            .into_iter()
            .find(|target| target.main_occurrence())
    }

    /// Route one document paste. Returns true when the event was consumed.
    pub fn paste(&self, event: PasteEvent) -> bool {
        if event.default_prevented || event.origin_is_editable || event.files.is_empty() {
            return false;
        }
        let Some(target) = self.paste_target() else {
            return false;
        };
        let directories: BTreeSet<String> = event
            .files
            .iter()
            .filter(|file| file.directory)
            .map(|file| file.id.clone())
            .collect();
        target.add(
            event.files,
            (!directories.is_empty()).then_some(directories),
        );
        true
    }

    pub fn is_empty(&self) -> bool {
        self.inner
            .lock()
            .expect("file intake poisoned")
            .targets
            .is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Target {
        id: usize,
        main: bool,
        accepts: bool,
        addressable: bool,
        focus: bool,
        added: Arc<Mutex<Vec<Vec<String>>>>,
    }

    impl ComposerFileIntakeTarget for Target {
        fn id(&self) -> usize {
            self.id
        }
        fn addressable(&self) -> bool {
            self.addressable
        }
        fn accepts(&self) -> bool {
            self.accepts
        }
        fn main_occurrence(&self) -> bool {
            self.main
        }
        fn contains_focus(&self) -> bool {
            self.focus
        }
        fn add(&self, files: Vec<ClipboardFile>, _: Option<BTreeSet<String>>) {
            self.added
                .lock()
                .unwrap()
                .push(files.into_iter().map(|file| file.id).collect());
        }
    }

    fn file(id: &str) -> ClipboardFile {
        ClipboardFile {
            id: id.into(),
            name: id.into(),
            directory: false,
        }
    }

    #[test]
    fn focused_accepting_composer_wins_over_main() {
        let added = Arc::new(Mutex::new(Vec::new()));
        let mut intake = ComposerFileIntake::default();
        let _unregister = intake.register(Arc::new(Target {
            id: 1,
            main: true,
            accepts: true,
            addressable: true,
            focus: false,
            added: added.clone(),
        }));
        let _unregister = intake.register(Arc::new(Target {
            id: 2,
            main: false,
            accepts: true,
            addressable: true,
            focus: true,
            added: added.clone(),
        }));
        intake.focus_in();
        assert!(intake.paste(PasteEvent {
            default_prevented: false,
            origin_is_editable: false,
            files: vec![file("f")]
        }));
        assert_eq!(added.lock().unwrap().as_slice(), [vec!["f".to_string()]]);
    }

    #[test]
    fn main_is_fallback_and_editable_or_empty_paste_is_not_routed() {
        let added = Arc::new(Mutex::new(Vec::new()));
        let mut intake = ComposerFileIntake::default();
        let _unregister = intake.register(Arc::new(Target {
            id: 1,
            main: true,
            accepts: true,
            addressable: true,
            focus: false,
            added: added.clone(),
        }));
        assert!(!intake.paste(PasteEvent {
            default_prevented: false,
            origin_is_editable: true,
            files: vec![file("f")]
        }));
        assert!(!intake.paste(PasteEvent {
            default_prevented: false,
            origin_is_editable: false,
            files: vec![]
        }));
        assert!(intake.paste(PasteEvent {
            default_prevented: false,
            origin_is_editable: false,
            files: vec![file("f")]
        }));
    }
}
