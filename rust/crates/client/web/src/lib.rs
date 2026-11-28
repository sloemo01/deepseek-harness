//! Rust migration crate for `packages/client/web`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

#[cfg(not(target_arch = "wasm32"))]
pub mod boot_adapter;
#[cfg(target_arch = "wasm32")]
pub mod browser_app;
#[cfg(target_arch = "wasm32")]
pub mod webclient {
    pub mod transport {
        pub mod websocket;
        pub mod wire;
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub mod chat_composition;
#[cfg(not(target_arch = "wasm32"))]
pub mod composition;
#[cfg(not(target_arch = "wasm32"))]
pub mod manifest;
#[cfg(not(target_arch = "wasm32"))]
pub mod navigation;
#[cfg(not(target_arch = "wasm32"))]
pub mod renderer;
#[cfg(not(target_arch = "wasm32"))]
pub mod shell_manifest;
#[cfg(not(target_arch = "wasm32"))]
pub mod slots;
#[cfg(not(target_arch = "wasm32"))]
pub mod static_shell;
#[cfg(not(target_arch = "wasm32"))]
pub mod units;
#[cfg(not(target_arch = "wasm32"))]
pub mod webclient;

#[cfg(not(target_arch = "wasm32"))]
pub use boot_adapter::*;
#[cfg(not(target_arch = "wasm32"))]
pub use chat_composition::*;
#[cfg(not(target_arch = "wasm32"))]
pub use composition::*;
#[cfg(not(target_arch = "wasm32"))]
pub use manifest::*;
#[cfg(not(target_arch = "wasm32"))]
pub use renderer::*;
#[cfg(not(target_arch = "wasm32"))]
pub use shell_manifest::*;
#[cfg(not(target_arch = "wasm32"))]
pub use slots::*;
