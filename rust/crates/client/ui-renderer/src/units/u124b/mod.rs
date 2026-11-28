//! Migration unit `u124b` for `packages/client/ui-renderer`.
//!
//! Service-side renderer machinery: application assembly, observable selector
//! binding, slot registry/store axes, renderer and locale installation, root
//! standard-source composition, declaration injection, and native mount
//! lifetime ownership. The module is presentation-neutral; u124c supplies the
//! GPUI render adapter and ordered document-style projection.

pub mod app;
pub mod bind;
pub mod errors;
pub mod registry;
pub mod renderer;

pub use app::{AssemblyDeps, build_render_app};
pub use bind::{
    ErasedSelectorHook, KeyedHookCall, KeyedStandardSource, Observable, ObservableAny,
    SnapshotSelector, TypedObservable, bind_snapshot_selector, keyed_hook_call,
};
pub use errors::SlotAssemblyError;
pub use registry::{
    EntryOptions, FactoryOccurrenceLease, FactoryOptions, FactoryRegistrationHandle, InjectFace,
    InjectFactory, InjectHookSource, InjectInvocation, InjectedProps, InjectionEffect,
    InjectionHandle, InstalledRenderer, LocaleFace, LocaleInstallHandle, OwnerProps, PropValue,
    RegistrationHandle, RendererFailure, RendererInstallHandle, RootContribution,
    RootContributionHandle, RuntimeSlotSpec, ScopeBindingSource, ScopeInstallHandle,
    ScopedStandardSourceBinding, SlotRegistry, SlotRendererHost, SlotScopeAdapter,
    StandardSourceBinding, StoreDeclaration, StoreHandle, StoreInstance, ValueSource,
};
pub use renderer::{NativeMountSurface, UiRenderer};
