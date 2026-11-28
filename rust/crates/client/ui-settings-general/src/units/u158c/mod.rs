//! Platform-neutral settings shell logic (`u158c`).
//!
//! Scope: `locales.ts`, `shell-contract.ts`, `shell-store.ts`, and
//! `settings-document-store.ts`. Renderers in `u158b` consume these types and
//! state machines; GPUI and composition details stay out of this unit.

pub mod locales;
pub mod settings_document_store;
pub mod shell_contract;
pub mod shell_store;

pub use locales::{NAMESPACE, copy, copy_with, is_settings_key, number_text};
pub use settings_document_store::{
    SettingsDescribeFace, SettingsDescribeSnapshot, SettingsDescribeView, SettingsDocumentRemote,
    SettingsDocumentState, SettingsDocumentStatus, SettingsDocumentStore,
};
pub use shell_contract::{
    SettingsOnboardingStep, SettingsRootInjected, SettingsRootRuntime, SettingsSectionRow,
    SettingsSectionViewRequest, SettingsShortcutCatalogEntry, ShellConnectionState,
    project_onboarding_steps, project_section_rows,
};
pub use shell_store::{SettingsShellState, create_settings_shell_store, resolved_active_id};
