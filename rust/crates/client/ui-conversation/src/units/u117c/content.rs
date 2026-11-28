//! Platform-neutral Conversation content orchestration.
//!
//! The oracle component is a factory composition point: slots remain opaque at
//! this unit boundary, while every measurement, workspace-pick, inert/blocked,
//! and composer-chain decision is represented as executable state.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::session::{WorkspaceChipResolutionInput, WorkspaceSummary};

/// Conversation factory occurrence (`main` or `embedded`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationVariant {
    #[default]
    Main,
    Embedded,
}

/// Reason a plugin currently blocks composer input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerBlock {
    pub reason: String,
}

/// Workspace registry readiness used by chip-label resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceRegistryPhase {
    #[default]
    Loading,
    Ready,
}

/// Pending interaction marker handed through the composer chain owner props.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInteraction {
    pub kind: String,
}

/// The interaction state owned by `ConversationContent` rather than slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConversationContentState {
    pub picker_open: bool,
    pub pending_workspace_id: Option<String>,
    pub composer_height: Option<f32>,
    pub viewport_height: Option<f32>,
    pub viewport_width: Option<f32>,
}

/// Gesture/effect product for workspace selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceSelectionEffect {
    ClosePicker,
    OpenPicker,
    ClearPending,
    SelectWorkspace { workspace_id: String },
    SelectionFailed { workspace_id: String },
}

impl ConversationContentState {
    pub fn toggle_picker(&mut self) {
        self.picker_open = !self.picker_open;
    }

    pub fn open_picker(&mut self) {
        self.picker_open = true;
    }

    pub fn close_picker(&mut self) {
        self.picker_open = false;
    }

    /// Start an optimistic pick. The transport itself remains an integration hook.
    pub fn begin_workspace_pick(&mut self, workspace_id: impl Into<String>) {
        self.picker_open = false;
        self.pending_workspace_id = Some(workspace_id.into());
    }

    /// Roll back only the same failed optimistic pick, preserving a newer pick.
    pub fn workspace_pick_failed(&mut self, workspace_id: &str) {
        if self.pending_workspace_id.as_deref() == Some(workspace_id) {
            self.pending_workspace_id = None;
        }
    }

    /// Clear the optimistic pick when it lands or its workspace disappears
    /// from a ready registry. This is the oracle effect, made explicit.
    pub fn reconcile_pending_workspace(
        &mut self,
        session_workspace_id: Option<&str>,
        registry_ready: bool,
        pending_workspace_exists: bool,
    ) {
        let Some(pending) = self.pending_workspace_id.as_deref() else {
            return;
        };
        if session_workspace_id == Some(pending) || (registry_ready && !pending_workspace_exists) {
            self.pending_workspace_id = None;
        }
    }

    /// Publish composer and scrollport measurements. Width is sticky on the
    /// content root and updates only when it actually changes.
    pub fn publish_measurements(
        &mut self,
        composer_height: f32,
        viewport_height: f32,
        viewport_width: f32,
    ) -> PublishedConversationMeasurements {
        self.composer_height = Some(composer_height);
        self.viewport_height = Some(viewport_height);
        let republish_width = self.viewport_width != Some(viewport_width);
        if republish_width {
            self.viewport_width = Some(viewport_width);
        }
        PublishedConversationMeasurements {
            composer_height,
            viewport_height,
            viewport_width,
            republish_width,
        }
    }
}

/// CSS-variable publication corresponding to the ResizeObserver report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublishedConversationMeasurements {
    pub composer_height: f32,
    pub viewport_height: f32,
    pub viewport_width: f32,
    pub republish_width: bool,
}

/// Inputs of the inert/blocked composer decision.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerDispositionInput {
    pub session_id: Option<String>,
    pub hero: bool,
    pub chip_title: Option<String>,
    pub composer_block: Option<ComposerBlock>,
}

/// One composer posture. The input tree is always the same slot; posture is props.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerDisposition {
    WorkspaceInert { workspace_picker_open: bool },
    Blocked { reason: String },
    Hero,
    Composer,
}

/// Resolve placeholder/disabled semantics without changing the mounted input tree.
pub fn resolve_composer_disposition(input: &ComposerDispositionInput) -> ComposerDisposition {
    let workspace_inert = input.session_id.is_none() || (input.hero && input.chip_title.is_none());
    if workspace_inert {
        return ComposerDisposition::WorkspaceInert {
            workspace_picker_open: false,
        };
    }
    if let Some(block) = &input.composer_block {
        return ComposerDisposition::Blocked {
            reason: block.reason.clone(),
        };
    }
    if input.hero {
        ComposerDisposition::Hero
    } else {
        ComposerDisposition::Composer
    }
}

/// Same disposition with the live picker-open fact filled in.
pub fn composer_disposition(
    input: &ComposerDispositionInput,
    state: &ConversationContentState,
) -> ComposerDisposition {
    match resolve_composer_disposition(input) {
        ComposerDisposition::WorkspaceInert { .. } => ComposerDisposition::WorkspaceInert {
            workspace_picker_open: state.picker_open,
        },
        other => other,
    }
}

/// Workspace facts assembled for chip resolution and the picker slot.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceSelectionState {
    pub session_workspace_id: Option<String>,
    pub selected_workspace_id: Option<String>,
    pub chip_input: WorkspaceChipResolutionInput,
}

/// Assemble owner facts in the exact precedence used by the oracle.
pub fn workspace_selection_state(
    session_id: Option<String>,
    cwd: Option<String>,
    registry_ready: bool,
    workspaces: Vec<WorkspaceSummary>,
    pending_workspace_id: Option<String>,
) -> WorkspaceSelectionState {
    let session_workspace = session_id.as_ref().and_then(|session_id| {
        workspaces
            .iter()
            .find(|workspace| workspace.session_ids.iter().any(|id| id == session_id))
    });
    let selected_workspace_id = pending_workspace_id
        .clone()
        .or_else(|| session_workspace.map(|workspace| workspace.workspace_id.clone()));
    WorkspaceSelectionState {
        session_workspace_id: session_workspace.map(|workspace| workspace.workspace_id.clone()),
        selected_workspace_id,
        chip_input: WorkspaceChipResolutionInput {
            session_id,
            cwd,
            workspaces_ready: registry_ready,
            workspaces,
            pending_workspace_id,
        },
    }
}

/// Chain publication facts for `conversation.composer`.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerChainInput {
    pub session_id: Option<String>,
    pub pending_interaction: Option<PendingInteraction>,
    pub fallback_only: bool,
}

pub fn composer_chain_input(
    session_id: Option<String>,
    pending_interaction: Option<PendingInteraction>,
) -> ComposerChainInput {
    ComposerChainInput {
        fallback_only: session_id.is_none(),
        session_id,
        pending_interaction,
    }
}

/// The width-control factory seat is rendered in every occurrence. Its
/// default component is null; main registrations supply the active controls.
pub fn width_controls_seat_present(_variant: ConversationVariant) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimistic_workspace_pick_reconciles_and_rolls_back_exactly() {
        let mut state = ConversationContentState::default();
        state.begin_workspace_pick("w1");
        assert!(!state.picker_open);
        state.workspace_pick_failed("w2");
        assert_eq!(state.pending_workspace_id.as_deref(), Some("w1"));
        state.workspace_pick_failed("w1");
        assert_eq!(state.pending_workspace_id, None);
        state.begin_workspace_pick("w1");
        state.reconcile_pending_workspace(Some("w1"), false, false);
        assert_eq!(state.pending_workspace_id, None);
        state.begin_workspace_pick("w2");
        state.reconcile_pending_workspace(None, true, false);
        assert_eq!(state.pending_workspace_id, None);
    }

    #[test]
    fn composer_inertness_never_replaces_the_input_tree() {
        let no_session = ComposerDispositionInput {
            session_id: None,
            hero: true,
            chip_title: None,
            composer_block: Some(ComposerBlock {
                reason: "model".into(),
            }),
        };
        assert!(matches!(
            resolve_composer_disposition(&no_session),
            ComposerDisposition::WorkspaceInert { .. }
        ));
        let blocked = ComposerDispositionInput {
            session_id: Some("s".into()),
            hero: true,
            chip_title: Some("Default workspace".into()),
            composer_block: Some(ComposerBlock {
                reason: "model".into(),
            }),
        };
        assert_eq!(
            resolve_composer_disposition(&blocked),
            ComposerDisposition::Blocked {
                reason: "model".into()
            }
        );
    }

    #[test]
    fn measurements_publish_all_lengths_and_width_identity() {
        let mut state = ConversationContentState::default();
        let published = state.publish_measurements(96.0, 720.0, 1280.0);
        assert_eq!(published.viewport_width, 1280.0);
        assert_eq!(state.viewport_width, Some(1280.0));
    }
}
