use std::{collections::HashMap, sync::Arc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        App, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, ImageSource, IntoElement,
        KeyDownEvent, ObjectFit, Render, ScrollHandle, SharedString, Stateful, Subscription, Task,
        Window, div, img, point, prelude::*, px, relative, rgb,
    },
    icon,
};

use super::{
    Drag, Dropped, FileCardState, FileType, ImageLoader, ImageVariant, Intake, MessageImageModel,
    MessageImageSpec, ObjectPosition, Surface, classify_file_type, copy::message, file_card_meta,
    image_variant, message_image_key, page_behavior, rail_edges, rail_page_distance, single_fit,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Upload {
    Ready,
    Loading(Option<f32>),
    Failed { retryable: bool },
}

pub struct Attachment {
    pub id: String,
    pub name: String,
    /// Owner-supplied detail override. An empty value derives the FileCard meta line.
    pub detail: String,
    pub image: bool,
    pub thumbnail: Option<ImageSource>,
    pub original: Option<ImageSource>,
    pub upload: Upload,
    pub bytes: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Localized Host refusal text. A refusal is not retryable and does not open a preview.
    pub refusal: Option<String>,
}

impl Attachment {
    pub fn file(
        id: impl Into<String>,
        name: impl Into<String>,
        bytes: f64,
        upload: Upload,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: String::new(),
            image: false,
            thumbnail: None,
            original: None,
            upload,
            bytes: Some(bytes),
            width: None,
            height: None,
            refusal: None,
        }
    }

    /// Project one message-gallery entry after its authorized URL has resolved.
    /// Durable history uses that same original URL for the thumbnail and lightbox,
    /// exactly like the React renderer; a pending or failed read has no source.
    pub fn message_image(
        spec: &MessageImageSpec,
        index: usize,
        source: Option<ImageSource>,
        load_failed: bool,
        fallback_label: &str,
    ) -> Self {
        let key = message_image_key(spec, index);
        let (width, height) = spec.dimensions().unwrap_or((0, 0));
        let upload = if source.is_some() {
            Upload::Ready
        } else if load_failed {
            Upload::Failed { retryable: true }
        } else {
            Upload::Loading(None)
        };
        Self {
            id: key,
            name: spec.label(fallback_label).to_owned(),
            detail: String::new(),
            image: true,
            thumbnail: source.clone(),
            original: source,
            upload,
            bytes: None,
            width: (width != 0).then_some(width),
            height: (height != 0).then_some(height),
            refusal: None,
        }
    }

    pub fn image(
        id: impl Into<String>,
        name: impl Into<String>,
        thumbnail: ImageSource,
        original: ImageSource,
        upload: Upload,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: String::new(),
            image: true,
            thumbnail: Some(thumbnail.clone()),
            original: Some(original),
            upload,
            bytes: None,
            width: None,
            height: None,
            refusal: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Composer,
    Gallery { align_end: bool, tiles: bool },
    ThumbnailGallery { align_end: bool },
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
    rail_scroll: ScrollHandle,
    item_count: Option<usize>,
    reveal_end: bool,
    reduced_motion: bool,
    page_sequence: usize,
    page_task: Option<Task<()>>,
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
            rail_scroll: ScrollHandle::new(),
            item_count: None,
            reveal_end: false,
            reduced_motion: false,
            page_sequence: 0,
            page_task: None,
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
        let count = items.len();
        if self.item_count.is_some_and(|previous| count > previous) {
            self.reveal_end = true;
        }
        self.item_count = Some(count);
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

    pub fn set_presentation(&mut self, presentation: Presentation, cx: &mut Context<Self>) {
        self.presentation = presentation;
        cx.notify();
    }

    /// Replace already-owned projections when focus restoration is unavailable,
    /// primarily asynchronous image-load settlement inside a gallery wrapper.
    pub fn replace_projection(
        &mut self,
        items: Vec<Attachment>,
        locale: Locale,
        accepting: bool,
        limits: Option<(usize, String)>,
        cx: &mut Context<Self>,
    ) {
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

    /// Forward the platform reduced-motion preference used by `pageBehavior()`.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        self.reduced_motion = reduced_motion;
        cx.notify();
    }

    fn page_rail(&mut self, direction: f32, cx: &mut Context<Self>) {
        let viewport: f32 = self.rail_scroll.bounds().size.width.into();
        let distance = rail_page_distance(viewport);
        let offset = self.rail_scroll.offset();
        let max: f32 = self.rail_scroll.max_offset().width.into();
        let current: f32 = (-offset.x).into();
        // GPUI scroll offsets are negative while moving toward the end, opposite DOM scrollLeft.
        let target = (current + direction * distance).clamp(0., max);
        self.page_sequence += 1;
        let sequence = self.page_sequence;
        if page_behavior(self.reduced_motion) == super::ScrollBehavior::Auto {
            self.page_task = None;
            self.rail_scroll.set_offset(point(-px(target), offset.y));
            cx.notify();
            return;
        }
        const STEPS: usize = 12;
        let start: f32 = offset.x.into();
        let target_x = -target;
        let y = offset.y;
        self.page_task = Some(cx.spawn(async move |entity, cx| {
            for step in 1..=STEPS {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let progress = step as f32 / STEPS as f32;
                // Ease-out motion approximates browser smooth paging. The sequence
                // prevents a stale animation from overwriting a newer wheel/page position.
                let eased = 1. - (1. - progress).powi(3);
                let _ = entity.update(cx, |this, cx| {
                    if this.page_sequence == sequence {
                        this.rail_scroll
                            .set_offset(point(px(start + (target_x - start) * eased), y));
                        cx.notify();
                    }
                });
            }
        }));
        cx.notify();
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
        let thumbnail_variant = matches!(self.presentation, Presentation::ThumbnailGallery { .. });
        let tile = item.image
            && (composer || matches!(self.presentation, Presentation::Gallery { tiles: true, .. }));
        let single = item.image && !composer && !tile && !thumbnail_variant;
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
        let retry =
            matches!(item.upload, Upload::Failed { retryable: true }) && item.refusal.is_none();
        let refused = item.refusal.is_some() || (failed && !retry);
        let open = !failed && item.original.is_some();
        let group: SharedString = format!("attachment:{}", item.id).into();
        let fit = single.then(|| match (item.width, item.height) {
            (Some(width), Some(height)) => single_fit(width, height),
            _ => single_fit(240, 240),
        });
        let mut frame = div()
            .id("attachment-frame")
            .relative()
            .flex()
            .items_center()
            .overflow_hidden()
            .border(px(0.5))
            .border_color(if failed {
                p.alias_state_error_primary
            } else if item.image {
                p.alias_border_l2_darkmode_thin
            } else {
                p.alias_border_l2
            })
            .bg(if failed && !composer && item.image {
                p.alias_interactive_bg_hover_danger
            } else if item.image {
                p.alias_interactive_bg_hover
            } else {
                p.specific_input_major
            })
            .rounded(px(if thumbnail_variant {
                12.
            } else if item.image {
                16.
            } else {
                12.
            }))
            .when(tile, |frame| {
                frame
                    .size(px(64.))
                    .min_w(px(64.))
                    .min_h(px(64.))
                    .justify_center()
            })
            .when(thumbnail_variant, |frame| {
                frame
                    .size(px(48.))
                    .min_w(px(48.))
                    .min_h(px(48.))
                    .p(px(2.))
                    .justify_center()
            })
            .when(!item.image, |frame| {
                frame.w(px(240.)).h(px(64.)).px(px(12.)).gap(px(10.))
            })
            .when(single, |frame| {
                let fit = fit.expect("single images always compute a fit");
                frame
                    .w(px(fit.width as f32))
                    .h(px(fit.height as f32))
                    .min_w(px(44.))
                    .min_h(px(44.))
                    .justify_center()
            });
        if item.image {
            let anchored_crop = single
                && fit.is_some_and(|fit| {
                    matches!(
                        fit.object_position,
                        ObjectPosition::CenterTop | ObjectPosition::LeftCenter
                    )
                });
            if anchored_crop {
                // GPUI has no object-position style. For the two extreme-ratio
                // cases, size the image to its cover rectangle and pin the edge
                // that CSS would anchor (`center top` / `left center`).
                if let Some(source) = item.thumbnail.clone() {
                    let fit = fit.expect("single images always compute a fit");
                    let natural_width = item.width.unwrap_or(fit.width).max(1) as f32;
                    let natural_height = item.height.unwrap_or(fit.height).max(1) as f32;
                    let scale =
                        (fit.width as f32 / natural_width).max(fit.height as f32 / natural_height);
                    frame = frame.child(
                        div().absolute().left(px(0.)).top(px(0.)).child(
                            img(source)
                                .w(px(natural_width * scale))
                                .h(px(natural_height * scale))
                                .object_fit(ObjectFit::Fill)
                                .when(failed, |image| image.opacity(0.4)),
                        ),
                    );
                }
            } else {
                frame = frame.children(item.thumbnail.clone().map(|source| {
                    img(source)
                        .object_fit(if thumbnail_variant {
                            ObjectFit::Contain
                        } else {
                            ObjectFit::Cover
                        })
                        .when(tile || single || thumbnail_variant, |image| {
                            image.size_full()
                        })
                        .when(failed, |image| image.opacity(0.4))
                }));
            }
            let status = match item.upload {
                Upload::Loading(_) if item.thumbnail.is_none() => Some("image.loading"),
                Upload::Failed { .. } if !composer && !thumbnail_variant => {
                    Some("image.loadFailed")
                }
                _ => None,
            };
            frame = frame.children(status.map(|key| {
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_label_tertiary)
                    .p(px(4.))
                    .child(message(self.locale, key))
            }));
            if matches!(item.upload, Upload::Loading(_))
                && thumbnail_variant
                && item.thumbnail.is_none()
            {
                frame = frame.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.alias_label_tertiary)
                        .child(icon("loading-outline").size(16.)),
                );
            }
            if failed && thumbnail_variant {
                frame = frame.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.alias_label_tertiary)
                        .child(icon("refresh-outline").size(16.)),
                );
            }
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
            let state = match item.upload {
                Upload::Ready => FileCardState::Ready,
                Upload::Loading(_) => FileCardState::Uploading,
                Upload::Failed { .. } => FileCardState::Error,
            };
            let meta = if item.detail.is_empty() {
                file_card_meta(self.locale, name, item.bytes.unwrap_or(0.), state)
            } else {
                item.detail.clone()
            };
            frame = frame
                .child(
                    div()
                        .size(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if state == FileCardState::Uploading {
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(p.alias_label_tertiary)
                                .child(icon("loading-outline").size(20.))
                        } else {
                            let kind = classify_file_type(name);
                            let color = match kind {
                                FileType::Code | FileType::Html | FileType::Markdown => {
                                    p.static_deepseek_500
                                }
                                FileType::Excel => p.static_green_500,
                                FileType::Image | FileType::Video => rgb(0x8b76f6),
                                FileType::Pdf => p.static_red_600,
                                FileType::Ppt => p.static_amber_500,
                                FileType::Word => p.static_deepseek_450,
                                FileType::Other => p.static_neutral_bluish_300,
                            };
                            let glyph = match kind {
                                FileType::Code => "code-outline",
                                FileType::Excel => "data-outline",
                                FileType::Html => "globe-outline",
                                FileType::Image => "browse-outline",
                                FileType::Markdown => "wrap-lines-outline",
                                FileType::Pdf | FileType::Word | FileType::Other => {
                                    "paperclip-outline"
                                }
                                FileType::Ppt => "apps-add-outline",
                                FileType::Video => "play-outline",
                            };
                            div()
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(22.))
                                        .h(px(28.))
                                        .rounded(px(5.))
                                        .bg(color)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(p.static_neutral_00)
                                        .child(icon(glyph).size(13.)),
                                )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(8.))
                        .child(
                            truncated(name.to_owned())
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                                .text_color(p.alias_label_primary),
                        )
                        .child(
                            truncated(meta)
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(if state == FileCardState::Error {
                                    p.alias_state_error_primary
                                } else {
                                    p.alias_label_tertiary
                                }),
                        ),
                );
        }
        if let Upload::Loading(progress) = item.upload {
            let horizontal = if item.image { 8. } else { 12. };
            let bottom = if item.image { 6. } else { 5. };
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(horizontal))
                    .right(px(horizontal))
                    .bottom(px(bottom))
                    .h(px(2.))
                    .rounded(px(1.))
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
                            .rounded(px(1.))
                            .bg(p.alias_brand_primary),
                    ),
            );
        }
        if retry || open {
            let label = if retry {
                self.label("file.retry", name)
            } else {
                message(self.locale, "image.openOriginal").into()
            };
            let action_id = item.id.clone();
            frame =
                interactive(frame, label, cx).on_click(cx.listener(move |this, _, window, cx| {
                    if retry {
                        cx.emit(AttachmentEvent::Retry(action_id.clone()));
                    } else {
                        this.open(action_id.clone(), window, cx);
                    }
                }));
        } else if refused && composer {
            frame = interactive(
                frame,
                item.refusal
                    .clone()
                    .unwrap_or_else(|| message(self.locale, "file.uploadFailed").to_owned())
                    .into(),
                cx,
            )
            .cursor_default();
        }
        let mut container = div()
            .id(ElementId::Name(id))
            .group(group.clone())
            .relative()
            .flex_none()
            .h(px(64.))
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
            let remove_offset = if item.image { 4. } else { 6. };
            container = container.child(
                interactive(
                    div()
                        .id("remove-attachment")
                        .absolute()
                        .top(px(remove_offset))
                        .right(px(remove_offset))
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(if failed {
                            p.alias_state_error_primary
                        } else {
                            p.alias_button_contrast_fill
                        })
                        .text_color(if failed {
                            p.alias_label_on_color
                        } else {
                            p.alias_label_primary_inverted
                        })
                        .opacity(if failed { 1. } else { 0. })
                        .group_hover(group, |button| button.opacity(1.))
                        .child(icon("close-fill").size(12.)),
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

/// Native message-image gallery. It owns the React `MessageImage` effect state,
/// resolves durable URLs through the injected loader, and delegates exact gallery
/// geometry/preview presentation to [`AttachmentView`].
pub struct MessageImageGallery {
    keys: Vec<String>,
    models: HashMap<String, MessageImageModel>,
    view: Entity<AttachmentView>,
    loader: Arc<dyn ImageLoader>,
    locale: Locale,
    align_end: bool,
    compact: bool,
    thumbnail: bool,
    _subscription: Subscription,
}

impl MessageImageGallery {
    pub fn new(loader: Arc<dyn ImageLoader>, locale: Locale, cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| {
            AttachmentView::new(
                Presentation::Gallery {
                    align_end: false,
                    tiles: false,
                },
                locale,
                cx,
            )
        });
        let subscription = cx.subscribe(&view, |this, _, event: &AttachmentEvent, cx| {
            if let AttachmentEvent::Retry(id) = event {
                this.retry(id, cx);
            }
        });
        Self {
            keys: Vec::new(),
            models: HashMap::new(),
            view,
            loader,
            locale,
            align_end: false,
            compact: false,
            thumbnail: false,
            _subscription: subscription,
        }
    }

    /// Replace the ordered gallery input. Keys preserve per-image effect state,
    /// while a changed durable reference or preview object receives a fresh model,
    /// matching React's keyed component remount/effect dependency behavior.
    pub fn set_images(
        &mut self,
        specs: Vec<MessageImageSpec>,
        align_end: bool,
        compact: bool,
        thumbnail: bool,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale;
        self.align_end = align_end;
        self.compact = compact;
        self.thumbnail = thumbnail;
        let presentation = match image_variant(specs.len(), compact, thumbnail) {
            Some(ImageVariant::Single) => Presentation::Gallery {
                align_end,
                tiles: false,
            },
            Some(ImageVariant::Tile) => Presentation::Gallery {
                align_end,
                tiles: true,
            },
            Some(ImageVariant::Thumbnail) => Presentation::ThumbnailGallery { align_end },
            None => Presentation::Gallery {
                align_end,
                tiles: false,
            },
        };
        self.view
            .update(cx, |view, cx| view.set_presentation(presentation, cx));

        let fallback = message(locale, "image.label").to_owned();
        let mut next = HashMap::with_capacity(specs.len());
        self.keys.clear();
        for (index, spec) in specs.into_iter().enumerate() {
            let key = message_image_key(&spec, index);
            let model = match self.models.remove(&key) {
                Some(mut model) if model.spec() == &spec => {
                    model.set_fallback_label(fallback.clone());
                    model
                }
                // The constructor peek is superseded by the first effect arm below,
                // which reinstalls the current cache value before loading.
                _ => MessageImageModel::new(spec, fallback.clone(), None),
            };
            self.keys.push(key.clone());
            next.insert(key, model);
        }
        self.models = next;
        self.start_missing_loads(cx);
        self.refresh_projection(cx);
    }

    pub fn model(&self, key: &str) -> Option<&MessageImageModel> {
        self.models.get(key)
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    fn durable(model: &MessageImageModel) -> Option<super::ImageAttachmentRef> {
        match model.spec() {
            MessageImageSpec::Attachment { attachment, .. } => Some(attachment.clone()),
            MessageImageSpec::Preview(_) => None,
        }
    }

    fn start_missing_loads(&mut self, cx: &mut Context<Self>) {
        let keys = self.keys.clone();
        for key in keys {
            let Some(model) = self.models.get_mut(&key) else {
                continue;
            };
            let Some(attachment) = Self::durable(model) else {
                continue;
            };
            if model.load_started() {
                continue;
            }
            let peek = self.loader.peek(&attachment);
            if let Some(generation) = model.start_load(peek) {
                Self::spawn_load(self.loader.clone(), key, attachment, generation, cx);
            }
        }
    }

    fn retry(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(model) = self.models.get_mut(key) else {
            return;
        };
        let Some(attachment) = Self::durable(model) else {
            return;
        };
        let peek = self.loader.peek(&attachment);
        if let Some(generation) = model.retry(peek) {
            Self::spawn_load(
                self.loader.clone(),
                key.to_owned(),
                attachment,
                generation,
                cx,
            );
        }
    }

    fn spawn_load(
        loader: Arc<dyn ImageLoader>,
        key: String,
        attachment: super::ImageAttachmentRef,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let future = loader.load(attachment);
        cx.spawn(async move |entity, cx| {
            let result = future.await.map_err(|error| error.to_string());
            let _ = entity.update(cx, |this, cx| {
                if let Some(model) = this.models.get_mut(&key)
                    && model.settle_load(generation, result)
                {
                    this.refresh_projection(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn refresh_projection(&mut self, cx: &mut Context<Self>) {
        let items = self
            .keys
            .iter()
            .enumerate()
            .filter_map(|(index, key)| {
                let model = self.models.get(key)?;
                let label = model.label().to_owned();
                Some(Attachment::message_image(
                    model.spec(),
                    index,
                    model.source().map(str::to_owned).map(ImageSource::from),
                    model.error(),
                    &label,
                ))
            })
            .collect();
        let locale = self.locale;
        self.view.update(cx, |view, cx| {
            view.replace_projection(items, locale, false, None, cx)
        });
    }
}

impl Render for MessageImageGallery {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.view.clone()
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
        if composer && std::mem::take(&mut self.reveal_end) && !self.items.is_empty() {
            self.rail_scroll.scroll_to_item(self.items.len() - 1);
        }
        let scroll_offset = self.rail_scroll.offset();
        let viewport_width = self.rail_scroll.bounds().size.width;
        let max_width = self.rail_scroll.max_offset().width;
        let scroll_left: f32 = (-scroll_offset.x).into();
        let edges = rail_edges(
            scroll_left,
            f32::from(viewport_width + max_width),
            viewport_width.into(),
        );
        let labels = super::attachment_rail_labels(self.locale);
        let scroller = div()
            .id("attachment-rail-scroll")
            .flex()
            .min_w_0()
            .gap(px(10.))
            .items_start()
            .overflow_hidden()
            .when(!composer, |rail| rail.flex_wrap().max_w_full())
            .when(
                !composer
                    && matches!(
                        self.presentation,
                        Presentation::Gallery {
                            align_end: true,
                            ..
                        } | Presentation::ThumbnailGallery { align_end: true }
                    ),
                |rail| rail.justify_end(),
            )
            .track_scroll(&self.rail_scroll)
            .on_scroll_wheel(cx.listener(
                |this, event: &dsh_ui_prelude::gpui::ScrollWheelEvent, _, cx| {
                    use dsh_ui_prelude::gpui::ScrollDelta;
                    let (delta_x, delta_y, mode) = match event.delta {
                        ScrollDelta::Pixels(delta) => (
                            f32::from(delta.x),
                            f32::from(delta.y),
                            super::WheelDeltaMode::Pixel,
                        ),
                        ScrollDelta::Lines(delta) => {
                            (delta.x, delta.y, super::WheelDeltaMode::Line)
                        }
                    };
                    let client_width: f32 = this.rail_scroll.bounds().size.width.into();
                    let step = if delta_y == 0. && delta_x != 0. {
                        Some(delta_x)
                    } else {
                        super::rail_wheel_step(delta_x, delta_y, mode, client_width)
                    };
                    if let Some(step) = step {
                        let offset = this.rail_scroll.offset();
                        this.rail_scroll
                            .set_offset(point(offset.x - px(step), offset.y));
                        cx.stop_propagation();
                        cx.notify();
                    }
                },
            ))
            .children(self.items.iter().map(|item| self.item(item, cx)));
        let mut rail = div()
            .id("attachment-rail")
            .relative()
            .min_w_0()
            .child(scroller);
        if composer && edges.left {
            rail = rail.child(
                interactive(
                    div()
                        .id("attachment-rail-left")
                        .absolute()
                        .left(px(4.))
                        .top(px(20.))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border(px(0.5))
                        .border_color(p.alias_border_l2_darkmode_thin)
                        .bg(p.specific_input_major)
                        .text_color(p.alias_label_secondary)
                        .child(icon("chevron-left-outline").size(16.)),
                    labels.scroll_left.clone().into(),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.page_rail(-1., cx))),
            );
        }
        if composer && edges.right {
            rail = rail.child(
                interactive(
                    div()
                        .id("attachment-rail-right")
                        .absolute()
                        .right(px(4.))
                        .top(px(20.))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border(px(0.5))
                        .border_color(p.alias_border_l2_darkmode_thin)
                        .bg(p.specific_input_major)
                        .text_color(p.alias_label_secondary)
                        .child(icon("chevron-right-outline").size(16.)),
                    labels.scroll_right.clone().into(),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.page_rail(1., cx))),
            );
        }
        let mut root = div()
            .relative()
            .min_w_0()
            .when(composer, |root| root.px(px(10.)).pt(px(2.)).mb(px(-6.)))
            .child(rail);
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
