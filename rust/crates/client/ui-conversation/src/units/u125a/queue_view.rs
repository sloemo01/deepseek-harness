//! Native GPUI adapter for the queue dock.
//!
//! The adapter owns only presentation. Queue projection, filtering, edit state,
//! and action serialization live in [`super::queue_model`]. Two cross-lane
//! seats remain intentionally narrow: the user-text factory renderer and the
//! inline editor renderer. They are function-value seats (not service leaks),
//! matching the browser slot/factory boundary.

use std::collections::BTreeMap;
use std::rc::Rc;

use dsh_attachment_attachment::units::u009a::FileAttachmentRef;
use dsh_client_ui_primitives::units::u129a::FileTypeIcon;
use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{
        AnyElement, Context, IntoElement, Render, SharedString, Window, div, img, prelude::*, px,
    },
    icon,
    metrics::radius,
};

use super::queue_model::{
    PendingAttachment, PendingSubmission, QueueAction, QueueAttachment, QueueDockState,
    QueuedMessage, authoritative_queue, file_size_text, pending_queue, queue_attachments, text_of,
};
use crate::units::u117a::l10n;

/// Preview renderer supplied by the `conversation.user.text` factory owner.
pub type QueueUserTextRenderer = Rc<dyn Fn(String) -> AnyElement>;
/// Inline editor renderer supplied by the ui-primitives inline-editor lane.
pub type QueueInlineEditorRenderer = Rc<dyn Fn(String, String) -> AnyElement>;
/// Session-scoped action executor. The controller lane serializes this through
/// `QueueOperations`; the view only emits the gesture and never assumes success.
pub type QueueActionHandler = Rc<dyn Fn(String, QueueAction)>;

struct QueueTooltip(SharedString);

impl Render for QueueTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded_md()
            .max_w(px(360.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

/// Live inputs and adapters for one queue dock occurrence.
pub struct QueueDockPresentation {
    pub inbox_rows: Vec<QueuedMessage>,
    pub pending_submissions: Vec<PendingSubmission>,
    pub running: bool,
    pub queue_mutable: bool,
    /// Durable image attachment id → already session-scoped image URL. Missing
    /// entries intentionally render the empty placeholder while the loader runs
    /// or after a read failure, exactly like the React effect.
    pub thumbnails: BTreeMap<String, String>,
    pub language: String,
    pub on_action: Option<QueueActionHandler>,
    pub render_user_text: Option<QueueUserTextRenderer>,
    pub render_inline_editor: Option<QueueInlineEditorRenderer>,
}

impl QueueDockPresentation {
    pub fn empty(language: impl Into<String>) -> Self {
        Self {
            inbox_rows: Vec::new(),
            pending_submissions: Vec::new(),
            running: false,
            queue_mutable: true,
            thumbnails: BTreeMap::new(),
            language: language.into(),
            on_action: None,
            render_user_text: None,
            render_inline_editor: None,
        }
    }
}

/// Native queue dock view. An empty queue renders an empty element.
pub struct QueueDockView {
    presentation: QueueDockPresentation,
    pub state: QueueDockState,
}

impl QueueDockView {
    pub fn new(presentation: QueueDockPresentation) -> Self {
        Self {
            presentation,
            state: QueueDockState::new(),
        }
    }

    pub fn update_presentation(
        &mut self,
        presentation: QueueDockPresentation,
        cx: &mut Context<Self>,
    ) {
        self.presentation = presentation;
        let queue = authoritative_queue(
            &self.presentation.inbox_rows,
            &self.presentation.pending_submissions,
        );
        let pending = pending_queue(&queue, &self.presentation.pending_submissions);
        let count = queue.len() + pending.len();
        self.state
            .reconcile(count, self.presentation.queue_mutable, |id| {
                queue.iter().any(|row| row.id == id)
            });
        cx.notify();
    }

    fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        l10n::t(&self.presentation.language, key, args)
    }

    fn queue_and_pending(&self) -> (Vec<QueuedMessage>, Vec<PendingSubmission>) {
        let queue = authoritative_queue(
            &self.presentation.inbox_rows,
            &self.presentation.pending_submissions,
        );
        let pending = pending_queue(&queue, &self.presentation.pending_submissions);
        (queue, pending)
    }

    fn preview(&self, text: String) -> AnyElement {
        if let Some(render) = &self.presentation.render_user_text {
            render(text)
        } else {
            // Integration fallback used before the user-text factory lane is wired:
            // the exact complete string, compressed by the model facts upstream.
            div().child(text).into_any_element()
        }
    }

    fn file_pill(
        &self,
        attachment: &FileAttachmentRef,
        label: String,
        element_id: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        div()
            .id(element_id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .min_w(px(74.0))
            .max_w(px(180.0))
            .h(px(24.0))
            .px(px(6.0))
            .overflow_hidden()
            .border(px(0.5))
            .border_color(p.alias_border_l1)
            .rounded(px(radius::SM))
            .bg(p.alias_bg_base)
            .child(
                div().flex_none().w(px(16.0)).h(px(16.0)).child(
                    FileTypeIcon::path(attachment.name.clone())
                        .size(16.0)
                        .render(cx),
                ),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_primary_dimmed)
                    .child(attachment.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .whitespace_nowrap()
                    .text_color(p.alias_label_tertiary)
                    .child(file_size_text(attachment.bytes)),
            )
            .tooltip(move |_, cx| cx.new(|_| QueueTooltip(label.clone().into())).into())
            .into_any_element()
    }

    fn durable_row(
        &mut self,
        row: QueuedMessage,
        row_count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let attachments = queue_attachments(&row.content);
        let text = text_of(&row.content);
        let editing = self
            .state
            .editing
            .as_ref()
            .is_some_and(|edit| edit.id == row.id);
        let busy = self.state.busy.is_some();
        let mutable = self.presentation.queue_mutable;
        let language_text = text.clone();
        let mut content = div().flex_1().min_w_0().flex().items_center().gap(px(10.0));
        if editing {
            let edit = self.state.editing.clone().expect("checked above");
            content = content.child(
                self.presentation
                    .render_inline_editor
                    .as_ref()
                    .map(|render| render(edit.text.clone(), self.t("queue.edit", &[])))
                    .unwrap_or_else(|| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_primary)
                            .child(edit.text)
                            .into_any_element()
                    }),
            );
        } else {
            if !attachments.is_empty() {
                let mut group = div()
                    .flex()
                    .flex_none()
                    .gap(px(4.0))
                    .max_w(px(320.0))
                    .overflow_hidden();
                for (attachment_index, item) in attachments.into_iter().enumerate() {
                    group = group.child(match item {
                        QueueAttachment::Image(image) => {
                            let key = image.attachment_id.as_str().to_owned();
                            let base = div()
                                .w(px(24.0))
                                .h(px(24.0))
                                .flex_none()
                                .border(px(0.5))
                                .border_color(p.alias_border_l1)
                                .rounded(px(radius::XS))
                                .bg(p.alias_bg_base)
                                .overflow_hidden();
                            match self.presentation.thumbnails.get(&key) {
                                Some(url) => base
                                    .child(img(SharedString::from(url.clone())).size(px(24.0)))
                                    .into_any_element(),
                                None => base.into_any_element(),
                            }
                        }
                        QueueAttachment::File(file) => self.file_pill(
                            &file,
                            self.t("queue.file", &[("name", &file.name)]),
                            SharedString::from(format!(
                                "queue-file-{}-{}",
                                row.id, attachment_index
                            )),
                            cx,
                        ),
                    });
                }
                content = content.child(group);
            }
            let preview_text = language_text.unwrap_or_else(|| {
                row.content
                    .iter()
                    .filter_map(|block| {
                        block
                            .get("text")
                            .and_then(dsh_prelude::serde_json::Value::as_str)
                    })
                    .collect::<Vec<_>>()
                    .join("")
            });
            content = content.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_primary_dimmed)
                    .child(self.preview(preview_text)),
            );
        }

        let mut actions = div().flex().flex_none().items_center().gap(px(8.0));
        if mutable {
            if editing {
                let save_disabled = busy
                    || self
                        .state
                        .editing
                        .as_ref()
                        .is_none_or(|edit| edit.text.trim().is_empty());
                let save_id = format!("queue-save-{}", row.id);
                let action = self.presentation.on_action.clone();
                let item = row.id.clone();
                let save = div()
                    .id(SharedString::from(save_id))
                    .flex_none()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .text_color(p.alias_label_tertiary)
                    .when(save_disabled, |el| el.opacity(0.45).cursor_default())
                    .when(!save_disabled, |el| {
                        el.cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(editing) = this.state.editing.clone() {
                                    if let Some(action) = &action {
                                        action(item.clone(), QueueAction::Edit {
                                            content: vec![dsh_prelude::serde_json::json!({"type":"text","text":editing.text})],
                                        });
                                    }
                                }
                                cx.notify();
                            }))
                    })
                    .child(icon("check-outline").size(14.0));
                actions = actions.child(save);
                let cancel = div()
                    .id(SharedString::from(format!("queue-cancel-{}", row.id)))
                    .flex_none()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .text_color(p.alias_label_tertiary)
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.cancel_edit();
                        cx.notify();
                    }))
                    .child(icon("close-outline").size(14.0));
                actions = actions.child(cancel);
            } else {
                let edit_disabled = busy || text.is_none();
                let edit_text = text.clone().unwrap_or_default();
                let item = row.id.clone();
                let edit = div()
                    .id(SharedString::from(format!("queue-edit-{}", row.id)))
                    .flex_none()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .text_color(p.alias_label_tertiary)
                    .when(edit_disabled, |el| el.opacity(0.45).cursor_default())
                    .when(!edit_disabled, |el| {
                        el.cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.begin_edit(item.clone(), edit_text.clone());
                                cx.notify();
                            }))
                    })
                    .child(icon("edit-outline").size(14.0));
                actions = actions.child(edit);

                let action = self.presentation.on_action.clone();
                let item = row.id.clone();
                let remove = div()
                    .id(SharedString::from(format!("queue-remove-{}", row.id)))
                    .flex_none()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .text_color(p.alias_label_tertiary)
                    .when(busy, |el| el.opacity(0.45).cursor_default())
                    .when(!busy, |el| {
                        el.cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(action) = &action {
                                    action(item.clone(), QueueAction::Remove);
                                }
                                this.state.busy = Some(item.clone());
                                cx.notify();
                            }))
                    })
                    .child(icon("trash-outline").size(14.0));
                actions = actions.child(remove);

                let steer_disabled = busy || !self.presentation.running;
                let action = self.presentation.on_action.clone();
                let item = row.id.clone();
                let steer = div()
                    .id(SharedString::from(format!("queue-steer-{}", row.id)))
                    .flex_none()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .text_color(p.alias_label_tertiary)
                    .when(steer_disabled, |el| el.opacity(0.45).cursor_default())
                    .when(!steer_disabled, |el| {
                        el.cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(action) = &action {
                                    action(item.clone(), QueueAction::Steer);
                                }
                                this.state.busy = Some(item.clone());
                                cx.notify();
                            }))
                    })
                    .child(icon("send-outline").size(14.0));
                actions = actions.child(steer);
            }
        }

        let mut line = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .min_h(px(36.0))
            .py(px(4.0))
            .pl(px(12.0))
            .pr(px(5.0))
            .rounded(px(radius::MD));
        if row_count == 1 {
            line = line.child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .child(icon("queue-outline").size(16.0)),
            );
        }
        line.child(content).child(actions).into_any_element()
    }

    fn pending_row(
        &mut self,
        submission: PendingSubmission,
        row_count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let submission_id = submission.request_id.clone();
        let mut content = div().flex_1().min_w_0().flex().items_center().gap(px(10.0));
        if !submission.attachments.is_empty() {
            let mut group = div().flex().gap(px(4.0)).max_w(px(320.0)).overflow_hidden();
            for (attachment_index, attachment) in submission.attachments.into_iter().enumerate() {
                group = group.child(match attachment {
                    PendingAttachment::Image { value } => div()
                        .w(px(24.0))
                        .h(px(24.0))
                        .border(px(0.5))
                        .border_color(p.alias_border_l1)
                        .rounded(px(radius::XS))
                        .bg(p.alias_bg_base)
                        .overflow_hidden()
                        .child(img(SharedString::from(value.preview_url)).size(px(24.0)))
                        .into_any_element(),
                    PendingAttachment::File { value } => self.file_pill(
                        &value,
                        self.t("queue.file", &[("name", &value.name)]),
                        SharedString::from(format!(
                            "queue-pending-file-{}-{}",
                            submission_id, attachment_index
                        )),
                        cx,
                    ),
                });
            }
            content = content.child(group);
        }
        content = content.child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .text_color(p.alias_label_primary_dimmed)
                .child(self.preview(submission.text)),
        );
        let mut line = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .min_h(px(36.0))
            .py(px(4.0))
            .pl(px(12.0))
            .pr(px(5.0))
            .rounded(px(radius::MD));
        if row_count == 1 {
            line = line.child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .child(icon("queue-outline").size(16.0)),
            );
        }
        line.child(content)
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.0))
                    .whitespace_nowrap()
                    .text_color(p.alias_label_tertiary)
                    .child(self.t("queue.sending", &[])),
            )
            .into_any_element()
    }
}

impl Render for QueueDockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (queue, pending) = self.queue_and_pending();
        let row_count = queue.len() + pending.len();
        if row_count == 0 {
            return div().into_any_element();
        }
        self.state
            .reconcile(row_count, self.presentation.queue_mutable, |id| {
                queue.iter().any(|row| row.id == id)
            });
        let expanded = self.state.expanded(self.presentation.queue_mutable);
        let list_visible = self
            .state
            .list_visible(row_count, self.presentation.queue_mutable);
        let interaction_active = self
            .state
            .interaction_active(self.presentation.queue_mutable);
        let p = cx.theme().palette;

        let mut panel = div()
            .relative()
            .w_full()
            .py(px(2.0))
            .rounded_tl(px(radius::LG))
            .rounded_tr(px(radius::LG))
            .bg(p.alias_bg_layer_2)
            .border(px(0.5))
            .border_color(p.alias_border_l1)
            .border_b(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_col();

        if row_count > 1 {
            let chevron = if expanded {
                "chevron-down-outline"
            } else {
                "chevron-up-outline"
            };
            let count_text = self.t("queue.count", &[("n", &row_count.to_string())]);
            let mut header = div()
                .id("queue-dock-header")
                .flex()
                .items_center()
                .gap(px(10.0))
                .w_full()
                .h(px(36.0))
                .py(px(4.0))
                .px(px(12.0))
                .text_color(p.alias_label_primary)
                .rounded(px(radius::MD))
                .when(interaction_active, |el| el.cursor_default())
                .when(!interaction_active, |el| {
                    el.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        this.state.toggle_collapsed();
                        cx.notify();
                    }))
                })
                .child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_tertiary)
                        .child(icon("queue-outline").size(16.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .line_height(px(24.0))
                        .child(count_text),
                );
            if !list_visible && !pending.is_empty() {
                header = header.child(
                    div()
                        .flex_none()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_tertiary)
                        .child(self.t("queue.sending", &[])),
                );
            }
            header = header.child(
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .text_color(p.alias_label_tertiary)
                    .child(icon(chevron).size(14.0)),
            );
            panel = panel.child(header);
        }

        if list_visible {
            let mut rows: Vec<AnyElement> = Vec::new();
            for row in queue {
                rows.push(self.durable_row(row, row_count, cx));
            }
            for submission in pending {
                rows.push(self.pending_row(submission, row_count, cx));
            }
            panel = panel.child(
                div()
                    .id("queue-dock-list")
                    .max_h(px(180.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            );
        }

        div()
            .w_full()
            .max_w(px(880.0))
            .mx_auto()
            // QueueDock.module.css tucks the square-bottom panel 3px under the input card.
            .mb(px(-3.0))
            .child(panel)
            .into_any_element()
    }
}
