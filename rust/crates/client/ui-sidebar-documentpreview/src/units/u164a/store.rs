//! Tab-local document content and view state, ported from `client/store.ts`.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u164a::document::DocumentLoadMode;

/// Transport failure shape consumed by the preview. `details` remains JSON so
/// endpoint-specific fields keep their wire representation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Value,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Value::Null,
        }
    }
}

/// One Host text page.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkspaceFileText {
    pub offset: u32,
    pub text: String,
    pub lines: u32,
    pub eof: bool,
    pub version: String,
}

/// Complete workspace bytes and the metadata renderers use for freshness.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DocumentFileBytes {
    pub data: Vec<u8>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub absolute_path: String,
}

/// One page as the store keeps it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct TextPage {
    pub text: String,
    pub lines: u32,
}

/// One tab's pages and view state.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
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
    pub pages: BTreeMap<u32, TextPage>,
    pub eof: bool,
    pub loading: bool,
    pub failure: Option<RemoteFailure>,
    pub scroll_top: f32,
    pub wrap: bool,
    pub revision: Option<u64>,
}

/// The empty bucket created on first write.
pub fn fresh_text_tab_state() -> TextTabState {
    TextTabState {
        auto_refresh: true,
        resources_dirty: false,
        renderer_id: None,
        mode: None,
        content_renderer_id: None,
        load_revision: 0,
        complete: None,
        version: None,
        observed_version: None,
        pages: BTreeMap::new(),
        eof: false,
        loading: false,
        failure: None,
        scroll_top: 0.0,
        wrap: true,
        revision: None,
    }
}

impl Default for TextTabState {
    fn default() -> Self {
        fresh_text_tab_state()
    }
}

/// Every tab's state, keyed by tab id.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct TextState {
    pub by_tab: BTreeMap<String, TextTabState>,
}

impl TextState {
    fn bucket(&mut self, tab_id: &str) -> &mut TextTabState {
        self.by_tab
            .entry(tab_id.to_owned())
            .or_insert_with(fresh_text_tab_state)
    }

    pub fn toggled_auto_refresh(&mut self, tab_id: &str) {
        let state = self.bucket(tab_id);
        state.auto_refresh = !state.auto_refresh;
    }

    pub fn resource_changed(&mut self, tab_id: &str) {
        self.bucket(tab_id).resources_dirty = true;
    }

    /// Record an explicit viewer choice; `None` restores automatic matching.
    pub fn selected(&mut self, tab_id: &str, renderer_id: Option<String>) {
        self.bucket(tab_id).renderer_id = renderer_id;
    }

    /// Mark a document read as in flight.
    pub fn loading(
        &mut self,
        tab_id: &str,
        mode: Option<DocumentLoadMode>,
        observed_version: Option<String>,
        content_renderer_id: Option<String>,
    ) {
        let state = self.bucket(tab_id);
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

    /// A renderer-owned load committed a source version.
    pub fn rendered(&mut self, tab_id: &str, revision: u64, version: String) {
        let Some(state) = self.by_tab.get_mut(tab_id) else {
            return;
        };
        if state.mode != Some(DocumentLoadMode::Renderer) || state.load_revision != revision {
            return;
        }
        state.version = Some(version);
        state.loading = false;
    }

    /// A renderer-owned load ended unsuccessfully.
    pub fn renderer_failed(&mut self, tab_id: &str, revision: u64) {
        let Some(state) = self.by_tab.get_mut(tab_id) else {
            return;
        };
        if state.mode != Some(DocumentLoadMode::Renderer) || state.load_revision != revision {
            return;
        }
        state.loading = false;
    }

    /// Keep a complete byte result.
    pub fn complete(&mut self, tab_id: &str, file: DocumentFileBytes) {
        let state = self.bucket(tab_id);
        state.version = Some(file.version.clone());
        state.complete = Some(file);
        state.eof = true;
        state.loading = false;
        state.failure = None;
    }

    /// Keep one page, invalidating the table when its file version changes.
    pub fn page(&mut self, tab_id: &str, page: WorkspaceFileText) {
        let state = self.bucket(tab_id);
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

    /// Record why a read failed; pages already held stay visible.
    pub fn failed(&mut self, tab_id: &str, failure: RemoteFailure) {
        let state = self.bucket(tab_id);
        state.loading = false;
        state.failure = Some(failure);
    }

    /// Drop loaded content while preserving view preferences and scroll position.
    pub fn reset(&mut self, tab_id: &str) {
        let state = self.bucket(tab_id);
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

    pub fn scrolled(&mut self, tab_id: &str, scroll_top: f32) {
        self.bucket(tab_id).scroll_top = scroll_top;
    }

    pub fn toggled_wrap(&mut self, tab_id: &str) {
        let state = self.bucket(tab_id);
        state.wrap = !state.wrap;
    }

    pub fn navigated(&mut self, tab_id: &str, revision: u64) {
        self.bucket(tab_id).revision = Some(revision);
    }

    /// Drop a tab whose record has ended.
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(offset: u32, version: &str) -> WorkspaceFileText {
        WorkspaceFileText {
            offset,
            text: "line".into(),
            lines: 1,
            eof: false,
            version: version.into(),
        }
    }

    #[test]
    fn pages_from_a_new_version_replace_the_old_table() {
        let mut state = TextState::default();
        state.page("tab", page(1, "v1"));
        state.page("tab", page(2, "v1"));
        assert_eq!(state.by_tab["tab"].pages.len(), 2);
        state.page("tab", page(4, "v2"));
        let tab = &state.by_tab["tab"];
        assert_eq!(tab.pages.len(), 1);
        assert!(tab.pages.contains_key(&4));
        assert_eq!(tab.version.as_deref(), Some("v2"));
    }

    #[test]
    fn reset_discards_content_but_not_view_state() {
        let mut state = TextState::default();
        state.scrolled("tab", 42.0);
        state.toggled_wrap("tab");
        state.navigated("tab", 7);
        state.page("tab", page(1, "v1"));
        state.reset("tab");
        let tab = &state.by_tab["tab"];
        assert!(tab.pages.is_empty());
        assert_eq!(tab.scroll_top, 42.0);
        assert!(!tab.wrap);
        assert_eq!(tab.revision, Some(7));
        assert_eq!(tab.load_revision, 1);
    }

    #[test]
    fn renderer_results_must_match_the_active_revision() {
        let mut state = TextState::default();
        state.loading(
            "tab",
            Some(DocumentLoadMode::Renderer),
            Some("v0".into()),
            Some("pdf".into()),
        );
        state.rendered("tab", 1, "v1".into());
        assert!(state.by_tab["tab"].loading);
        state.rendered("tab", 0, "v1".into());
        assert!(!state.by_tab["tab"].loading);
        assert_eq!(state.by_tab["tab"].version.as_deref(), Some("v1"));
    }

    #[test]
    fn failure_retains_pages_and_next_page_clears_it() {
        let mut state = TextState::default();
        state.page("tab", page(1, "v1"));
        state.failed(
            "tab",
            RemoteFailure {
                code: "gateway/internal".into(),
                message: "boom".into(),
                details: Value::Null,
            },
        );
        assert!(state.by_tab["tab"].failure.is_some());
        assert_eq!(state.by_tab["tab"].pages.len(), 1);
        state.page("tab", page(2, "v1"));
        assert!(state.by_tab["tab"].failure.is_none());
    }
}
