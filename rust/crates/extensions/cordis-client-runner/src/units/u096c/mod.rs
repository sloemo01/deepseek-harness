//! Migration unit `u096c` for inspect-provider registration, run orchestration,
//! package lifecycle/runtime convergence, native contribution seating, and the
//! client-safe dynamic Cordis wire vocabulary.

pub mod inspect_registry;
pub mod node_runtime;
pub mod orchestrator;
pub mod providers;
pub mod runtime;
pub mod wire;

pub use inspect_registry::{
    ClientCordisInspectHost, ClientCordisInspectProviderRegistration,
    ClientCordisInspectQueryContext, ClientCordisInspectRegistry, InspectCancellation,
};
pub use node_runtime::{
    InMemoryDynamicContributionBackend, NativeDynamicContributionBackend, NodeDynamicRuntimeBackend,
};
pub use orchestrator::{
    CordisRunActivity, CordisRunFailure, CordisRunFailureReason, CordisRunHostSeam,
    CordisRunOrchestrator, CordisRunRequest, CordisUserRunRequest, DynamicClientHalfLoader,
    DynamicCordisClientHalf, DynamicCordisLoadErrorCause, DynamicCordisLoadResult,
};
pub use providers::{
    ClientInspectProviderDeps, ClientSlotsInspectionFacade, ClientThemeInspectionFacade,
    LiveCompositionNode, client_builtin_inspection, client_inspect_providers,
};
pub use runtime::{
    CordisObservable, DynamicCordisLivePackage, DynamicCordisPackageRunner, DynamicCordisRunnerEnv,
    DynamicCordisSlotLedgerRow, DynamicFiber, DynamicGuardHooks, DynamicHostInvoker,
    DynamicModuleRegistration, DynamicRuntimeBackend, PackageRunnerLoader, SlotCrashEvent,
    SlotCrashSupervisor, module_id_of, render_failure_message,
};
pub use wire::*;
