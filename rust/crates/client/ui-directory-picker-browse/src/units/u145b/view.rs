use std::time::Duration;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        Context, Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
        IntoElement, KeyDownEvent, Render, SharedString, Stateful, Subscription, Task, Window, div,
        prelude::*, px,
    },
    icon,
};

use super::{
    Browser, DRAFT_PREVIEW_MS, Entry, Listing, PARENT_WAIT_MS, Request, SLOW_SCAN_MS, Step, Ticket,
    copy::message, visible_entries,
};

pub enum Selection {
    Open(String),
    Cancel,
}

struct Editor {
    input: Entity<ComposerInput>,
    _events: Subscription,
    previous: String,
    value: String,
}

pub struct DirectoryDialog {
    browser: Browser,
    locale: Locale,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    editor: Option<Editor>,
    preview_timer: Option<Task<()>>,
    scan_timer: Option<Task<()>>,
    parent_timer: Option<Task<()>>,
    slow: bool,
    busy: bool,
}

impl EventEmitter<Request> for DirectoryDialog {}
impl EventEmitter<Selection> for DirectoryDialog {}

impl DirectoryDialog {
    pub fn new(locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            browser: Browser::default(),
            locale,
            focus: cx.focus_handle(),
            return_focus: None,
            editor: None,
            preview_timer: None,
            scan_timer: None,
            parent_timer: None,
            slow: false,
            busy: false,
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.browser.show() {
            self.return_focus = window.focused(cx);
            self.busy = false;
            window.focus(&self.focus);
            self.request(Some(request), cx);
        }
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browser.close();
        self.editor = None;
        self.preview_timer = None;
        self.scan_timer = None;
        self.parent_timer = None;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
        cx.notify();
    }

    pub fn settle(
        &mut self,
        ticket: Ticket,
        response: Result<Listing, String>,
        cx: &mut Context<Self>,
    ) {
        match self.browser.settle(ticket, response) {
            Step::Ignored => return,
            Step::Landed => {
                self.scan_timer = None;
                self.parent_timer = None;
                self.slow = false;
            }
            Step::LoadParent {
                request,
                permit_early_landing,
            } => {
                let ticket = request.ticket;
                cx.emit(request);
                if permit_early_landing {
                    let timer = cx
                        .background_executor()
                        .timer(Duration::from_millis(PARENT_WAIT_MS));
                    self.parent_timer = Some(cx.spawn(async move |this, cx| {
                        timer.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.browser.parent_wait_expired(ticket) {
                                this.slow = false;
                                cx.notify();
                            }
                        });
                    }));
                }
            }
        }
        cx.notify();
    }

    fn request(&mut self, request: Option<Request>, cx: &mut Context<Self>) {
        let Some(request) = request else {
            return;
        };
        self.parent_timer = None;
        self.slow = false;
        let timer = cx
            .background_executor()
            .timer(Duration::from_millis(SLOW_SCAN_MS));
        self.scan_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.slow = this.browser.loading();
                if this.slow {
                    cx.notify();
                }
            });
        }));
        cx.emit(request);
        cx.notify();
    }

    fn navigate(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.editor.take().is_some() {
            window.focus(&self.focus);
        }
        self.preview_timer = None;
        let request = self.browser.navigate(Some(path), false);
        self.request(request, cx);
    }

    fn choose(&mut self, entry: Entry, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if right {
            self.navigate(entry.path, window, cx);
        } else {
            if self.editor.take().is_some() {
                window.focus(&self.focus);
            }
            self.preview_timer = None;
            let request = self.browser.select(entry);
            self.request(request, cx);
        }
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_some() {
            return;
        }
        let Some(path) = self.browser.target().map(str::to_owned) else {
            return;
        };
        let input = cx
            .new(|cx| ComposerInput::new(Draft::new(&path), message(self.locale, "editPath"), cx));
        let events = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            let Some(editor) = &mut this.editor else {
                return;
            };
            let draft = input.read(cx).draft().text().to_owned();
            match event {
                ComposerInputEvent::DraftChanged => {
                    editor.value = draft;
                    this.preview_timer = None;
                    if let Some(path) = this
                        .browser
                        .right
                        .as_deref()
                        .or(this.browser.left.as_deref())
                        .and_then(|listing| listing.draft_directory(&editor.value))
                        .map(str::to_owned)
                    {
                        let timer = cx
                            .background_executor()
                            .timer(Duration::from_millis(DRAFT_PREVIEW_MS));
                        this.preview_timer = Some(cx.spawn(async move |this, cx| {
                            timer.await;
                            let _ = this.update(cx, |this, cx| {
                                let request = this.browser.navigate(Some(path), true);
                                this.request(request, cx);
                            });
                        }));
                    }
                    cx.notify();
                }
                ComposerInputEvent::Submit { .. } if !draft.trim().is_empty() => {
                    this.navigate(draft, window, cx)
                }
                _ => {}
            }
        });
        window.focus(&input.read(cx).focus_handle(cx));
        self.editor = Some(Editor {
            input,
            _events: events,
            previous: path.clone(),
            value: path,
        });
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(editor) = self.editor.take() {
            self.navigate(editor.previous, window, cx);
            window.focus(&self.focus);
        } else {
            self.dismiss(window, cx);
            cx.emit(Selection::Cancel);
        }
    }

    fn act(
        body: Div,
        id: impl Into<ElementId>,
        disabled: bool,
        cx: &Context<Self>,
        command: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = cx.theme().palette;
        let row = body.id(id);
        if disabled {
            return row.opacity(0.45);
        }
        row.focusable()
            .tab_index(0)
            .cursor_pointer()
            .focus_ring_inset(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .active(move |style| style.bg(p.alias_interactive_bg_active))
            .on_click(cx.listener(move |this, _, window, cx| command(this, window, cx)))
    }

    fn entries(&self, listing: &Listing, right: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.theme().palette;
        let selected = (!right)
            .then(|| {
                self.browser
                    .selected
                    .as_ref()
                    .map(|entry| entry.path.as_str())
            })
            .flatten();
        let prefix = self
            .editor
            .as_ref()
            .filter(|_| right || self.browser.right.is_none())
            .and_then(|editor| self.browser.prefix(listing, &editor.value));
        div()
            .id(if right {
                "directory-right"
            } else {
                "directory-left"
            })
            .flex()
            .flex_col()
            .min_w(px(256.))
            .min_h_0()
            .flex_1()
            .gap(px(2.))
            .pr(px(8.))
            .overflow_y_scroll()
            .children(
                visible_entries(&listing.entries, selected, self.browser.show_hidden, prefix)
                    .into_iter()
                    .map(|entry| {
                        let entry = entry.clone();
                        let chosen = selected == Some(entry.path.as_str());
                        Self::act(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .w_full()
                                .h(px(28.))
                                .px(px(4.))
                                .rounded(px(8.))
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .when(chosen, |row| row.bg(p.alias_interactive_bg_active))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(if chosen {
                                            p.alias_state_business_primary
                                        } else {
                                            p.alias_label_tertiary
                                        })
                                        .child(
                                            icon(if chosen {
                                                "folder-open"
                                            } else {
                                                "folder-close"
                                            })
                                            .size(16.),
                                        ),
                                )
                                .child(truncated(entry.name.clone()).flex_1())
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(p.alias_label_tertiary)
                                        .child(icon("chevron-right-outline").size(14.)),
                                ),
                            SharedString::from(entry.path.clone()),
                            self.busy,
                            cx,
                            move |this, window, cx| this.choose(entry.clone(), right, window, cx),
                        )
                    }),
            )
    }
}

impl Render for DirectoryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.browser.open {
            return div();
        }
        let theme = cx.theme();
        let p = theme.palette;
        let active = self
            .browser
            .right
            .as_deref()
            .or(self.browser.left.as_deref());
        let label = |key| message(self.locale, key);
        let crumbs = div()
            .id("directory-crumbs")
            .flex()
            .items_center()
            .gap(px(4.))
            .min_h(px(24.))
            .min_w_0()
            .overflow_x_scroll()
            .children(active.map(|listing| {
                let crumbs = listing.display_crumbs(label("home"));
                div().flex().gap(px(4.)).items_center().children(
                    crumbs.into_iter().enumerate().map(|(index, crumb)| {
                        let path = crumb.path;
                        div()
                            .flex()
                            .gap(px(4.))
                            .items_center()
                            .when(index > 0, |row| {
                                row.child(icon("chevron-right-outline").size(12.))
                            })
                            .child(Self::act(
                                div()
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .max_w(px(160.))
                                    .text_size(px(13.))
                                    .child(truncated(crumb.name)),
                                ("directory-crumb", index),
                                self.busy,
                                cx,
                                move |this, window, cx| this.navigate(path.clone(), window, cx),
                            ))
                    }),
                )
            }));
        let path = if let Some(editor) = &self.editor {
            div()
                .min_w_0()
                .h(px(24.))
                .px(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.alias_border_l2)
                .child(editor.input.clone())
        } else {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(4.))
                .child(crumbs.flex_1())
                .child(Self::act(
                    div()
                        .size(px(24.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("edit-outline").size(14.)),
                    "directory-edit-path",
                    active.is_none() || self.busy,
                    cx,
                    Self::edit,
                ))
        };
        let columns = div()
            .id("directory-columns")
            .flex()
            .gap(px(8.))
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .px(px(24.))
            .pt(px(8.))
            .children(
                self.browser
                    .left
                    .as_ref()
                    .map(|listing| self.entries(listing, false, cx)),
            )
            .when(self.browser.selected.is_some(), |row| {
                row.child(div().w(px(0.5)).flex_none().bg(p.alias_border_l3))
                    .child(
                        div().min_w(px(256.)).min_h_0().flex_1().flex().children(
                            self.browser
                                .right
                                .as_ref()
                                .map(|listing| self.entries(listing, true, cx)),
                        ),
                    )
            });
        let footer_action = |name| {
            div()
                .h(px(36.))
                .px(px(14.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .child(label(name))
        };
        let open_disabled = self.busy
            || self.browser.loading()
            || self.browser.target().is_none()
            || self.editor.is_some();
        let panel = div()
            .id("directory-dialog")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .w(px(680.))
            .max_w_full()
            .h(px(500.))
            .max_h((window.viewport_size().height - px(32.)).max(px(0.)))
            .rounded(px(16.))
            .bg(p.alias_bg_base)
            .text_color(p.alias_label_primary)
            .shadow(theme.elevation_panel(p.alias_border_l1))
            .on_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
                if key.keystroke.key == "escape" && !key.is_held {
                    if this
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.input.read(cx).draft().is_composing())
                    {
                        return;
                    }
                    cx.stop_propagation();
                    this.cancel(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(8.))
                    .pt(px(16.))
                    .pl(px(24.))
                    .pr(px(14.))
                    .pb(px(8.))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l3)
                    .child(
                        div()
                            .min_h(px(28.))
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(label("title")),
                    )
                    .child(path),
            )
            .child(columns)
            .when(self.slow && self.browser.loading(), |panel| {
                panel.child(
                    div()
                        .px(px(24.))
                        .text_size(px(12.))
                        .text_color(p.alias_label_tertiary)
                        .child(label("loading")),
                )
            })
            .when(active.is_some_and(|listing| listing.truncated), |panel| {
                panel.child(
                    div()
                        .px(px(24.))
                        .text_size(px(12.))
                        .text_color(p.alias_label_tertiary)
                        .child(label("truncated")),
                )
            })
            .children(self.browser.error.as_ref().map(|error| {
                truncated(error.clone())
                    .px(px(24.))
                    .text_size(px(12.))
                    .text_color(p.alias_state_error_primary)
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .flex_none()
                    .gap(px(8.))
                    .px(px(24.))
                    .py(px(16.))
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_size(px(13.))
                    .child(Self::act(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(4.))
                            .rounded(px(6.))
                            .child(label("showHidden"))
                            .child(div().w(px(14.)).when(self.browser.show_hidden, |row| {
                                row.child(icon("check-outline").size(14.))
                            })),
                        "directory-show-hidden",
                        self.busy,
                        cx,
                        |this, _, cx| {
                            this.browser.show_hidden = !this.browser.show_hidden;
                            cx.notify();
                        },
                    ))
                    .child(div().flex_1())
                    .child(Self::act(
                        footer_action("cancel")
                            .border_1()
                            .border_color(p.alias_border_l3),
                        "directory-cancel",
                        self.busy,
                        cx,
                        |this, window, cx| {
                            this.dismiss(window, cx);
                            cx.emit(Selection::Cancel);
                        },
                    ))
                    .child(Self::act(
                        footer_action("open")
                            .bg(p.alias_button_primary_fill)
                            .text_color(p.alias_label_primary_foreground),
                        "directory-open",
                        open_disabled,
                        cx,
                        |this, _, cx| {
                            if let Some(target) = this.browser.target().filter(|_| {
                                !this.browser.loading() && !this.busy && this.editor.is_none()
                            }) {
                                cx.emit(Selection::Open(target.to_owned()));
                            }
                        },
                    )),
            );
        div().child(panel)
    }
}
