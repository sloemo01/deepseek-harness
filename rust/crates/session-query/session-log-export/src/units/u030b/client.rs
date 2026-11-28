//! Native client-equivalent copy/export controller state.
use crate::units::u030b::markdown::format_session_markdown;
use async_trait::async_trait;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExportLocale {
    En,
    ZhCn,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportDialogCopy {
    pub title: &'static str,
    pub include_subagents: &'static str,
    pub export: &'static str,
    pub cancel: &'static str,
    pub copy: &'static str,
    pub copied: &'static str,
    pub failed: &'static str,
    pub close: &'static str,
}
pub fn dialog_copy(locale: ExportLocale) -> ExportDialogCopy {
    if locale == ExportLocale::En {
        ExportDialogCopy {
            title: "Export session log",
            include_subagents: "Include subagent logs",
            export: "Download",
            cancel: "Cancel",
            copy: "Copy Markdown",
            copied: "Copied session log",
            failed: "Copy failed",
            close: "Close",
        }
    } else {
        ExportDialogCopy {
            title: "",
            include_subagents: "",
            export: "",
            cancel: "",
            copy: " Markdown",
            copied: "",
            failed: "",
            close: "",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyState {
    Idle,
    Working,
    Copied,
    Failed(String),
}
#[async_trait]
pub trait Clipboard: Send + Sync {
    async fn write_text(&self, text: String) -> Result<(), String>;
}
#[derive(Default)]
pub struct MemoryClipboard(pub std::sync::Mutex<Option<String>>);
#[async_trait]
impl Clipboard for MemoryClipboard {
    async fn write_text(&self, text: String) -> Result<(), String> {
        *self.0.lock().expect("clipboard poisoned") = Some(text);
        Ok(())
    }
}
pub struct SessionLogExportController {
    clipboard: Arc<dyn Clipboard>,
    pub include_descendants: bool,
    pub copy_state: CopyState,
    last_events: Option<Vec<serde_json::Value>>,
    last_source_path: Option<String>,
}
impl SessionLogExportController {
    pub fn new(clipboard: Arc<dyn Clipboard>) -> Self {
        Self {
            clipboard,
            include_descendants: false,
            copy_state: CopyState::Idle,
            last_events: None,
            last_source_path: None,
        }
    }
    pub fn open(&mut self, events: Vec<serde_json::Value>, source_path: Option<String>) {
        self.last_events = Some(events);
        self.last_source_path = source_path;
        self.copy_state = CopyState::Idle;
    }
    pub fn close(&mut self) {
        self.copy_state = CopyState::Idle;
    }
    pub fn toggle_include_descendants(&mut self) {
        self.include_descendants = !self.include_descendants;
    }
    pub async fn copy_markdown(&mut self) -> Result<(), String> {
        if self.copy_state == CopyState::Working {
            return Ok(());
        }
        let events = self
            .last_events
            .clone()
            .ok_or_else(|| "no session log is open".to_owned())?;
        self.copy_state = CopyState::Working;
        let markdown = format_session_markdown(&events, self.last_source_path.as_deref());
        match self.clipboard.write_text(markdown).await {
            Ok(()) => {
                self.copy_state = CopyState::Copied;
                Ok(())
            }
            Err(error) => {
                self.copy_state = CopyState::Failed(error.clone());
                Err(error)
            }
        }
    }
}
