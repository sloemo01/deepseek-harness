//! Native Desktop shell orchestration migrated from `apps/desktop/src/main.ts`.
//!
//! Electron-specific objects are represented as explicit platform-neutral
//! decisions and specifications. GPUI/native adapters own windows, menus,
//! dialogs, clipboard, and process integration, while this module preserves the
//! oracle's validation, ordering, localization, lifecycle, protocol, and state
//! transition behavior.

pub mod ipc;
pub mod lifecycle;
pub mod locale_shell;
pub mod menu;
pub mod protocol;
pub mod runtime;
pub mod shell_runtime;
pub mod startup;
pub mod update_flow;
pub mod update_install;
pub mod update_prompt;
pub mod windowing;

pub use ipc::*;
pub use lifecycle::*;
pub use locale_shell::*;
pub use menu::*;
pub use protocol::*;
pub use runtime::*;
pub use shell_runtime::*;
pub use startup::*;
pub use update_flow::*;
pub use update_install::*;
pub use update_prompt::*;
pub use windowing::*;
