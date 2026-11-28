//! Per-tab document content and view state.
//!
//! State is keyed by tab because two tabs of one file scroll independently.
//! A tab's view survives body unmounts, while every content reset increments
//! `load_revision` so stale renderer settlements are ignored exactly as the
//! TypeScript store does.

use std::collections::HashMap;

use crate::units::u164a::model::{DocumentFileBytes, RemoteFailure, TabId, WorkspaceFileText};
use crate::units::u164a::registry::DocumentLoadMode;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextPage {
    pub text: String,
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextTabState {
    pub auto_refresh: bool,
    pub resources_dirty: bool,
    pub renderer_id: Option<String>,
    pub mode: Option<DocumentLoadMode>,
    pub content_renderer_id: Option<String>,
    pub load_revision: u64,
    pub complete: Option<DocumentFileBytes>,
    pub version: Option<String>,
    pub observed_version: Option<String>,
    pub pages: HashMap<usize, TextPage>,
    pub eof: bool,
    pub loading: bool,
    pub failure: Option<RemoteFailure>,
    pub scroll_top: f32,
    pub wrap: bool,
    pub revision: Option<u64>,
}

impl Default for TextTabState {
    fn default() -> Self {
        Self {
            auto_refresh: true,
            resources_dirty: false,
            renderer_id: None,
            mode: None,
            content_renderer_id: None,
            load_revision: 0,
            complete: None,
            version: None,
            observed_version: None,
            pages: HashMap::new(),
            eof: false,
            loading: false,
            failure: None,
            scroll_top: 0.0,
            wrap: true,
            revision: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextState {
    pub by_tab: HashMap<TabId, TextTabState>,
}

impl TextState {
    pub fn bucket(&mut self, tab: &str) -> &mut TextTabState {
        self.by_tab.entry(tab.to_owned()).or_default()
    }

    pub fn toggled_auto_refresh(&mut self, tab: &str) {
        let state = self.bucket(tab);
        state.auto_refresh = !state.auto_refresh;
    }
    pub fn resource_changed(&mut self, tab: &str) {
        self.bucket(tab).resources_dirty = true;
    }

    pub fn selected(&mut self, tab: &str, renderer: Option<String>) {
        self.bucket(tab).renderer_id = renderer;
    }

    pub fn loading(
        &mut self,
        tab: &str,
        mode: Option<DocumentLoadMode>,
        observed_version: Option<String>,
        content_renderer_id: Option<String>,
    ) {
        let state = self.bucket(tab);
        if state.version.is_none() && !state.loading {
            state.observed_version = observed_version;
        }
        state.content_renderer_id = content_renderer_id;
        state.loading = true;
        state.failure = None;
        if let Some(mode) = mode {
            state.mode = Some(mode);
        }
    }

    pub fn rendered(&mut self, tab: &str, revision: u64, version: String) {
        let Some(state) = self.by_tab.get_mut(tab) else {
            return;
        };
        if state.mode != Some(DocumentLoadMode::Renderer) || state.load_revision != revision {
            return;
        }
        state.version = Some(version);
        state.loading = false;
    }

    pub fn renderer_failed(&mut self, tab: &str, revision: u64) {
        let Some(state) = self.by_tab.get_mut(tab) else {
            return;
        };
        if state.mode != Some(DocumentLoadMode::Renderer) || state.load_revision != revision {
            return;
        }
        state.loading = false;
    }

    pub fn complete(&mut self, tab: &str, file: DocumentFileBytes) {
        let state = self.bucket(tab);
        state.version = Some(file.version.clone());
        state.complete = Some(file);
        state.eof = true;
        state.loading = false;
        state.failure = None;
    }

    /// Keep one page. A page from a newer file invalidates pages of the older
    /// one so a body never displays two source versions at once.
    pub fn page(&mut self, tab: &str, page: WorkspaceFileText) {
        let state = self.bucket(tab);
        if state
            .version
            .as_deref()
            .is_some_and(|version| version != page.version)
        {
            state.pages.clear();
        }
        state.version = Some(page.version);
        state.pages.insert(
            page.offset,
            TextPage {
                text: page.text,
                lines: page.lines,
            },
        );
        state.eof = page.eof;
        state.loading = false;
        state.failure = None;
    }

    pub fn failed(&mut self, tab: &str, failure: RemoteFailure) {
        let state = self.bucket(tab);
        state.loading = false;
        state.failure = Some(failure);
    }

    /// Drop content while retaining reader position, wrap, refresh and viewer choice.
    pub fn reset(&mut self, tab: &str) {
        let state = self.bucket(tab);
        state.resources_dirty = false;
        state.load_revision += 1;
        state.pages.clear();
        state.complete = None;
        state.eof = false;
        state.version = None;
        state.observed_version = None;
        state.loading = false;
        state.failure = None;
    }

    pub fn scrolled(&mut self, tab: &str, scroll_top: f32) {
        self.bucket(tab).scroll_top = scroll_top;
    }
    pub fn toggled_wrap(&mut self, tab: &str) {
        let state = self.bucket(tab);
        state.wrap = !state.wrap;
    }
    pub fn navigated(&mut self, tab: &str, revision: u64) {
        self.bucket(tab).revision = Some(revision);
    }
    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoomPreference {
    FitWidth,
    Fixed { scale: f32 },
}

impl Default for ZoomPreference {
    fn default() -> Self {
        Self::FitWidth
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoomState {
    pub by_tab: HashMap<TabId, ZoomPreference>,
}

impl ZoomState {
    pub fn zoom(&mut self, tab: &str, preference: ZoomPreference) {
        self.by_tab.insert(tab.into(), preference);
    }
    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
    pub fn get(&self, tab: &str) -> ZoomPreference {
        self.by_tab.get(tab).copied().unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OfficeView {
    pub revision: u64,
    pub file: Option<crate::units::u164a::model::OfficeFileBytes>,
    pub failure: Option<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeState {
    pub by_tab: HashMap<TabId, OfficeView>,
}

impl OfficeState {
    pub fn loading(&mut self, tab: &str, revision: u64) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: None,
            },
        );
    }
    pub fn complete(
        &mut self,
        tab: &str,
        revision: u64,
        file: crate::units::u164a::model::OfficeFileBytes,
    ) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: Some(file),
                failure: None,
            },
        );
    }
    pub fn failed(&mut self, tab: &str, revision: u64, code: String, message: String) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: Some((code, message)),
            },
        );
    }
    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(version: &str, offset: usize) -> WorkspaceFileText {
        WorkspaceFileText {
            offset,
            text: "x".into(),
            lines: 1,
            eof: false,
            version: version.into(),
        }
    }

    #[test]
    fn newer_page_version_invalidates_old_pages_but_view_survives_reset() {
        let mut state = TextState::default();
        state.scrolled("tab", 42.0);
        state.toggled_wrap("tab");
        state.page("tab", page("a", 1));
        state.page("tab", page("b", 2));
        assert_eq!(state.by_tab["tab"].pages.len(), 1);
        let revision = state.by_tab["tab"].load_revision;
        state.reset("tab");
        assert_eq!(state.by_tab["tab"].load_revision, revision + 1);
        assert_eq!(state.by_tab["tab"].scroll_top, 42.0);
        assert!(!state.by_tab["tab"].wrap);
    }

    #[test]
    fn renderer_completion_must_match_revision() {
        let mut state = TextState::default();
        state.loading(
            "tab",
            Some(DocumentLoadMode::Renderer),
            None,
            Some("office".into()),
        );
        state.rendered("tab", 1, "v".into());
        assert!(state.by_tab["tab"].loading);
        state.rendered("tab", 0, "v".into());
        assert!(!state.by_tab["tab"].loading);
    }
}
