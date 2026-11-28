//! Review thread cards, folded resolved rows, outdated sections, comment
//! actions, reply/edit forms, excerpts, and original-file disclosure.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    self, AnyElement, App, Context, Entity, ObjectFit, SharedString, Subscription, Window, div,
    img, prelude::*,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon, px};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::units::u044::types::{
    DiffSide, ForgeAnchor, ForgeCommentAuthor, ForgeCommentId, ForgeReviewComment,
    ForgeReviewThread, ForgeThreadId,
};
use crate::units::u048a::format::format_ago;
use crate::units::u048a::review_threads::{ThreadPlace, anchor_range, hunk_excerpt};

use super::copy;
use super::markdown::{self, MarkdownLinkHandler};
use super::worktree_progress::small_button;

/// A write to one thread or its comments, without the head commit the changes view adds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ThreadWrite {
    Reply {
        thread: ForgeThreadId,
        body: String,
        pending: bool,
    },
    Resolve {
        thread: ForgeThreadId,
        resolved: bool,
    },
    EditComment {
        comment: ForgeCommentId,
        body: String,
    },
    DeleteComment {
        comment: ForgeCommentId,
    },
}

pub type WriteFuture = BoxFuture<'static, Result<Option<String>, String>>;
pub type WriteCallback = Arc<dyn Fn(ThreadWrite) -> WriteFuture + Send + Sync>;
pub type ReadTextFuture = BoxFuture<'static, Result<String, String>>;
pub type ReadTextCallback = Arc<dyn Fn(String, String) -> ReadTextFuture + Send + Sync>;

/// Writes the signed-in user can make to the threads of one changes view.
#[derive(Clone)]
pub struct ThreadWrites {
    /// Send a write. `Ok(None)` means accepted; `Ok(Some(message))` is the
    /// failure message the host asked the card to show; `Err` is unknown failure.
    pub write: WriteCallback,
    pub review_started: bool,
    pub can_review: bool,
}

/// Copy of the quote button; the input's copy by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteCopy {
    pub add: &'static str,
    pub added: &'static str,
    pub failed: &'static str,
}

pub const INPUT_QUOTE_COPY: QuoteCopy = QuoteCopy {
    add: "review.addToInput",
    added: "review.quoted",
    failed: "review.inputFailed",
};

/// Reads, actions, and identities every thread card of one changes view shares.
#[derive(Clone)]
pub struct ThreadActions {
    pub author: Option<String>,
    /// Quote the whole thread. The native facade is synchronous; async host
    /// implementations are expected to resolve before injecting this callback.
    pub add_to_input: Arc<dyn Fn(ForgeReviewThread, Option<String>) -> bool + Send + Sync>,
    pub quote_copy: Option<QuoteCopy>,
    pub open_link: Arc<dyn Fn(String) + Send + Sync>,
    pub read_text: ReadTextCallback,
    pub input_failed: Arc<dyn Fn() + Send + Sync>,
    pub focused: Option<ThreadFocus>,
    pub writes: Option<ThreadWrites>,
}

/// One jump to a thread; each jump has its own revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadFocus {
    pub id: ForgeThreadId,
    pub revision: u64,
}

/// A host thread shown on lines of one side.
#[derive(Clone, Debug)]
pub struct LineThread {
    pub thread: ForgeReviewThread,
    pub side: DiffSide,
    pub start_line: u32,
    pub end_line: u32,
}

/// Host threads of one file and the actions their cards share.
#[derive(Clone)]
pub struct FileThreads {
    pub lines: Vec<LineThread>,
    pub file: Vec<ForgeReviewThread>,
    pub outdated: Vec<ForgeReviewThread>,
    pub unresolved: u64,
    pub actions: ThreadActions,
}

/// The commit a thread was written on, abbreviated, or `None` for a file thread.
pub fn written_on(thread: &ForgeReviewThread) -> Option<String> {
    thread
        .original
        .as_ref()
        .map(|original| original.commit.chars().take(7).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownCodeLabels {
    pub copy_label: String,
    pub copied_label: String,
    pub code_label: String,
    pub wrap_label: String,
    pub unwrap_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownLabels {
    pub code: MarkdownCodeLabels,
    pub footnotes: String,
}

/// Markdown chrome copy of comment bodies.
pub fn markdown_labels(locale: &str) -> MarkdownLabels {
    MarkdownLabels {
        code: MarkdownCodeLabels {
            copy_label: copy::copy(locale, "thread.copy"),
            copied_label: copy::copy(locale, "thread.copied"),
            code_label: copy::copy(locale, "thread.codeBlock"),
            wrap_label: copy::copy(locale, "thread.wrap"),
            unwrap_label: copy::copy(locale, "thread.unwrap"),
        },
        footnotes: copy::copy(locale, "thread.footnotes"),
    }
}

/// Serial write state of one card section. While `running` is true another
/// attempt is refused without clearing the visible failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writing {
    pub busy: bool,
    pub error: Option<String>,
    pub running: bool,
}

impl Writing {
    /// Try to start an attempt. Returns whether this caller owns it.
    pub fn begin(&mut self) -> bool {
        if self.running {
            return false;
        }
        self.running = true;
        self.busy = true;
        self.error = None;
        true
    }

    /// Settle with the host result; returns whether the write was accepted.
    pub fn settle(&mut self, result: Result<Option<String>, String>, unknown: &str) -> bool {
        self.running = false;
        self.busy = false;
        match result {
            Ok(None) => {
                self.error = None;
                true
            }
            Ok(Some(message)) => {
                self.error = Some(message);
                false
            }
            Err(_) => {
                self.error = Some(unknown.to_string());
                false
            }
        }
    }
}

/// Settle a quote result; rejected asynchronous quotes count as refused in the
/// source, and this synchronous facade receives the already-settled answer.
pub fn settle_quote(accepted: bool, done: impl FnOnce(bool)) {
    done(accepted)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommentMode {
    View,
    Edit,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WriteSuccess {
    None,
    Reply,
    Edit(ForgeCommentId),
    Delete(ForgeCommentId),
}

struct TextForm {
    input: Entity<ComposerInput>,
    value: String,
    _events: Subscription,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum OriginalState {
    Closed,
    Loading,
    Lines(Vec<String>),
    Failed(String),
}

impl Default for OriginalState {
    fn default() -> Self {
        Self::Closed
    }
}

/// One thread card. Its local fold/draft/menu/form state is owned by the card,
/// exactly as the React component's hooks owned it.
pub struct ThreadCardView {
    pub thread: ForgeReviewThread,
    pub place: ThreadPlace,
    pub actions: ThreadActions,
    pub locale: String,
    open: bool,
    folded_at: Option<u64>,
    drafts: HashSet<String>,
    modes: HashMap<ForgeCommentId, CommentMode>,
    open_menus: HashSet<ForgeCommentId>,
    forms: HashMap<String, TextForm>,
    writings: HashMap<String, Writing>,
    original: OriginalState,
    focus: gpui::FocusHandle,
}

impl ThreadCardView {
    pub fn new(
        thread: ForgeReviewThread,
        place: ThreadPlace,
        actions: ThreadActions,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            thread,
            place,
            actions,
            locale: locale.into(),
            open: false,
            folded_at: None,
            drafts: HashSet::new(),
            modes: HashMap::new(),
            open_menus: HashSet::new(),
            forms: HashMap::new(),
            writings: HashMap::new(),
            original: OriginalState::Closed,
            focus: cx.focus_handle(),
        }
    }

    fn make_form(
        &mut self,
        key: String,
        initial: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| ComposerInput::new(Draft::new(&initial), label, cx));
        let event_key = key.clone();
        let events = cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                let value = input.read(cx).draft().text().to_owned();
                if let Some(form) = this.forms.get_mut(&event_key) {
                    form.value = value;
                }
                cx.notify();
            }
        });
        self.forms.insert(
            key,
            TextForm {
                input,
                value: initial,
                _events: events,
            },
        );
    }

    fn close_form(&mut self, key: &str) {
        self.forms.remove(key);
        self.drafts.remove(key);
    }

    fn set_comment_mode(
        &mut self,
        comment: &ForgeReviewComment,
        mode: CommentMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modes.insert(comment.id.clone(), mode);
        let key = format!("edit:{}", comment.id);
        if mode == CommentMode::Edit {
            self.drafts.insert(comment.id.clone());
            if !self.forms.contains_key(&key) {
                self.make_form(
                    key,
                    comment.body.clone(),
                    copy::copy(&self.locale, "thread.editAria"),
                    window,
                    cx,
                );
            }
        } else {
            self.close_form(&key);
        }
        cx.notify();
    }

    fn send_write(
        &mut self,
        key: &str,
        write: ThreadWrite,
        success: WriteSuccess,
        cx: &mut Context<Self>,
    ) {
        let Some(callback) = self
            .actions
            .writes
            .as_ref()
            .map(|writes| writes.write.clone())
        else {
            return;
        };
        let writing_key = key.to_string();
        {
            let writing = self.writings.entry(writing_key.clone()).or_default();
            if !writing.begin() {
                return;
            }
        }
        let future = callback(write);
        let unknown = copy::copy(&self.locale, "thread.writeUnknown");
        cx.spawn(async move |this, cx| {
            let outcome = future.await;
            let _ = this.update(cx, |this, cx| {
                let accepted = this
                    .writings
                    .entry(writing_key.clone())
                    .or_default()
                    .settle(outcome, &unknown);
                if accepted {
                    match success {
                        WriteSuccess::Reply => this.close_form("reply"),
                        WriteSuccess::Edit(id) | WriteSuccess::Delete(id) => {
                            this.modes.insert(id.clone(), CommentMode::View);
                            this.close_form(&format!("edit:{id}"));
                        }
                        WriteSuccess::None => {}
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn writing(&self, key: &str) -> Writing {
        self.writings.get(key).cloned().unwrap_or_default()
    }

    fn avatar(author: Option<&ForgeCommentAuthor>, size: f32, cx: &App) -> AnyElement {
        let palette = cx.theme().palette;
        let login = author
            .map(|author| author.login.clone())
            .unwrap_or_else(|| "?".into());
        let letter = login
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .collect::<String>();
        let fallback = {
            let palette = palette.alias_label_secondary;
            move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(palette)
                    .child(SharedString::from(letter.clone()))
                    .into_any_element()
            }
        };
        let body: AnyElement =
            if let Some(url) = author.and_then(|author| author.avatar_url.clone()) {
                img(SharedString::from(url))
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(fallback)
                    .into_any_element()
            } else {
                fallback().into_any_element()
            };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded_full()
            .size(px(size))
            .bg(palette.alias_interactive_bg_hover)
            .text_color(palette.alias_label_secondary)
            .text_size(px((size * 0.45).round()))
            .line_height(px(size))
            .child(body)
            .into_any_element()
    }

    fn tag(label: String, warning: bool, success: bool, cx: &App) -> AnyElement {
        let palette = cx.theme().palette;
        let (ink, border) = if warning {
            (
                palette.alias_state_warn_primary,
                palette.alias_state_warn_primary,
            )
        } else if success {
            (
                palette.alias_state_success_primary,
                palette.alias_state_success_primary,
            )
        } else {
            (palette.alias_label_secondary, palette.alias_border_l3)
        };
        div()
            .flex_none()
            .px(px(5.0))
            .h(px(18.0))
            .rounded(px(4.0))
            .border(px(0.5))
            .border_color(border)
            .text_size(px(11.0))
            .line_height(px(17.0))
            .text_color(ink)
            .child(label)
            .into_any_element()
    }

    fn link_button(
        id: impl Into<gpui::ElementId>,
        label: String,
        expanded: Option<bool>,
        action: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = cx.theme().palette;
        let mut button = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .text_size(px(12.0))
            .line_height(px(20.0))
            .text_color(palette.alias_state_business_primary)
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.text_color(palette.alias_label_primary))
            .on_click(action)
            .child(label);
        if expanded == Some(false) {
            button = button.child(
                icon("chevron-down-outline")
                    .size(12.0)
                    .color(palette.alias_state_business_primary),
            );
        }
        button
    }

    fn form_element(
        &self,
        key: &str,
        cancel_label: String,
        error: Option<String>,
        buttons: Vec<AnyElement>,
        cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let Some(form) = self.forms.get(key) else {
            return div().into_any_element();
        };
        let mut element = div().mt(px(10.0)).flex().flex_col().child(
            div()
                .min_h(px(68.0))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l4)
                .bg(palette.alias_bg_layer_3)
                .px(px(12.0))
                .py(px(6.0))
                .child(form.input.clone()),
        );
        if let Some(error) = error {
            element = element.child(
                div()
                    .mt(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_state_error_primary)
                    .child(error),
            );
        }
        element
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .mt(px(8.0))
                    .child(small_button(
                        SharedString::from(format!("cancel-{key}")),
                        cancel_label,
                        false,
                        Some(cancel),
                        cx,
                    ))
                    .children(buttons),
            )
            .into_any_element()
    }

    fn comment_element(
        &mut self,
        comment: &ForgeReviewComment,
        last: bool,
        labels: &MarkdownLabels,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        let mode = self
            .modes
            .get(&comment.id)
            .copied()
            .unwrap_or(CommentMode::View);
        let login = comment.author.as_ref().map(|author| author.login.clone());
        let editable = self.actions.writes.is_some() && comment.viewer_can_edit;
        let deletable = self.actions.writes.is_some() && comment.viewer_can_delete;
        let writing_key = format!("comment:{}", comment.id);
        let writing = self.writing(&writing_key);
        let open_link = self.actions.open_link.clone();
        let link_handler: MarkdownLinkHandler = Rc::new(move |url, _, _| open_link(url));
        let mut main = div().flex_1().min_w_0().flex().flex_col();
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .min_h(px(20.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(SharedString::from(login.clone().unwrap_or_else(|| {
                        copy::copy(&locale, "thread.deletedAuthor")
                    }))),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.alias_label_tertiary)
                    .child(SharedString::from(
                        format_ago(&comment.created_at, now, &locale)
                            .unwrap_or_else(|| comment.created_at.clone()),
                    )),
            );
        if login.is_some() && login == self.actions.author {
            header = header.child(Self::tag(
                copy::copy(&locale, "thread.author"),
                false,
                false,
                cx,
            ));
        }
        if comment.author.as_ref().is_some_and(|author| author.bot) {
            header = header.child(Self::tag(
                copy::copy(&locale, "thread.bot"),
                false,
                false,
                cx,
            ));
        }
        if comment.pending {
            header = header.child(Self::tag(
                copy::copy(&locale, "review.pending"),
                true,
                false,
                cx,
            ));
        }
        if (editable || deletable) && mode == CommentMode::View {
            let id = comment.id.clone();
            let menu_open = self.open_menus.contains(&comment.id);
            header = header.child(div().flex_1());
            header = header.child(
                div()
                    .id(SharedString::from(format!("comment-menu-{}", comment.id)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(if menu_open {
                        palette.alias_label_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .bg(if menu_open {
                        palette.alias_interactive_bg_hover
                    } else {
                        gpui::Rgba::default()
                    })
                    .hover(move |style| {
                        style
                            .bg(palette.alias_interactive_bg_hover)
                            .text_color(palette.alias_label_primary)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open_menus.insert(id.clone()) {
                            this.open_menus.remove(&id);
                        }
                        cx.notify();
                    }))
                    .child(icon("ellipsis-outline").size(14.0)),
            );
        }
        main = main.child(header);
        if self.open_menus.contains(&comment.id) && mode == CommentMode::View {
            let mut menu = div()
                .mt(px(2.0))
                .mb(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .w(px(120.0))
                .p(px(4.0))
                .rounded(px(7.0))
                .bg(palette.menu_surface_fill)
                .border(px(0.5))
                .border_color(palette.alias_border_l2);
            if editable {
                let comment_data = comment.clone();
                menu = menu.child(small_button(
                    SharedString::from(format!("edit-{}", comment.id)),
                    copy::copy(&locale, "review.edit"),
                    false,
                    Some(cx.listener(move |this, _, window, cx| {
                        this.open_menus.remove(&comment_data.id);
                        this.set_comment_mode(&comment_data, CommentMode::Edit, window, cx);
                    })),
                    cx,
                ));
            }
            if deletable {
                let comment_data = comment.clone();
                menu = menu.child(small_button(
                    SharedString::from(format!("delete-{}", comment.id)),
                    copy::copy(&locale, "review.remove"),
                    false,
                    Some(cx.listener(move |this, _, window, cx| {
                        this.open_menus.remove(&comment_data.id);
                        this.set_comment_mode(&comment_data, CommentMode::Delete, window, cx);
                    })),
                    cx,
                ));
            }
            main = main.child(menu);
        }
        if mode == CommentMode::Edit {
            let form_key = format!("edit:{}", comment.id);
            let text = self
                .forms
                .get(&form_key)
                .map(|form| form.value.clone())
                .unwrap_or_default();
            let blank = text.trim().is_empty();
            let unchanged = text == comment.body;
            let comment_id = comment.id.clone();
            let save = small_button(
                SharedString::from(format!("save-{}", comment.id)),
                copy::copy(
                    &locale,
                    if writing.busy {
                        "thread.saving"
                    } else {
                        "thread.save"
                    },
                ),
                true,
                (!(writing.busy || blank || unchanged)).then(|| {
                    cx.listener(move |this, _, _, cx| {
                        let body = this
                            .forms
                            .get(&format!("edit:{comment_id}"))
                            .map(|form| form.value.clone())
                            .unwrap_or_default();
                        this.send_write(
                            &format!("comment:{comment_id}"),
                            ThreadWrite::EditComment {
                                comment: comment_id.clone(),
                                body,
                            },
                            WriteSuccess::Edit(comment_id.clone()),
                            cx,
                        );
                    })
                }),
                cx,
            );
            let key = form_key.clone();
            main = main.child(self.form_element(
                &form_key,
                copy::copy(&locale, "review.cancel"),
                writing.error.clone(),
                vec![save.into_any_element()],
                cx.listener(move |this, _, window, cx| {
                    let comment = this
                        .thread
                        .comments
                        .iter()
                        .find(|comment| format!("edit:{}", comment.id) == key)
                        .cloned();
                    if let Some(comment) = comment {
                        this.set_comment_mode(&comment, CommentMode::View, window, cx);
                    }
                }),
                cx,
            ));
        } else {
            let _ = labels;
            main = main.child(
                div()
                    .mt(px(2.0))
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_primary)
                    .child(markdown::markdown_document(
                        &comment.body,
                        Some(&link_handler),
                        cx,
                    )),
            );
        }
        if mode == CommentMode::Delete {
            let question = copy::copy(
                &locale,
                if last {
                    "thread.deleteLast"
                } else {
                    "thread.deleteConfirm"
                },
            );
            let comment_id = comment.id.clone();
            let confirm = small_button(
                SharedString::from(format!("confirm-delete-{}", comment.id)),
                copy::copy(
                    &locale,
                    if writing.busy {
                        "thread.deleting"
                    } else {
                        "review.remove"
                    },
                ),
                true,
                (!writing.busy).then(|| {
                    cx.listener(move |this, _, _, cx| {
                        this.send_write(
                            &format!("comment:{comment_id}"),
                            ThreadWrite::DeleteComment {
                                comment: comment_id.clone(),
                            },
                            WriteSuccess::Delete(comment_id.clone()),
                            cx,
                        );
                    })
                }),
                cx,
            );
            let comment_data = comment.clone();
            let mut confirm_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .mt(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(palette.alias_label_secondary)
                        .child(question.clone()),
                )
                .child(small_button(
                    SharedString::from(format!("cancel-delete-{}", comment.id)),
                    copy::copy(&locale, "review.cancel"),
                    false,
                    Some(cx.listener(move |this, _, window, cx| {
                        this.set_comment_mode(&comment_data, CommentMode::View, window, cx);
                    })),
                    cx,
                ))
                .child(confirm);
            if let Some(error) = writing.error {
                confirm_row = confirm_row.child(
                    div()
                        .w_full()
                        .text_size(px(12.0))
                        .text_color(palette.alias_state_error_primary)
                        .child(error),
                );
            }
            main = main.child(confirm_row);
        }
        div()
            .flex()
            .gap(px(8.0))
            .min_w_0()
            .child(Self::avatar(comment.author.as_ref(), 20.0, cx))
            .child(main)
            .into_any_element()
    }

    fn reply_element(&mut self, writes: &ThreadWrites, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        if !self.forms.contains_key("reply") {
            return div()
                .id("forge-reply-prompt")
                .w_full()
                .min_h(px(32.0))
                .mt(px(10.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l4)
                .bg(palette.alias_bg_layer_3)
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_dimmed)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.drafts.insert("reply".into());
                    this.make_form(
                        "reply".into(),
                        String::new(),
                        copy::copy(&this.locale, "thread.replyPlaceholder"),
                        window,
                        cx,
                    );
                    cx.notify();
                }))
                .child(copy::copy(&locale, "thread.replyPlaceholder"))
                .into_any_element();
        }
        let writing = self.writing("reply");
        let text = self
            .forms
            .get("reply")
            .map(|form| form.value.clone())
            .unwrap_or_default();
        let blank = text.trim().is_empty();
        let thread_id = self.thread.id.clone();
        let mut buttons = Vec::new();
        if writes.review_started {
            buttons.push(
                small_button(
                    "send-reply-pending",
                    copy::copy(
                        &locale,
                        if writing.busy {
                            "review.publishing"
                        } else {
                            "review.queue"
                        },
                    ),
                    true,
                    (!(writing.busy || blank)).then(|| {
                        cx.listener(move |this, _, _, cx| {
                            let body = this
                                .forms
                                .get("reply")
                                .map(|form| form.value.clone())
                                .unwrap_or_default();
                            this.send_write(
                                "reply",
                                ThreadWrite::Reply {
                                    thread: thread_id.clone(),
                                    body,
                                    pending: true,
                                },
                                WriteSuccess::Reply,
                                cx,
                            );
                        })
                    }),
                    cx,
                )
                .into_any_element(),
            );
        } else {
            let publish_thread = thread_id.clone();
            buttons.push(
                small_button(
                    "send-reply",
                    copy::copy(
                        &locale,
                        if writing.busy {
                            "review.publishing"
                        } else {
                            "thread.reply"
                        },
                    ),
                    true,
                    (!(writing.busy || blank)).then(|| {
                        cx.listener(move |this, _, _, cx| {
                            let body = this
                                .forms
                                .get("reply")
                                .map(|form| form.value.clone())
                                .unwrap_or_default();
                            this.send_write(
                                "reply",
                                ThreadWrite::Reply {
                                    thread: publish_thread.clone(),
                                    body,
                                    pending: false,
                                },
                                WriteSuccess::Reply,
                                cx,
                            );
                        })
                    }),
                    cx,
                )
                .into_any_element(),
            );
            if writes.can_review {
                buttons.push(
                    small_button(
                        "send-reply-start-review",
                        copy::copy(&locale, "review.startReview"),
                        false,
                        (!(writing.busy || blank)).then(|| {
                            cx.listener(move |this, _, _, cx| {
                                let body = this
                                    .forms
                                    .get("reply")
                                    .map(|form| form.value.clone())
                                    .unwrap_or_default();
                                this.send_write(
                                    "reply",
                                    ThreadWrite::Reply {
                                        thread: thread_id.clone(),
                                        body,
                                        pending: true,
                                    },
                                    WriteSuccess::Reply,
                                    cx,
                                );
                            })
                        }),
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        self.form_element(
            "reply",
            copy::copy(&locale, "review.cancel"),
            writing.error,
            buttons,
            cx.listener(|this, _, _, cx| {
                this.close_form("reply");
                cx.notify();
            }),
            cx,
        )
    }

    fn excerpt_element(hunk: &str, side: DiffSide, lines: u32, cx: &App) -> AnyElement {
        let palette = cx.theme().palette;
        let (header, excerpt_lines) = hunk_excerpt(hunk, side, lines as usize);
        div()
            .mb(px(10.0))
            .id("forge-thread-excerpt")
            .overflow_x_scroll()
            .rounded(px(6.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l2)
            .font_family(cx.theme().typography.code_family.clone())
            .text_size(px(12.0))
            .children(header.into_iter().map(|header| {
                div()
                    .min_h(px(20.0))
                    .px(px(10.0))
                    .line_height(px(20.0))
                    .whitespace_nowrap()
                    .text_color(palette.alias_label_tertiary)
                    .child(header)
                    .into_any_element()
            }))
            .children(excerpt_lines.into_iter().map(|line| {
                let bg = if line.starts_with('+') {
                    palette.alias_file_diff_added_bg
                } else if line.starts_with('-') {
                    palette.alias_file_diff_deleted_bg
                } else {
                    gpui::Rgba::default()
                };
                div()
                    .min_h(px(20.0))
                    .px(px(10.0))
                    .line_height(px(20.0))
                    .whitespace_nowrap()
                    .bg(bg)
                    .child(line)
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn original_element(&mut self, commit: &str, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        let open = self.original != OriginalState::Closed;
        let _loading = self.original == OriginalState::Loading;
        let commit_owned = commit.to_string();
        let path = self.thread.path.clone();
        let mut element = div().flex().flex_col();
        element = element.child(Self::link_button(
            "forge-view-original",
            copy::copy(
                &locale,
                if open {
                    "thread.hideOriginal"
                } else {
                    "thread.viewOriginal"
                },
            ),
            Some(!open),
            cx.listener(move |this, _, _, cx| {
                if this.original != OriginalState::Closed && this.original != OriginalState::Loading
                {
                    this.original = OriginalState::Closed;
                    cx.notify();
                    return;
                }
                if this.original == OriginalState::Loading {
                    return;
                }
                let callback = this.actions.read_text.clone();
                this.original = OriginalState::Loading;
                let future = callback(commit_owned.clone(), path.clone());
                cx.spawn(async move |this, cx| {
                    let result = future.await;
                    let _ = this.update(cx, |this, cx| {
                        this.original = match result {
                            Ok(text) => {
                                OriginalState::Lines(text.split('\n').map(str::to_string).collect())
                            }
                            Err(message) => OriginalState::Failed(message),
                        };
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }),
            cx,
        ));
        if open {
            let mut region = div()
                .mt(px(6.0))
                .mb(px(10.0))
                .max_h(px(320.0))
                .id("forge-original-file-scroll")
                .overflow_y_scroll()
                .rounded(px(6.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .font_family(cx.theme().typography.code_family.clone())
                .text_size(px(12.0));
            match &self.original {
                OriginalState::Loading => {
                    region = region.child(
                        div()
                            .px(px(10.0))
                            .py(px(8.0))
                            .text_color(palette.alias_label_secondary)
                            .child(copy::copy(&locale, "thread.originalLoading")),
                    );
                }
                OriginalState::Failed(message) => {
                    region = region.child(
                        div()
                            .px(px(10.0))
                            .py(px(8.0))
                            .text_color(palette.alias_state_error_primary)
                            .child(copy::text(
                                &locale,
                                "thread.originalFailed",
                                &[("message", message.clone())],
                            )),
                    );
                }
                OriginalState::Lines(lines) => {
                    let range = self.thread.original.clone();
                    region = region.children(lines.iter().enumerate().map(|(index, line)| {
                        let number = index as u32 + 1;
                        let inside = range.as_ref().is_some_and(|range| {
                            number >= range.start_line && number <= range.end_line
                        });
                        div()
                            .flex()
                            .min_h(px(20.0))
                            .px(px(10.0))
                            .line_height(px(20.0))
                            .bg(if inside {
                                palette.alias_interactive_bg_hover
                            } else {
                                gpui::Rgba::default()
                            })
                            .child(
                                div()
                                    .w(px(36.0))
                                    .text_right()
                                    .pr(px(12.0))
                                    .text_color(palette.alias_label_tertiary)
                                    .child(number.to_string()),
                            )
                            .child(div().whitespace_nowrap().child(line.clone()))
                            .into_any_element()
                    }));
                }
                OriginalState::Closed => {}
            }
            element = element.child(region);
        }
        element.into_any_element()
    }
}

impl Render for ThreadCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        let labels = markdown_labels(&locale);
        let now = chrono::Utc::now().timestamp_millis();
        let focused = self.actions.focused.as_ref().is_some_and(|focused| {
            focused.id == self.thread.id && Some(focused.revision) != self.folded_at
        });
        let unfolded = self.open || !self.thread.resolved || focused || !self.drafts.is_empty();
        let _side = match &self.place {
            ThreadPlace::Line { side, .. } => *side,
            _ => self.thread.side,
        };
        let original = if self.place == ThreadPlace::Outdated {
            self.thread.original.clone()
        } else {
            None
        };
        let range = match &self.place {
            ThreadPlace::Line {
                side,
                start_line,
                end_line,
            } => Some(anchor_range(
                *side,
                &ForgeAnchor {
                    commit: String::new(),
                    start_line: *start_line,
                    end_line: *end_line,
                },
            )),
            _ => original
                .as_ref()
                .map(|original| anchor_range(self.thread.side, original)),
        };
        let commit = written_on(&self.thread);
        let first = self.thread.comments.first().cloned();
        let writes = self.actions.writes.clone();
        if !unfolded {
            let author = first
                .as_ref()
                .and_then(|comment| comment.author.as_ref())
                .map(|author| author.login.clone())
                .unwrap_or_else(|| copy::copy(&locale, "thread.deletedAuthor"));
            return div()
                .id(SharedString::from(format!(
                    "forge-thread-folded-{}",
                    self.thread.id
                )))
                .flex()
                .items_center()
                .gap(px(6.0))
                .w_full()
                .max_w(px(720.0))
                .min_h(px(32.0))
                .my(px(10.0))
                .mx(px(10.0))
                .px(px(12.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l3)
                .bg(palette.alias_bg_layer_1)
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_secondary)
                .child(
                    icon("check-outline")
                        .size(14.0)
                        .color(palette.alias_state_success_primary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(copy::text(
                            &locale,
                            "thread.resolvedRow",
                            &[("author", author)],
                        )),
                )
                .child(Self::link_button(
                    "forge-expand-thread",
                    copy::copy(&locale, "thread.expand"),
                    None,
                    cx.listener(|this, _, _, cx| {
                        this.open = true;
                        cx.notify();
                    }),
                    cx,
                ));
        }
        let label = if let Some(original) = &original {
            copy::text(
                &locale,
                "thread.originally",
                &[("range", anchor_range(self.thread.side, original))],
            )
        } else {
            range
                .clone()
                .unwrap_or_else(|| copy::copy(&locale, "thread.fileLevel"))
        };
        let mut card = div()
            .id(SharedString::from(format!(
                "forge-thread-{}",
                self.thread.id
            )))
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(720.0))
            .my(px(10.0))
            .mx(px(10.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(7.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l3)
            .bg(if self.thread.resolved {
                palette.alias_bg_layer_2
            } else {
                palette.alias_bg_layer_1
            })
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(palette.alias_label_primary);
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .mb(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(palette.alias_label_secondary)
                    .child(if let Some(commit) = &commit {
                        format!(
                            "{} · {}",
                            label,
                            copy::text(&locale, "thread.onCommit", &[("commit", commit.clone())])
                        )
                    } else {
                        label.clone()
                    }),
            );
        if self.place == ThreadPlace::Outdated {
            header = header.child(Self::tag(
                copy::copy(&locale, "thread.outdatedTag"),
                true,
                false,
                cx,
            ));
        }
        if self.thread.resolved {
            header = header.child(Self::tag(
                copy::copy(&locale, "thread.filter.resolved"),
                false,
                true,
                cx,
            ));
        }
        header = header.child(div().flex_1());
        if self.thread.resolved {
            header = header.child(Self::link_button(
                "forge-collapse-thread",
                copy::copy(&locale, "thread.collapse"),
                None,
                cx.listener(|this, _, _, cx| {
                    this.open = false;
                    this.folded_at = this
                        .actions
                        .focused
                        .as_ref()
                        .map(|focused| focused.revision);
                    cx.notify();
                }),
                cx,
            ));
        }
        if original.is_some() && self.thread.side == DiffSide::R {
            let original_commit = original.as_ref().expect("checked").commit.clone();
            header = header.child(self.original_element(&original_commit, cx));
        }
        card = card.child(header);
        if self.place == ThreadPlace::Outdated
            && let (Some(hunk), Some(original_anchor)) = (&self.thread.diff_hunk, &original)
        {
            card = card.child(Self::excerpt_element(
                hunk,
                self.thread.side,
                original_anchor.end_line - original_anchor.start_line + 1,
                cx,
            ));
        }
        let mut comments = div().flex().flex_col().gap(px(12.0));
        for comment in self.thread.comments.clone() {
            comments = comments.child(self.comment_element(
                &comment,
                self.thread.comments.len() == 1,
                &labels,
                now,
                cx,
            ));
        }
        card = card.child(comments);
        if let Some(writes) = writes.clone()
            && self.thread.viewer_can_reply
        {
            card = card.child(self.reply_element(&writes, cx));
        }
        let thread_for_quote = self.thread.clone();
        let quote_range = range.clone();
        let add_to_input = self.actions.add_to_input.clone();
        let input_failed = self.actions.input_failed.clone();
        let quote_label = copy::copy(
            &locale,
            self.actions.quote_copy.unwrap_or(INPUT_QUOTE_COPY).add,
        );
        let mut actions_row =
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .mt(px(10.0))
                .child(small_button(
                    "forge-quote-thread",
                    quote_label,
                    false,
                    Some(move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                        let accepted = add_to_input(thread_for_quote.clone(), quote_range.clone());
                        settle_quote(accepted, |accepted| {
                            if !accepted {
                                input_failed();
                            }
                        });
                    }),
                    cx,
                ));
        if let Some(url) = first.as_ref().and_then(|comment| comment.url.clone()) {
            let open_link = self.actions.open_link.clone();
            actions_row = actions_row.child(small_button(
                "forge-open-thread",
                copy::copy(&locale, "thread.openOnHost"),
                false,
                Some(move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                    open_link(url.clone())
                }),
                cx,
            ));
        }
        if writes.is_some() && self.thread.viewer_can_resolve {
            let writing = self.writing("resolution");
            let resolved = self.thread.resolved;
            let thread_id = self.thread.id.clone();
            actions_row = actions_row.child(small_button(
                "forge-resolve-thread",
                copy::copy(
                    &locale,
                    if resolved {
                        "thread.unresolve"
                    } else {
                        "thread.resolve"
                    },
                ),
                false,
                (!writing.busy).then(|| {
                    cx.listener(move |this, _, _, cx| {
                        this.send_write(
                            "resolution",
                            ThreadWrite::Resolve {
                                thread: thread_id.clone(),
                                resolved: !resolved,
                            },
                            WriteSuccess::None,
                            cx,
                        );
                    })
                }),
                cx,
            ));
            if let Some(error) = writing.error {
                actions_row = actions_row.child(
                    div()
                        .w_full()
                        .px(px(8.0))
                        .text_size(px(12.0))
                        .text_color(palette.alias_state_error_primary)
                        .child(error),
                );
            }
        }
        card.child(actions_row)
    }
}

/// Outdated threads of one file after its lines, as one foldable section.
pub struct OutdatedThreadsView {
    pub threads: Vec<ForgeReviewThread>,
    pub actions: ThreadActions,
    pub locale: String,
    folded: Option<u64>,
    views: HashMap<ForgeThreadId, Entity<ThreadCardView>>,
    focus: gpui::FocusHandle,
}

impl OutdatedThreadsView {
    pub fn new(
        threads: Vec<ForgeReviewThread>,
        actions: ThreadActions,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            threads,
            actions,
            locale: locale.into(),
            folded: None,
            views: HashMap::new(),
            focus: cx.focus_handle(),
        }
    }
}

impl Render for OutdatedThreadsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        if self.threads.is_empty() {
            return div().id("forge-outdated-empty");
        }
        let jump = self.actions.focused.clone();
        let open = self.folded.is_none()
            || jump.as_ref().is_some_and(|jump| {
                Some(jump.revision) != self.folded
                    && self.threads.iter().any(|thread| thread.id == jump.id)
            });
        for thread in &self.threads {
            if !self.views.contains_key(&thread.id) {
                let entity = cx.new(|cx| {
                    ThreadCardView::new(
                        thread.clone(),
                        ThreadPlace::Outdated,
                        self.actions.clone(),
                        self.locale.clone(),
                        cx,
                    )
                });
                self.views.insert(thread.id.clone(), entity);
            }
        }
        let revision = jump.as_ref().map(|jump| jump.revision);
        let mut section = div()
            .id("forge-outdated-threads")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .border_t(px(0.5))
            .border_color(palette.alias_border_l3)
            .pb(px(2.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_h(px(32.0))
                    .px(px(12.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(copy::text(
                        &self.locale,
                        "thread.outdatedSection",
                        &[("count", self.threads.len() as u64)],
                    ))
                    .child(div().flex_1())
                    .child(ThreadCardView::link_button(
                        "forge-toggle-outdated",
                        copy::copy(
                            &self.locale,
                            if open {
                                "thread.collapse"
                            } else {
                                "thread.expand"
                            },
                        ),
                        Some(!open),
                        cx.listener(move |this, _, _, cx| {
                            this.folded = if open { revision.or(Some(0)) } else { None };
                            cx.notify();
                        }),
                        cx,
                    )),
            );
        if open {
            section = section.children(
                self.threads
                    .iter()
                    .filter_map(|thread| self.views.get(&thread.id).cloned()),
            );
        }
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ReviewThreadSubject;

    fn thread() -> ForgeReviewThread {
        ForgeReviewThread {
            id: "t1".into(),
            path: "src/a.rs".into(),
            side: DiffSide::R,
            subject: ReviewThreadSubject::Line,
            current: Some(ForgeAnchor {
                commit: "abcdef123456".into(),
                start_line: 2,
                end_line: 3,
            }),
            original: Some(ForgeAnchor {
                commit: "abcdef123456".into(),
                start_line: 2,
                end_line: 3,
            }),
            diff_hunk: None,
            resolved: false,
            viewer_can_reply: true,
            viewer_can_resolve: true,
            comments: Vec::new(),
        }
    }

    #[test]
    fn written_on_abbreviates_only_line_threads() {
        assert_eq!(written_on(&thread()).as_deref(), Some("abcdef1"));
        let mut file = thread();
        file.original = None;
        assert_eq!(written_on(&file), None);
    }

    #[test]
    fn writing_serializes_and_keeps_host_message() {
        let mut writing = Writing::default();
        assert!(writing.begin());
        assert!(!writing.begin());
        assert!(!writing.settle(Ok(Some("host refused".into())), "unknown"));
        assert_eq!(writing.error.as_deref(), Some("host refused"));
        assert!(!writing.busy);
        assert!(writing.begin());
        assert!(writing.settle(Ok(None), "unknown"));
        assert_eq!(writing.error, None);
        assert!(writing.begin());
        assert!(!writing.settle(Err("io".into()), "unknown"));
        assert_eq!(writing.error.as_deref(), Some("unknown"));
    }

    #[test]
    fn markdown_labels_use_locale_copy() {
        let labels = markdown_labels("en");
        assert_eq!(labels.code.copy_label, "Copy");
        assert_eq!(labels.footnotes, "Footnotes");
    }
}
