//! Migration unit `u151a`: the Plugin Manager page assembly and its exact
//! stylesheet contract.
//!
//! Most store, protocol, locale, version, detail-document, and registration
//! behavior already has completed sibling implementations from the newer base
//! work. This unit preserves that work by re-exporting it through one lane
//! façade, while owning the previously missing page derivation, stylesheet
//! transcription, and native page renderer.

pub mod install_view;
pub mod page_model;
pub mod page_view;
pub mod style;
pub mod stylesheet_data;
pub mod text_search;
pub mod version_bridge;

/// Completed configuration-registration ledger implementation preserved from the newer base.
pub mod config_ledger {
    pub use crate::units::u153a::config_ledger::*;
}
/// Completed bundle-detail controller implementation preserved from the newer base.
pub mod detail_store {
    pub use crate::units::u153a::detail::*;
}
/// Completed header measurement and scroll layout implementation preserved from the newer base.
pub mod header_scroll {
    pub use crate::units::u153a::header::*;
}
/// Completed native notice/detail chrome preserved from the newer base.
pub mod chrome {
    pub use crate::units::u153a::view::*;
}
/// Completed manager reducer, protocol, install state and effects preserved from the newer base.
pub mod manager_store {
    pub use crate::units::u153b::{
        asks_mirror, effects, github_recovery_registry, manager, model, navigation,
        offered_registries, presentation, protocol, registry_key, sanitize_install_input, state,
    };
}
/// Completed slot contract and tab ledger implementation preserved from the newer base.
pub mod slots {
    pub use crate::units::u153c::{slots::*, versions::*};
}
/// Complete eight-language plugin-manager dictionary preserved from the newer base.
pub mod locales {
    pub use crate::units::u159a::*;
}

pub use page_model::*;
pub use page_view::{Dispatch, PageGesture, PageInput, SlotContent, render_plugin_manager_page};
