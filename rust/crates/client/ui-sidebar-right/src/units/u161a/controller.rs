//! Sidebar-right service controller and command-facing behavior.

use std::collections::BTreeMap;

use super::model::{
    SidebarRightLayout, SidebarTabState, clamp_sidebar_width, close_tab, dock_tab, float_tab,
    locate_tab, occurrence_key, open_tab, remove_empty_secondary, split_tab,
};

/// Session-scoped facade. The persistence owner serializes this exact shape;
/// no cross-session cache is used for externally visible layout state.
#[derive(Clone, Debug, Default)]
pub struct SidebarRightStore {
    pub sessions: BTreeMap<String, SidebarRightLayout>,
}

impl SidebarRightStore {
    pub fn layout(&self, session: &str) -> &SidebarRightLayout {
        self.sessions.get(session).unwrap_or_else(|| {
            static EMPTY: std::sync::OnceLock<SidebarRightLayout> = std::sync::OnceLock::new();
            EMPTY.get_or_init(SidebarRightLayout::default)
        })
    }
    pub fn layout_mut(&mut self, session: &str) -> &mut SidebarRightLayout {
        self.sessions.entry(session.into()).or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarCommandTarget {
    Active,
    Occurrence(String),
    Guide,
}

pub struct SidebarRightController {
    pub session_id: String,
    pub layout: SidebarRightLayout,
    pub hidden: bool,
    pub focused: bool,
}

impl SidebarRightController {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            layout: SidebarRightLayout::default(),
            hidden: false,
            focused: false,
        }
    }

    pub fn open_resource(&mut self, page: &str, resource: Option<String>) -> String {
        let tab = SidebarTabState::new(page, page, resource);
        let key = open_tab(&mut self.layout.primary, tab);
        self.layout.expanded = true;
        self.hidden = false;
        self.layout.revision += 1;
        key
    }

    pub fn open_content(
        &mut self,
        page: &str,
        resource: Option<String>,
        content_key: Option<String>,
        title: Option<String>,
    ) -> String {
        let mut tab = SidebarTabState::new(page, page, resource);
        tab.content_key = content_key;
        tab.title = title;
        let key = open_tab(&mut self.layout.primary, tab);
        self.layout.expanded = true;
        self.hidden = false;
        self.layout.revision += 1;
        key
    }

    pub fn open_tab(&mut self, tab: SidebarTabState) -> String {
        let key = open_tab(&mut self.layout.primary, tab);
        self.layout.expanded = true;
        self.layout.revision += 1;
        key
    }

    pub fn close(&mut self, key: &str) -> bool {
        let mut closed = false;
        if close_tab(&mut self.layout.primary, key).is_some() {
            closed = true;
        }
        if let Some(secondary) = &mut self.layout.secondary {
            closed |= close_tab(secondary, key).is_some();
        }
        let floating_ids: Vec<_> = self.layout.floating.keys().cloned().collect();
        for id in floating_ids {
            if let Some(pane) = self.layout.floating.get_mut(&id) {
                closed |= close_tab(pane, key).is_some();
                if pane.tabs.is_empty() {
                    self.layout.floating.remove(&id);
                }
            }
        }
        if closed {
            remove_empty_secondary(&mut self.layout);
            self.layout.revision += 1;
        }
        closed
    }

    pub fn hide(&mut self) {
        self.hidden = true;
        self.layout.expanded = false;
    }
    pub fn toggle_expanded(&mut self) {
        self.layout.expanded = !self.layout.expanded;
        self.hidden = !self.layout.expanded;
    }
    pub fn toggle_fullscreen(&mut self) {
        self.layout.fullscreen = !self.layout.fullscreen;
        self.layout.revision += 1;
    }

    /// Open the guide doorway in one pane. The guide is unique per pane in the
    /// oracle and cannot be split or floated.
    pub fn open_guide(&mut self) -> String {
        if let Some(existing) = self
            .layout
            .primary
            .tabs
            .iter()
            .find(|tab| tab.guide)
            .map(super::model::occurrence_key)
        {
            self.layout.primary.active = Some(existing.clone());
            self.layout.revision += 1;
            return existing;
        }
        let mut tab = super::model::SidebarTabState::new("guide", "guide", None);
        tab.guide = true;
        let key = super::model::open_tab(&mut self.layout.primary, tab);
        self.layout.expanded = true;
        self.hidden = false;
        self.layout.revision += 1;
        key
    }
    pub fn is_expanded(&self) -> bool {
        self.layout.expanded && !self.hidden
    }
    pub fn active(&self) -> Option<String> {
        self.layout.primary.active.clone()
    }

    pub fn focus(&mut self, key: Option<&str>) -> bool {
        self.focused = true;
        if let Some(key) = key {
            for pane in [&self.layout.primary]
                .into_iter()
                .chain(self.layout.secondary.iter())
                .chain(self.layout.floating.values())
            {
                if pane.tabs.iter().any(|tab| occurrence_key(tab) == key) {
                    return true;
                }
            }
            false
        } else {
            true
        }
    }

    pub fn split(&mut self, key: &str) -> Option<String> {
        split_tab(&mut self.layout, key)
    }
    pub fn float(&mut self, key: &str) -> Option<String> {
        float_tab(&mut self.layout, key)
    }
    pub fn dock(&mut self, pane: &str) -> Option<String> {
        dock_tab(&mut self.layout, pane)
    }

    pub fn resize(&mut self, width: f32, container: f32) {
        self.layout.width = clamp_sidebar_width(width, container);
        self.layout.primary.width = self.layout.width;
        self.layout.revision += 1;
    }

    /// Resolve command occurrence targets. Guide resolves to the stable guide
    /// occurrence, active to the currently selected tab on its active surface.
    pub fn resolve_target(&self, target: &SidebarCommandTarget) -> Option<String> {
        match target {
            SidebarCommandTarget::Occurrence(key) => Some(key.clone()),
            SidebarCommandTarget::Active => self.layout.primary.active.clone().or_else(|| {
                self.layout
                    .secondary
                    .as_ref()
                    .and_then(|pane| pane.active.clone())
            }),
            SidebarCommandTarget::Guide => self
                .layout
                .primary
                .tabs
                .iter()
                .find(|tab| tab.guide)
                .map(occurrence_key),
        }
    }

    pub fn location(&self, id: &str, occurrence: Option<u64>) -> Option<super::model::TabLocation> {
        locate_tab(&self.layout, id, occurrence)
    }
}

/// Serialized persistence checkpoint. Unknown or newer versions are rejected
/// loudly by the owner rather than silently downgraded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistenceError {
    UnsupportedVersion(u32),
    Malformed,
}

pub fn checkpoint_json(
    layout: &SidebarRightLayout,
) -> Result<String, dsh_ui_prelude::serde_json::Error> {
    dsh_ui_prelude::serde_json::to_string(layout)
}

pub fn restore_checkpoint_json(json: &str) -> Result<SidebarRightLayout, PersistenceError> {
    dsh_ui_prelude::serde_json::from_str(json).map_err(|_| PersistenceError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_open_close_and_geometry() {
        let mut controller = SidebarRightController::new("s");
        let key = controller.open_resource("files", Some("/x".into()));
        assert!(controller.is_expanded());
        assert_eq!(controller.active(), Some(key.clone()));
        assert!(controller.close(&key));
        assert_eq!(controller.active(), None);
        controller.resize(100.0, 1000.0);
        assert_eq!(controller.layout.width, super::super::model::MIN_WIDTH);
    }

    #[test]
    fn persistence_round_trip() {
        let mut controller = SidebarRightController::new("s");
        controller.open_resource("files", Some("/x".into()));
        let json = checkpoint_json(&controller.layout).unwrap();
        assert_eq!(
            restore_checkpoint_json(&json).unwrap().primary.tabs.len(),
            1
        );
    }
}
