//! Whole-client test assembly runtime migrated from
//! `packages/test-support/client-runtime/src/assembly/*` and `workspaces.ts`.
//!
//! The unit preserves the oracle's externally visible roster, patch-composition,
//! default-response, module-arrival, Workspace-double, lazy-fixture, and failure
//! behavior in native Rust. Browser-specific DOM mounting and dynamic JavaScript
//! module imports are represented by explicit native integration seams rather
//! than hidden WebView or script-runtime dependencies.

pub mod bundle_roster;
pub mod client_fixture;
pub mod context;
pub mod modules;
pub mod remote;
pub mod roster;
pub mod test_client;
pub mod workspaces;
mod yaml_dialect;

pub use bundle_roster::{
    DisabledContext, WEB_PROFILE_BUNDLES, apply_entry_patches, bundle_roster,
    exact_package_specifier, locate_manifest, profile_context, web_app,
};
pub use client_fixture::ClientFixture;
pub use context::{TestContext, TestRuntime};
pub use modules::{
    ClientModuleTable, InProcessBootManifest, InProcessModuleSystem, MODULES_PACKAGE,
    create_in_process_modules, graph_for_rows, load_plugin_modules, parse_in_process_boot_manifest,
    register_static_client_module, unregister_static_client_module,
};
pub use remote::{
    CatalogConnectionCarrier, ConnectionCarrier, NamespaceProxy, ProxyInvocation,
    REMOTE_ACCESS_PACKAGE, REMOTES_PACKAGE, RemoteEndpointCatalog, RemoteEndpointMode,
    RemoteProxiesPlugin, RemoteProxyRegistry, RemoteStreamFrame, RemoteStreamScript,
    RemoteTableData, SharedConnectionCarrier, cancelled_failure, carrier_failure,
    remote_default_responses, remote_namespaces_of,
};
pub use roster::{
    AssemblyPlan, ClientPluginModule, ClientRoster, ClientRosterRow, FunctionPlugin, LOCAL_REV,
    PLATFORM_MODULES, PluginInject, WebBootBatch, WebBootBatchPhase, WebBootEntry, WebBootGraph,
    assert_plan, graph_from_roster,
};
pub use test_client::{
    AccessEffect, GENERATED_REMOTE_PACKAGES, MockConnectionModule, SharedTestConnection,
    StaticAccessObservable, StaticAccessPlugin, StaticRemoteAccess, TestClient, TestClientMount,
    TestClientOptions, TestConnectionHandle, TestConnectionState,
};
pub use workspaces::{
    AbortSignal, SessionId, SnapshotStore, Stabilizer, TestWorkspaces, WorkspaceActionStubs,
    WorkspaceCall, WorkspaceCreateInput, WorkspaceFixtureSnapshot, WorkspaceId, WorkspaceListPhase,
    WorkspaceSyncState, WorkspaceView, workspace_snapshot,
};
