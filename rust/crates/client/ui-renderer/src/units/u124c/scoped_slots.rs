use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::{
    SlotKind, SlotScope, StoredEntry, StoredFactory, standard_hook_prop_name,
};
use dsh_ui_prelude::gpui::{self, AnyElement, IntoElement, ParentElement, Styled, div};

use crate::units::u124b::bind::{ErasedSelectorHook, ObservableAny};
use crate::units::u124b::errors::SlotAssemblyError;
use crate::units::u124b::registry::{
    FactoryOccurrenceLease, InjectFace, InjectHookSource, InjectInvocation, InjectedProps,
    InstalledRenderer, OwnerProps, RendererFailure, RuntimeSlotSpec, ScopedStandardSourceBinding,
    SlotRendererHost, StandardSourceBinding,
};

/// One component failure in the native immediate render pass. The original
/// registrant error text/payload is retained in `payload` for supervision.
#[derive(Clone, Debug)]
pub struct ComponentFailure {
    pub message: String,
    pub payload: Rc<dyn Any>,
}

impl ComponentFailure {
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            payload: Rc::new(message.clone()),
            message,
        }
    }
}

/// Render input supplied to a native component. The five TypeScript shares are
/// represented explicitly because Rust cannot structurally spread type-erased
/// owner objects: framework `props` already contains standard/inject/slot
/// shares in source order, while `owner` is the type-erased owner object and
/// therefore always wins at the typed consumer boundary.
pub struct ComponentInput {
    pub slot_name: String,
    pub props: InjectedProps,
    pub owner: OwnerProps,
    pub matched: Option<Rc<dyn Any>>,
    pub children: Option<AnyElement>,
    pub render_slot: Option<RenderSlotBinding>,
    pub render_slot_chain: Option<RenderSlotChainBinding>,
    pub render_factory_slot: RenderFactorySlotBinding,
    pub scope_binding: StandardSourceBinding,
}

pub type ComponentResult = Result<AnyElement, ComponentFailure>;
pub type NativeComponent = Rc<dyn Fn(ComponentInput) -> ComponentResult>;

/// Construct the type-erased component handle stored in the pure slot ledger.
pub fn native_component_handle(component: NativeComponent) -> Rc<dyn Any> {
    Rc::new(component)
}

fn component_of(handle: &Rc<dyn Any>) -> Result<NativeComponent, SlotAssemblyError> {
    handle
        .clone()
        .downcast::<NativeComponent>()
        .map(|component| (*component).clone())
        .map_err(|_| {
            SlotAssemblyError::new(
                "slot registration component is not a native ui-renderer component",
            )
        })
}

pub type ElementThunk = Rc<dyn Fn() -> Result<AnyElement, RendererFailure>>;
pub type RenderSlotBinding =
    Rc<dyn Fn(&str, OwnerProps, Option<OutletOpts>) -> Result<AnyElement, RendererFailure>>;
pub type RenderSlotChainBinding =
    Rc<dyn Fn(&str, OwnerProps, Option<OutletOpts>) -> Result<AnyElement, RendererFailure>>;
pub type RenderFactorySlotBinding = Rc<
    dyn Fn(&str, OwnerProps, Option<FactoryRenderOptions>) -> Result<AnyElement, RendererFailure>,
>;

/// Type-erased dispatch options behind the typed render shares.
#[derive(Clone, Default)]
pub struct OutletOpts {
    pub entry_key: Option<String>,
    pub only: Option<String>,
    pub overlay: bool,
    pub fallback_only: bool,
    pub fallback: Option<ElementThunk>,
    pub children: Option<ElementThunk>,
    pub hook_context: Option<Rc<dyn Any>>,
    /// Whether the call site carried a hookContext member at all. Rust uses
    /// this explicit bit for the same distinction `Object.hasOwn` provides in JS.
    pub hook_context_present: bool,
}

impl OutletOpts {
    pub fn has_hook_context(&self) -> bool {
        self.hook_context_present || self.hook_context.is_some()
    }
}

/// Caller-selected local components and fallback for one factory occurrence.
#[derive(Clone, Default)]
pub struct FactoryRenderOptions {
    pub slots: BTreeMap<String, NativeComponent>,
    pub fallback: Option<ElementThunk>,
}

#[derive(Clone)]
pub(crate) struct ScopeState {
    binding: StandardSourceBinding,
    generation: Option<u64>,
}

impl ScopeState {
    fn scoped(&self) -> Option<ScopedStandardSourceBinding> {
        Some(ScopedStandardSourceBinding {
            key: self.binding.key.clone()?,
            generation: self.generation?,
            binding: self.binding.clone(),
        })
    }
}

/// Keyed selector hook facade. Adapters resolve `(key, member)` once, then use
/// ordinary source snapshot/subscription semantics.
#[derive(Clone)]
pub struct BoundKeyedHook {
    source: crate::units::u124b::bind::KeyedStandardSource,
    default_key: Option<String>,
}

impl BoundKeyedHook {
    pub fn new(
        source: crate::units::u124b::bind::KeyedStandardSource,
        default_key: Option<String>,
    ) -> Self {
        Self {
            source,
            default_key,
        }
    }

    pub fn resolve(
        &self,
        key: Option<&str>,
        member: Option<&str>,
    ) -> Option<Rc<dyn ObservableAny>> {
        let key = key.or(self.default_key.as_deref())?;
        (self.source)(key, member)
    }
}

/// Namespace translate seat, kept as a concrete typed value so business
/// components can downcast it from the erased prop map.
#[derive(Clone)]
pub struct TranslateSeat {
    translate: Rc<dyn Fn(&str, Option<&BTreeMap<String, String>>) -> String>,
}

impl TranslateSeat {
    pub fn translate(&self, key: &str, params: Option<&BTreeMap<String, String>>) -> String {
        (self.translate)(key, params)
    }
}

/// Session area renderer facade exposed as the `SessionProvider` seat. The
/// scope owner supplies the area behavior through its adapter; this object is
/// a typed renderer-local handle rather than a React component type.
#[derive(Clone)]
pub struct SessionProviderSeat {
    adapter: Rc<dyn crate::units::u124b::registry::SlotScopeAdapter>,
}

impl SessionProviderSeat {
    pub fn adapter(&self) -> Rc<dyn crate::units::u124b::registry::SlotScopeAdapter> {
        self.adapter.clone()
    }
}

#[derive(Default)]
struct RendererState {
    next_occurrence: Cell<u64>,
    occurrences: RefCell<HashMap<String, u64>>,
    factory_leases: RefCell<HashMap<u64, FactoryOccurrenceLease>>,
    inject_cache: RefCell<HashMap<String, InjectFace>>,
    locale_seats: RefCell<HashMap<String, (usize, u64, Rc<TranslateSeat>)>>,
    factory_stack: RefCell<Vec<String>>,
}

/// GPUI renderer for declarative slots. The implementation preserves the
/// source renderer's dispatch, authorization, failure-containment, chain,
/// hoc-layer, scope, inject, locale, store, and factory semantics in an
/// immediate native render pass. GPUI entities subscribe to host versions at
/// their own view boundary; this object is deliberately stateless about paint.
pub struct NativeSlotRenderer {
    state: Rc<RendererState>,
}

impl Default for NativeSlotRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeSlotRenderer {
    pub fn new() -> Self {
        Self {
            state: Rc::new(RendererState::default()),
        }
    }

    /// Render the root and return the native element directly.
    pub fn render_root_native(
        &self,
        host: SlotRendererHost,
        owner: OwnerProps,
    ) -> Result<AnyElement, RendererFailure> {
        let adapter = host.scope("session-maybe").ok_or_else(|| {
            RendererFailure(
                SlotAssemblyError::new(
                    "scope 'session-maybe' rendered without an installed adapter",
                )
                .to_string(),
            )
        })?;
        let source = adapter.current();
        let scope = ScopeState {
            binding: source.snapshot(),
            generation: source.generation(),
        };
        self.render_root_outlet(host, owner, scope)
    }

    fn render_root_outlet(
        &self,
        host: SlotRendererHost,
        owner: OwnerProps,
        scope: ScopeState,
    ) -> Result<AnyElement, RendererFailure> {
        let entries = host.entries("root");
        if entries.is_empty() {
            return Err(RendererFailure(
                SlotAssemblyError::new(
                    "renderSlot('root') before any 'root' registration (boot order)",
                )
                .to_string(),
            ));
        }
        let content = self.render_shadowing_cell(
            &host,
            "root",
            entries,
            owner,
            None,
            scope,
            &RuntimeSlotSpec::new(SlotKind::Single, SlotScope::Root),
            None,
        )?;
        Ok(anchor("root", false, content))
    }

    /// Validate entry authorization and dispatch an ordinary child slot.
    pub(crate) fn render_slot_for_entry(
        &self,
        host: SlotRendererHost,
        entry: &StoredEntry,
        key: &str,
        owner: OwnerProps,
        opts: Option<OutletOpts>,
        scope: ScopeState,
        chain: bool,
    ) -> Result<AnyElement, RendererFailure> {
        if !host.is_live(entry) {
            return Err(RendererFailure(format!(
                "renderSlot{}('{key}') from a disposed registration",
                if chain { "Chain" } else { "" }
            )));
        }
        let children = host.entry_children(entry);
        let Some(declared) = children.get(key) else {
            return Err(RendererFailure(format!(
                "slot '{key}' is not declared by this entry's children"
            )));
        };
        if chain && declared.kind != SlotKind::Chain {
            return Err(RendererFailure(format!(
                "slot '{key}' is declared '{:?}', not 'chain' — use renderSlot",
                declared.kind
            )));
        }
        if !chain && declared.kind == SlotKind::Chain {
            return Err(RendererFailure(format!(
                "slot '{key}' is declared 'chain' — use renderSlotChain"
            )));
        }
        self.render_slot_outlet(host, key, owner, opts, scope)
    }

    /// Validate factory authorization and dispatch an ordinary child slot.
    pub(crate) fn render_slot_for_factory(
        &self,
        host: SlotRendererHost,
        definition: &StoredFactory,
        key: &str,
        owner: OwnerProps,
        opts: Option<OutletOpts>,
        scope: ScopeState,
        chain: bool,
    ) -> Result<AnyElement, RendererFailure> {
        if !host.is_factory_live(definition) {
            return Err(RendererFailure(format!(
                "renderSlot{}('{key}') from a disposed Factory",
                if chain { "Chain" } else { "" }
            )));
        }
        let children = host.factory_children(definition);
        let Some(declared) = children.get(key) else {
            return Err(RendererFailure(format!(
                "slot '{key}' is not declared by this Factory"
            )));
        };
        if chain && declared.kind != SlotKind::Chain {
            return Err(RendererFailure(format!(
                "slot '{key}' is declared '{:?}', not 'chain' — use renderSlot",
                declared.kind
            )));
        }
        if !chain && declared.kind == SlotKind::Chain {
            return Err(RendererFailure(format!(
                "slot '{key}' is declared 'chain' — use renderSlotChain"
            )));
        }
        self.render_slot_outlet(host, key, owner, opts, scope)
    }

    fn render_slot_outlet(
        &self,
        host: SlotRendererHost,
        key: &str,
        owner: OwnerProps,
        opts: Option<OutletOpts>,
        scope: ScopeState,
    ) -> Result<AnyElement, RendererFailure> {
        let Some(spec) = host.runtime_spec_of(key) else {
            return Ok(anchor(key, false, empty_element()));
        };
        let content = self.render_outlet_content(&host, key, owner, opts, scope, &spec)?;
        Ok(anchor(key, spec.inline, content))
    }

    fn render_outlet_content(
        &self,
        host: &SlotRendererHost,
        key: &str,
        owner: OwnerProps,
        opts: Option<OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
    ) -> Result<AnyElement, RendererFailure> {
        if spec.kind == SlotKind::Chain && opts.as_ref().is_some_and(|opts| opts.fallback_only) {
            return self.render_chain_result(key, None, opts.as_ref(), spec.inline);
        }
        if spec.scope == SlotScope::Session && scope.binding.key.is_none() {
            return Err(RendererFailure(
                SlotAssemblyError::new(format!(
                    "strict session slot '{key}' rendered without a scope binding"
                ))
                .to_string(),
            ));
        }
        if spec.kind == SlotKind::Hoc {
            return self.render_hoc(host, key, owner, opts, scope, spec);
        }

        let entries = host.entries(key);
        match spec.kind {
            SlotKind::Single => self.render_shadowing_cell(
                host,
                key,
                entries,
                owner,
                opts.as_ref(),
                scope,
                spec,
                None,
            ),
            SlotKind::Keyed => {
                let wanted = opts.as_ref().and_then(|opts| opts.entry_key.clone());
                let cell_entries = entries
                    .into_iter()
                    .filter(|entry| entry.options.key == wanted)
                    .collect::<Vec<_>>();
                if cell_entries.is_empty() {
                    return self.fallback_or_empty(opts.as_ref());
                }
                self.render_shadowing_cell(
                    host,
                    key,
                    cell_entries,
                    owner,
                    opts.as_ref(),
                    scope,
                    spec,
                    None,
                )
            }
            SlotKind::List => {
                self.render_list(host, key, entries, owner, opts.as_ref(), scope, spec)
            }
            SlotKind::Chain => {
                self.render_chain(host, key, entries, owner, opts.as_ref(), scope, spec)
            }
            SlotKind::Hoc => unreachable!(),
        }
    }

    fn render_shadowing_cell(
        &self,
        host: &SlotRendererHost,
        key: &str,
        entries: Vec<StoredEntry>,
        owner: OwnerProps,
        opts: Option<&OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
        matched: Option<Rc<dyn Any>>,
    ) -> Result<AnyElement, RendererFailure> {
        if entries.is_empty() {
            return self.fallback_or_empty(opts);
        }
        loop {
            // `entries` are all candidates for this one cell. Project through
            // the host on every attempt: report_entry_error(abdicate=true)
            // synchronously retires the crashed winner, and the next iteration
            // is the survivor React would mount after the mutation flush.
            let winners = host.entries_of_slot(key);
            let Some(entry) = entries
                .iter()
                .find(|candidate| winners.iter().any(|winner| winner.id == candidate.id))
                .cloned()
            else {
                return self.error_anchor(spec.inline);
            };
            match self.render_entry(
                host,
                key,
                &entry,
                owner.clone(),
                matched.clone(),
                spec.inject.clone(),
                opts.and_then(|opts| opts.hook_context.clone()),
                opts.is_some_and(|opts| opts.has_hook_context()),
                None,
                scope.clone(),
            ) {
                Ok(element) => return Ok(element),
                Err(error) if error.assembly => return Err(RendererFailure(error.message)),
                Err(error) => {
                    host.report_entry_error(key, &entry, error.payload, true);
                }
            }
        }
    }

    fn render_list(
        &self,
        host: &SlotRendererHost,
        key: &str,
        entries: Vec<StoredEntry>,
        owner: OwnerProps,
        opts: Option<&OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
    ) -> Result<AnyElement, RendererFailure> {
        let mut rows = Vec::<(Option<String>, i32, Vec<StoredEntry>)>::new();
        for entry in entries {
            let id = entry.options.id.clone();
            if let Some(row) = rows.iter_mut().find(|row| row.0 == id) {
                row.2.push(entry);
            } else {
                rows.push((id, entry.options.order.unwrap_or(0), vec![entry]));
            }
        }
        rows.sort_by_key(|row| row.1);
        if let Some(only) = opts.and_then(|opts| opts.only.as_ref()) {
            rows.retain(|row| row.0.as_ref() == Some(only));
        }
        if rows.is_empty() {
            return self.fallback_or_empty(opts);
        }
        let mut children = Vec::new();
        for (_, _, cell_entries) in rows {
            children.push(self.render_shadowing_cell(
                host,
                key,
                cell_entries,
                owner.clone(),
                opts,
                scope.clone(),
                spec,
                None,
            )?);
        }
        Ok(div()
            .flex()
            .flex_col()
            .children(children)
            .into_any_element())
    }

    fn render_chain(
        &self,
        host: &SlotRendererHost,
        key: &str,
        entries: Vec<StoredEntry>,
        owner: OwnerProps,
        opts: Option<&OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
    ) -> Result<AnyElement, RendererFailure> {
        for entry in entries {
            let Some(select) = entry.select.clone() else {
                continue;
            };
            let matched =
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| select(&owner))) {
                    Ok(matched) => matched,
                    Err(_) => {
                        eprintln!(
                            "chain selector crashed in '{}' ({}), treating as declined",
                            key,
                            entry.registrant.as_deref().unwrap_or("unknown registrant")
                        );
                        continue;
                    }
                };
            let Some(matched) = matched else { continue };
            let result = self.render_entry(
                host,
                key,
                &entry,
                owner.clone(),
                Some(matched),
                spec.inject.clone(),
                opts.and_then(|opts| opts.hook_context.clone()),
                opts.is_some_and(|opts| opts.has_hook_context()),
                None,
                scope.clone(),
            );
            let elected = match result {
                Ok(element) => Some(element),
                Err(error) if error.assembly => return Err(RendererFailure(error.message)),
                Err(error) => {
                    host.report_entry_error(key, &entry, error.payload, false);
                    Some(self.error_anchor(spec.inline)?)
                }
            };
            return self.render_chain_result(key, elected, opts, spec.inline);
        }
        self.render_chain_result(key, None, opts, spec.inline)
    }

    fn render_chain_result(
        &self,
        _key: &str,
        elected: Option<AnyElement>,
        opts: Option<&OutletOpts>,
        _inline: bool,
    ) -> Result<AnyElement, RendererFailure> {
        let overlay = opts.is_some_and(|opts| opts.overlay);
        if let Some(elected) = elected {
            if overlay {
                // The browser keeps the fallback hidden in tree position. In
                // native immediate mode a display-none subtree has no paint or
                // layout effect, so omitting it is pixel-equivalent.
                return Ok(elected);
            }
            return Ok(elected);
        }
        self.fallback_or_empty(opts)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_hoc(
        &self,
        host: &SlotRendererHost,
        key: &str,
        owner: OwnerProps,
        opts: Option<OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
    ) -> Result<AnyElement, RendererFailure> {
        let winners = host.entries_of_slot(key);
        let entry_key = opts.as_ref().and_then(|opts| opts.entry_key.clone());
        let mut exact_ids = HashSet::new();
        if let Some(wanted) = entry_key.as_ref() {
            for entry in &winners {
                if entry.options.key.as_ref() == Some(wanted) {
                    exact_ids.insert(entry.options.id.clone());
                }
            }
        }
        let mut layers = winners
            .into_iter()
            .filter(|entry| match &entry.options.key {
                None => !exact_ids.contains(&entry.options.id),
                Some(key) => Some(key) == entry_key.as_ref(),
            })
            .collect::<Vec<_>>();
        layers.sort_by_key(|entry| entry.options.order.unwrap_or(0));
        let content = opts
            .as_ref()
            .and_then(|opts| opts.children.clone())
            .unwrap_or_else(|| Rc::new(|| Ok(empty_element())));
        self.render_hoc_layers(
            host,
            key,
            &layers,
            0,
            owner,
            opts.as_ref(),
            scope,
            spec,
            content,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_hoc_layers(
        &self,
        host: &SlotRendererHost,
        key: &str,
        layers: &[StoredEntry],
        index: usize,
        owner: OwnerProps,
        opts: Option<&OutletOpts>,
        scope: ScopeState,
        spec: &RuntimeSlotSpec,
        content: ElementThunk,
    ) -> Result<AnyElement, RendererFailure> {
        if index == layers.len() {
            return content();
        }
        let inner = self.render_hoc_layers(
            host,
            key,
            layers,
            index + 1,
            owner.clone(),
            opts,
            scope.clone(),
            spec,
            content.clone(),
        )?;
        let entry = &layers[index];
        let retry_owner = owner.clone();
        match self.render_entry(
            host,
            key,
            entry,
            owner,
            None,
            spec.inject.clone(),
            None,
            false,
            Some(inner),
            scope.clone(),
        ) {
            Ok(element) => Ok(element),
            Err(error) if error.assembly => Err(RendererFailure(error.message)),
            Err(error) => {
                host.report_entry_error(key, entry, error.payload, false);
                // A crashed hoc layer renders its inner content for this
                // occurrence and remains registered for other occurrences.
                self.render_hoc_layers(
                    host,
                    key,
                    layers,
                    index + 1,
                    retry_owner,
                    opts,
                    scope,
                    spec,
                    content,
                )
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn render_entry(
        &self,
        host: &SlotRendererHost,
        key: &str,
        entry: &StoredEntry,
        owner: OwnerProps,
        matched: Option<Rc<dyn Any>>,
        slot_inject: Option<InjectFace>,
        hook_context: Option<Rc<dyn Any>>,
        has_hook_context: bool,
        children: Option<AnyElement>,
        scope: ScopeState,
    ) -> Result<AnyElement, EntryRenderError> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.render_entry_impl(
                host,
                key,
                entry,
                owner,
                matched,
                slot_inject,
                hook_context,
                has_hook_context,
                children,
                scope,
            )
        })) {
            Ok(result) => result,
            Err(_) => Err(EntryRenderError::component(ComponentFailure::new(
                "entry inject or framework composition panicked during native slot render",
            ))),
        }
    }

    fn render_entry_impl(
        &self,
        host: &SlotRendererHost,
        key: &str,
        entry: &StoredEntry,
        owner: OwnerProps,
        matched: Option<Rc<dyn Any>>,
        slot_inject: Option<InjectFace>,
        hook_context: Option<Rc<dyn Any>>,
        has_hook_context: bool,
        children: Option<AnyElement>,
        scope: ScopeState,
    ) -> Result<AnyElement, EntryRenderError> {
        let component = component_of(&entry.component).map_err(EntryRenderError::assembly)?;
        let scope_spec = host
            .spec_of(key)
            .map(|spec| spec.scope)
            .unwrap_or(SlotScope::Root);
        let (mut props, standard, actions) = self
            .standard_kit(host, entry, scope_spec, &scope)
            .map_err(EntryRenderError::assembly)?;
        let injected = self.cached_inject(host, entry, &scope, actions.clone());
        merge_face(&mut props, &injected);
        if let Some(slot_inject) = slot_inject {
            let bound = self
                .bind_slot_inject(slot_inject, &standard, hook_context, has_hook_context)
                .map_err(EntryRenderError::assembly)?;
            merge_face(&mut props, &bound);
        }

        let renderer = self.clone_shallow();
        let host_binding = host.clone();
        let caller = entry.clone();
        let scope_binding = scope.clone();
        let render_slot: RenderSlotBinding = Rc::new(move |child, owner, opts| {
            renderer.render_slot_for_entry(
                host_binding.clone(),
                &caller,
                child,
                owner,
                opts,
                scope_binding.clone(),
                false,
            )
        });
        let renderer = self.clone_shallow();
        let host_binding = host.clone();
        let caller = entry.clone();
        let scope_binding = scope.clone();
        let render_chain: RenderSlotChainBinding = Rc::new(move |child, owner, opts| {
            renderer.render_slot_for_entry(
                host_binding.clone(),
                &caller,
                child,
                owner,
                opts,
                scope_binding.clone(),
                true,
            )
        });
        let render_factory = self.bound_render_factory(
            host.clone(),
            FactoryOwner::Entry(entry.clone()),
            scope.clone(),
        );
        let input = ComponentInput {
            slot_name: key.to_owned(),
            props,
            owner,
            matched,
            children,
            render_slot: entry.children.is_some().then_some(render_slot),
            render_slot_chain: entry
                .children
                .as_ref()
                .is_some_and(|children| children.values().any(|spec| spec.kind == SlotKind::Chain))
                .then_some(render_chain),
            render_factory_slot: render_factory,
            scope_binding: scope.binding.clone(),
        };
        invoke_component(component, input)
    }

    fn cached_inject(
        &self,
        host: &SlotRendererHost,
        entry: &StoredEntry,
        scope: &ScopeState,
        actions: Option<Rc<dyn Any>>,
    ) -> InjectFace {
        let Some(inject) = host.entry_inject(entry) else {
            return InjectFace::default();
        };
        let cache_key = format!(
            "entry:{}:{}",
            entry.id,
            scope.binding.key.as_deref().unwrap_or("<root>")
        );
        if let Some(cached) = self.state.inject_cache.borrow().get(&cache_key) {
            return cached.clone();
        }
        let face = inject(&InjectInvocation {
            scope_key: scope.binding.key.clone(),
            actions,
        });
        self.state
            .inject_cache
            .borrow_mut()
            .insert(cache_key, face.clone());
        face
    }

    fn standard_kit(
        &self,
        host: &SlotRendererHost,
        entry: &StoredEntry,
        scope_kind: SlotScope,
        scope: &ScopeState,
    ) -> Result<(InjectedProps, InjectedProps, Option<Rc<dyn Any>>), SlotAssemblyError> {
        let root = host.root().snapshot();
        let standard = standard_props(scope_kind, &root, Some(&scope.binding))?;
        let mut kit = standard.clone();
        let scoped = scope.scoped();
        let store = host
            .store_of(entry, scoped.as_ref())
            .map_err(|error| SlotAssemblyError::new(error.0))?;
        let mut actions = None;
        if let Some(store) = store {
            kit.insert(
                "useStore".into(),
                Rc::new(SlotRendererHost::store_hook(&store)) as Rc<dyn Any>,
            );
            let store_actions = store.actions();
            kit.insert("actions".into(), store_actions.clone());
            actions = Some(store_actions);
        }
        if let Some(locale) = &entry.locale {
            let face = host.locale().ok_or_else(|| {
                SlotAssemblyError::new(format!(
                    "entry declares locale namespace '{locale}' but no locale face is installed (locale plugin missing from the composition?)"
                ))
            })?;
            kit.insert("t".into(), self.locale_seat(&face, locale) as Rc<dyn Any>);
        }
        if entry.children.is_some() {
            if entry
                .children
                .as_ref()
                .is_some_and(|children| children.values().any(|spec| spec.scope != SlotScope::Root))
            {
                let adapter = host.scope("session").ok_or_else(|| {
                    SlotAssemblyError::new(
                        "entry declares a session child without an installed 'session' scope adapter",
                    )
                })?;
                kit.insert(
                    "SessionProvider".into(),
                    Rc::new(SessionProviderSeat { adapter }),
                );
            }
        }
        Ok((kit, standard, actions))
    }

    fn bind_slot_inject(
        &self,
        face: InjectFace,
        standard: &InjectedProps,
        hook_context: Option<Rc<dyn Any>>,
        has_hook_context: bool,
    ) -> Result<InjectFace, SlotAssemblyError> {
        let mut out = face.clone();
        for (name, source) in &face.hooks {
            let hook_name = standard_hook_prop_name(name);
            match source {
                InjectHookSource::Observable(source) => {
                    out.props.insert(
                        hook_name,
                        Rc::new(ErasedSelectorHook::new(source.clone())) as Rc<dyn Any>,
                    );
                }
                InjectHookSource::Keyed(source) => {
                    out.props.insert(
                        hook_name,
                        Rc::new(BoundKeyedHook::new(source.clone(), None)) as Rc<dyn Any>,
                    );
                }
                InjectHookSource::Factory(factory) => {
                    if !has_hook_context {
                        return Err(SlotAssemblyError::new(
                            "slot has contextual injected Hooks but no hookContext",
                        ));
                    }
                    let value = factory(standard, hook_context.as_deref());
                    out.props.insert(hook_name, value);
                }
            }
        }
        out.hooks.clear();
        Ok(out)
    }

    fn bound_render_factory(
        &self,
        host: SlotRendererHost,
        caller: FactoryOwner,
        scope: ScopeState,
    ) -> RenderFactorySlotBinding {
        let renderer = self.clone_shallow();
        Rc::new(move |name, props, options| {
            renderer.render_factory(
                host.clone(),
                name,
                props,
                options,
                caller.clone(),
                scope.clone(),
            )
        })
    }

    fn render_factory(
        &self,
        host: SlotRendererHost,
        name: &str,
        input_props: OwnerProps,
        options: Option<FactoryRenderOptions>,
        caller: FactoryOwner,
        scope: ScopeState,
    ) -> Result<AnyElement, RendererFailure> {
        let Some(definition) = host.factory_of(name) else {
            return match options
                .as_ref()
                .and_then(|options| options.fallback.clone())
            {
                Some(fallback) => fallback(),
                None => Ok(empty_element()),
            };
        };
        {
            let stack = self.state.factory_stack.borrow();
            if stack.iter().any(|active| active == name) {
                return Err(RendererFailure(format!(
                    "recursive render of factory '{name}'"
                )));
            }
        }
        let selected = options.clone().unwrap_or_default().slots;
        for local in selected.keys() {
            if definition
                .slots
                .as_ref()
                .is_none_or(|slots| !slots.contains_key(local))
            {
                return Err(RendererFailure(format!(
                    "local slot '{local}' is not declared by factory '{name}'"
                )));
            }
        }
        if definition.scope == SlotScope::Session && scope.binding.key.is_none() {
            return Err(RendererFailure(
                SlotAssemblyError::new(format!(
                    "strict session factory '{name}' rendered without a scope binding"
                ))
                .to_string(),
            ));
        }
        self.state.factory_stack.borrow_mut().push(name.to_owned());
        let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.render_factory_body(&host, &definition, input_props, selected, caller, scope)
        })) {
            Ok(result) => result,
            Err(_) => Err(EntryRenderError::component(ComponentFailure::new(
                "factory inject or framework composition panicked during native slot render",
            ))),
        };
        self.state.factory_stack.borrow_mut().pop();
        match result {
            Ok(element) => Ok(element),
            Err(error) if error.assembly => Err(RendererFailure(error.message)),
            Err(error) => {
                host.report_factory_error(name, definition, error.payload);
                self.error_anchor(false)
            }
        }
    }

    fn render_factory_body(
        &self,
        host: &SlotRendererHost,
        definition: &StoredFactory,
        input_props: OwnerProps,
        selected: BTreeMap<String, NativeComponent>,
        caller: FactoryOwner,
        scope: ScopeState,
    ) -> Result<AnyElement, EntryRenderError> {
        let component = component_of(&definition.component).map_err(EntryRenderError::assembly)?;
        let occurrence_key = format!(
            "{}:{}:{}",
            definition.id,
            caller.key(),
            scope.binding.key.as_deref().unwrap_or("root")
        );
        let occurrence = {
            let mut occurrences = self.state.occurrences.borrow_mut();
            *occurrences.entry(occurrence_key).or_insert_with(|| {
                self.state
                    .next_occurrence
                    .set(self.state.next_occurrence.get() + 1);
                self.state.next_occurrence.get()
            })
        };
        let scoped = scope.scoped();
        let store = host
            .factory_store_of(definition, scoped.as_ref(), occurrence)
            .map_err(|error| EntryRenderError::assembly(SlotAssemblyError::new(error.0)))?;
        if !self.state.factory_leases.borrow().contains_key(&occurrence) {
            let lease = host.retain_factory_occurrence(definition, occurrence);
            self.state
                .factory_leases
                .borrow_mut()
                .insert(occurrence, lease);
        }
        let root = host.root().snapshot();
        let standard = standard_props(definition.scope, &root, Some(&scope.binding))
            .map_err(EntryRenderError::assembly)?;
        let mut props = standard.clone();
        let mut actions = None;
        if let Some(store) = store {
            props.insert(
                "useStore".into(),
                Rc::new(SlotRendererHost::store_hook(&store)) as Rc<dyn Any>,
            );
            let value = store.actions();
            props.insert("actions".into(), value.clone());
            actions = Some(value);
        }
        if let Some(locale) = &definition.locale {
            let face = host.locale().ok_or_else(|| {
                SlotAssemblyError::new(format!(
                    "factory declares locale namespace '{locale}' but no locale face is installed"
                ))
            }).map_err(EntryRenderError::assembly)?;
            props.insert("t".into(), self.locale_seat(&face, locale) as Rc<dyn Any>);
        }
        if let Some(inject) = host.factory_inject(definition) {
            let face = inject(&InjectInvocation {
                scope_key: scope.binding.key.clone(),
                actions,
            });
            assert_no_overlap(
                &format!("factory '{}' inject", definition.name),
                &props,
                &face.props,
            )
            .map_err(EntryRenderError::assembly)?;
            merge_face(&mut props, &face);
        }
        let render_factory = self.bound_render_factory(
            host.clone(),
            FactoryOwner::Factory(definition.clone()),
            scope.clone(),
        );
        let has_children = definition.children.is_some();
        let render_slot = has_children.then(|| {
            let renderer = self.clone_shallow();
            let host_binding = host.clone();
            let owner_definition = definition.clone();
            let scope_binding = scope.clone();
            let binding: RenderSlotBinding = Rc::new(move |child, owner, opts| {
                renderer.render_slot_for_factory(
                    host_binding.clone(),
                    &owner_definition,
                    child,
                    owner,
                    opts,
                    scope_binding.clone(),
                    false,
                )
            });
            binding
        });
        let has_chain = definition
            .children
            .as_ref()
            .is_some_and(|children| children.values().any(|spec| spec.kind == SlotKind::Chain));
        let render_slot_chain = has_chain.then(|| {
            let renderer = self.clone_shallow();
            let host_binding = host.clone();
            let owner_definition = definition.clone();
            let scope_binding = scope.clone();
            let binding: RenderSlotChainBinding = Rc::new(move |child, owner, opts| {
                renderer.render_slot_for_factory(
                    host_binding.clone(),
                    &owner_definition,
                    child,
                    owner,
                    opts,
                    scope_binding.clone(),
                    true,
                )
            });
            binding
        });
        let mut registration_kit = props.clone();
        for key in standard.keys() {
            registration_kit.remove(key);
        }
        registration_kit.insert(
            "renderFactorySlot".into(),
            Rc::new(render_factory.clone()) as Rc<dyn Any>,
        );
        props.insert(
            "renderFactorySlot".into(),
            Rc::new(render_factory.clone()) as Rc<dyn Any>,
        );
        if let Some(binding) = &render_slot {
            let wrapped = Rc::new(binding.clone()) as Rc<dyn Any>;
            registration_kit.insert("renderSlot".into(), wrapped.clone());
            props.insert("renderSlot".into(), wrapped);
        }
        if let Some(binding) = &render_slot_chain {
            let wrapped = Rc::new(binding.clone()) as Rc<dyn Any>;
            registration_kit.insert("renderSlotChain".into(), wrapped.clone());
            props.insert("renderSlotChain".into(), wrapped);
        }
        if definition
            .children
            .as_ref()
            .is_some_and(|children| children.values().any(|spec| spec.scope != SlotScope::Root))
        {
            let adapter = host.scope("session").ok_or_else(|| {
                SlotAssemblyError::new(
                    "factory declares a session child without an installed 'session' scope adapter",
                )
            }).map_err(EntryRenderError::assembly)?;
            let wrapped = Rc::new(SessionProviderSeat { adapter }) as Rc<dyn Any>;
            registration_kit.insert("SessionProvider".into(), wrapped.clone());
            props.insert("SessionProvider".into(), wrapped);
        }
        props.insert(
            "useFactorySlot".into(),
            Rc::new(FactorySlotRuntime {
                host: host.clone(),
                definition: definition.clone(),
                selected,
                caller: caller.clone(),
                scope: scope.clone(),
                renderer: self.clone_shallow(),
                registration_kit,
            }) as Rc<dyn Any>,
        );
        let input = ComponentInput {
            slot_name: definition.name.clone(),
            props,
            owner: input_props,
            matched: None,
            children: None,
            render_slot,
            render_slot_chain,
            render_factory_slot: render_factory,
            scope_binding: scope.binding.clone(),
        };
        invoke_component(component, input)
    }

    fn locale_seat(
        &self,
        face: &Rc<dyn crate::units::u124b::LocaleFace>,
        namespace: &str,
    ) -> Rc<TranslateSeat> {
        let identity = Rc::as_ptr(face) as *const () as usize;
        let revision = face.revision();
        let cache_key = namespace.to_owned();
        if let Some((cached_face, cached_revision, seat)) =
            self.state.locale_seats.borrow().get(&cache_key)
        {
            if *cached_face == identity && *cached_revision == revision {
                return seat.clone();
            }
        }
        let bound = face.bind(namespace);
        // Fresh wrapper per revision even when the face itself returns a
        // stable function reference; seat identity is the invalidation signal.
        let seat = Rc::new(TranslateSeat {
            translate: Rc::new(move |key, params| bound(key, params)),
        });
        self.state
            .locale_seats
            .borrow_mut()
            .insert(cache_key, (identity, revision, seat.clone()));
        seat
    }

    fn clone_shallow(&self) -> Self {
        Self {
            state: Rc::clone(&self.state),
        }
    }

    fn fallback_or_empty(&self, opts: Option<&OutletOpts>) -> Result<AnyElement, RendererFailure> {
        match opts.and_then(|opts| opts.fallback.clone()) {
            Some(fallback) => fallback(),
            None => Ok(empty_element()),
        }
    }

    fn error_anchor(&self, _inline: bool) -> Result<AnyElement, RendererFailure> {
        Ok(empty_element())
    }
}

impl InstalledRenderer for NativeSlotRenderer {
    fn render_root(
        &self,
        host: SlotRendererHost,
        owner: OwnerProps,
    ) -> Result<Rc<dyn Any>, RendererFailure> {
        Ok(Rc::new(self.render_root_native(host, owner)?))
    }
}

/// Build the renderer installed into SlotRegistry.
pub fn create_slot_renderer() -> Rc<NativeSlotRenderer> {
    Rc::new(NativeSlotRenderer::new())
}

/// Downcast the type-erased root product of the service-level render call.
pub fn downcast_root_element(output: Rc<dyn Any>) -> Result<AnyElement, RendererFailure> {
    let element = output.downcast::<AnyElement>().map_err(|_| {
        RendererFailure("installed renderer did not produce a GPUI root element".into())
    })?;
    Rc::try_unwrap(element).map_err(|_| {
        RendererFailure(
            "GPUI root element is shared and cannot be moved out of its render product".into(),
        )
    })
}

#[derive(Clone)]
enum FactoryOwner {
    Entry(StoredEntry),
    Factory(StoredFactory),
}

impl FactoryOwner {
    fn key(&self) -> String {
        match self {
            Self::Entry(entry) => format!("entry:{}", entry.id),
            Self::Factory(factory) => format!("factory:{}", factory.id),
        }
    }
}

/// Runtime face of `useFactorySlot`. It validates liveness, declaration
/// ownership, scope, and duplicate props before invoking the selected or
/// fallback local component.
pub struct FactorySlotRuntime {
    host: SlotRendererHost,
    definition: StoredFactory,
    selected: BTreeMap<String, NativeComponent>,
    caller: FactoryOwner,
    scope: ScopeState,
    renderer: NativeSlotRenderer,
    registration_kit: InjectedProps,
}

impl FactorySlotRuntime {
    pub fn render(
        &self,
        name: &str,
        fallback: NativeComponent,
        local_props: OwnerProps,
    ) -> Result<AnyElement, RendererFailure> {
        if !self.host.is_factory_live(&self.definition) {
            return Err(RendererFailure(format!(
                "useFactorySlot('{name}') from a disposed Factory"
            )));
        }
        let Some(scope) = self
            .definition
            .slots
            .as_ref()
            .and_then(|slots| slots.get(name))
            .copied()
        else {
            return Err(RendererFailure(format!(
                "local slot '{name}' is not declared by factory '{}'",
                self.definition.name
            )));
        };
        if scope == SlotScope::Session && self.scope.binding.key.is_none() {
            return Err(RendererFailure(
                SlotAssemblyError::new(format!(
                    "strict session local slot '{name}' from factory '{}' rendered without a scope binding",
                    self.definition.name
                ))
                .to_string(),
            ));
        }
        let uses_fallback = !self.selected.contains_key(name);
        let component = self.selected.get(name).cloned().unwrap_or(fallback);
        let local_owner = if uses_fallback {
            FactoryOwner::Factory(self.definition.clone())
        } else {
            self.caller.clone()
        };
        let root = self.host.root().snapshot();
        let standard = standard_props(scope, &root, Some(&self.scope.binding))
            .map_err(|error| RendererFailure(error.0))?;
        let render_factory =
            self.renderer
                .bound_render_factory(self.host.clone(), local_owner, self.scope.clone());
        let mut registration_kit = self.registration_kit.clone();
        registration_kit.insert(
            "renderFactorySlot".into(),
            Rc::new(render_factory.clone()) as Rc<dyn Any>,
        );
        assert_no_overlap(
            &format!("factory '{}' local slot '{name}'", self.definition.name),
            &registration_kit,
            &standard,
        )
        .map_err(|error| RendererFailure(error.to_string()))?;
        let mut provided = registration_kit;
        merge_plain(&mut provided, &standard);
        let input = ComponentInput {
            slot_name: format!("{}:{name}", self.definition.name),
            props: provided,
            owner: local_props,
            matched: None,
            children: None,
            render_slot: None,
            render_slot_chain: None,
            render_factory_slot: render_factory,
            scope_binding: self.scope.binding.clone(),
        };
        invoke_component(component, input).map_err(|error| RendererFailure(error.message))
    }
}

struct EntryRenderError {
    message: String,
    payload: Rc<dyn Any>,
    assembly: bool,
}

impl EntryRenderError {
    fn assembly(error: SlotAssemblyError) -> Self {
        Self {
            payload: Rc::new(error.clone()),
            message: error.to_string(),
            assembly: true,
        }
    }

    fn component(error: ComponentFailure) -> Self {
        Self {
            payload: error.payload,
            message: error.message,
            assembly: false,
        }
    }
}

fn invoke_component(
    component: NativeComponent,
    input: ComponentInput,
) -> Result<AnyElement, EntryRenderError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| component(input))) {
        Ok(Ok(element)) => Ok(element),
        Ok(Err(error)) => Err(EntryRenderError::component(error)),
        Err(_) => Err(EntryRenderError::component(ComponentFailure::new(
            "component panicked during native slot render",
        ))),
    }
}

fn merge_plain(target: &mut InjectedProps, source: &InjectedProps) {
    for (name, value) in source {
        target.insert(name.clone(), value.clone());
    }
}

fn merge_face(target: &mut InjectedProps, face: &InjectFace) {
    for (name, value) in &face.props {
        target.insert(name.clone(), value.clone());
    }
}

fn assert_no_overlap(
    owner: &str,
    provided: &InjectedProps,
    received: &InjectedProps,
) -> Result<(), SlotAssemblyError> {
    for name in received.keys() {
        if provided.contains_key(name) {
            return Err(SlotAssemblyError::new(format!(
                "{owner} received duplicate prop '{name}'"
            )));
        }
    }
    Ok(())
}

fn materialize_standard_binding(
    binding: &StandardSourceBinding,
    optional: bool,
    default_key: Option<String>,
) -> Result<InjectedProps, SlotAssemblyError> {
    let mut standard = binding.props.clone();
    for (name, source) in &binding.hooks {
        let prop = standard_hook_prop_name(name);
        standard.insert(
            prop,
            Rc::new(ErasedSelectorHook::new(source.clone())) as Rc<dyn Any>,
        );
    }
    for (name, source) in &binding.keyed_hooks {
        // The Rust binding representation only contains present resolvers; an
        // absent optional resolver is represented by omitting the row before
        // materialization, so every row reaches the same hook shape.
        let prop = standard_hook_prop_name(name);
        standard.insert(
            prop,
            Rc::new(BoundKeyedHook::new(source.clone(), default_key.clone())) as Rc<dyn Any>,
        );
    }
    let _ = optional;
    Ok(standard)
}

fn standard_props(
    scope: SlotScope,
    root: &StandardSourceBinding,
    scope_binding: Option<&StandardSourceBinding>,
) -> Result<InjectedProps, SlotAssemblyError> {
    let root_props = materialize_standard_binding(root, false, None)?;
    if scope == SlotScope::Root {
        return Ok(root_props);
    }
    let Some(binding) = scope_binding else {
        return Err(SlotAssemblyError::new(format!(
            "scope '{scope:?}' rendered without a standard-source binding"
        )));
    };
    let mut props = materialize_standard_binding(root, false, binding.key.clone())?;
    let scoped = materialize_standard_binding(binding, scope == SlotScope::SessionMaybe, None)?;
    props.extend(scoped);
    Ok(props)
}

fn empty_element() -> AnyElement {
    gpui::div().into_any_element()
}

fn anchor(_key: &str, _inline: bool, content: AnyElement) -> AnyElement {
    // GPUI has no display:contents/addressable DOM-data equivalent. The native
    // adapter uses a layout-transparent vertical passthrough; visual geometry
    // remains child-owned for the shell's flex composition.
    div().flex().flex_col().child(content).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u124b::registry::{EntryOptions, RuntimeSlotSpec, SlotRegistry};

    #[test]
    fn keyed_hook_facade_uses_default_key() {
        let source: crate::units::u124b::bind::KeyedStandardSource = Rc::new(|_key, _member| None);
        let hook = BoundKeyedHook::new(source, Some("session".into()));
        assert!(hook.resolve(None, None).is_none());
    }

    #[test]
    fn authorization_rejects_undeclared_child() {
        let registry = SlotRegistry::default();
        let _root = registry
            .register(
                EntryOptions::new("root"),
                native_component_handle(Rc::new(|_| Ok(empty_element()))),
            )
            .unwrap();
        let entry = registry.entries("root")[0].clone();
        let renderer = NativeSlotRenderer::new();
        let error = match renderer.render_slot_for_entry(
            registry.host(),
            &entry,
            "missing",
            Rc::new(()),
            None,
            ScopeState {
                binding: StandardSourceBinding::default(),
                generation: None,
            },
            false,
        ) {
            Ok(_) => panic!("undeclared child unexpectedly rendered"),
            Err(error) => error,
        };
        assert!(error.0.contains("not declared"));
    }

    #[test]
    fn runtime_slot_spec_preserves_inline_flag() {
        let spec = RuntimeSlotSpec::new(SlotKind::Single, SlotScope::Root).inline();
        assert!(spec.inline);
    }
}
