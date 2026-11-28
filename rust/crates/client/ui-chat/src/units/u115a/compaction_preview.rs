//! Compaction marker state, summary preview loading, and native row rendering.
//!
//! This is the canonical `u115a` implementation; `u116b` keeps only
//! compatibility exports for pre-consolidation import paths.

use dsh_ui_prelude::gpui::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::{async_trait, tokio};
use dsh_ui_prelude::gpui::{AnyElement, App, ElementId, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::format::format_tokens;
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::CompactionSummaryNode;
use crate::units::u116b::controls::{RowCallback, action_control, with_tooltip};

/// Extract text only from a valid `compaction/summary` event payload.
///
/// The payload is untrusted wire JSON: any unrelated event, malformed summary
/// array, malformed block, malformed text block, or empty joined Markdown is
/// absent rather than partially interpreted.
pub fn compaction_summary_text(event_type: &str, data: &Value) -> Option<String> {
    if event_type != "compaction/summary" {
        return None;
    }
    let blocks = data.get("summary")?.as_array()?;
    let mut text = String::new();
    for block in blocks {
        let object = block.as_object()?;
        if !object.contains_key("type") {
            return None;
        }
        if object.get("type")?.as_str()? != "text" {
            continue;
        }
        text.push_str(object.get("text")?.as_str()?);
    }
    (!text.trim().is_empty()).then_some(text)
}

/// Marker summary shown inline in the row.
pub fn compaction_inline_summary(
    node: &CompactionSummaryNode,
    fallback_summary: Option<&str>,
    locale: Locale,
) -> String {
    match (node.shadowed_item_count, node.shadowed_token_count) {
        (Some(items), Some(tokens)) => t_with(
            locale,
            "message.compaction.completed",
            &[
                ("items", items.to_string()),
                ("tokens", format_tokens(tokens, locale)),
            ],
        ),
        _ => fallback_summary
            .map(str::to_owned)
            .unwrap_or_else(|| t(locale, "message.compaction.landed")),
    }
}

/// Row-local async interaction state. Identity changes (marker seq, summary
/// seq, or opener generation) reset it and retire the in-flight request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactionInteractionState {
    pub identity: String,
    pub opening: bool,
    pub failure: Option<String>,
    request_epoch: u64,
}

impl CompactionInteractionState {
    pub fn new(identity: impl Into<String>) -> Self {
        Self {
            identity: identity.into(),
            opening: false,
            failure: None,
            request_epoch: 0,
        }
    }

    /// Reset after any identity change. Returns the retired request epoch that
    /// the integration must cancel and whose late settlement must be ignored.
    pub fn reset_identity(&mut self, identity: impl Into<String>) -> Option<u64> {
        let identity = identity.into();
        if identity == self.identity {
            return None;
        }
        self.identity = identity;
        let retired = self.opening.then_some(self.request_epoch);
        self.opening = false;
        self.failure = None;
        retired
    }

    /// Begin one open request. A second click while busy is ignored before it
    /// reaches the backend, exactly like the ref-guarded React row.
    pub fn begin(&mut self, available: bool) -> Option<u64> {
        if !available || self.opening {
            return None;
        }
        self.request_epoch = self.request_epoch.wrapping_add(1).max(1);
        self.opening = true;
        self.failure = None;
        Some(self.request_epoch)
    }

    /// Settle the current request; retired epochs cannot write success or failure.
    pub fn finish(&mut self, epoch: u64, failure: Option<String>) -> bool {
        if !self.opening || epoch != self.request_epoch {
            return false;
        }
        self.opening = false;
        self.failure = failure;
        true
    }

    /// Cancel the current request on unmount; its late result is ignored.
    pub fn cancel(&mut self) -> Option<u64> {
        let retired = self.opening.then_some(self.request_epoch);
        self.opening = false;
        retired
    }
}

/// Cooperative cancellation shared with a summary-read future.
#[derive(Clone, Debug)]
pub struct CompactionCancellation {
    cancelled: Arc<AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

impl Default for CompactionCancellation {
    fn default() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl CompactionCancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn wait(&self) {
        if self.cancelled() {
            return;
        }
        self.notify.notified().await;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentSessionAddress {
    pub parent_session_id: String,
    pub child_session_id: String,
    pub mode: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompactionSessionAddress {
    Session { session_id: String },
    Subagent(SubagentSessionAddress),
}

/// One wire-history record needed by the checkpoint preview reader.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactionEventRecord {
    pub seq: u64,
    pub event_type: String,
    pub data: Value,
}

/// Failure reading the event page. Details are intentionally not surfaced:
/// both transport failure and a non-ok remote result produce the same
/// localized read failure in the TypeScript row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactionEventsFailure(pub String);

/// Narrow host seam used by `compaction-preview.ts`.
#[async_trait]
pub trait CompactionPreviewBackend: Send + Sync {
    /// Resolve a session to its subagent address when the viewed row belongs
    /// to a subagent transcript.
    fn subagent_address(&self, session_id: &str) -> Option<SubagentSessionAddress>;

    /// Read the events through `summary_seq` with the source's one-message page bound.
    async fn events_through(
        &self,
        address: &CompactionSessionAddress,
        summary_seq: u64,
    ) -> Result<Vec<CompactionEventRecord>, CompactionEventsFailure>;

    /// Open the extracted Markdown in the right sidebar's compaction-summary
    /// document preview under the exact stable key.
    fn open_summary_markdown(&self, key: String, markdown: String);
}

fn address_identity(address: &CompactionSessionAddress) -> Vec<Value> {
    match address {
        CompactionSessionAddress::Session { session_id } => {
            vec![Value::String(session_id.clone())]
        }
        CompactionSessionAddress::Subagent(child) => vec![
            Value::String(child.parent_session_id.clone()),
            Value::String(child.child_session_id.clone()),
            Value::String(child.mode.clone()),
        ],
    }
}

/// Stable sidebar key: identity values followed by the checkpoint summary seq,
/// compact-serialized exactly like `JSON.stringify`.
pub fn compaction_preview_key(address: &CompactionSessionAddress, summary_seq: u64) -> String {
    let mut identity = address_identity(address);
    identity.push(Value::from(summary_seq));
    serde_json::to_string(&Value::Array(identity)).unwrap_or_else(|_| "[]".to_owned())
}

/// Load one checkpoint summary, open its Markdown preview, and return a
/// user-visible failure string when the read or extraction failed. Cancellation
/// is deliberately success-neutral: a cancelled row has no read failure to show.
pub async fn open_compaction_summary(
    backend: &dyn CompactionPreviewBackend,
    session_id: &str,
    summary_seq: u64,
    cancellation: CompactionCancellation,
    locale: Locale,
) -> Option<String> {
    if cancellation.cancelled() {
        return None;
    }
    let address = match backend.subagent_address(session_id) {
        Some(child) => CompactionSessionAddress::Subagent(child),
        None => CompactionSessionAddress::Session {
            session_id: session_id.to_owned(),
        },
    };
    let read = backend.events_through(&address, summary_seq);
    tokio::pin!(read);
    let result = tokio::select! {
        biased;
        _ = cancellation.wait() => return None,
        result = &mut read => result,
    };
    if cancellation.cancelled() {
        return None;
    }
    let Ok(records) = result else {
        return Some(t(locale, "message.compaction.readFailed"));
    };
    let Some(record) = records.iter().find(|record| record.seq == summary_seq) else {
        return Some(t(locale, "message.compaction.notFound"));
    };
    let Some(markdown) = compaction_summary_text(&record.event_type, &record.data) else {
        return Some(t(locale, "message.compaction.notFound"));
    };
    backend.open_summary_markdown(compaction_preview_key(&address, summary_seq), markdown);
    None
}

/// Availability handle mirroring the document-preview injection lifecycle.
#[derive(Debug, Default)]
pub struct CompactionPreviewAvailability {
    available: AtomicBool,
    generation: AtomicU64,
}

impl CompactionPreviewAvailability {
    pub fn activate(&self) {
        self.available.store(true, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn deactivate(&self) {
        self.available.store(false, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

/// Render the checkpoint marker. The leading context icon yields to the open
/// chevron on hover/focus in the web CSS; GPUI's current retained-style tree
/// cannot cross-style a child on parent hover, so the native row keeps the
/// stable context glyph while preserving the same hit target, labels, state,
/// spacing, and action.
pub fn render_compaction_item(
    node: &CompactionSummaryNode,
    title: Option<&str>,
    fallback_summary: Option<&str>,
    available: bool,
    interaction: &CompactionInteractionState,
    open_action: RowCallback,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let actionable = available && node.summary_event_seq.is_some() && !interaction.opening;
    let summary = compaction_inline_summary(node, fallback_summary, locale);
    let action = t(locale, "message.compaction.open");
    let title_text = title
        .map(str::to_owned)
        .unwrap_or_else(|| t(locale, "message.compaction"));
    let mut button = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .h(px(24.0))
        .min_w_0()
        .rounded(px(6.0))
        .text_size(px(13.0))
        .line_height(px(24.0))
        .text_color(if actionable {
            palette.alias_label_tertiary
        } else {
            palette.alias_label_caption
        })
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(16.0))
                .mr(px(6.0))
                .child(icon("api-outline").size(14.0)),
        )
        .child(div().flex_none().child(title_text))
        .child(
            div()
                .flex_none()
                .size(px(2.0))
                .mx(px(8.0))
                .rounded(px(1.0))
                .bg(palette.alias_label_caption),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(summary),
        );
    if actionable {
        button = button.hover(move |style| {
            style
                .bg(palette.alias_interactive_bg_hover)
                .text_color(palette.alias_label_secondary)
        });
    }
    let control = action_control(
        ElementId::Name(format!("compaction-marker-{}", node.seq).into()),
        button,
        if actionable {
            open_action
        } else {
            std::rc::Rc::new(|_, _| {})
        },
        cx,
    );
    let control = with_tooltip(control, action);
    let mut row = div().flex().flex_col().py(px(2.0)).child(control);
    if let Some(failure) = &interaction.failure {
        row = row.child(
            div()
                .pt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(palette.alias_label_primary)
                .child(failure.clone()),
        );
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_extraction_accepts_text_blocks_and_rejects_malformed_payloads() {
        let data = serde_json::json!({
            "summary": [
                {"type":"text","text":"one"},
                {"type":"image","x":1},
                {"type":"text","text":"two"}
            ]
        });
        assert_eq!(
            compaction_summary_text("compaction/summary", &data).as_deref(),
            Some("onetwo")
        );
        assert_eq!(compaction_summary_text("other", &data), None);
        assert_eq!(
            compaction_summary_text(
                "compaction/summary",
                &serde_json::json!({"summary":[{"type":"text","text":"  "}]})
            ),
            None
        );
        assert_eq!(
            compaction_summary_text(
                "compaction/summary",
                &serde_json::json!({"summary":[{"type":"text"}]})
            ),
            None
        );
        assert_eq!(
            compaction_summary_text(
                "compaction/summary",
                &serde_json::json!({"summary":[{"type":"image"}]})
            ),
            None
        );
    }

    #[test]
    fn interaction_allows_one_request_and_ignores_retired_settlement() {
        let mut state = CompactionInteractionState::new("5:4:1");
        assert_eq!(state.begin(true), Some(1));
        assert_eq!(state.begin(true), None);
        assert!(state.finish(1, Some("failed".into())));
        assert_eq!(state.failure.as_deref(), Some("failed"));
        assert_eq!(state.begin(true), Some(2));
        assert_eq!(state.reset_identity("9:8:1"), Some(2));
        assert!(!state.finish(2, Some("late".into())));
        assert_eq!(state.failure, None);
    }

    #[test]
    fn preview_key_is_compact_identity_json() {
        let address = CompactionSessionAddress::Session {
            session_id: "s1".into(),
        };
        assert_eq!(compaction_preview_key(&address, 42), "[\"s1\",42]");
        let child = CompactionSessionAddress::Subagent(SubagentSessionAddress {
            parent_session_id: "p".into(),
            child_session_id: "c".into(),
            mode: "task".into(),
        });
        assert_eq!(
            compaction_preview_key(&child, 4),
            "[\"p\",\"c\",\"task\",4]"
        );
    }
}
