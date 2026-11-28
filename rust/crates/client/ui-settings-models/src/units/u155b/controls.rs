use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    composer::{Draft, Motion},
    div,
    gpui::prelude::*,
    gpui::{
        self, App, Bounds, ClipboardItem, Context, CursorStyle, Div, Element, ElementId,
        ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
        GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId, MouseButton, ParentElement,
        Pixels, Point, Render, ShapedLine, Stateful, Style, Styled, TextRun, UTF16Selection,
        UnderlineStyle, Window, fill, point, relative, size,
    },
    icon,
    metrics::radius,
    px,
};
use std::{ops::Range, rc::Rc};

use super::ModelsCopy;

/// Native field notifications. Read the draft on Changed; saved secrets are not drafts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldChange {
    Changed,
    ClearSaved,
    Enter,
    Blur,
    Focus,
}

#[derive(Clone, Default)]
enum Secret {
    #[default]
    Plain,
    Draft {
        revealed: bool,
    },
    Saved {
        preview: String,
        clearable: bool,
    },
}

/// Single-line GPUI editing seat with IME, clipboard and controlled display state.
pub struct FieldInput {
    draft: Draft,
    placeholder: String,
    focus: FocusHandle,
    disabled: bool,
    invalid: bool,
    code: bool,
    secret: Secret,
    layout: Option<FieldLayout>,
    selecting: bool,
    offset: Pixels,
    _focus_events: [gpui::Subscription; 2],
}

impl FieldInput {
    pub fn new(value: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let events = [
            cx.on_focus(&focus, window, |_, _, cx| {
                cx.emit(FieldChange::Focus);
                cx.notify();
            }),
            cx.on_blur(&focus, window, |_, _, cx| {
                cx.emit(FieldChange::Blur);
                cx.notify();
            }),
        ];
        Self {
            draft: Draft::new(&single_line(value)),
            focus,
            placeholder: String::new(),
            disabled: false,
            invalid: false,
            code: false,
            secret: Secret::Plain,
            layout: None,
            selecting: false,
            offset: px(0.),
            _focus_events: events,
        }
    }

    /// Unsaved text, never the saved preview.
    pub fn value(&self) -> &str {
        self.draft.text()
    }

    /// Set controlled text without dispatching a user change.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        if value != self.value() {
            self.draft = Draft::new(&single_line(value));
            self.offset = px(0.);
            self.mask();
            cx.notify();
        }
    }

    /// Set the rendered field attributes. No value or selection is changed.
    pub fn configure(
        &mut self,
        placeholder: String,
        disabled: bool,
        invalid: bool,
        code: bool,
        cx: &mut Context<Self>,
    ) {
        if (
            self.placeholder.as_str(),
            self.disabled,
            self.invalid,
            self.code,
        ) != (placeholder.as_str(), disabled, invalid, code)
        {
            self.placeholder = placeholder;
            self.disabled = disabled;
            self.invalid = invalid;
            self.code = code;
            cx.notify();
        }
    }

    fn mask(&mut self) {
        if let Secret::Draft { revealed } = &mut self.secret {
            *revealed = false;
        }
    }

    fn display_text(&self) -> String {
        if let Secret::Saved { preview, .. } = &self.secret {
            return preview.clone();
        }
        if self.draft.text().is_empty() {
            return self.placeholder.clone();
        }
        if matches!(self.secret, Secret::Draft { revealed: false }) {
            return "•".repeat(self.draft.text().chars().count());
        }
        self.draft.text().to_owned()
    }

    fn edited(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            if matches!(self.secret, Secret::Saved { .. }) {
                self.secret = Secret::Draft { revealed: false };
            }
            self.mask();
            cx.emit(FieldChange::Changed);
        }
        cx.notify();
    }

    fn select_at(&mut self, position: Point<Pixels>, extend: bool, cx: &mut Context<Self>) {
        if let Some(layout) = &self.layout {
            self.draft.select_to(layout.index(position), extend);
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.draft.is_composing() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let mac = cfg!(target_os = "macos");
        let shortcut = if mac {
            mods.platform && !mods.control
        } else {
            mods.control && !mods.platform
        };
        let plain = !mods.alt && !mods.control && !mods.platform;
        let word = if mac {
            mods.alt && !mods.control && !mods.platform
        } else {
            shortcut && !mods.alt
        };
        let saved = matches!(self.secret, Secret::Saved { .. });
        let clipboard = matches!(
            self.secret,
            Secret::Plain | Secret::Draft { revealed: true }
        );
        let motion = |left| match (left, word, mac && shortcut) {
            (true, true, _) => Motion::WordLeft,
            (false, true, _) => Motion::WordRight,
            (true, _, true) => Motion::LineStart,
            (false, _, true) => Motion::LineEnd,
            (true, _, _) => Motion::Left,
            (false, _, _) => Motion::Right,
        };
        let mut changed = false;
        match key {
            "left" | "right" if plain || word || (mac && shortcut && !mods.alt) => {
                self.draft.move_caret(motion(key == "left"), mods.shift)
            }
            "home" | "end" if plain || shortcut => self.draft.move_caret(
                if key == "home" {
                    Motion::LineStart
                } else {
                    Motion::LineEnd
                },
                mods.shift,
            ),
            "backspace" | "delete" if plain || word => {
                if matches!(
                    self.secret,
                    Secret::Saved {
                        clearable: true,
                        ..
                    }
                ) {
                    self.secret = Secret::Draft { revealed: false };
                    cx.emit(FieldChange::ClearSaved);
                } else if !saved {
                    changed = self.draft.delete(motion(key == "backspace"));
                }
            }
            "a" if shortcut && !mods.alt => self.draft.select_all(),
            "c" | "x" if shortcut && !mods.alt => {
                let selection = self.draft.selection();
                if clipboard && !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.value()[selection].to_owned(),
                    ));
                    if key == "x" {
                        changed = self.draft.insert("");
                    }
                }
            }
            "v" if shortcut && !mods.alt => {
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    changed = self.draft.insert(&single_line(&value));
                }
            }
            "z" if shortcut && !mods.alt => {
                changed = if mods.shift {
                    self.draft.redo()
                } else {
                    self.draft.undo()
                }
            }
            "y" if !mac && shortcut && !mods.alt => changed = self.draft.redo(),
            "enter" if plain => cx.emit(FieldChange::Enter),
            _ => return,
        }
        self.edited(changed, cx);
        cx.stop_propagation();
    }
}

fn single_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect()
}

impl EventEmitter<FieldChange> for FieldInput {}

impl Focusable for FieldInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FieldInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let reserve = if matches!(self.secret, Secret::Draft { .. })
            && !self.value().is_empty()
            && !self.disabled
        {
            40.
        } else {
            10.
        };
        let mut element = div()
            .id("settings-field")
            .flex()
            .items_center()
            .w_full()
            .min_w(px(0.))
            .h(px(32.))
            .pl(px(10.))
            .pr(px(reserve))
            .border(px(0.5))
            .rounded(px(radius::MD))
            .border_color(if self.invalid {
                p.alias_state_error_primary
            } else {
                p.alias_border_l4
            })
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .text_size(px(if self.code { 13. } else { 14. }))
            .line_height(px(22.));
        if self.code {
            element = element.font_family(dsh_ui_prelude::theme::CODE_FAMILY_STACK[0]);
        }
        if self.disabled {
            element = element.opacity(0.6);
        } else {
            element = element
                .track_focus(&self.focus)
                .focus(move |s| s.border_color(p.alias_state_business_primary))
                .cursor(CursorStyle::IBeam)
                .on_key_down(cx.listener(Self::key_down))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                        this.focus.focus(window);
                        if e.click_count >= 3 {
                            this.draft.select_all();
                            cx.notify();
                        } else if e.click_count == 2 {
                            this.select_at(e.position, false, cx);
                            this.draft.move_caret(Motion::WordLeft, false);
                            this.draft.move_caret(Motion::WordRight, true);
                            cx.notify();
                        } else {
                            this.select_at(e.position, e.modifiers.shift, cx);
                        }
                        this.selecting = true;
                    }),
                )
                .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                    if this.selecting {
                        this.select_at(e.position, true, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.selecting = false),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.selecting = false),
                );
        }
        element.child(FieldElement(cx.entity()))
    }
}

struct FieldLayout {
    line: ShapedLine,
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
    boundaries: Option<Vec<usize>>,
    empty: bool,
}

impl FieldLayout {
    fn x(&self, original: usize) -> Pixels {
        let index = self.boundaries.as_ref().map_or(original, |b| {
            b.binary_search(&original)
                .unwrap_or_else(|at| at.saturating_sub(1))
                * "•".len()
        });
        self.origin.x + self.line.x_for_index(if self.empty { 0 } else { index })
    }

    fn index(&self, position: Point<Pixels>) -> usize {
        if self.empty {
            return 0;
        }
        let idx = self.line.closest_index_for_x(position.x - self.origin.x);
        self.boundaries
            .as_ref()
            .map_or(idx, |b| b[(idx / "•".len()).min(b.len() - 1)])
    }
}

struct FieldElement(Entity<FieldInput>);

impl IntoElement for FieldElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for FieldElement {
    type RequestLayoutState = ();
    type PrepaintState = FieldLayout;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), px(22.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> FieldLayout {
        let input = self.0.read(cx);
        let empty = input.value().is_empty();
        let text = single_line(&input.display_text());
        let boundaries = (!empty && matches!(input.secret, Secret::Draft { revealed: false }))
            .then(|| {
                let mut out: Vec<_> = input
                    .value()
                    .char_indices()
                    .map(|(index, _)| index)
                    .collect();
                out.push(input.value().len());
                out
            });
        let style = window.text_style();
        let color = if empty && !matches!(input.secret, Secret::Saved { .. }) {
            cx.theme().palette.alias_label_tertiary.into()
        } else {
            style.color
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.draft.marked() {
            Some(marked) if boundaries.is_none() && !empty => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..run
                },
            ],
            _ => vec![run],
        };
        let line = window.text_system().shape_line(
            text.into(),
            px(if input.code { 13. } else { 14. }),
            &runs,
            None,
        );
        let mut layout = FieldLayout {
            line,
            origin: bounds.origin,
            bounds,
            boundaries,
            empty,
        };
        if !empty {
            let caret = layout.x(input.draft.caret()) - bounds.left();
            let width = (bounds.size.width - px(1.)).max(px(0.));
            let mut offset = input.offset.min((layout.line.width - width).max(px(0.)));
            if caret < offset {
                offset = caret;
            }
            if caret > offset + width {
                offset = caret - width;
            }
            layout.origin.x -= offset;
        }
        layout
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut FieldLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.0.read(cx);
        let focus = input.focus.clone();
        let focused = !input.disabled && focus.is_focused(window);
        let selection = input.draft.selection();
        if focused {
            window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        }
        let palette = cx.theme().palette;
        let color = window.text_style().color;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            if focused && !selection.is_empty() {
                let a = layout.x(selection.start);
                let b = layout.x(selection.end);
                window.paint_quad(fill(
                    Bounds::new(
                        point(a.min(b), bounds.top()),
                        size((b - a).abs(), bounds.size.height),
                    ),
                    palette.alias_bg_document_selection,
                ));
            }
            let _ = layout
                .line
                .paint(layout.origin, bounds.size.height, window, cx);
            if focused && selection.is_empty() {
                let x = layout.x(selection.start);
                window.paint_quad(fill(
                    Bounds::new(
                        point(x, bounds.top() + px(2.)),
                        size(px(1.), bounds.size.height - px(4.)),
                    ),
                    color,
                ));
            }
        });
        self.0.update(cx, |input, _| {
            input.offset = bounds.left() - layout.origin.x;
            input.layout = Some(FieldLayout {
                line: layout.line.clone(),
                origin: layout.origin,
                bounds,
                boundaries: layout.boundaries.clone(),
                empty: layout.empty,
            });
        });
    }
}

impl EntityInputHandler for FieldInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.draft.range_from_utf16(range);
        let utf16 = self.draft.range_to_utf16(range.clone());
        *adjusted = Some(utf16.clone());
        Some(
            if matches!(
                self.secret,
                Secret::Plain | Secret::Draft { revealed: true }
            ) {
                self.value()[range].to_owned()
            } else {
                "•".repeat(utf16.len())
            },
        )
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.draft.range_to_utf16(self.draft.selection()),
            reversed: self.draft.selection_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.draft
            .marked()
            .map(|range| self.draft.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.finish_composition();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.draft.commit_text(range, &single_line(text));
        self.edited(changed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = self.draft.mark_text(range, &single_line(text), selection);
        self.edited(changed, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.draft.range_from_utf16(range);
        let a = layout.x(range.start);
        let b = layout.x(range.end);
        Some(Bounds::new(
            point(a.min(b), layout.bounds.top()),
            size((a - b).abs().max(px(1.)), layout.bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        layout.bounds.localize(&position)?;
        Some(self.draft.utf16_offset(layout.index(position)))
    }
}

/// A credential editor; saved values enter only as masked placeholders.
pub struct ApiKeyField {
    input: Entity<FieldInput>,
    reveal: FocusHandle,
    _subscription: gpui::Subscription,
}

impl ApiKeyField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut field = FieldInput::new("", window, cx);
            field.secret = Secret::Draft { revealed: false };
            field
        });
        let subscription = cx.subscribe(&input, |_, _, event, cx| {
            cx.emit(*event);
            cx.notify();
        });
        Self {
            input,
            reveal: cx.focus_handle().tab_stop(true),
            _subscription: subscription,
        }
    }

    pub fn value<'a>(&self, cx: &'a App) -> &'a str {
        self.input.read(cx).value()
    }

    /// Reconfigure for a saved key without admitting stored credential bytes into the field.
    pub fn set_saved_preview(&self, preview: Option<(String, bool)>, cx: &mut App) {
        self.input.update(cx, |field, cx| {
            field.set_value("", cx);
            field.secret = preview
                .map_or(Secret::Draft { revealed: false }, |(preview, clearable)| {
                    Secret::Saved { preview, clearable }
                });
            cx.notify();
        });
    }

    pub fn configure(&self, placeholder: String, disabled: bool, invalid: bool, cx: &mut App) {
        self.input.update(cx, |field, cx| {
            field.configure(placeholder, disabled, invalid, false, cx)
        });
    }
}

impl EventEmitter<FieldChange> for ApiKeyField {}

impl Focusable for ApiKeyField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for ApiKeyField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = self.input.read(cx);
        let shown = match field.secret {
            Secret::Draft { revealed } if !field.disabled && !field.value().is_empty() => {
                Some(revealed)
            }
            _ => None,
        };
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let field = self.input.clone();
        div()
            .relative()
            .child(self.input.clone())
            .children(shown.map(|shown| {
                let title = copy.text(if shown { "keyHide" } else { "keyReveal" });
                control(title, &self.reveal, false, cx, move |_, cx| {
                    field.update(cx, |field, cx| {
                        if let Secret::Draft { revealed } = &mut field.secret {
                            *revealed = !*revealed;
                        }
                        cx.notify();
                    });
                })
                .size(px(32.))
                .absolute()
                .top(px(0.))
                .right(px(1.))
                .text_color(p.alias_label_secondary)
                .hover(move |s| s.text_color(p.alias_label_primary))
                .child(
                    icon(if shown {
                        "eye-off-outline"
                    } else {
                        "eye-outline"
                    })
                    .size(14.)
                    .color(p.alias_label_secondary),
                )
            }))
    }
}

pub(crate) fn control(
    id: impl Into<gpui::SharedString>,
    focus: &FocusHandle,
    disabled: bool,
    cx: &App,
    fire: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut node = div().id(id.into()).flex().items_center().justify_center();
    if disabled {
        return node.opacity(0.4);
    }
    let fire = Rc::new(fire);
    let click = fire.clone();
    let handle = focus.clone();
    node = node
        .track_focus(focus)
        .cursor_pointer()
        .focus_ring(cx)
        .on_click(move |_, window, cx| {
            handle.focus(window);
            click(window, cx);
        })
        .on_key_down(move |e, window, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "space") && !e.is_held {
                cx.stop_propagation();
                fire(window, cx);
            }
        });
    node
}

pub(crate) fn button(
    label: String,
    focus: &FocusHandle,
    disabled: bool,
    primary: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let node = control(label.clone(), focus, disabled, cx, action)
        .h(px(36.))
        .px(px(14.))
        .rounded(px(radius::MD))
        .text_size(px(14.))
        .line_height(px(22.))
        .child(label);
    if primary {
        let node = node
            .bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_foreground);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_button_primary_hover))
        }
    } else {
        let node = node
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(p.alias_label_primary);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_interactive_bg_hover_solid))
        }
    }
}

/// Shared provider actions; dismiss stays enabled on a read-only card.
pub fn editor_footer(
    copy: ModelsCopy,
    labels: (&str, &str, &str),
    busy: bool,
    submit_disabled: bool,
    actions: [(&FocusHandle, Rc<dyn Fn(&mut Window, &mut App)>); 2],
    cx: &App,
) -> Div {
    let [(cancel_focus, cancel), (submit_focus, submit)] = actions;
    let (cancel_label, submit_label, busy_label) = labels;
    div()
        .flex()
        .justify_end()
        .gap(px(8.))
        .child(button(
            copy.text(cancel_label),
            cancel_focus,
            busy,
            false,
            cx,
            move |w, c| cancel(w, c),
        ))
        .child(button(
            copy.text(if busy { busy_label } else { submit_label }),
            submit_focus,
            submit_disabled,
            true,
            cx,
            move |w, c| submit(w, c),
        ))
}

pub(crate) fn label(text: String, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
}

pub(crate) fn error(text: String, cx: &App) -> Div {
    label(text, cx).text_color(cx.theme().palette.alias_state_error_primary)
}

pub(crate) fn field(text: String, input: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .gap(px(6.))
        .child(
            label(text, cx)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(cx.theme().palette.alias_label_secondary),
        )
        .child(input)
}

pub(crate) fn check(
    text: String,
    focus: &FocusHandle,
    checked: bool,
    disabled: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mark = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(px(4.))
        .border(px(1.))
        .border_color(if checked {
            p.alias_state_business_primary
        } else {
            p.alias_border_l3
        })
        .when(checked, |node| {
            node.bg(p.alias_state_business_primary).child(
                icon("check-outline")
                    .size(12.)
                    .color(p.alias_label_primary_foreground),
            )
        });
    control(text.clone(), focus, disabled, cx, action)
        .gap(px(8.))
        .justify_start()
        .text_size(px(13.))
        .line_height(px(20.))
        .child(mark)
        .child(text)
}

pub(crate) struct SelectInput {
    focus: FocusHandle,
    options: Vec<(String, String)>,
    value: String,
    disabled: bool,
    active: Option<usize>,
    _blur: gpui::Subscription,
}

#[derive(Clone)]
pub(crate) struct Selected(pub String);

impl EventEmitter<Selected> for SelectInput {}

impl SelectInput {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let blur = cx.on_blur(&focus, window, |view: &mut Self, _, cx| {
            if view.active.take().is_some() {
                cx.notify();
            }
        });
        Self {
            focus,
            options: Vec::new(),
            value: String::new(),
            disabled: false,
            active: None,
            _blur: blur,
        }
    }

    pub fn configure(
        &mut self,
        value: String,
        options: Vec<(String, String)>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) {
        if (self.value.as_str(), &self.options, self.disabled)
            != (value.as_str(), &options, disabled)
        {
            self.value = value;
            self.options = options;
            self.disabled = disabled;
            if disabled || self.active.is_some_and(|index| index >= self.options.len()) {
                self.active = None;
            }
            cx.notify();
        }
    }

    fn selected(&self) -> usize {
        self.options
            .iter()
            .position(|(value, _)| *value == self.value)
            .unwrap_or_default()
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = None;
        if let Some((value, _)) = self.options.get(index) {
            if *value != self.value {
                cx.emit(Selected(value.clone()));
            }
        }
        cx.notify();
    }
}

impl Render for SelectInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let current = self.selected();
        let title = self
            .options
            .get(current)
            .map(|(_, title)| title.clone())
            .unwrap_or_default();
        let mut trigger = div()
            .id("select-input")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .max_w(px(240.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(22.))
            .child(div().min_w(px(0.)).truncate().child(title))
            .child(
                icon("chevron-down-outline")
                    .size(12.)
                    .color(gpui::rgb(0x81858c)),
            );
        if self.disabled || self.options.is_empty() {
            trigger = trigger.opacity(0.6);
        } else {
            trigger = trigger
                .track_focus(&self.focus)
                .cursor_pointer()
                .focus(move |s| s.border_color(p.alias_state_business_primary))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window);
                    this.active = if this.active.is_some() {
                        None
                    } else {
                        Some(current)
                    };
                    cx.notify();
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let current = this.active.unwrap_or_else(|| this.selected());
                    let last = this.options.len().saturating_sub(1);
                    match event.keystroke.key.as_str() {
                        "up" | "down" | "home" | "end" => {
                            let next = match event.keystroke.key.as_str() {
                                "up" => current.saturating_sub(1),
                                "down" => (current + 1).min(last),
                                "home" => 0,
                                _ => last,
                            };
                            if this.active.is_some() {
                                this.active = Some(next);
                            } else {
                                this.choose(next, cx);
                            }
                        }
                        "enter" | "space" => {
                            if this.active.is_some() {
                                this.choose(current, cx);
                            } else {
                                this.active = Some(current);
                            }
                        }
                        "escape" if this.active.is_some() => {
                            this.active = None;
                        }
                        "tab" if this.active.is_some() => {
                            this.active = None;
                            cx.notify();
                            return;
                        }
                        key if key.len() == 1
                            && !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control =>
                        {
                            let Some(index) = (1..=this.options.len())
                                .map(|step| (current + step) % this.options.len())
                                .find(|index| {
                                    this.options[*index].1.to_lowercase().starts_with(key)
                                })
                            else {
                                return;
                            };
                            if this.active.is_some() {
                                this.active = Some(index);
                            } else {
                                this.choose(index, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }));
        }
        let menu = self.active.map(|active| {
            let options = self.options.iter().enumerate().map(|(index, (_, title))| {
                div()
                    .id(("select-choice", index))
                    .cursor_pointer()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(radius::SM))
                    .truncate()
                    .when(index == active, |row| row.bg(p.alias_interactive_bg_hover))
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| view.choose(index, cx)))
                    .child(title.clone())
            });
            let body = div()
                .id("select-menu")
                .w(px(240.))
                .max_h(px(240.))
                .overflow_y_scroll()
                .occlude()
                .p(px(4.))
                .rounded(px(radius::MD))
                .bg(p.alias_bg_layer_2)
                .shadow(cx.theme().elevation_panel(p.alias_border_l3))
                .text_size(px(14.))
                .text_color(p.alias_label_primary)
                .children(options)
                .on_mouse_down_out(cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                    view.active = None;
                    cx.notify();
                }));
            div().absolute().top(px(34.)).left(px(0.)).child(
                gpui::deferred(
                    gpui::anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(2),
            )
        });
        div()
            .relative()
            .min_w(px(0.))
            .w_full()
            .child(trigger)
            .children(menu)
    }
}

pub(crate) struct Caption(pub String);

impl Render for Caption {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(320.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(radius::SM))
            .bg(p.alias_bg_layer_2)
            .shadow(cx.theme().elevation_panel(p.alias_border_l3))
            .text_color(p.alias_label_primary)
            .text_size(px(12.))
            .line_height(px(18.))
            .child(self.0.clone())
    }
}

pub(crate) fn tooltip(node: Stateful<Div>, text: String) -> Stateful<Div> {
    node.tooltip(move |_, cx| cx.new(|_| Caption(text.clone())).into())
}
