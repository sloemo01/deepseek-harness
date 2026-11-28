use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::units::u124c::document_styles::{ClientModuleLoader, DocumentStyles, StyleDocument};

use super::app::{AssemblyDeps, build_render_app};
use super::registry::SlotRegistry;

/// Native presentation surface replacing the browser container element. The
/// implementation owns whatever GPUI window/entity attachment is appropriate;
/// this renderer only requires root replacement and an ordered style document.
pub trait NativeMountSurface {
    /// Install the application root and return the root-specific unmount operation.
    fn install_root(&mut self, root: Rc<dyn Any>) -> Result<Box<dyn FnOnce()>, String>;
    /// Ordered style destination owned by this presentation surface.
    fn style_document(&self) -> Rc<RefCell<dyn StyleDocument>>;
}

/// Resources belonging to one mount, retained so stale cleanup cannot affect a later mount.
struct RendererMount {
    styles: DocumentStyles,
    root: Option<Box<dyn FnOnce()>>,
    releasing: bool,
}

struct UiRendererState {
    current: Option<Rc<RefCell<RendererMount>>>,
    disposed: bool,
}

/// Owns the current application root and its document styles. Semantics mirror
/// the browser UiRenderer: mount-once, boot-order failure is loud, mount cleanup
/// is transactional, and stale unmount closures cannot affect a replacement.
#[derive(Clone)]
pub struct UiRenderer {
    slots: SlotRegistry,
    state: Rc<RefCell<UiRendererState>>,
}

impl UiRenderer {
    pub fn new(slots: SlotRegistry) -> Self {
        Self {
            slots,
            state: Rc::new(RefCell::new(UiRendererState {
                current: None,
                disposed: false,
            })),
        }
    }

    /// Mount the assembled application into a native presentation surface.
    /// Document styles install synchronously before the root is produced, just
    /// as stylesheet attachment precedes the React root render in the browser.
    pub fn mount(
        &self,
        surface: &mut dyn NativeMountSurface,
        modules: Rc<dyn ClientModuleLoader>,
    ) -> Result<Box<dyn FnMut()>, String> {
        if self.state.borrow().disposed {
            return Err("renderer: cannot mount a disposed renderer".into());
        }
        if self.state.borrow().current.is_some() {
            return Err("renderer: application is already mounted".into());
        }
        let mounted = Rc::new(RefCell::new(RendererMount {
            styles: DocumentStyles::new(surface.style_document(), modules),
            root: None,
            releasing: false,
        }));
        self.state.borrow_mut().current = Some(mounted.clone());
        let result = (|| {
            mounted.borrow_mut().styles.mount()?;
            let app = build_render_app(AssemblyDeps {
                slots: self.slots.clone(),
            });
            let root = app().map_err(|error| error.to_string())?;
            if !self
                .state
                .borrow()
                .current
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &mounted))
            {
                return Err("renderer: disposed during application mount".into());
            }
            let uninstall = surface.install_root(root)?;
            mounted.borrow_mut().root = Some(uninstall);
            Ok(())
        })();
        if let Err(error) = result {
            let cleanup = unmount_mount(&self.state, mounted.clone());
            return Err(match cleanup {
                Ok(()) => error,
                Err(cleanup_error) => {
                    format!("renderer: mount and cleanup failed: {error}; {cleanup_error}")
                }
            });
        }
        let state = Rc::downgrade(&self.state);
        let this_mount = mounted.clone();
        let mut detached = false;
        Ok(Box::new(move || {
            if detached {
                return;
            }
            detached = true;
            if let Some(state) = Weak::upgrade(&state)
                && let Err(error) = unmount_mount(&state, this_mount.clone())
            {
                panic!("{error}");
            }
        }))
    }

    /// Close the renderer and release its current root and styles.
    pub fn dispose(&self) {
        if self.state.borrow().disposed {
            return;
        }
        self.state.borrow_mut().disposed = true;
        if let Some(current) = self.state.borrow().current.clone() {
            let _ = unmount_mount(&self.state, current);
        }
    }
}

fn unmount_mount(
    state: &Rc<RefCell<UiRendererState>>,
    mounted: Rc<RefCell<RendererMount>>,
) -> Result<(), String> {
    if !state
        .borrow()
        .current
        .as_ref()
        .is_some_and(|current| Rc::ptr_eq(current, &mounted))
    {
        return Ok(());
    }
    {
        let mut borrowed = mounted.borrow_mut();
        if borrowed.releasing {
            return Ok(());
        }
        borrowed.releasing = true;
    }
    let mut failures = Vec::new();
    let root = mounted.borrow_mut().root.take();
    if let Some(unmount) = root
        && std::panic::catch_unwind(std::panic::AssertUnwindSafe(unmount)).is_err()
    {
        failures.push("root unmount panicked".to_owned());
    }
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mounted.borrow_mut().styles.dispose();
    }))
    .is_err()
    {
        failures.push("document styles disposal panicked".to_owned());
    }
    state.borrow_mut().current = None;
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "renderer: unmount cleanup failed: {}",
            failures.join("; ")
        ))
    }
}
