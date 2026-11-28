//! Client-side terminal models migrated from `packages/api/terminal-controller/src/client`.
//!
//! This unit contains the platform-neutral native client behavior: browser-storage-compatible persistence,
//! shared inventories, reconnecting roster and retention ownership, terminal view state, input flow control,
//! close recovery, and the ClientTerminals service core. GPUI rendering consumes these models in the UI crate.

pub mod bindings;
pub mod client;
pub mod close_requests;
pub mod inventory;
pub mod model;
pub(crate) mod reconnect;
pub mod remote;
pub mod retention;
pub mod roster;
pub mod shell_preference;
pub mod storage;
pub mod store;

pub use bindings::{TERMINAL_BINDING_PREFIX, TerminalBindings, binding_key};
pub use client::{ClientTerminals, TerminalCloseFailure, TerminalLaunchShells, TerminalOpenTab};
pub use close_requests::{
    TERMINAL_CLOSE_PREFIX, TerminalCloseRequest, TerminalCloseRequests, is_valid_request,
};
pub use inventory::{InventoryLoad, InventoryMap, TerminalInventory};
pub use model::{
    TerminalRenderFrame, TerminalView, TerminalViewIssue, TerminalViewPhase, TerminalViewState,
};
pub use remote::{TerminalAttachmentStream, TerminalRemote};
pub use retention::TerminalWindowHold;
pub use roster::{TerminalRosterListener, TerminalRosterWatch, TerminalRosters};
pub use shell_preference::{SHELL_PREFERENCE_KEY, preferred_shell, remember_shell};
pub use storage::{KeyValueStorage, MemoryKeyValueStorage, UnavailableKeyValueStorage};
pub use store::{SharedSnapshotStore, SnapshotStore};
