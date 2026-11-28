//! Session-scoped Timeline viewing state.
//!
//! This mirrors `client/store.ts`: view choices are local and mutable, while committed
//! trees/reports remain projection-owned. Detail pages and drafts survive tab navigation.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::units::u053b::records::{IntervalReport, Task, Tree};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum DetailTarget {
    #[serde(rename = "task")]
    Task { tree: String, task: String },
    #[serde(rename = "report")]
    Report { report: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetailPage {
    pub target: DetailTarget,
    #[serde(rename = "scrollTop")]
    pub scroll_top: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnnotationMessageKey {
    #[serde(rename = "annotationSaved")]
    Saved,
    #[serde(rename = "annotationNotifyFailed")]
    NotifyFailed,
    #[serde(rename = "annotationSaveFailed")]
    SaveFailed,
}

impl AnnotationMessageKey {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Saved => "annotationSaved",
            Self::NotifyFailed => "annotationNotifyFailed",
            Self::SaveFailed => "annotationSaveFailed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationDraft {
    pub open: bool,
    pub text: String,
    pub id: Option<String>,
    pub busy: bool,
    #[serde(rename = "messageKey")]
    pub message_key: Option<AnnotationMessageKey>,
}

impl Default for AnnotationDraft {
    fn default() -> Self {
        empty_draft()
    }
}

pub fn empty_draft() -> AnnotationDraft {
    AnnotationDraft {
        open: false,
        text: String::new(),
        id: None,
        busy: false,
        message_key: None,
    }
}

pub type TreeIdOrString = String;
pub type TaskIdOrString = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimelineTab {
    Tasks,
    Timeline,
}

impl TimelineTab {
    pub fn key(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Timeline => "reports",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewLevel {
    Level(u32),
    Named(ViewLevelName),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewLevelName {
    Follow,
    All,
}

impl Serialize for ViewLevel {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Named(ViewLevelName::All) => serializer.serialize_str("all"),
            Self::Named(ViewLevelName::Follow) => serializer.serialize_none(),
            Self::Level(level) => serializer.serialize_u32(*level),
        }
    }
}

impl<'de> Deserialize<'de> for ViewLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.is_null() {
            return Ok(Self::Named(ViewLevelName::Follow));
        }
        if value.as_str() == Some("all") {
            return Ok(Self::Named(ViewLevelName::All));
        }
        value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .map(Self::Level)
            .ok_or_else(|| serde::de::Error::custom("expected null, 'all', or a level number"))
    }
}

impl Default for ViewLevel {
    fn default() -> Self {
        Self::Named(ViewLevelName::Follow)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetailStacks {
    pub tasks: Vec<DetailPage>,
    pub timeline: Vec<DetailPage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    pub tree: Option<TreeIdOrString>,
    pub collapsed: HashMap<String, Vec<TaskIdOrString>>,
    pub zoom: Option<f64>,
    pub level: ViewLevel,
    #[serde(rename = "scrollMs")]
    pub scroll_ms: f64,
    #[serde(rename = "scrollLeft")]
    pub scroll_left: f64,
    pub anchor: Option<f64>,
    #[serde(rename = "historyReport")]
    pub history_report: Option<Option<String>>,
    pub tab: TimelineTab,
    #[serde(rename = "historyOpen")]
    pub history_open: bool,
    pub details: DetailStacks,
    pub drafts: HashMap<String, AnnotationDraft>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            tree: None,
            collapsed: HashMap::new(),
            zoom: None,
            level: ViewLevel::default(),
            scroll_ms: 0.0,
            scroll_left: 0.0,
            anchor: None,
            history_report: None,
            tab: TimelineTab::Tasks,
            history_open: false,
            details: DetailStacks {
                tasks: vec![],
                timeline: vec![],
            },
            drafts: HashMap::new(),
        }
    }
}

impl ViewState {
    pub fn pages(&self, tab: TimelineTab) -> &Vec<DetailPage> {
        match tab {
            TimelineTab::Tasks => &self.details.tasks,
            TimelineTab::Timeline => &self.details.timeline,
        }
    }

    pub fn pages_mut(&mut self, tab: TimelineTab) -> &mut Vec<DetailPage> {
        match tab {
            TimelineTab::Tasks => &mut self.details.tasks,
            TimelineTab::Timeline => &mut self.details.timeline,
        }
    }

    /// Open a task through a tool card. A task-less tree opens only the tree list; a task
    /// replaces the task detail stack with exactly one page.
    pub fn open(&mut self, tree: &TreeIdOrString, task: Option<&TaskIdOrString>) {
        self.tree = Some(tree.clone());
        self.tab = TimelineTab::Tasks;
        self.details.tasks = task
            .map(|task| {
                vec![DetailPage {
                    target: DetailTarget::Task {
                        tree: tree.clone(),
                        task: task.clone(),
                    },
                    scroll_top: 0.0,
                }]
            })
            .unwrap_or_default();
    }

    pub fn forget_tree(&mut self, tree: &str) {
        if self.tree.as_deref() == Some(tree) {
            self.tree = None;
        }
        for tab in [TimelineTab::Tasks, TimelineTab::Timeline] {
            self.pages_mut(tab).retain(|page| {
                !matches!(&page.target, DetailTarget::Task { tree: item, .. } if item == tree)
            });
        }
    }

    pub fn toggle(&mut self, tree: &str, id: &str) {
        let collapsed = self.collapsed.entry(tree.to_owned()).or_default();
        if let Some(index) = collapsed.iter().position(|item| item == id) {
            collapsed.remove(index);
        } else {
            collapsed.push(id.to_owned());
        }
    }

    pub fn draft_update(&mut self, key: &str, patch: AnnotationDraftPatch) {
        let entry = self.drafts.entry(key.to_owned()).or_default();
        patch.apply(entry);
    }

    pub fn current_page(&self) -> Option<&DetailPage> {
        self.pages(self.tab).last()
    }

    pub fn collapse_all(&mut self, tree: &Tree, parents: impl Iterator<Item = TaskIdOrString>) {
        self.collapsed.insert(tree.id.clone(), parents.collect());
    }

    pub fn expand_all(&mut self, tree: &Tree) {
        self.collapsed.insert(tree.id.clone(), vec![]);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnotationDraftPatch {
    pub open: Option<bool>,
    pub text: Option<String>,
    pub id: Option<Option<String>>,
    pub busy: Option<bool>,
    pub message_key: Option<Option<AnnotationMessageKey>>,
}

impl AnnotationDraftPatch {
    pub fn apply(self, draft: &mut AnnotationDraft) {
        if let Some(value) = self.open {
            draft.open = value;
        }
        if let Some(value) = self.text {
            draft.text = value;
        }
        if let Some(value) = self.id {
            draft.id = value;
        }
        if let Some(value) = self.busy {
            draft.busy = value;
        }
        if let Some(value) = self.message_key {
            draft.message_key = value;
        }
    }

    pub fn reset() -> Self {
        Self {
            open: Some(false),
            text: Some(String::new()),
            id: Some(None),
            busy: Some(false),
            message_key: Some(None),
        }
    }
}

#[allow(dead_code)]
fn _oracle_types(_: Option<&Task>, _: Option<&IntervalReport>) {}
