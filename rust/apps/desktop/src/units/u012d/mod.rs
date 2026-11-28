//! Desktop shell support behavior: device/locale/release metadata, update settings,
//! evidence journals, preload validation, window/overlay/tray state, and updater adapters.

mod attention_overlay;
mod background_notice;
mod command_manager;
mod device_info;
mod locale_cache;
mod operation_report;
mod parent_authentication;
mod preload;
mod release;
mod settings_file;
mod types;
mod update_configuration;
mod update_journal;
mod update_presentation;
mod update_settings;
mod update_window;
mod updater_adapters;
mod welcome_api;

pub use attention_overlay::*;
pub use background_notice::*;
pub use command_manager::*;
pub use device_info::*;
pub use locale_cache::*;
pub use operation_report::*;
pub use parent_authentication::*;
pub use preload::*;
pub use release::*;
pub use types::*;
pub use update_configuration::*;
pub use update_journal::*;
pub use update_presentation::*;
pub use update_settings::*;
pub use update_window::*;
pub use updater_adapters::*;
pub use welcome_api::*;
