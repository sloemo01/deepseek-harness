//! Staged worktree row settings using the shared Plugins form model semantics.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSettings {
    pub retain_on_archive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsFieldState {
    pub text: &'static str,
    pub overridden: bool,
    pub invalid: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorktreeFormState {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub retain_on_archive: SettingsFieldState,
}

impl Default for SettingsFieldState {
    fn default() -> Self {
        Self {
            text: "false",
            overridden: false,
            invalid: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeScopeSnapshot {
    pub status: WorktreeScopeStatus,
    pub value: Option<WorktreeSettings>,
    /// Whether the composition base carries the field, and its value.
    pub base: Option<bool>,
    /// Whether the raw user layer carries the field, and its value.
    pub user: Option<bool>,
    pub writable: bool,
    pub revision: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeScopeStatus {
    Loading,
    Ready,
    Unavailable,
}

/// Host-backed configuration form facade. This is intentionally narrow because the shared settings
/// controller lane has not yet published a Rust `SettingsFormScope`.
pub trait WorktreeSettingsScope {
    fn snapshot(&self) -> WorktreeScopeSnapshot;
    fn mutate<'a>(
        &'a mut self,
        value: Option<bool>,
        expected_revision: Option<u64>,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

/// Stages the retain switch until the reader saves it; draft text is exactly `true` or `false`.
pub struct WorktreeSettingsForm<S> {
    scope: S,
    staged: Option<Option<bool>>,
    baseline_revision: Option<u64>,
    saving: bool,
    failed: bool,
}

impl<S: WorktreeSettingsScope> WorktreeSettingsForm<S> {
    pub fn new(scope: S) -> Self {
        Self {
            scope,
            staged: None,
            baseline_revision: None,
            saving: false,
            failed: false,
        }
    }

    fn accepted(&self) -> bool {
        self.scope
            .snapshot()
            .value
            .map(|value| value.retain_on_archive)
            .or(self.scope.snapshot().base)
            .unwrap_or(false)
    }

    pub fn state(&self) -> WorktreeFormState {
        let snapshot = self.scope.snapshot();
        let effective = self.staged.unwrap_or_else(|| Some(self.accepted()));
        let text = if effective.unwrap_or(false) {
            "true"
        } else {
            "false"
        };
        let dirty = match self.staged {
            None => false,
            Some(None) => snapshot.user.is_some(),
            Some(Some(value)) => Some(value) != snapshot.value.map(|v| v.retain_on_archive),
        };
        WorktreeFormState {
            available: snapshot.status == WorktreeScopeStatus::Ready,
            writable: snapshot.writable,
            dirty,
            invalid: false,
            saving: self.saving,
            failed: self.failed,
            retain_on_archive: SettingsFieldState {
                text,
                overridden: self
                    .staged
                    .map_or(snapshot.user.is_some(), |value| value.is_some()),
                invalid: false,
            },
        }
    }

    pub fn edit_retain_on_archive(&mut self, value: bool) {
        if self.staged.is_none() {
            self.baseline_revision = self.scope.snapshot().revision;
        }
        self.staged = Some(Some(value));
        self.failed = false;
    }

    pub fn reset_retain_on_archive(&mut self) {
        if self.staged.is_none() {
            self.baseline_revision = self.scope.snapshot().revision;
        }
        self.staged = Some(None);
        self.failed = false;
    }

    pub fn discard(&mut self) {
        self.staged = None;
        self.baseline_revision = None;
        self.failed = false;
    }

    /// Write the staged edit. A refused write keeps the draft, matching the shared form model.
    pub async fn save(&mut self) {
        let Some(value) = self.staged else {
            return;
        };
        if self.saving || !self.scope.snapshot().writable {
            return;
        }
        self.saving = true;
        self.failed = false;
        let landed = self.scope.mutate(value, self.baseline_revision).await;
        self.saving = false;
        if landed {
            self.staged = None;
            self.baseline_revision = None;
        }
        self.failed = !landed;
    }
}

/// Labels used by the row page's shared form chrome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFormLabels {
    pub unavailable: String,
    pub read_only: String,
    pub save_failed: String,
    pub save: String,
    pub saving: String,
}

pub fn form_labels(mut t: impl FnMut(&str) -> String) -> SettingsFormLabels {
    SettingsFormLabels {
        unavailable: t("settings.unavailable"),
        read_only: t("settings.readOnly"),
        save_failed: t("settings.saveFailed"),
        save: t("settings.save"),
        saving: t("settings.saving"),
    }
}

/// Merge arbitrary user JSON layers in tests/adapters; retained for exact field-presence semantics.
pub fn has_own_field(user: &HashMap<String, serde_json::Value>, field: &str) -> bool {
    user.contains_key(field)
}
