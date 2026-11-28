//! Host-facing loading contract and pure document-owner decisions.

use std::sync::Arc;

use crate::units::u164a::documents::{LoadedPage, last_line_loaded, loaded_pages};
use crate::units::u164a::model::SessionFile;
use crate::units::u164a::registry::{DocumentLoadMode, DocumentPreviewDefinition};
use crate::units::u164a::store::{
    DocumentFileBytes, RemoteFailure, TextTabState, WorkspaceFileText,
};

/// Content passed to a renderer exactly at the document-body boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentContent {
    Text {
        text: String,
        pages: Vec<LoadedPage>,
        eof: bool,
    },
    Bytes {
        data: Arc<Vec<u8>>,
    },
    Renderer {
        revision: u64,
    },
}

/// Accumulate only positive-line pages in source order. Joining with `\n` is
/// deliberate: page text excludes the delimiter at its boundary even when the
/// final source line itself is empty.
pub fn text_content(tab: &TextTabState) -> Option<DocumentContent> {
    let pages = loaded_pages(&tab.pages);
    if pages.is_empty() {
        return None;
    }
    let text = pages
        .iter()
        .filter(|page| page.lines > 0)
        .map(|page| page.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Some(DocumentContent::Text {
        text,
        pages,
        eof: tab.eof,
    })
}

pub fn bytes_content(tab: &TextTabState) -> Option<DocumentContent> {
    tab.complete.as_ref().map(|file| DocumentContent::Bytes {
        data: Arc::new(file.data.clone()),
    })
}

pub fn renderer_content(tab: &TextTabState) -> Option<DocumentContent> {
    (tab.mode == Some(DocumentLoadMode::Renderer)).then_some(DocumentContent::Renderer {
        revision: tab.load_revision,
    })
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
    tab.resources_dirty
        || match (
            tab.version.as_deref(),
            observed_version,
            tab.observed_version.as_deref(),
        ) {
            (Some(version), Some(observed), initial) => {
                observed != version && Some(observed) != initial
            }
            _ => false,
        }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentLoadCommand {
    ReadTextPage {
        file: SessionFile,
        line: usize,
        observed_version: Option<String>,
    },
    ReadAll {
        file: SessionFile,
        observed_version: Option<String>,
    },
    PrepareRenderer {
        renderer_id: String,
        revision: u64,
        observed_version: Option<String>,
    },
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
    if reload {
        tab.load_revision += 1;
    }
    tab.observed_version = observed_version.clone();
    tab.loading = true;
    tab.failure = None;
    tab.content_renderer_id = Some(implementation.id.clone());
    match implementation.loading {
        DocumentLoadMode::TextPages => {
            tab.mode = Some(DocumentLoadMode::TextPages);
            DocumentLoadCommand::ReadTextPage {
                file: file.clone(),
                line,
                observed_version,
            }
        }
        DocumentLoadMode::BytesComplete => {
            tab.mode = Some(DocumentLoadMode::BytesComplete);
            DocumentLoadCommand::ReadAll {
                file: file.clone(),
                observed_version,
            }
        }
        DocumentLoadMode::Renderer => {
            tab.mode = Some(DocumentLoadMode::Renderer);
            DocumentLoadCommand::PrepareRenderer {
                renderer_id: implementation.id.clone(),
                revision: tab.load_revision,
                observed_version,
            }
        }
    }
}

/// Next-page policy for scrolling and source-line navigation. It refuses
/// duplicate loads during loading/failure/EOF and only advances from the
/// contiguous loaded prefix.
pub fn next_text_page(tab: &TextTabState) -> Option<usize> {
    if tab.mode != Some(DocumentLoadMode::TextPages)
        || tab.eof
        || tab.loading
        || tab.failure.is_some()
    {
        return None;
    }
    let pages = loaded_pages(&tab.pages);
    if pages.is_empty() {
        return Some(1);
    }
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

pub fn navigation_answer(
    tab: &TextTabState,
    line: Option<usize>,
    source_lines: bool,
    revision: u64,
) -> NavigationAnswer {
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

/// Execute one workspace-owned content command and settle it into tab state.
/// Cancellation is ordinary future cancellation: dropping this future drops the
/// backend read, and no store settlement can occur after cancellation.
pub async fn execute_document_load<B: DocumentFileBackend + ?Sized>(
    backend: &B,
    state: &mut crate::units::u164a::store::TextState,
    tab_id: &str,
    command: DocumentLoadCommand,
) -> Result<(), RemoteFailure> {
    match command {
        DocumentLoadCommand::ReadTextPage {
            file,
            line,
            observed_version,
        } => {
            match backend
                .read_text_page(&file, line, observed_version.as_deref())
                .await
            {
                Ok(page) => {
                    state.page(tab_id, page);
                    Ok(())
                }
                Err(failure) => {
                    state.failed(tab_id, failure.clone());
                    Err(failure)
                }
            }
        }
        DocumentLoadCommand::ReadAll {
            file,
            observed_version,
        } => match backend.read_all(&file, observed_version.as_deref()).await {
            Ok(bytes) => {
                state.complete(tab_id, bytes);
                Ok(())
            }
            Err(failure) => {
                state.failed(tab_id, failure.clone());
                Err(failure)
            }
        },
        // Renderer work belongs to the implementation's injected owner. The
        // owner writes rendered/renderer_failed with this same revision.
        DocumentLoadCommand::PrepareRenderer { .. } => Ok(()),
        DocumentLoadCommand::None => Ok(()),
    }
}

/// Office conversion detail reason to the renderer-owned locale key.
pub fn office_conversion_error_key(code: &str) -> &'static str {
    match code {
        "input-too-large" | "output-too-large" => "tooLarge",
        "invalid-document" | "unsupported-format" => "invalid",
        "timeout" => "timeout",
        "unavailable" => "unavailable",
        "busy" => "busy",
        "source-changed" => "changed",
        _ => "failed",
    }
}

/// Office conversion failures displayed without a Host detail reason.
pub fn office_failure_key(code: &str) -> &'static str {
    match code {
        "gateway/invocation-unavailable" | "gateway/service-unavailable" => "unavailable",
        "workspace-file/not-found" | "workspace-file/not-regular-file" => "invalid",
        _ => "failed",
    }
}

/// Narrow asynchronous backend consumed by integration. It deliberately does
/// not know GPUI or tab identity; cancellation is owned by the caller task.
pub trait DocumentFileBackend: Send + Sync {
    fn read_text_page<'a>(
        &'a self,
        file: &'a SessionFile,
        line: usize,
        observed_version: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<WorkspaceFileText, RemoteFailure>> + Send + 'a>,
    >;
    fn read_all<'a>(
        &'a self,
        file: &'a SessionFile,
        observed_version: Option<&'a str>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<DocumentFileBytes, RemoteFailure>> + Send + 'a>,
    >;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u164a::store::TextPage;
    use std::collections::BTreeMap;

    #[test]
    fn accumulated_text_joins_positive_pages_with_boundary_newline() {
        let mut tab = TextTabState::default();
        tab.mode = Some(DocumentLoadMode::TextPages);
        tab.pages = BTreeMap::from([
            (
                1,
                TextPage {
                    text: "a".into(),
                    lines: 1,
                },
            ),
            (
                2,
                TextPage {
                    text: "".into(),
                    lines: 1,
                },
            ),
            (
                3,
                TextPage {
                    text: "c".into(),
                    lines: 1,
                },
            ),
        ]);
        let DocumentContent::Text { text, .. } = text_content(&tab).unwrap() else {
            panic!("text")
        };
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

    struct FakeBackend;
    impl DocumentFileBackend for FakeBackend {
        fn read_text_page<'a>(
            &'a self,
            _file: &'a SessionFile,
            line: usize,
            _observed_version: Option<&'a str>,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<WorkspaceFileText, RemoteFailure>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                Ok(WorkspaceFileText {
                    offset: line as u32,
                    text: "line".into(),
                    lines: 1,
                    eof: true,
                    version: "v".into(),
                })
            })
        }
        fn read_all<'a>(
            &'a self,
            _file: &'a SessionFile,
            _observed_version: Option<&'a str>,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<DocumentFileBytes, RemoteFailure>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                Ok(DocumentFileBytes {
                    absolute_path: "/x".into(),
                    version: "v".into(),
                    data: vec![1],
                })
            })
        }
    }

    #[test]
    fn executing_content_commands_settles_state() {
        let file = SessionFile {
            session_id: "s".into(),
            path: "x".into(),
        };
        let mut state = crate::units::u164a::store::TextState::default();
        dsh_prelude::futures::executor::block_on(execute_document_load(
            &FakeBackend,
            &mut state,
            "t",
            DocumentLoadCommand::ReadTextPage {
                file: file.clone(),
                line: 1,
                observed_version: None,
            },
        ))
        .unwrap();
        assert!(state.by_tab["t"].eof);
        dsh_prelude::futures::executor::block_on(execute_document_load(
            &FakeBackend,
            &mut state,
            "t",
            DocumentLoadCommand::ReadAll {
                file,
                observed_version: None,
            },
        ))
        .unwrap();
        assert_eq!(state.by_tab["t"].complete.as_ref().unwrap().data, vec![1]);
    }

    #[test]
    fn office_conversion_reasons_map_to_locale_keys() {
        assert_eq!(office_conversion_error_key("input-too-large"), "tooLarge");
        assert_eq!(office_conversion_error_key("unsupported-format"), "invalid");
        assert_eq!(office_conversion_error_key("unknown"), "failed");
    }

    #[test]
    fn navigation_loads_until_requested_line_then_reveals() {
        let mut tab = TextTabState::default();
        tab.mode = Some(DocumentLoadMode::TextPages);
        assert_eq!(
            navigation_answer(&tab, Some(4), true, 1),
            NavigationAnswer::LoadMore
        );
        tab.pages.insert(
            1,
            TextPage {
                text: "a\nb\nc\nd".into(),
                lines: 4,
            },
        );
        assert_eq!(
            navigation_answer(&tab, Some(4), true, 1),
            NavigationAnswer::RevealLine(4)
        );
    }
}
