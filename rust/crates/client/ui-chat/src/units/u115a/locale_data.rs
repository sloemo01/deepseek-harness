//! Compatibility re-exports for the canonical chat dictionary tables.
//!
//! The tables are owned by `dsh-client-ui-core::chat::locale_data`; this module
//! preserves the migration-unit import path without copying message content.

pub use dsh_client_ui_core::chat::locale_data::{DE, EN, ES, FR, JA, PT, RU, ZH};
