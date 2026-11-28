//! Rust port of `packages/test-support/client-runtime` (unit `u070b`).
//!
//! The unit provides the package's fixture model, observable session/workspace
//! doubles, static access face, synced configuration semantics, remote event
//! double, roster/assembly data machinery, and platform-neutral render-test
//! runtime. Browser/GPUI adapters consume these models; no JavaScript, React,
//! Electron, or WebView runtime is embedded.

pub mod access;
pub mod assembly;
pub mod config_form;
pub mod context_menu;
pub mod core;
pub mod fixtures;
pub mod locale_env;
pub mod remote;
pub mod runtime;
pub mod sessions;
pub mod snapshot;
pub mod synced_config;
pub mod translate;
pub mod workspaces;

pub use access::{
    AccessStandardProps, StaticAccessPlugin, StaticRemoteAccess, allow_all_access,
    allow_all_access_plugin, static_access_plugin,
};
pub use config_form::{
    ConfigForm, ConfigFormPatch, ConfigFormSnapshot, ConfigFormStatus, StubConfigForm,
    stub_config_form,
};
pub use context_menu::{
    ContextMenuBindings, ContextMenuTriggerBinding, ContextMenuTriggerProps, MenuGestureEvent,
    MenuPoint, MenuTarget, context_menu_hook, create_context_menu_bindings,
};
pub use fixtures::{
    SessionBehaviorOverrides, SessionFixture, Stabilizer, WorkspaceListPhase, WorkspaceSnapshot,
    WorkspaceSnapshotState, WorkspaceView, chat_snapshot, conversation_snapshot,
    immediate_stabilizer, session_snapshot, workspace_snapshot,
};
pub use locale_env::{
    BrowserLanguagePin, BrowserLanguages, browser_languages, pin_browser_languages,
    use_pinned_browser_languages,
};
pub use remote::TestRemote;
pub use sessions::{
    CreateSessionOptions, FixtureSession, ForkSessionOptions, ProjectionsFace,
    SessionRetainOptions, SessionSearchPage, SessionsCall, TestSessionBinding,
    TestSessionReference, TestSessions, test_sessions,
};
pub use snapshot::{
    DomSnapshotSerializer, ElementNode, fingerprint, needs_normalization, normalize_class_value,
    register_dom_snapshot_serializer, svgs_of,
};
pub use synced_config::{SyncedConfig, SyncedConfigEntry, SyncedConfigRef, synced_config};
pub use translate::{Translate, interpolate_template, make_translate, translate_with_dicts};
pub use workspaces::{TestWorkspaces, WorkspaceCall};

pub use runtime::{
    ChildrenDecl, HostObservable, OwnerPropsCell, SessionStatusRemote, SlotRegistration,
    SlotRegistrationLease, SlotRegistry, SlotRenderer, SlotTestRenderOptions, SlotTestRuntime,
    SlotView, SnapshotSelectorHook, TestFileUpload, TestRoot, UploadBehavior,
    bind_snapshot_selector, create_slot_renderer, idle_reading_stream, wait_for_open,
};
