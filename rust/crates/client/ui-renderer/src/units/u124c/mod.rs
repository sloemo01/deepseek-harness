//! Migration unit `u124c` for `packages/client/ui-renderer`.
//!
//! Native scoped-slot renderer and ordered document-style projection. Render
//! dispatch preserves child authorization, scope strictness, shadowing and
//! crash fallback, chain election, hoc layering, inject hook binding, locale
//! seats, factory occurrence stores, and recursion/ownership validation while
//! producing GPUI elements rather than React nodes.

pub mod document_styles;
pub mod scoped_slots;

pub use document_styles::{
    ClientModuleLoader, ClientModuleMeta, ClientModuleRecord, DocumentStyles, MemoryStyleDocument,
    RequestedStyle, StyleDocument, StylesheetDescriptor,
};
pub use scoped_slots::{
    BoundKeyedHook, ComponentFailure, ComponentInput, ComponentResult, ElementThunk,
    FactoryRenderOptions, FactorySlotRuntime, NativeComponent, NativeSlotRenderer, OutletOpts,
    RenderFactorySlotBinding, RenderSlotBinding, RenderSlotChainBinding, SessionProviderSeat,
    TranslateSeat, create_slot_renderer, downcast_root_element, native_component_handle,
};
