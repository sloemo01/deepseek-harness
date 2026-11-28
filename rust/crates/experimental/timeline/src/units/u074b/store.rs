//! Session and settings view-state stores for native Timeline panels.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::navigation::DetailTarget;
use crate::units::u053b::store::EditableSettings;
use crate::units::u053b::{ReportId, TaskId, TreeId};

/// One unsaved discussion and its request identity across navigation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationDraft {
    pub open: bool,
    pub text: String,
    pub id: Option<String>,
    pub busy: bool,
    pub message_key: Option<String>,
}

/// Initial state before a discussion editor has been opened.
pub fn empty_draft() -> AnnotationDraft {
    AnnotationDraft::default()
}

/// The current discussion draft and its target-scoped update.
pub trait AnnotationDraftControl {
    fn draft(&self) -> &AnnotationDraft;
    fn update(&mut self, patch: AnnotationDraftPatch);
}

/// Partial draft update with JavaScript `Object.assign` semantics.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationDraftPatch {
    pub open: Option<bool>,
    pub text: Option<String>,
    pub id: Option<Option<String>>,
    pub busy: Option<bool>,
    pub message_key: Option<Option<String>>,
}

impl AnnotationDraft {
    pub fn patch(&mut self, patch: AnnotationDraftPatch) {
        if let Some(value) = patch.open {
            self.open = value;
        }
        if let Some(value) = patch.text {
            self.text = value;
        }
        if let Some(value) = patch.id {
            self.id = value;
        }
        if let Some(value) = patch.busy {
            self.busy = value;
        }
        if let Some(value) = patch.message_key {
            self.message_key = value;
        }
    }
}

/// Session view state shared by the dock, sidebar, and tool cards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    pub tree: Option<TreeId>,
    pub collapsed: HashMap<TreeId, Vec<TaskId>>,
    pub zoom: Option<f64>,
    /// `None` follows the first available level. `All` gives columns equal widths.
    pub level: ScheduleLevel,
    /// A positive offset in live mode keeps the newest report in view.
    pub scroll_ms: f64,
    pub scroll_left: f64,
    /// An explicit history position, or `None` to follow live reports.
    pub anchor: Option<f64>,
    /// The last report present when the user entered history. The outer `None` means
    /// undefined in the oracle; `Some(None)` means the report list was empty.
    pub history_report: Option<Option<ReportId>>,
    pub tab: TimelineTab,
    pub history_open: bool,
    pub details: DetailStacks,
    pub drafts: HashMap<String, AnnotationDraft>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimelineTab {
    #[default]
    #[serde(rename = "tasks")]
    Tasks,
    #[serde(rename = "timeline")]
    Timeline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleLevel {
    #[default]
    Follow,
    Level(u32),
    All,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DetailStacks {
    pub tasks: Vec<DetailStackEntry>,
    pub timeline: Vec<DetailStackEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetailStackEntry {
    pub target: DetailTarget,
    pub scroll_top: f64,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            tree: None,
            collapsed: HashMap::new(),
            zoom: None,
            level: ScheduleLevel::Follow,
            scroll_ms: 0.0,
            scroll_left: 0.0,
            anchor: None,
            history_report: None,
            tab: TimelineTab::Tasks,
            history_open: false,
            details: DetailStacks::default(),
            drafts: HashMap::new(),
        }
    }
}

impl ViewState {
    pub fn open(&mut self, tree: TreeId, task: Option<TaskId>) {
        self.tree = Some(tree.clone());
        self.tab = TimelineTab::Tasks;
        self.details.tasks = task
            .map(|task| {
                vec![DetailStackEntry {
                    target: DetailTarget::task(tree, task),
                    scroll_top: 0.0,
                }]
            })
            .unwrap_or_default();
    }

    pub fn forget_tree(&mut self, tree: &str) {
        if self.tree.as_deref() == Some(tree) {
            self.tree = None;
        }
        let keep = |entry: &DetailStackEntry| match &entry.target {
            DetailTarget::Task { tree: owner, .. } => owner != tree,
            DetailTarget::Report { .. } => true,
        };
        self.details.tasks.retain(keep);
        self.details.timeline.retain(keep);
    }

    pub fn update(&mut self, patch: ViewStatePatch) {
        if let Some(value) = patch.tree {
            self.tree = value;
        }
        if let Some(value) = patch.collapsed {
            self.collapsed = value;
        }
        if let Some(value) = patch.zoom {
            self.zoom = value;
        }
        if let Some(value) = patch.level {
            self.level = value;
        }
        if let Some(value) = patch.scroll_ms {
            self.scroll_ms = value;
        }
        if let Some(value) = patch.scroll_left {
            self.scroll_left = value;
        }
        if let Some(value) = patch.anchor {
            self.anchor = value;
        }
        if let Some(value) = patch.history_report {
            self.history_report = value;
        }
        if let Some(value) = patch.tab {
            self.tab = value;
        }
        if let Some(value) = patch.history_open {
            self.history_open = value;
        }
        if let Some(value) = patch.details {
            self.details = value;
        }
        if let Some(value) = patch.drafts {
            self.drafts = value;
        }
    }

    pub fn draft(&mut self, key: &str, patch: AnnotationDraftPatch) {
        let mut draft = self.drafts.get(key).cloned().unwrap_or_default();
        draft.patch(patch);
        self.drafts.insert(key.into(), draft);
    }

    pub fn toggle(&mut self, tree: &str, id: &str) {
        let rows = self.collapsed.entry(tree.into()).or_default();
        if let Some(index) = rows.iter().position(|item| item == id) {
            rows.remove(index);
        } else {
            rows.push(id.into());
        }
    }
}

/// Optional fields of `Partial<ViewState>`. A nested optional preserves whether the key
/// itself was present, matching JavaScript object-patch semantics at the boundary.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewStatePatch {
    pub tree: Option<Option<TreeId>>,
    pub collapsed: Option<HashMap<TreeId, Vec<TaskId>>>,
    pub zoom: Option<Option<f64>>,
    pub level: Option<ScheduleLevel>,
    pub scroll_ms: Option<f64>,
    pub scroll_left: Option<f64>,
    pub anchor: Option<Option<f64>>,
    pub history_report: Option<Option<Option<ReportId>>>,
    pub tab: Option<TimelineTab>,
    pub history_open: Option<bool>,
    pub details: Option<DetailStacks>,
    pub drafts: Option<HashMap<String, AnnotationDraft>>,
}

fn param<T: serde::de::DeserializeOwned>(params: &[Value], index: usize, action: &str) -> T {
    serde_json::from_value(params.get(index).cloned().unwrap_or(Value::Null))
        .unwrap_or_else(|error| panic!("timeline store action {action} parameter {index}: {error}"))
}

/// Session-scoped viewing state, owned and instantiated by slot registration.
///
/// The returned declaration uses the migrated client-store engine; state methods above
/// remain the typed reducer oracle for tests and non-reactive adapters.
pub fn create_view_store() -> dsh_client_store::units::u139b::StoreHandle<ViewState> {
    use dsh_client_store::units::u139b::{StoreSpec, define_store};
    let mut writes = std::collections::HashMap::new();
    writes.insert(
        "open".to_owned(),
        std::sync::Arc::new(|state: &mut ViewState, params: Vec<Value>| {
            let tree = param(&params, 0, "open");
            let task = param(&params, 1, "open");
            state.open(tree, task);
        }) as dsh_client_store::units::u139b::StoreAction<ViewState>,
    );
    writes.insert(
        "forgetTree".to_owned(),
        std::sync::Arc::new(|state: &mut ViewState, params: Vec<Value>| {
            state.forget_tree(&param::<String>(&params, 0, "forgetTree"));
        }) as dsh_client_store::units::u139b::StoreAction<ViewState>,
    );
    writes.insert(
        "update".to_owned(),
        std::sync::Arc::new(|state: &mut ViewState, params: Vec<Value>| {
            state.update(param(&params, 0, "update"));
        }) as dsh_client_store::units::u139b::StoreAction<ViewState>,
    );
    writes.insert(
        "toggle".to_owned(),
        std::sync::Arc::new(|state: &mut ViewState, params: Vec<Value>| {
            state.toggle(
                &param::<String>(&params, 0, "toggle"),
                &param::<String>(&params, 1, "toggle"),
            );
        }) as dsh_client_store::units::u139b::StoreAction<ViewState>,
    );
    writes.insert(
        "draft".to_owned(),
        std::sync::Arc::new(|state: &mut ViewState, params: Vec<Value>| {
            state.draft(
                &param::<String>(&params, 0, "draft"),
                param(&params, 1, "draft"),
            );
        }) as dsh_client_store::units::u139b::StoreAction<ViewState>,
    );
    define_store(
        StoreSpec {
            init: std::sync::Arc::new(ViewState::default),
            persist: None,
            actions: writes,
        },
        None,
    )
}

/// Unsaved settings and the current editor selection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsState {
    pub draft: Option<EditableSettings>,
    pub revision: Option<u64>,
    pub level: i32,
    pub units: Vec<PeriodUnit>,
    pub saving: bool,
    pub message_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeriodUnit {
    #[serde(rename = "minute")]
    Minute,
    #[serde(rename = "hour")]
    Hour,
}

/// `Partial<SettingsState>` applied with object-assign semantics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsStatePatch {
    pub draft: Option<Option<EditableSettings>>,
    pub revision: Option<Option<u64>>,
    pub level: Option<i32>,
    pub units: Option<Vec<PeriodUnit>>,
    pub saving: Option<bool>,
    pub message_key: Option<Option<String>>,
}

impl SettingsState {
    pub fn update(&mut self, patch: SettingsStatePatch) {
        if let Some(value) = patch.draft {
            self.draft = value;
        }
        if let Some(value) = patch.revision {
            self.revision = value;
        }
        if let Some(value) = patch.level {
            self.level = value;
        }
        if let Some(value) = patch.units {
            self.units = value;
        }
        if let Some(value) = patch.saving {
            self.saving = value;
        }
        if let Some(value) = patch.message_key {
            self.message_key = value;
        }
    }
}

fn initial_settings_state() -> SettingsState {
    SettingsState {
        level: -1,
        ..SettingsState::default()
    }
}

/// Keep unsaved edits across panel navigation; accepted values remain owned by settings integration.
pub fn create_settings_store() -> dsh_client_store::units::u139b::StoreHandle<SettingsState> {
    use dsh_client_store::units::u139b::{StoreSpec, define_store};
    let mut writes = std::collections::HashMap::new();
    writes.insert(
        "update".to_owned(),
        std::sync::Arc::new(|state: &mut SettingsState, params: Vec<Value>| {
            let patch = serde_json::from_value(params.first().cloned().unwrap_or(Value::Null))
                .expect("timeline settings update patch");
            state.update(patch);
        }) as dsh_client_store::units::u139b::StoreAction<SettingsState>,
    );
    define_store(
        StoreSpec {
            init: std::sync::Arc::new(initial_settings_state),
            persist: None,
            actions: writes,
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_actions_match_store_contract() {
        let mut state = ViewState::default();
        state.open("tree".into(), Some("task".into()));
        assert_eq!(state.tab, TimelineTab::Tasks);
        assert_eq!(state.details.tasks.len(), 1);
        state.toggle("tree", "group");
        state.toggle("tree", "leaf");
        state.toggle("tree", "group");
        assert_eq!(state.collapsed["tree"], vec!["leaf"]);
        state.draft(
            "task",
            AnnotationDraftPatch {
                text: Some("hello".into()),
                ..Default::default()
            },
        );
        state.draft(
            "task",
            AnnotationDraftPatch {
                busy: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(state.drafts["task"].text, "hello");
        assert!(state.drafts["task"].busy);
        state.forget_tree("tree");
        assert!(state.details.tasks.is_empty());
        assert!(state.tree.is_none());
    }

    #[test]
    fn settings_store_starts_at_inherited_level() {
        assert_eq!(initial_settings_state().level, -1);
    }

    #[test]
    fn client_store_handle_exposes_oracle_actions() {
        use dsh_client_store::units::u139b::ObservableSnapshot;
        let view = create_view_store().create(None);
        view.invoke(
            "open",
            vec![serde_json::json!("tree"), serde_json::json!("task")],
        )
        .unwrap();
        assert_eq!(view.get_snapshot().tree.as_deref(), Some("tree"));
        view.invoke(
            "toggle",
            vec![serde_json::json!("tree"), serde_json::json!("group")],
        )
        .unwrap();
        assert_eq!(view.get_snapshot().collapsed["tree"], vec!["group"]);
        let settings = create_settings_store().create(None);
        settings
            .invoke("update", vec![serde_json::json!({"saving": true})])
            .unwrap();
        assert!(settings.get_snapshot().saving);
        assert_eq!(settings.get_snapshot().level, -1);
    }
}
