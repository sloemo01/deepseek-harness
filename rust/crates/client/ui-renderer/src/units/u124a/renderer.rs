use std::collections::HashMap;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{self, AnyElement, IntoElement, ParentElement, Styled, div};

use super::registry::SlotRegistry;
use super::types::*;

/// Context passed across one render dispatch. It intentionally carries no
/// cordis context; entries receive data, callbacks, and scoped render faces.
pub struct RenderContext<'a> {
    pub registry: &'a SlotRegistry,
    pub owner: OwnerProps,
}

/// Result wrapper used by adapters that want to preserve fallback identity.
pub struct RenderedSlot {
    pub element: AnyElement,
    pub entry_count: usize,
}

/// Native renderer over a registry. It performs the same authorization checks
/// as the React implementation before constructing elements.
#[derive(Clone)]
pub struct SlotRenderer {
    registry: SlotRegistry,
}

impl SlotRenderer {
    pub fn new(registry: SlotRegistry) -> Self {
        Self { registry }
    }

    /// The single ctx-level render entry. Only `root` may be rendered through
    /// this boot face; child slots always use an entry-authorized binding.
    pub fn render_root(&self, owner: OwnerProps) -> Result<AnyElement, RenderError> {
        let entries = self.registry.entries_of_slot("root");
        if entries.is_empty() {
            return Err(RenderError::EmptyRoot);
        }
        self.render_entries("root", entries, owner, None)
    }

    /// Render an ordinary slot without caller authorization. This is the
    /// registry/factory dispatcher path; entry-local bindings use
    /// `render_child_for_entry` and receive ownership validation.
    pub fn render_slot(&self, key: &str, owner: OwnerProps) -> Result<AnyElement, RenderError> {
        if self.registry.spec(key).is_none() {
            return Err(RenderError::UndeclaredSlot(key.to_owned()));
        }
        let entries = self.registry.entries_of_slot(key);
        self.render_entries(key, entries, owner, None)
    }

    /// Render chain matches in ascending priority order. Nonmatching entries
    /// produce no element; selected values are passed as `matched`.
    pub fn render_slot_chain(
        &self,
        key: &str,
        owner: OwnerProps,
    ) -> Result<AnyElement, RenderError> {
        match self.registry.spec(key) {
            None => return Err(RenderError::UndeclaredSlot(key.to_owned())),
            Some(spec) if spec.kind != SlotKind::Chain => {
                return Err(RenderError::SlotOwnership(format!(
                    "slot '{key}' is declared '{:?}', not 'chain' — use renderSlot",
                    spec.kind
                )));
            }
            _ => {}
        }
        let matches = self.registry.chain_matches(key, &owner);
        let children = matches
            .into_iter()
            .map(|(entry, matched)| self.render_one(key, &entry, owner.clone(), Some(matched)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(div()
            .flex()
            .flex_col()
            .children(children)
            .into_any_element())
    }

    /// Authorize and render a child declared by one live entry. This is the
    /// stale-authorization and ownership backstop of the browser binding.
    pub fn render_child_for_entry(
        &self,
        entry: &StoredEntry,
        key: &str,
        owner: OwnerProps,
        chain: bool,
    ) -> Result<AnyElement, RenderError> {
        if !self.registry.is_entry_live(entry) {
            return Err(RenderError::StaleAuthorization(format!(
                "renderSlot('{key}') from a disposed registration"
            )));
        }
        let Some(declared) = entry.options.children.get(key) else {
            return Err(RenderError::SlotOwnership(format!(
                "slot '{key}' is not declared by this entry's children"
            )));
        };
        if chain && declared.kind != SlotKind::Chain {
            return Err(RenderError::SlotOwnership(format!(
                "slot '{key}' is declared '{:?}', not 'chain' — use renderSlot",
                declared.kind
            )));
        }
        if !chain && declared.kind == SlotKind::Chain {
            return Err(RenderError::SlotOwnership(format!(
                "slot '{key}' is declared 'chain' — use renderSlotChain"
            )));
        }
        if chain {
            self.render_slot_chain(key, owner)
        } else {
            self.render_slot(key, owner)
        }
    }

    /// Render one committed occurrence of a reusable factory.
    pub fn render_factory_slot(
        &self,
        name: &str,
        values: HashMap<String, Value>,
    ) -> Result<AnyElement, RenderError> {
        let factory = self
            .registry
            .factory(name)
            .ok_or_else(|| RenderError::UndeclaredSlot(format!("factory:{name}")))?;
        let renderer = self.clone();
        let render_slot =
            Rc::new(move |key: &str, owner: OwnerProps| renderer.render_slot(key, owner));
        let renderer = self.clone();
        let render_chain =
            Rc::new(move |key: &str, owner: OwnerProps| renderer.render_slot_chain(key, owner));
        let renderer = self.clone();
        let render_factory = Rc::new(move |factory_name: &str, values| {
            renderer.render_factory_slot(factory_name, values)
        });
        let input = RenderInput {
            slot_name: name,
            owner: Rc::new(()),
            matched: None,
            inject: Rc::new(values),
            render_slot,
            render_slot_chain: render_chain,
            render_factory_slot: render_factory,
        };
        (factory.component)(&input)
    }

    fn render_entries(
        &self,
        key: &str,
        entries: Vec<StoredEntry>,
        owner: OwnerProps,
        matched: Option<Value>,
    ) -> Result<AnyElement, RenderError> {
        let children = entries
            .iter()
            .map(|entry| self.render_one(key, entry, owner.clone(), matched.clone()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(div()
            .flex()
            .flex_col()
            .children(children)
            .into_any_element())
    }

    fn render_one(
        &self,
        key: &str,
        entry: &StoredEntry,
        owner: OwnerProps,
        matched: Option<Value>,
    ) -> Result<AnyElement, RenderError> {
        if !self.registry.is_entry_live(entry) {
            return Err(RenderError::StaleAuthorization(format!(
                "entry for slot '{key}' was disposed before render"
            )));
        }
        let inject = entry
            .options
            .inject
            .as_ref()
            .map(|inject| Rc::new(inject()))
            .unwrap_or_else(|| Rc::new(HashMap::new()));
        let renderer = self.clone();
        let caller = entry.clone();
        let render_slot = Rc::new(move |child: &str, owner: OwnerProps| {
            renderer.render_child_for_entry(&caller, child, owner, false)
        });
        let renderer = self.clone();
        let caller = entry.clone();
        let render_chain = Rc::new(move |child: &str, owner: OwnerProps| {
            renderer.render_child_for_entry(&caller, child, owner, true)
        });
        let renderer = self.clone();
        let render_factory =
            Rc::new(move |name: &str, values| renderer.render_factory_slot(name, values));
        let input = RenderInput {
            slot_name: key,
            owner,
            matched,
            inject,
            render_slot,
            render_slot_chain: render_chain,
            render_factory_slot: render_factory,
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (entry.component)(&input)))
            .unwrap_or_else(|_| {
                Err(RenderError::ComponentPanic(format!(
                    "entry for slot '{key}' panicked during render"
                )))
            })
    }

    /// Empty GPUI fallback used by adapters that explicitly model optional
    /// slots. Absence of a registration is not silently mapped to this value.
    pub fn empty() -> AnyElement {
        gpui::div().into_any_element()
    }
}
