//! Migration unit `u150a`: pi-ai model-list editing and endpoint discovery.
//!
//! The row/control implementation is native GPUI. Model data and validation
//! use the narrow sibling-unit facade already established for Models settings;
//! this unit owns the generic controlled list behavior, inherited catalog
//! input fallback, interrogation picker, and their exact presentation state.

mod catalog;
// The native control mirror includes the complete field/select/button surface;
// this unit consumes only the subset needed by the model-list component.
#[allow(dead_code)]
mod controls;
mod copy;
mod list;
mod model_rows;

pub(crate) use crate::units::u155b::{
    InputField, ModelDraft, ModelsCopy, append_effort, change_effort, effort_choices,
    format_capacity, initial_efforts, parse_capacity,
};
pub(crate) use controls::{FieldChange, FieldInput};

pub use list::{
    DiscoveryOutcome, ModelListEditor, ModelListEvent, ModelListHost, ModelListOptions,
    ModelListReply, ProbeTarget,
};
pub use model_rows::{CatalogChange, CatalogOptions, FetchAction, ModelRowsEditor};
