//! Browser renderer adapter contract for slot composition.
//!
//! The composition kernel stores platform-neutral component keys. This trait is
//! the only edge at which a host renderer (GPUI in the native shell, or another
//! WASM-capable renderer) resolves those keys and composes host elements.

use std::any::Any;
use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::{StoredEntry, StoredFactory};

use crate::slots::BrowserSlotKind;

/// Host-renderer bridge for slot occupants and reusable factories.
///
/// Returned values are opaque host element/view handles. The composition kernel
/// never inspects them, so this contract carries no GPUI, DOM, or thread affine
/// types and remains usable by a WASM-hosted renderer adapter.
pub trait BrowserRendererAdapter {
    /// Resolve one registered entry component into a host renderable value.
    fn render_entry(&self, entry: &StoredEntry) -> Result<Rc<dyn Any>, String>;

    /// Resolve one registered factory definition into a host renderable value.
    fn render_factory(&self, factory: &StoredFactory) -> Result<Rc<dyn Any>, String>;

    /// Compose the already-rendered active occupants of one slot according to
    /// its cardinality. Chain ordering and shadowing have already been applied
    /// by the slot registry; the adapter must not reorder them.
    fn compose_slot(
        &self,
        slot: &str,
        kind: BrowserSlotKind,
        occupants: Vec<Rc<dyn Any>>,
    ) -> Result<Rc<dyn Any>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::{
        BrowserComponentKey, BrowserSlotComposition, BrowserSlotEntrySpec, BrowserSlotScope,
    };
    use std::cell::RefCell;

    struct Adapter {
        seen: RefCell<Vec<String>>,
    }

    impl BrowserRendererAdapter for Adapter {
        fn render_entry(&self, entry: &StoredEntry) -> Result<Rc<dyn Any>, String> {
            let key = entry
                .component
                .downcast_ref::<BrowserComponentKey>()
                .ok_or_else(|| "component is not a browser component key".to_owned())?;
            self.seen.borrow_mut().push(key.component.clone());
            Ok(Rc::new(key.component.clone()))
        }

        fn render_factory(&self, _factory: &StoredFactory) -> Result<Rc<dyn Any>, String> {
            Err("no factory in this test".to_owned())
        }

        fn compose_slot(
            &self,
            slot: &str,
            _kind: BrowserSlotKind,
            occupants: Vec<Rc<dyn Any>>,
        ) -> Result<Rc<dyn Any>, String> {
            Ok(Rc::new((slot.to_owned(), occupants.len())))
        }
    }

    #[test]
    fn adapter_resolves_browser_component_keys_at_the_renderer_edge() {
        let slots = BrowserSlotComposition::new();
        let parent = slots
            .register_entry(
                BrowserSlotEntrySpec::new("root", BrowserSlotScope::Root).child(
                    "test.slot",
                    BrowserSlotKind::Single,
                    BrowserSlotScope::Root,
                ),
                BrowserComponentKey::new("test", "parent").handle(),
            )
            .unwrap();
        let lease = slots
            .register_entry(
                BrowserSlotEntrySpec::new("test.slot", BrowserSlotScope::Root),
                BrowserComponentKey::new("test", "child").handle(),
            )
            .unwrap();
        let entries = slots.entries_of_slot("test.slot");
        let adapter = Adapter {
            seen: RefCell::new(Vec::new()),
        };
        let rendered = adapter.render_entry(&entries[0]).unwrap();
        assert_eq!(rendered.downcast_ref::<String>().unwrap(), "child");
        drop(lease);
        drop(parent);
    }
}
