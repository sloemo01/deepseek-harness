//! Migration unit `u098a`: native Rust/GPUI implementation of
//! `packages/extensions/ui-cordis`' client card models, inventory stores,
//! status machines, localization, panel logic, and presentation.

pub mod card_model;
pub mod composition;
pub mod dynamic_port;
pub mod events;
pub mod inventory;
pub mod locales;
pub mod ordered_map;
pub mod panel;
pub mod panel_driver;
pub mod plugin;
pub mod readings;
pub mod run_card_index;
pub mod slots;
pub mod status;
pub mod ui;

pub use card_model::{
    CordisActionCard, CordisDefineCard, CordisRunCard, CordisToolState, StartedToolCall,
    ToolCallBlock, ToolCallError, ToolCallReference, ToolResultNode, cordis_action_card,
    cordis_define_card, cordis_run_card,
};
pub use composition::CordisClientRuntime;
pub use dynamic_port::{
    CordisRemoteAnswer, CordisRemoteError, FoldingCordisPort, fold_inventory_answer,
    fold_remove_answer, fold_remove_response, fold_stop_answer, fold_stop_response,
};
pub use events::*;
pub use inventory::{
    CordisActionResult, CordisDynamicPort, CordisInventory, CordisInventoryRow,
    CordisInventorySnapshot, InventoryReadFailure, create_cordis_inventory,
};
pub use locales::{CordisLanguage, common_translate, interpolate, translate};
pub use ordered_map::OrderedMap;
pub use panel::{
    PanelActionKind, PanelRowModel, PanelStatus, RowView, StateDotState, blocking_first,
    ordered_row_views, panel_dot_state, project_panel_rows, row_views, selected_package_id_of,
    visible_panel_status,
};
pub use panel_driver::{
    CordisPanelActionDriver, PanelActionDriverSnapshot, PanelActionDriverSubscription,
};
pub use plugin::{InventoryInvalidation, TOOL_CARD_REGISTRATIONS, ToolCardRegistration, apply};
pub use readings::{
    CardReading, RunReading, define_card_reading, run_attempt_failure_message, run_business_key,
    run_card_pointer, run_card_reading,
};
pub use run_card_index::{
    CordisRunCardPointer, CordisRunCardRegistry, CordisRunCardStore, CordisToolViewKey,
    cordis_tool_view_key,
};
pub use slots::{
    CORDIS_TOOL_VIEW_SLOT, CordisCardFace, CordisCardHooks, CordisPanelActions, CordisPanelFace,
    CordisPanelHooks, CordisRunCardFace, CordisRunCardHooks, CordisToolViewOwnerProps,
    CordisToolViewSlotDeclaration, HostObservable, SELF_ENTRY_KEY, TOOL_VIEW_CORDIS_SLOT,
    Unsubscribe, subscribe_card_face, subscribe_panel_face, subscribe_run_card_face,
};
pub use status::{CordisVisibleStatus, cordis_visible_status, package_of};
pub use ui::{
    BusinessViewRenderer, CordisActionRowView, CordisDefineRowView, CordisPanelView,
    CordisPreparingRowView, CordisRunRowView, PanelAction, PanelIntent, SourceTab, action_row_view,
    configure_panel_view, define_row_view_from_face, panel_actions_for_model,
    run_row_view_from_face,
};
