//! Checkpoint export/import review and tree deletion transfer state.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, ClickEvent, Render, Window, div, px};
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::checkpoint::{CHECKPOINT_BYTES, Checkpoint};
use crate::units::u053b::error::{TimelineError, TimelineResult};
use crate::units::u053b::records::{Annotation, TimelineView, Tree};
use crate::units::u053b::tasks::measure_all;
use crate::units::u057b::progress::format_progress;
use crate::units::u057c::copy;

#[derive(Debug, Clone, PartialEq)]
pub struct ExportedTreeFile {
    pub filename: String,
    pub content: String,
    pub mime: &'static str,
}

fn utf16_prefix(text: &str, limit: usize) -> String {
    let mut result = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if used + width > limit {
            break;
        }
        result.push(ch);
        used += width;
    }
    result
}

fn js_slice_utf16(text: &str, units: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(units).collect::<Vec<_>>())
}

/// Download payload for the acknowledged plan. The browser oracle writes no host file; native
/// integration hands this payload to the platform save dialog.
pub fn export_tree(
    tree: &Tree,
    annotations: &[Annotation],
    session_id: &str,
    now_ms: f64,
    client_version: Option<&str>,
) -> TimelineResult<ExportedTreeFile> {
    let checkpoint = Checkpoint::from_tree(tree, annotations, now_ms, session_id, client_version);
    let content = checkpoint.to_string()?;
    let mut sanitized = String::new();
    for ch in tree.title.chars() {
        if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch <= '\u{1f}' {
            sanitized.push('-');
        } else {
            sanitized.push(ch);
        }
    }
    let filename = format!("{}.timeline.json", js_slice_utf16(&sanitized, 80));
    Ok(ExportedTreeFile {
        filename,
        content,
        mime: "application/json",
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeTransferMode {
    Import,
    Remove,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectedCheckpoint {
    pub name: String,
    pub content: String,
    pub checkpoint: Checkpoint,
}

/// Modal state, including request identity regeneration when either checkbox changes.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeTransferState {
    pub mode: TreeTransferMode,
    pub file: Option<SelectedCheckpoint>,
    pub proceed: bool,
    pub copy: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub request_id: String,
    saving: bool,
    version: u64,
}

impl TreeTransferState {
    pub fn new(mode: TreeTransferMode) -> Self {
        Self {
            mode,
            file: None,
            proceed: false,
            copy: false,
            busy: false,
            error: None,
            request_id: uuid::Uuid::new_v4().to_string(),
            saving: false,
            version: 0,
        }
    }

    pub fn regenerate_request_id(&mut self) {
        self.request_id = uuid::Uuid::new_v4().to_string();
    }

    pub fn set_proceed(&mut self, value: bool) {
        self.proceed = value;
        self.regenerate_request_id();
    }

    pub fn set_copy(&mut self, value: bool) {
        self.copy = value;
        self.regenerate_request_id();
    }

    /// Read a selected JSON checkpoint. Oversize, malformed JSON, schema, and bound errors are
    /// retained in the modal; stale asynchronous versions are rejected by `read_version`.
    pub fn read_checkpoint(
        &mut self,
        name: impl Into<String>,
        content: String,
        size: usize,
        read_version: u64,
    ) -> TimelineResult<()> {
        self.version += 1;
        if read_version != self.version {
            return Ok(());
        }
        self.busy = true;
        self.file = None;
        self.error = None;
        let result = (|| {
            if size > CHECKPOINT_BYTES {
                return Err(TimelineError::new("Timeline checkpoint exceeds 2 MiB"));
            }
            Checkpoint::from_string(&content)
        })();
        match result {
            Ok(checkpoint) => {
                self.file = Some(SelectedCheckpoint {
                    name: name.into(),
                    content,
                    checkpoint,
                });
                self.regenerate_request_id();
            }
            Err(error) => {
                self.error = Some(utf16_prefix(&error.to_string(), 1000));
            }
        }
        self.busy = false;
        Ok(())
    }

    pub fn begin_submit(&mut self) -> bool {
        if self.saving {
            return false;
        }
        self.saving = true;
        self.busy = true;
        self.error = None;
        true
    }

    pub fn finish_submit(&mut self, result: Result<(), String>, language: &str) -> bool {
        self.saving = false;
        self.busy = false;
        match result {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(if error.is_empty() {
                    copy::translate(language, "treeTransferFailed", &[])
                } else {
                    utf16_prefix(&error, 1000)
                });
                false
            }
        }
    }

    pub fn import_progress(&self, segmented: bool) -> f64 {
        self.file
            .as_ref()
            .and_then(|file| {
                measure_all(&file.checkpoint.tasks, segmented)
                    .get(&None)
                    .map(|m| m.progress)
            })
            .unwrap_or(0.0)
    }
}

/// Warning decision after deletion: a committed removal without confirmed agent notification
/// warns unless this was only the draft import-removal path.
pub fn removal_warning(removed: bool, notified: bool, draft: bool) -> bool {
    removed && !notified && !draft
}

/// Warning decision after import when the user asked the agent to continue.
pub fn import_warning(continue_work: bool, notified: bool) -> bool {
    continue_work && !notified
}

/// Perform the modal submit operation against caller-owned RPC closures. State locking,
/// error clipping, modal close-on-success, and warning outcomes mirror the oracle.
pub async fn perform_tree_transfer<ImportFut, RemoveFut>(
    state: &mut TreeTransferState,
    tree: Option<&Tree>,
    language: &str,
    import: impl FnOnce(crate::units::u057b::actions::ImportRequest) -> ImportFut,
    remove: impl FnOnce(String) -> RemoveFut,
) -> Option<Result<TreeTransferOutcome, String>>
where
    ImportFut: std::future::Future<Output = Result<(String, bool, bool), String>>,
    RemoveFut: std::future::Future<Output = Result<(bool, bool, bool), String>>,
{
    if !state.begin_submit() {
        return None;
    }
    let outcome = match state.mode {
        TreeTransferMode::Remove => {
            let Some(tree) = tree else {
                state.finish_submit(Err(String::new()), language);
                return Some(Err(copy::translate(language, "treeTransferFailed", &[])));
            };
            match remove(tree.id.clone()).await {
                Ok((removed, notified, draft)) => Ok(TreeTransferOutcome::Removed {
                    warning: removal_warning(removed, notified, draft),
                }),
                Err(error) => Err(error),
            }
        }
        TreeTransferMode::Import => {
            let Some(file) = &state.file else {
                state.finish_submit(Err(String::new()), language);
                return Some(Err(copy::translate(language, "treeTransferFailed", &[])));
            };
            let request = crate::units::u057b::actions::ImportRequest {
                id: state.request_id.clone(),
                content: file.content.clone(),
                copy: state.copy,
                continue_work: state.proceed,
            };
            match import(request).await {
                Ok((tree, _reused, notified)) => Ok(TreeTransferOutcome::Imported {
                    tree,
                    warning: import_warning(state.proceed, notified),
                }),
                Err(error) => Err(error),
            }
        }
    };
    let success = outcome.is_ok();
    let close = state.finish_submit(outcome.clone().map(|_| ()), language);
    debug_assert_eq!(success, close);
    Some(outcome)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeTransferOutcome {
    Imported { tree: String, warning: bool },
    Removed { warning: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeTransferEvent {
    ChooseFile,
    Cancel,
    Export,
    Submit,
    Close,
}

/// Native checkpoint review/deletion modal content. File picking and RPC submission are events
/// for the host shell; validation and modal state transitions stay in this unit.
pub struct TreeTransferView {
    pub state: TreeTransferState,
    pub tree: Option<Tree>,
    pub running: bool,
    pub decimals: u32,
    pub segmented: bool,
    pub language: String,
    pub events: Vec<TreeTransferEvent>,
}

impl TreeTransferView {
    pub fn new(mode: TreeTransferMode, tree: Option<Tree>, language: impl Into<String>) -> Self {
        Self {
            state: TreeTransferState::new(mode),
            tree,
            running: false,
            decimals: 2,
            segmented: true,
            language: language.into(),
            events: vec![],
        }
    }

    pub fn take_events(&mut self) -> Vec<TreeTransferEvent> {
        std::mem::take(&mut self.events)
    }
}

impl Render for TreeTransferView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let language = self.language.clone();
        let remove = self.state.mode == TreeTransferMode::Remove && self.tree.is_some();
        let title_key = if remove { "deleteTree" } else { "importTree" };
        let description = if remove {
            copy::translate(
                &language,
                "deleteTreeHint",
                &[(
                    "title",
                    self.tree
                        .as_ref()
                        .map(|tree| tree.title.as_str())
                        .unwrap_or(""),
                )],
            )
        } else {
            copy::translate(&language, "checkpointHint", &[])
        };
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .rounded(px(10.0))
            .bg(theme.palette.specific_menu)
            .border_1()
            .border_color(theme.palette.alias_border_l1)
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(copy::translate(&language, title_key, &[])),
            )
            .child(
                div()
                    .text_color(theme.palette.alias_label_secondary)
                    .child(description),
            );
        if self.state.mode == TreeTransferMode::Import {
            let mut options = div().flex().flex_col().gap(px(12.0)).child(
                div()
                    .id("timeline-choose-checkpoint")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme.palette.alias_border_l1)
                    .cursor_pointer()
                    .child(copy::translate(&language, "chooseCheckpoint", &[]))
                    .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                        if !this.state.busy {
                            this.events.push(TreeTransferEvent::ChooseFile);
                        }
                        cx.notify();
                    })),
            );
            if let Some(file) = &self.state.file {
                let count = file.checkpoint.tasks.len().to_string();
                let progress = format!(
                    "{}%",
                    format_progress(self.state.import_progress(self.segmented), self.decimals)
                );
                options = options.child(
                    div()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(file.checkpoint.to_json().title),
                        )
                        .child(
                            div()
                                .text_color(theme.palette.alias_label_secondary)
                                .child(file.name.clone()),
                        )
                        .child(format!(
                            "{} · {}",
                            copy::translate(&language, "taskCount", &[("count", &count)]),
                            progress
                        )),
                );
            }
            for (id, checked, key) in [
                (
                    "timeline-continue-checkpoint",
                    self.state.proceed,
                    "continueCheckpoint",
                ),
                (
                    "timeline-copy-checkpoint",
                    self.state.copy,
                    "copyCheckpoint",
                ),
            ] {
                options = options.child(
                    div()
                        .id(id)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .child(if checked { "☑" } else { "☐" })
                        .child(copy::translate(&language, key, &[]))
                        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                            if !this.state.busy {
                                if key == "continueCheckpoint" {
                                    this.state.set_proceed(!this.state.proceed);
                                } else {
                                    this.state.set_copy(!this.state.copy);
                                }
                            }
                            cx.notify();
                        })),
                );
            }
            root = root.child(options);
        }
        if self.running {
            root = root.child(
                div()
                    .text_color(theme.palette.alias_label_secondary)
                    .child(copy::translate(&language, "treeIdleRequired", &[])),
            );
        }
        if let Some(error) = &self.state.error {
            root = root.child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme.palette.alias_state_error_primary)
                    .text_color(theme.palette.alias_state_error_primary)
                    .child(error.clone()),
            );
        }
        let submit_enabled = !self.state.busy
            && !self.running
            && (remove
                || (self.state.mode == TreeTransferMode::Import && self.state.file.is_some()));
        root.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .when(remove, |this| {
                    this.child(
                        div()
                            .id("timeline-transfer-export")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .child(copy::translate(&language, "exportTree", &[]))
                            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                                if !this.state.busy {
                                    this.events.push(TreeTransferEvent::Export);
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .id("timeline-transfer-cancel")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .child(copy::translate(&language, "cancel", &[]))
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            if !this.state.busy {
                                this.events.push(TreeTransferEvent::Cancel);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("timeline-transfer-submit")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .bg(if remove {
                            theme.palette.alias_state_error_primary
                        } else {
                            theme.palette.alias_label_primary
                        })
                        .text_color(theme.palette.alias_bg_base)
                        .when(submit_enabled, |this| this.cursor_pointer())
                        .when(!submit_enabled, |this| this.opacity(0.5))
                        .child(copy::translate(
                            &language,
                            if self.state.busy {
                                "saving"
                            } else if remove {
                                "deleteTree"
                            } else {
                                "importTree"
                            },
                            &[],
                        ))
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            let remove =
                                this.state.mode == TreeTransferMode::Remove && this.tree.is_some();
                            let enabled = !this.state.busy
                                && !this.running
                                && (remove
                                    || (this.state.mode == TreeTransferMode::Import
                                        && this.state.file.is_some()));
                            if enabled && this.state.begin_submit() {
                                this.events.push(TreeTransferEvent::Submit);
                            }
                            cx.notify();
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::records::Tree;

    #[test]
    fn filename_sanitizes_and_uses_eighty_utf16_units() {
        assert_eq!(js_slice_utf16("ab😀cd", 4), "ab😀");
        let tree = Tree {
            id: "tree".into(),
            title: "a/b\\c:d*e?f\"g<h>i|".into(),
            description: String::new(),
            tasks: vec![],
            created_at: 0.0,
            last_task_update: None,
        };
        let exported = export_tree(&tree, &[], "session", 0.0, None).unwrap();
        assert!(
            exported
                .filename
                .starts_with("a-b-c-d-e-f-g-h-i-.timeline.json")
        );
    }
}
