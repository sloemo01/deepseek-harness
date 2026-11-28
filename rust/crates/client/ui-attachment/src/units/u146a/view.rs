use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        App, Context, Div, ElementId, EventEmitter, FocusHandle, ImageSource, IntoElement,
        KeyDownEvent, ObjectFit, Render, SharedString, Stateful, Window, div, img, prelude::*, px,
        relative,
    },
    icon,
};

use super::{Drag, Dropped, Intake, Surface, copy::message};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Upload {
    Ready,
    Loading(Option<f32>),
    Failed { retryable: bool },
}

pub struct Attachment {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub image: bool,
    pub thumbnail: Option<ImageSource>,
    pub original: Option<ImageSource>,
    pub upload: Upload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Composer,
    Gallery { align_end: bool, tiles: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentEvent {
    Retry(String),
    Remove(String),
}

pub struct AttachmentView {
    surface: Surface,
    items: Vec<Attachment>,
    presentation: Presentation,
    locale: Locale,
    accepting: bool,
    limits: Option<(usize, String)>,
    preview_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

impl EventEmitter<AttachmentEvent> for AttachmentView {}

impl AttachmentView {
    pub fn new(presentation: Presentation, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            surface: Surface::default(),
            items: Vec::new(),
            presentation,
            locale,
            accepting: false,
            limits: None,
            preview_focus: cx.focus_handle(),
            return_focus: None,
        }
    }

    pub fn project(
        &mut self,
        items: Vec<Attachment>,
        locale: Locale,
        accepting: bool,
        limits: Option<(usize, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.surface.preview().is_some();
        self.surface.reconcile_preview(
            items
                .iter()
                .filter(|item| item.original.is_some())
                .map(|item| item.id.as_str()),
        );
        if was_open && self.surface.preview().is_none() {
            self.restore_focus(window);
        }
        self.items = items;
        self.locale = locale;
        self.accepting = accepting;
        self.limits = limits;
        cx.notify();
    }

    pub fn drag_enter(&mut self, drag: Drag, over_composer: bool, cx: &mut Context<Self>) -> bool {
        let recognized = self.surface.enter(drag, over_composer);
        if recognized {
            cx.notify();
        }
        recognized
    }

    pub fn drag_leave(
        &mut self,
        drag: Drag,
        over_composer: bool,
        left_window: bool,
        cx: &mut Context<Self>,
    ) {
        self.surface.leave(drag, over_composer, left_window);
        cx.notify();
    }

    pub fn drop_items<T>(
        &mut self,
        drag: Drag,
        over_composer: bool,
        external: Vec<Dropped<T>>,
        internal: Option<T>,
        cx: &mut Context<Self>,
    ) -> Intake<T> {
        let result = self
            .surface
            .intake(drag, over_composer, self.accepting, external, internal);
        if matches!(result, Intake::Handled(_)) {
            cx.notify();
        }
        result
    }

    fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .items
            .iter()
            .any(|item| item.id == id && item.original.is_some())
        {
            self.return_focus = window.focused(cx);
            self.surface.open_preview(id);
            window.focus(&self.preview_focus);
            cx.notify();
        }
    }

    fn restore_focus(&mut self, window: &mut Window) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.close_preview();
        self.restore_focus(window);
        cx.notify();
    }

    fn label(&self, key: &str, name: &str) -> SharedString {
        message(self.locale, key).replace("{name}", name).into()
    }

    fn item(&self, item: &Attachment, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.theme().palette;
        let composer = self.presentation == Presentation::Composer;
        let tile = item.image
            && (composer || matches!(self.presentation, Presentation::Gallery { tiles: true, .. }));
        let id: SharedString = item.id.clone().into();
        let name = if item.name.is_empty() {
            message(
                self.locale,
                if item.image {
                    "image.pending"
                } else {
                    "file.label"
                },
            )
        } else {
            &item.name
        };
        let failed = matches!(item.upload, Upload::Failed { .. });
        let retry = matches!(item.upload, Upload::Failed { retryable: true });
        let open = !failed && item.original.is_some();
        let group: SharedString = format!("attachment:{}", item.id).into();
        let mut frame = div()
            .id("attachment-frame")
            .relative()
            .flex()
            .items_center()
            .overflow_hidden()
            .border(px(0.5))
            .border_color(if failed {
                p.alias_state_error_primary
            } else {
                p.alias_border_l2_darkmode_thin
            })
            .bg(if item.image {
                p.alias_interactive_bg_hover
            } else {
                p.specific_input_major
            })
            .rounded(px(if item.image { 16. } else { 12. }))
            .when(tile, |frame| frame.size(px(64.)).justify_center())
            .when(!item.image, |frame| {
                frame.w(px(240.)).h(px(64.)).px(px(12.)).gap(px(10.))
            })
            .when(item.image && !tile, |frame| {
                frame
                    .max_w(px(240.))
                    .max_h(px(240.))
                    .min_w(px(44.))
                    .min_h(px(44.))
            });
        if item.image {
            frame = frame.children(item.thumbnail.clone().map(|source| {
                img(source)
                    .object_fit(ObjectFit::Cover)
                    .when(tile, |image| image.size_full())
                    .when(failed, |image| image.opacity(0.4))
            }));
            let status = match item.upload {
                Upload::Loading(_) if item.thumbnail.is_none() => Some("image.loading"),
                Upload::Failed { .. } if !composer => Some("image.loadFailed"),
                _ => None,
            };
            frame = frame.children(status.map(|key| {
                div()
                    .text_size(px(12.))
                    .text_color(p.alias_label_tertiary)
                    .p(px(4.))
                    .child(message(self.locale, key))
            }));
            if failed && composer {
                frame = frame.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.alias_state_error_primary)
                        .child(
                            icon(if retry {
                                "refresh-outline"
                            } else {
                                "warning-outline"
                            })
                            .size(16.),
                        ),
                );
            }
        } else {
            frame = frame
                .child(
                    div()
                        .size(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            icon(if failed {
                                "warning-outline"
                            } else {
                                "paperclip-outline"
                            })
                            .size(20.),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(truncated(name.to_owned()).text_size(px(14.)))
                        .child(
                            truncated(item.detail.clone())
                                .text_size(px(11.))
                                .text_color(p.alias_label_tertiary),
                        ),
                );
        }
        if let Upload::Loading(progress) = item.upload {
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .bottom(px(6.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(p.specific_file_upload_track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(
                                progress
                                    .filter(|value| value.is_finite())
                                    .unwrap_or(0.35)
                                    .clamp(0., 1.),
                            ))
                            .rounded_full()
                            .bg(p.alias_brand_primary),
                    ),
            );
        }
        if retry || open {
            let label = self.label(
                if retry {
                    "file.retry"
                } else {
                    "image.openOriginal"
                },
                name,
            );
            let action_id = item.id.clone();
            frame =
                interactive(frame, label, cx).on_click(cx.listener(move |this, _, window, cx| {
                    if retry {
                        cx.emit(AttachmentEvent::Retry(action_id.clone()));
                    } else {
                        this.open(action_id.clone(), window, cx);
                    }
                }));
        }
        let mut container = div()
            .id(ElementId::Name(id))
            .group(group.clone())
            .relative()
            .flex_none()
            .child(frame);
        if composer {
            let remove_id = item.id.clone();
            let label = self.label(
                if item.image {
                    "image.remove"
                } else {
                    "file.remove"
                },
                name,
            );
            container = container.child(
                interactive(
                    div()
                        .id("remove-attachment")
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(p.alias_button_contrast_fill)
                        .text_color(p.alias_label_primary_inverted)
                        .opacity(0.)
                        .group_hover(group, |button| button.opacity(1.))
                        .child(icon("close-outline").size(10.)),
                    label,
                    cx,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(AttachmentEvent::Remove(remove_id.clone()))
                })),
            );
        }
        container
    }

    fn overlay(&self, cx: &App) -> Div {
        let p = cx.theme().palette;
        let description = self
            .limits
            .as_ref()
            .filter(|_| self.accepting)
            .map(|(count, size)| {
                message(self.locale, "attachment.dropDesc")
                    .replace("{count}", &count.to_string())
                    .replace("{size}", size)
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.alias_bg_mask_drop)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px(px(40.))
                    .gap(px(16.))
                    .text_color(p.alias_label_primary)
                    .child(icon("paperclip-outline").size(84.))
                    .child(div().text_size(px(20.)).child(message(
                        self.locale,
                        if self.accepting {
                            "attachment.dropTitle"
                        } else {
                            "attachment.dropBlocked"
                        },
                    )))
                    .children(description.map(|text| {
                        div()
                            .text_size(px(14.))
                            .text_color(p.alias_label_tertiary)
                            .child(text)
                    })),
            )
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn interactive(button: Stateful<Div>, label: SharedString, cx: &App) -> Stateful<Div> {
    button
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .focus(|button| button.opacity(1.))
        .cursor_pointer()
        .hover(|button| button.opacity(0.9))
        .active(|button| button.opacity(0.75))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
}

impl Render for AttachmentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use dsh_ui_prelude::gpui::{anchored, deferred, point};

        let p = cx.theme().palette;
        let viewport = window.viewport_size();
        let composer = self.presentation == Presentation::Composer;
        let rail = div()
            .id("attachment-rail")
            .flex()
            .min_w_0()
            .gap(px(8.))
            .items_start()
            .when(composer, |rail| {
                rail.px(px(10.)).pt(px(2.)).mb(px(-6.)).overflow_x_scroll()
            })
            .when(!composer, |rail| rail.flex_wrap())
            .when(
                matches!(
                    self.presentation,
                    Presentation::Gallery {
                        align_end: true,
                        ..
                    }
                ),
                |rail| rail.justify_end(),
            )
            .children(self.items.iter().map(|item| self.item(item, cx)));
        let mut root = div().relative().child(rail);
        if self.surface.overlay() {
            root = root.child(
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        self.overlay(cx)
                            .relative()
                            .w(viewport.width)
                            .h(viewport.height),
                    ),
                )
                .with_priority(2),
            );
        }
        if let Some(source) = self
            .surface
            .preview()
            .and_then(|id| self.items.iter().find(|item| item.id == id))
            .and_then(|item| item.original.clone())
        {
            let preview = div()
                .id("attachment-preview")
                .relative()
                .w(viewport.width)
                .h(viewport.height)
                .flex()
                .items_center()
                .justify_center()
                .track_focus(&self.preview_focus)
                .bg(p.alias_bg_mask_photo)
                .block_mouse_except_scroll()
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                .on_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
                    if key.keystroke.key == "escape" {
                        this.close(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .id("original-image")
                        .w(relative(0.9))
                        .h(relative(0.9))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(img(source).size_full().object_fit(ObjectFit::Contain)),
                )
                .child(
                    interactive(
                        div()
                            .id("close-attachment-preview")
                            .absolute()
                            .top(px(16.))
                            .right(px(16.))
                            .size(px(32.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(p.alias_button_contrast_fill)
                            .text_color(p.alias_label_primary_inverted)
                            .child(icon("close-outline").size(16.)),
                        message(self.locale, "image.closePreview").into(),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close(window, cx);
                        cx.stop_propagation();
                    })),
                );
            root = root.child(
                deferred(anchored().position(point(px(0.), px(0.))).child(preview))
                    .with_priority(3),
            );
        }
        root
    }
}
