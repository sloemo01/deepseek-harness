//! Unsaved task forms survive navigation without persisting business records,
//! ported from `editor-store.ts`.

use std::collections::BTreeMap;

use crate::units::u148a::editor_timing::TimingDraft;
use crate::units::u148a::model::ScheduleCatalogEntry;

/// Editable task fields beyond the timing projection.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskEditorDraft {
    pub timing: TimingDraft,
    pub title: String,
    pub prompt: String,
    pub target: TaskEditorTarget,
    pub session_id: String,
    pub cwd: String,
}

/// Delivery destination choices of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEditorTarget {
    Session,
    NewOnce,
    New,
}

impl TaskEditorTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::NewOnce => "new_once",
            Self::New => "new",
        }
    }
}

/// Localized reason an edit or create did not take effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorFailure {
    SaveError,
    Conflict,
    NotFuture,
    InvalidRule,
    Missing,
    CreateError,
}

impl EditorFailure {
    pub const fn key(self) -> &'static str {
        match self {
            Self::SaveError => "host.saveError",
            Self::Conflict => "host.conflict",
            Self::NotFuture => "host.notFuture",
            Self::InvalidRule => "host.invalidRule",
            Self::Missing => "detail.missing",
            Self::CreateError => "host.createError",
        }
    }
}

/// One retained draft and the authoritative state it started from.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorDraft {
    pub draft: TaskEditorDraft,
    pub base: Option<ScheduleCatalogEntry>,
    pub initial: Option<TaskEditorDraft>,
    pub pending: Option<bool>,
    pub failure: Option<EditorFailure>,
}

/// Store state: drafts keyed by the owning detail/create entry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditorState {
    pub drafts: BTreeMap<String, EditorDraft>,
}

/// Actions are the complete mutation API, mirroring `editorActions`.
#[derive(Debug, Clone, PartialEq)]
pub enum EditorAction {
    SetDraft { key: String, draft: EditorDraft },
    ClearDraft { key: String },
}

/// Reduce one action exactly as the store declaration does.
pub fn reduce_editor_state(state: &mut EditorState, action: EditorAction) {
    match action {
        EditorAction::SetDraft { key, draft } => {
            state.drafts.insert(key, draft);
        }
        EditorAction::ClearDraft { key } => {
            state.drafts.remove(&key);
        }
    }
}

/// Small owned store handle used by native registrations. Its listeners are
/// synchronous and publication happens after the mutation commits.
#[derive(Default)]
pub struct EditorStore {
    state: EditorState,
    listeners: Vec<Box<dyn Fn(&EditorState)>>,
}

impl EditorStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn subscribe(&mut self, listener: Box<dyn Fn(&EditorState)>) {
        self.listeners.push(listener);
    }

    pub fn dispatch(&mut self, action: EditorAction) {
        reduce_editor_state(&mut self.state, action);
        for listener in &self.listeners {
            listener(&self.state);
        }
    }

    pub fn set_draft(&mut self, key: impl Into<String>, draft: EditorDraft) {
        self.dispatch(EditorAction::SetDraft {
            key: key.into(),
            draft,
        });
    }

    pub fn clear_draft(&mut self, key: impl Into<String>) {
        self.dispatch(EditorAction::ClearDraft { key: key.into() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::editor_timing::default_timing_at;

    fn draft(title: &str) -> EditorDraft {
        EditorDraft {
            draft: TaskEditorDraft {
                timing: default_timing_at(0, "UTC"),
                title: title.into(),
                prompt: String::new(),
                target: TaskEditorTarget::NewOnce,
                session_id: String::new(),
                cwd: String::new(),
            },
            base: None,
            initial: None,
            pending: None,
            failure: None,
        }
    }

    #[test]
    fn set_and_clear_match_store_actions() {
        let mut state = EditorState::default();
        reduce_editor_state(
            &mut state,
            EditorAction::SetDraft {
                key: "new".into(),
                draft: draft("Task"),
            },
        );
        assert!(state.drafts.contains_key("new"));
        reduce_editor_state(&mut state, EditorAction::ClearDraft { key: "new".into() });
        assert!(state.drafts.is_empty());
    }
}
