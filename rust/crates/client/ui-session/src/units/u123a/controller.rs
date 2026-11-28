//! Adapters between the resident Session Controller object layer and the
//! session-scoped UI binding model.

use std::rc::Rc;

use dsh_api_session_controller::units::u003::{
    ClientSessions, SessionBinding as ControllerSessionBinding, SessionListState, SessionReference,
};

use super::binding::{SessionBinding, StandardSourceBinding};
use super::observable::SnapshotStore;
use super::service::{SessionListRow, UiSession};

/// Convert the Controller-owned binding into the UI session port. The original
/// Controller binding is retained whole as the opaque context token, so a
/// session-scoped source can downcast it back to the authoritative object
/// without a parallel identity table.
pub fn ui_session_binding(binding: &ControllerSessionBinding) -> SessionBinding {
    SessionBinding {
        session_id: binding.session_id.to_string(),
        context: Rc::new(binding.clone()),
    }
}

impl From<&ControllerSessionBinding> for SessionBinding {
    fn from(binding: &ControllerSessionBinding) -> Self {
        ui_session_binding(binding)
    }
}

/// Project the Controller catalog's retention facts in authoritative list
/// order. `mainView` is the source label used by the main conversation view;
/// absent counts mean zero exactly as in the TypeScript lookup.
pub fn ui_session_list_rows(state: &SessionListState) -> Vec<SessionListRow> {
    state
        .ids
        .iter()
        .filter_map(|id| state.by_id.get(id))
        .map(|row| SessionListRow {
            id: row.id.to_string(),
            retained_by_main_view: row.retained_by.get("mainView").copied().unwrap_or(0) as usize,
        })
        .collect()
}

/// Read the current Controller catalog as UI session main-view rows.
pub fn current_ui_session_list_rows(sessions: &ClientSessions) -> Vec<SessionListRow> {
    ui_session_list_rows(&sessions.list_snapshot())
}

/// Synchronous adapter owned by the UI thread. Reactive subscription wiring is
/// intentionally outside this object because `UiSession` is deliberately
/// single-threaded while Controller subscriptions are cross-thread; callers
/// invoke these methods from their UI-side Controller notification adapter.
pub struct ControllerUiSession {
    ui: UiSession,
}

impl ControllerUiSession {
    pub fn new(ui: UiSession) -> Self {
        Self { ui }
    }

    pub fn ui(&self) -> &UiSession {
        &self.ui
    }

    /// Admit the exact generation held by a live Controller reference. The
    /// Controller's released-generation error propagates unchanged.
    pub fn activate_reference(
        &self,
        reference: &SessionReference,
    ) -> Result<SnapshotStore<StandardSourceBinding>, String> {
        let binding = reference.binding()?;
        Ok(self.ui.activate_binding(ui_session_binding(&binding)))
    }

    /// Release one UI binding generation after its Controller reference or
    /// scope generation is released.
    pub fn release_session(&self, session_id: &str) -> Result<(), super::service::UiSessionError> {
        self.ui.release_binding(session_id)
    }

    /// Publish the current main-view retention projection from a Controller
    /// catalog snapshot already read on the UI side.
    pub fn publish_main_snapshot(&self, state: &SessionListState) {
        self.ui.publish_main(&ui_session_list_rows(state));
    }
}
