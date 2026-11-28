//! Native GPUI thread list, inline review-thread card, and review composer.

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Context, EventEmitter, FocusHandle, KeyDownEvent, SharedString, Subscription, Window, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon};

use super::review_cards::{
    ReviewComposerModel, ReviewRecordKind, ReviewThreadMode, review_card_menu_items,
    review_record_kind, review_record_status_key,
};
use super::styles::{
    review_composer as composer_css, review_thread as card_css, thread_list as css,
};
use super::threads::{
    PlacedThread, ThreadListLayout, plain_excerpt, thread_filter_counts, thread_groups,
    thread_list_layout, thread_meta,
};
use crate::units::u044::types::ForgeDiffFile;
use crate::units::u048a::locales;
use crate::units::u048a::review::ReviewSelection;
use crate::units::u048a::review_queue::ReviewThread;
use crate::units::u048a::review_threads::{THREAD_FILTERS, ThreadFilter, ThreadPlace};

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}
fn interpolate(locale: &str, key: &str, values: &[(&str, String)]) -> SharedString {
    let mut out = locales::copy(locale, key).unwrap_or(key).to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    SharedString::from(out)
}
fn translate(
    locale: &str,
) -> impl Fn(&str, &std::collections::HashMap<String, String>) -> String + '_ {
    move |key, values| {
        let mut out = locales::copy(locale, key).unwrap_or(key).to_string();
        for (key, value) in values {
            out = out.replace(&format!("{{{key}}}"), value);
        }
        out
    }
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    primary: bool,
    disabled: bool,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let p = cx.theme().palette;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .bg(if primary {
            p.alias_button_primary_fill
        } else {
            gpui::Rgba::default()
        })
        .text_color(if primary {
            p.alias_label_primary_foreground
        } else {
            p.alias_label_primary
        })
        .when(!primary, |button| {
            button.border(px(0.5)).border_color(p.alias_border_l2)
        })
        .when(disabled, |button| button.opacity(0.55))
        .when(!disabled, |button| {
            button.cursor_pointer().hover(move |style| {
                style.bg(if primary {
                    p.alias_button_primary_fill
                } else {
                    p.alias_interactive_bg_hover
                })
            })
        })
        .child(label)
}

fn tag(label: SharedString, tone: &str, cx: &gpui::App) -> gpui::Div {
    let p = cx.theme().palette;
    let (bg, color): (gpui::Hsla, gpui::Hsla) = match tone {
        "success" => (
            gpui::Hsla::from(p.alias_state_success_primary).alpha(0.12),
            p.alias_state_success_primary.into(),
        ),
        "warning" => (
            gpui::Hsla::from(p.alias_state_warn_primary).alpha(0.12),
            p.alias_state_warn_primary.into(),
        ),
        "outline" => (
            gpui::Hsla::from(gpui::Rgba::default()),
            p.alias_label_secondary.into(),
        ),
        _ => (
            p.alias_interactive_bg_hover.into(),
            p.alias_label_secondary.into(),
        ),
    };
    div()
        .px(px(5.0))
        .rounded(px(4.0))
        .bg(bg)
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(color)
        .when(tone == "outline", |tag| {
            tag.border(px(0.5)).border_color(p.alias_border_l2)
        })
        .child(label)
}

fn avatar(
    author: Option<&crate::units::u044::types::ForgeCommentAuthor>,
    size: f32,
    cx: &gpui::App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let login = author.map(|author| author.login.as_str()).unwrap_or("?");
    let initial = login
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .bg(p.alias_interactive_bg_hover)
        .text_color(p.alias_label_secondary)
        .text_size(px(size * 0.48))
        .child(SharedString::from(initial))
}

#[derive(Clone, Debug)]
pub enum ThreadListEvent {
    Choose(ThreadFilter),
    Open(usize, bool),
    OpenLink(String),
    Close,
    Claimed,
}
impl EventEmitter<ThreadListEvent> for ThreadListView {}

/// Thread list docked beside, covering, or taking the width of the changed files.
pub struct ThreadListView {
    pub entries: Vec<PlacedThread>,
    pub files: Vec<ForgeDiffFile>,
    pub truncated: bool,
    pub url: String,
    pub filter: ThreadFilter,
    pub claim: bool,
    pub container_width: f32,
    pub locale: String,
    focus: FocusHandle,
}

impl ThreadListView {
    pub fn new(
        entries: Vec<PlacedThread>,
        files: Vec<ForgeDiffFile>,
        truncated: bool,
        url: impl Into<String>,
        filter: ThreadFilter,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            entries,
            files,
            truncated,
            url: url.into(),
            filter,
            claim: false,
            container_width: 1200.0,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    fn item(
        &self,
        index: usize,
        entry: &PlacedThread,
        layout: ThreadListLayout,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = cx.theme().palette;
        let first = entry.thread.comments.first();
        let covering = layout.covers_files();
        div()
            .id(SharedString::from(format!(
                "forge-thread-item-{}",
                entry.thread.id
            )))
            .flex()
            .gap(px(8.0))
            .w_full()
            .px(px(6.0))
            .py(px(8.0))
            .rounded(px(css::ITEM_RADIUS))
            .cursor_pointer()
            .text_align(gpui::TextAlign::Left)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .focus_ring_inset(cx)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ThreadListEvent::Open(index, covering));
            }))
            .child(avatar(
                first.and_then(|comment| comment.author.as_ref()),
                css::AVATAR_SIZE,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(css::META_SIZE))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(thread_meta(
                                &entry.thread,
                                &entry.place,
                                translate(&self.locale),
                            ))),
                    )
                    .child(
                        div()
                            .max_h(px(36.0))
                            .overflow_hidden()
                            .text_color(p.alias_label_primary)
                            .child(SharedString::from(plain_excerpt(
                                first.map(|comment| comment.body.as_str()).unwrap_or(""),
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children(matches!(&entry.place, ThreadPlace::Outdated).then(|| {
                                tag(copy(&self.locale, "thread.outdatedTag"), "warning", cx)
                            }))
                            .children(matches!(&entry.place, ThreadPlace::Elsewhere).then(|| {
                                tag(copy(&self.locale, "thread.elsewhereTag"), "neutral", cx)
                            }))
                            .children(entry.thread.resolved.then(|| {
                                tag(copy(&self.locale, "thread.filter.resolved"), "success", cx)
                            }))
                            .children(
                                (first
                                    .and_then(|comment| comment.author.as_ref())
                                    .is_some_and(|author| author.bot))
                                .then(|| tag(copy(&self.locale, "thread.bot"), "outline", cx)),
                            ),
                    ),
            )
    }
}

impl Render for ThreadListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let layout = thread_list_layout(self.container_width);
        if self.claim {
            self.claim = false;
            cx.emit(ThreadListEvent::Claimed);
            if layout.covers_files() {
                window.focus(&self.focus);
            }
        }
        let counts = thread_filter_counts(&self.entries);
        let groups = thread_groups(&self.entries, &self.files, self.filter);
        let total = self.entries.len();
        let filters = div()
            .flex()
            .h(px(28.0))
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(p.alias_interactive_bg_hover)
            .children(
                THREAD_FILTERS
                    .iter()
                    .zip(counts.iter())
                    .map(|(filter, (_, count))| {
                        let selected = *filter == self.filter;
                        let chosen = *filter;
                        div()
                            .id(SharedString::from(format!("thread-filter-{chosen:?}")))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .h(px(24.0))
                            .px(px(4.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_size(px(12.0))
                            .when(selected, |segment| {
                                segment
                                    .bg(p.alias_bg_layer_1)
                                    .shadow(cx.theme().elevation_soft(p.alias_border_l2))
                                    .text_color(p.alias_label_primary)
                            })
                            .when(!selected, |segment| {
                                segment.text_color(p.alias_label_secondary)
                            })
                            .hover(move |style| style.text_color(p.alias_label_primary))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ThreadListEvent::Choose(chosen));
                            }))
                            .child(copy(
                                &self.locale,
                                &format!("thread.filter.{:?}", chosen).to_lowercase(),
                            ))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(count.to_string())),
                            )
                    }),
            );
        let rows: Vec<gpui::AnyElement> = if total == 0 {
            vec![
                div()
                    .p(px(24.0))
                    .text_align(gpui::TextAlign::Center)
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "thread.empty"))
                    .into_any_element(),
            ]
        } else if groups.is_empty() {
            vec![
                div()
                    .p(px(24.0))
                    .text_align(gpui::TextAlign::Center)
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "thread.none"))
                    .into_any_element(),
            ]
        } else {
            groups
                .iter()
                .map(|group| {
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(6.0))
                                .pt(px(8.0))
                                .pb(px(4.0))
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(SharedString::from(group.path.clone())),
                        )
                        .children(group.entries.iter().enumerate().map(|(index, entry)| {
                            // Indices are stable because entries are in host order before grouping.
                            let host_index = self
                                .entries
                                .iter()
                                .position(|candidate| candidate.thread.id == entry.thread.id)
                                .unwrap_or(index);
                            self.item(host_index, entry, layout, cx).into_any_element()
                        }))
                        .into_any_element()
                })
                .collect()
        };
        let width = layout.width(self.container_width);
        let pane = div()
            .id("forge-thread-list")
            .track_focus(&self.focus)
            .tab_index(0)
            .flex()
            .flex_none()
            .flex_col()
            .w(px(width))
            .h_full()
            .min_h_0()
            .bg(p.alias_bg_base)
            .text_size(px(css::FONT_SIZE))
            .text_color(p.alias_label_primary)
            .when(layout == ThreadListLayout::Docked, |pane| {
                pane.border_l(px(0.5)).border_color(p.alias_border_l3)
            })
            .when(layout == ThreadListLayout::Covering, |pane| {
                pane.absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .border_l(px(0.5))
                    .border_color(p.alias_border_l3)
                    .shadow(cx.theme().elevation_panel(p.alias_border_l2))
            })
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(ThreadListEvent::Close);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_h(px(css::HEADER_MIN_HEIGHT))
                    .pl(px(if layout == ThreadListLayout::FullWidth {
                        6.0
                    } else {
                        12.0
                    }))
                    .pr(px(6.0))
                    .children((layout == ThreadListLayout::FullWidth).then(|| {
                        div()
                            .id("thread-list-back")
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .h(px(28.0))
                            .pl(px(4.0))
                            .pr(px(8.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ThreadListEvent::Close)))
                            .child(icon("chevron-left-outline").size(14.0))
                            .child(copy(&self.locale, "thread.back"))
                    }))
                    .children((layout != ThreadListLayout::FullWidth).then(|| {
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(copy(&self.locale, "thread.list"))
                    }))
                    .children((layout != ThreadListLayout::FullWidth).then(|| {
                        div()
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .bg(p.alias_card_fill)
                            .text_size(px(11.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_secondary)
                            .child(SharedString::from(total.to_string()))
                    }))
                    .child(div().flex_1())
                    .children((layout != ThreadListLayout::FullWidth).then(|| {
                        div()
                            .id("thread-list-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(28.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_color(p.alias_label_secondary)
                            .hover(move |style| {
                                style
                                    .bg(p.alias_interactive_bg_hover)
                                    .text_color(p.alias_label_primary)
                            })
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ThreadListEvent::Close)))
                            .child(icon("close-outline").size(14.0))
                    })),
            )
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(10.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l3)
                    .child(filters),
            )
            .child(
                div()
                    .id("thread-list-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(6.0))
                    .py(px(4.0))
                    .children(rows),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .children(self.truncated.then(|| {
                        interpolate(
                            &self.locale,
                            "thread.truncated",
                            &[("count", total.to_string())],
                        )
                    }))
                    .child(
                        div()
                            .id("thread-open-all")
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .cursor_pointer()
                            .text_color(p.alias_label_primary_bluish)
                            .hover(|style| style.underline())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.emit(ThreadListEvent::OpenLink(this.url.clone()));
                            }))
                            .child(icon("right-up-outline").size(14.0))
                            .child(copy(&self.locale, "thread.openAll")),
                    ),
            );
        if layout == ThreadListLayout::Covering {
            div()
                .relative()
                .size_full()
                .child(
                    div()
                        .id("thread-list-mask")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .bg(p.alias_bg_mask_1)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ThreadListEvent::Close))),
                )
                .child(pane)
        } else {
            div().relative().size_full().child(pane)
        }
    }
}

#[derive(Clone, Debug)]
pub enum ReviewThreadEvent {
    Quote(ReviewSelection),
    Edit(u64, Option<String>),
    Remove(u64),
    Queue(ReviewSelection),
    OpenLink(String),
}
impl EventEmitter<ReviewThreadEvent> for ForgeReviewThreadCard {}

/// Compact inline card of a browser draft, agent reference, or publication receipt.
pub struct ForgeReviewThreadCard {
    pub thread: ReviewThread,
    pub locked: bool,
    pub outdated: bool,
    pub review_started: bool,
    pub queue_available: bool,
    pub locale: String,
    pub model: super::review_cards::ReviewThreadModel,
    editor: gpui::Entity<ComposerInput>,
    _events: Subscription,
}

impl ForgeReviewThreadCard {
    pub fn new(
        thread: ReviewThread,
        locked: bool,
        outdated: bool,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = locale.into();
        let model = super::review_cards::ReviewThreadModel::new(&thread);
        let placeholder = locales::copy(&locale, "review.comment")
            .unwrap_or("Leave a comment")
            .to_string();
        let initial = model.body.clone();
        let editor = cx.new(|cx| ComposerInput::new(Draft::new(&initial), placeholder, cx));
        let events = cx.subscribe(&editor, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                this.model.body = input.read(cx).draft().text().to_owned();
                cx.emit(ReviewThreadEvent::Edit(
                    this.thread.key(),
                    Some(this.model.body.clone()),
                ));
                cx.notify();
            }
        });
        Self {
            thread,
            locked,
            outdated,
            review_started: false,
            queue_available: false,
            locale,
            model,
            editor,
            _events: events,
        }
    }
}

impl Render for ForgeReviewThreadCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let kind = review_record_kind(&self.thread);
        let editing = self.model.editing(&self.thread);
        let confirming = self.model.confirming(&self.thread);
        let selection = self.model.quoted(&self.thread);
        let comment = &selection.comment;
        let range = crate::units::u048a::review::review_range(comment);
        let status = review_record_status_key(kind, "review.addedToInput");
        let waiting = self.model.waiting(self.locked);
        let key = self.thread.key();
        let mut header = div()
            .flex()
            .items_start()
            .gap(px(card_css::HEADER_GAP))
            .mb(px(8.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .min_h(px(20.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .child(SharedString::from(range.clone())),
                    )
                    .child(tag(copy(&self.locale, status), "neutral", cx))
                    .children(
                        self.outdated
                            .then(|| tag(copy(&self.locale, "review.outdated"), "neutral", cx)),
                    ),
            );
        if !confirming {
            let items = review_card_menu_items(kind, editing);
            header = header.child(div().flex().gap(px(4.0)).children(items.into_iter().map(
                |item| {
                    let label = copy(&self.locale, item.label_key);
                    let id = item.id;
                    button(
                        SharedString::from(format!("review-card-{id}")),
                        label,
                        false,
                        kind == ReviewRecordKind::Pending && waiting,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if id == "edit" {
                            this.model.start_edit(&this.thread);
                            this.editor.update(cx, |editor, cx| {
                                editor.set_draft(Draft::new(&this.model.body), cx)
                            });
                        } else if id == "delete" {
                            this.model.start_delete();
                        } else {
                            cx.emit(ReviewThreadEvent::Remove(key));
                        }
                        cx.notify();
                    }))
                },
            )));
        }
        let body: gpui::AnyElement = if editing {
            div()
                .h(px(composer_css::INPUT_HEIGHT))
                .child(self.editor.clone())
                .into_any_element()
        } else {
            div()
                .whitespace_normal()
                .text_color(p.alias_label_primary)
                .child(SharedString::from(comment.body.clone()))
                .into_any_element()
        };
        let mut card = div()
            .id(SharedString::from(format!("forge-review-thread-{key}")))
            .w_full()
            .max_w(px(card_css::MAX_WIDTH))
            .m(px(card_css::MARGIN))
            .px(px(card_css::PADDING_INLINE))
            .py(px(card_css::PADDING_BLOCK))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .rounded(px(7.0))
            .bg(p.alias_bg_layer_1)
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(p.alias_label_primary)
            .child(header)
            .child(body);
        if confirming {
            card = card.child(
                div()
                    .mt(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .text_color(p.alias_label_secondary)
                            .child(copy(&self.locale, "thread.deleteConfirm")),
                    )
                    .child(
                        button(
                            "review-delete-cancel",
                            copy(&self.locale, "review.cancel"),
                            false,
                            waiting,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.cancel_delete();
                            cx.notify();
                        })),
                    )
                    .child(
                        button(
                            "review-delete-confirm",
                            copy(&self.locale, "review.remove"),
                            true,
                            waiting,
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ReviewThreadEvent::Edit(key, None));
                        })),
                    ),
            );
        }
        if let Some(error) = &self.model.error {
            card = card.child(
                div()
                    .mt(px(8.0))
                    .text_color(p.alias_state_error_primary)
                    .child(SharedString::from(error.clone())),
            );
        }
        let quote = selection.clone();
        let edited_body = self.model.body.clone();
        card.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(card_css::ACTIONS_GAP))
                .mt(px(10.0))
                .child(
                    button(
                        "review-quote",
                        copy(&self.locale, "review.addToInput"),
                        false,
                        comment.body.trim().is_empty(),
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewThreadEvent::Quote(quote.clone()));
                    })),
                )
                .children(editing.then(|| {
                    button(
                        "review-edit-done",
                        copy(&self.locale, "review.done"),
                        false,
                        waiting || self.model.body.trim().is_empty(),
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewThreadEvent::Edit(key, Some(edited_body.clone())));
                    }))
                }))
                .children(
                    (kind == ReviewRecordKind::Pending
                        && self.queue_available
                        && self.model.mode == ReviewThreadMode::View
                        && !self.outdated)
                        .then(|| {
                            let selection = self.thread.selection().clone();
                            button(
                                "review-queue-host",
                                copy(
                                    &self.locale,
                                    if self.model.moving {
                                        "review.publishing"
                                    } else if self.review_started {
                                        "review.queue"
                                    } else {
                                        "review.startReview"
                                    },
                                ),
                                false,
                                waiting,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(ReviewThreadEvent::Queue(selection.clone()))
                                },
                            ))
                        }),
                )
                .children((kind == ReviewRecordKind::Published).then(|| {
                    let url = match &self.thread {
                        ReviewThread::Published { url, .. } => url.clone(),
                        _ => String::new(),
                    };
                    button(
                        "review-recheck",
                        copy(&self.locale, "review.recheck"),
                        false,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewThreadEvent::OpenLink(url.clone()))
                    }))
                })),
        )
    }
}

#[derive(Clone, Debug)]
pub enum ReviewComposerEvent {
    Cancel,
    Quote(ReviewSelection),
    Publish(ReviewSelection),
    Queue(ReviewSelection),
}
impl EventEmitter<ReviewComposerEvent> for ForgeReviewComposer {}

/// Plain-text inline comment editor for a frozen selection.
pub struct ForgeReviewComposer {
    pub selection: ReviewSelection,
    pub visible: bool,
    pub review_started: bool,
    pub publishing_blocked: bool,
    pub publish_available: bool,
    pub queue_available: bool,
    pub locale: String,
    pub model: ReviewComposerModel,
    input: gpui::Entity<ComposerInput>,
    _events: Subscription,
}

impl ForgeReviewComposer {
    pub fn new(
        selection: ReviewSelection,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = locale.into();
        let model = ReviewComposerModel::new(&selection);
        let placeholder = locales::copy(&locale, "review.comment")
            .unwrap_or("Leave a comment")
            .to_string();
        let initial = model.body.clone();
        let input = cx.new(|cx| ComposerInput::new(Draft::new(&initial), placeholder, cx));
        let events = cx.subscribe(&input, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                this.model
                    .edit_body(input.read(cx).draft().text().to_owned());
                cx.notify();
            }
        });
        Self {
            selection,
            visible: true,
            review_started: false,
            publishing_blocked: false,
            publish_available: false,
            queue_available: false,
            locale,
            model,
            input,
            _events: events,
        }
    }
}

impl Render for ForgeReviewComposer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let range = self.model.range(&self.selection);
        let selection = self.model.selection(&self.selection);
        let disabled = self.model.busy;
        let empty = self.model.empty;
        let mut root = div()
            .id("forge-review-composer")
            .w_full()
            .max_w(px(composer_css::MAX_WIDTH))
            .m(px(composer_css::MARGIN))
            .p(px(composer_css::PADDING))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .rounded(px(9.0))
            .bg(p.alias_bg_layer_2)
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .mb(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(interpolate(
                        &self.locale,
                        "review.range",
                        &[("range", range)],
                    )),
            )
            .child(
                div()
                    .h(px(composer_css::INPUT_HEIGHT))
                    .child(self.input.clone()),
            );
        if let Some(error) = &self.model.error {
            root = root.child(
                div()
                    .mt(px(8.0))
                    .text_color(p.alias_state_error_primary)
                    .child(SharedString::from(error.clone())),
            );
        }
        let quote = selection.clone();
        let publish = selection.clone();
        let queue = selection.clone();
        root.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(composer_css::ACTIONS_GAP))
                .pt(px(10.0))
                .mt(px(10.0))
                .border_t(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div().flex_1().child(
                        button(
                            "review-cancel",
                            copy(&self.locale, "review.cancel"),
                            false,
                            disabled,
                            cx,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewComposerEvent::Cancel))),
                    ),
                )
                .child(
                    button(
                        "review-add-input",
                        copy(&self.locale, "review.addToInput"),
                        !self.queue_available,
                        disabled || empty,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewComposerEvent::Quote(quote.clone()))
                    })),
                )
                .children((self.visible && self.queue_available).then(|| {
                    button(
                        "review-queue",
                        copy(
                            &self.locale,
                            if self.model.busy {
                                "review.publishing"
                            } else if self.review_started {
                                "review.queue"
                            } else {
                                "review.startReview"
                            },
                        ),
                        true,
                        disabled || self.publishing_blocked || empty,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewComposerEvent::Queue(queue.clone()))
                    }))
                }))
                .children((!self.queue_available && self.publish_available).then(|| {
                    button(
                        "review-publish",
                        copy(&self.locale, "review.publish"),
                        true,
                        disabled || self.publishing_blocked || empty,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReviewComposerEvent::Publish(publish.clone()))
                    }))
                })),
        )
    }
}
