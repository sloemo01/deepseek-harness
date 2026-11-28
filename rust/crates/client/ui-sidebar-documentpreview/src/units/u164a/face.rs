//! Host-facing loading contract and pure document-owner decisions.

use std::sync::Arc;

use crate::units::u164a::documents::{LoadedPage, loaded_pages, last_line_loaded};
use crate::units::u164a::model::{DocumentFileBytes, RemoteFailure, SessionFile, WorkspaceFileText};
use crate::units::u164a::registry::{DocumentLoadMode, DocumentPreviewDefinition};
use crate::units::u164a::store::TextTabState;

/// Content passed to a renderer exactly at the document-body boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentContent {
    Text { text: String, pages: Vec<LoadedPage>, eof: bool },
    Bytes { data: Arc<Vec<u8>> },
    Renderer { revision: u64 },
}

/// Accumulate only positive-line pages in source order. Joining with `\n` is
/// deliberate: page text excludes the delimiter at its boundary even when the
/// final source line itself is empty.
pub fn text_content(tab: &TextTabState) -> Option<DocumentContent> {
    let pages = loaded_pages(&tab.pages);
    if pages.is_empty() { return None; }
    let text = pages.iter().filter(|page| page.lines > 0).map(|page| page.text.as_str()).collect::<Vec<_>>().join("\n");
    Some(DocumentContent::Text { text, pages, eof: tab.eof })
}

pub fn bytes_content(tab: &TextTabState) -> Option<DocumentContent> {
    tab.complete.as_ref().map(|file| DocumentContent::Bytes { data: Arc::new(file.data.clone()) })
}

pub fn renderer_content(tab: &TextTabState) -> Option<DocumentContent> {
    (tab.mode == Some(DocumentLoadMode::Renderer)).then_some(DocumentContent::Renderer { revision: tab.load_revision })
}

pub fn document_content(tab: &TextTabState) -> Option<DocumentContent> {
    match tab.mode.unwrap_or_default() {
        DocumentLoadMode::TextPages => text_content(tab),
        DocumentLoadMode::BytesComplete => bytes_content(tab),
        DocumentLoadMode::Renderer => renderer_content(tab),
    }
}

/// Resource/version dirty condition. A newly observed version equal to the
/// initial observed version is the load already noticing the change; it is not stale.
pub fn content_changed(tab: &TextTabState, observed_version: Option<&str>) -> bool {
    tab.resources_dirty || match (tab.version.as_deref(), observed_version, tab.observed_version.as_deref()) {
        (Some(version), Some(observed), initial) => observed != version && Some(observed) != initial,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentLoadCommand {
    ReadTextPage { file: SessionFile, line: usize, observed_version: Option<String> },
    ReadAll { file: SessionFile, observed_version: Option<String> },
    PrepareRenderer { renderer_id: String, revision: u64, observed_version: Option<String> },
    None,
}

/// First-load or reload command chosen from mode. Callers execute the command
/// through their workspace/Host backend and write its result into TextState.
pub fn load_command(
    implementation: &DocumentPreviewDefinition,
    tab: &mut TextTabState,
    file: &SessionFile,
    line: usize,
    observed_version: Option<String>,
    reload: bool,
) -> DocumentLoadCommand {
    if reload { tab.load_revision += 1; }
    tab.observed_version = observed_version.clone();
    tab.loading = true;
    tab.failure = None;
    tab.content_renderer_id = Some(implementation.id.clone());
    match implementation.loading {
        DocumentLoadMode::TextPages => {
            tab.mode = Some(DocumentLoadMode::TextPages);
            DocumentLoadCommand::ReadTextPage { file: file.clone(), line, observed_version }
        }
        DocumentLoadMode::BytesComplete => {
            tab.mode = Some(DocumentLoadMode::BytesComplete);
            DocumentLoadCommand::ReadAll { file: file.clone(), observed_version }
        }
        DocumentLoadMode::Renderer => {
            tab.mode = Some(DocumentLoadMode::Renderer);
            DocumentLoadCommand::PrepareRenderer { renderer_id: implementation.id.clone(), revision: tab.load_revision, observed_version }
        }
    }
}

/// Next-page policy for scrolling and source-line navigation. It refuses
/// duplicate loads during loading/failure/EOF and only advances from the
/// contiguous loaded prefix.
pub fn next_text_page(tab: &TextTabState) -> Option<usize> {
    if tab.mode != Some(DocumentLoadMode::TextPages) || tab.eof || tab.loading || tab.failure.is_some() { return None; }
    let pages = loaded_pages(&tab.pages);
    if pages.is_empty() { return Some(1); }
    Some(last_line_loaded(&pages) + 1)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationAnswer {
    /// No source line was requested, or the renderer has no source-line anchors.
    AnswerWithoutMoving,
    /// Load another page; the requested line is beyond the loaded prefix.
    LoadMore,
    /// Reveal the line in the source viewport.
    RevealLine(usize),
}

pub fn navigation_answer(tab: &TextTabState, line: Option<usize>, source_lines: bool, revision: u64) -> NavigationAnswer {
    if line.is_none() || tab.mode != Some(DocumentLoadMode::TextPages) || !source_lines {
        return NavigationAnswer::AnswerWithoutMoving;
    }
    let line = line.unwrap();
    let pages = loaded_pages(&tab.pages);
    if line > last_line_loaded(&pages) && !tab.eof && tab.revision != Some(revision) {
        NavigationAnswer::LoadMore
    } else {
        NavigationAnswer::RevealLine(line)
    }
}

/// Narrow asynchronous backend consumed by integration. It deliberately does
/// not know GPUI or tab identity; cancellation is owned by the caller task.
pub trait DocumentFileBackend: Send + Sync {
    fn read_text_page<'a>(&'a self, file: &'a SessionFile, line: usize, observed_version: Option<&'a str>)
        -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<WorkspaceFileText, RemoteFailure>> + Send + 'a>>;
    fn read_all<'a>(&'a self, file: &'a SessionFile, observed_version: Option<&'a str>)
        -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<DocumentFileBytes, RemoteFailure>> + Send + 'a>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u164a::store::TextPage;
    use std::collections::HashMap;

    #[test]
    fn accumulated_text_joins_positive_pages_with_boundary_newline() {
        let mut tab = TextTabState::default();
        tab.mode = Some(DocumentLoadMode::TextPages);
        tab.pages = HashMap::from([
            (1, TextPage { text: "a".into(), lines: 1 }),
            (2, TextPage { text: "".into(), lines: 1 }),
            (3, TextPage { text: "c".into(), lines: 1 }),
        ]);
        let DocumentContent::Text { text, .. } = text_content(&tab).unwrap() else { panic!("text") };
        assert_eq!(text, "a\n\nc");
    }

    #[test]
    fn initial_observed_version_is_not_stale_but_later_version_is() {
        let mut tab = TextTabState::default();
        tab.version = Some("a".into());
        tab.observed_version = Some("b".into());
        assert!(!content_changed(&tab, Some("b")));
        assert!(content_changed(&tab, Some("c")));
    }

    #[test]
    fn navigation_loads_until_requested_line_then_reveals() {
        let mut tab = TextTabState::default();
        tab.mode = Some(DocumentLoadMode::TextPages);
        assert_eq!(navigation_answer(&tab, Some(4), true, 1), NavigationAnswer::LoadMore);
        tab.pages.insert(1, TextPage { text: "a\nb\nc\nd".into(), lines: 4 });
        assert_eq!(navigation_answer(&tab, Some(4), true, 1), NavigationAnswer::RevealLine(4));
    }
}
