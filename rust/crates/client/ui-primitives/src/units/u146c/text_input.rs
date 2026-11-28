//! The native single-line text editing seat behind `Input` and `SearchField`:
//! GPUI `EntityInputHandler` with IME composition, clipboard, selection, undo,
//! and platform shortcut semantics. Multi-line inline edits and the composer
//! are owned by their own units.

use std::ops::Range;

use dsh_ui_prelude::composer::{Draft, Motion};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyDownEvent, LayoutId, MouseButton, Pixels, Point, Render, ShapedLine, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, div, fill, point, relative, size,
};
use dsh_ui_prelude::{ActiveTheme, px};

/// Strip line endings: a single-line input never admits them, even from paste.
pub fn single_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect()
}

/// Native field notifications. Read the text on `Changed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    Changed,
    Enter,
    Blur,
    Focus,
}

/// Single-line GPUI editing seat with IME, clipboard and controlled display state.
pub struct TextInput {
    pub draft: Draft,
    pub placeholder: String,
    pub focus: FocusHandle,
    pub disabled: bool,
    /// Font size in px: 14 for `Input`, 13 for `SearchField` (their CSS).
    pub font_size: f32,
    pub layout: Option<InputLayout>,
    pub selecting: bool,
    pub offset: Pixels,
    _focus_events: [gpui::Subscription; 2],
}

impl TextInput {
    pub fn new(value: &str, font_size: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let events = [
            cx.on_focus(&focus, window, |_, _, cx| {
                cx.emit(TextInputEvent::Focus);
                cx.notify();
            }),
            cx.on_blur(&focus, window, |_, _, cx| {
                cx.emit(TextInputEvent::Blur);
                cx.notify();
            }),
        ];
        Self {
            draft: Draft::new(&single_line(value)),
            focus,
            placeholder: String::new(),
            disabled: false,
            font_size,
            layout: None,
            selecting: false,
            offset: px(0.),
            _focus_events: events,
        }
    }

    /// The current single-line text.
    pub fn value(&self) -> &str {
        self.draft.text()
    }

    /// Set controlled text without dispatching a user change.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        if value != self.value() {
            self.draft = Draft::new(&single_line(value));
            self.offset = px(0.);
            cx.notify();
        }
    }

    /// Set rendered attributes; no value or selection is changed.
    pub fn configure(&mut self, placeholder: String, disabled: bool, cx: &mut Context<Self>) {
        if self.placeholder != placeholder || self.disabled != disabled {
            self.placeholder = placeholder;
            self.disabled = disabled;
            cx.notify();
        }
    }

    pub(crate) fn display_text(&self) -> String {
        if self.draft.text().is_empty() {
            return self.placeholder.clone();
        }
        self.draft.text().to_owned()
    }

    pub(crate) fn edited(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            cx.emit(TextInputEvent::Changed);
        }
        cx.notify();
    }

    pub(crate) fn select_at(
        &mut self,
        position: Point<Pixels>,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(layout) = &self.layout {
            self.draft.select_to(layout.index(position), extend);
            cx.notify();
        }
    }

    pub(crate) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                changed = self.draft.delete(motion(key == "backspace"));
            }
            "a" if shortcut && !mods.alt => self.draft.select_all(),
            "c" | "x" if shortcut && !mods.alt => {
                let selection = self.draft.selection();
                if !selection.is_empty() {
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
            "enter" if plain => cx.emit(TextInputEvent::Enter),
            _ => return,
        }
        self.edited(changed, cx);
        cx.stop_propagation();
    }
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub struct InputLayout {
    pub line: ShapedLine,
    pub origin: Point<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub empty: bool,
}

impl InputLayout {
    pub(crate) fn x(&self, index: usize) -> Pixels {
        self.origin.x + self.line.x_for_index(if self.empty { 0 } else { index })
    }

    pub(crate) fn index(&self, position: Point<Pixels>) -> usize {
        if self.empty {
            return 0;
        }
        self.line.closest_index_for_x(position.x - self.origin.x)
    }
}

/// The custom painting element of a [`TextInput`]: text runs with IME
/// marked-text underline, selection highlight, caret, and horizontal scroll
/// tracking. Embed once inside the input's styled wrapper.
pub struct TextInputElement(pub Entity<TextInput>);

impl IntoElement for TextInputElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextInputElement {
    type RequestLayoutState = ();
    type PrepaintState = InputLayout;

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
    ) -> InputLayout {
        let input = self.0.read(cx);
        let empty = input.value().is_empty();
        let text = single_line(&input.display_text());
        let style = window.text_style();
        let color = if empty {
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
            Some(marked) if !empty => vec![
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
        let line = window
            .text_system()
            .shape_line(text.into(), px(input.font_size), &runs, None);
        let mut layout = InputLayout {
            line,
            origin: bounds.origin,
            bounds,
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
        layout: &mut InputLayout,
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
            input.layout = Some(InputLayout {
                line: layout.line.clone(),
                origin: layout.origin,
                bounds,
                empty: layout.empty,
            });
        });
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.draft.range_from_utf16(range);
        let utf16 = self.draft.range_to_utf16(range.clone());
        *adjusted = Some(utf16);
        Some(self.value()[range].to_owned())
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

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The bare editing seat paints only the text; wrappers (`Input`,
        // `SearchField`) own their chrome. Key handling lives here so every
        // embedding shares one editing behavior.
        div()
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(22.))
            .on_key_down(cx.listener(Self::key_down))
            .child(TextInputElement(cx.entity()))
    }
}

/// Wire the shared mouse editing gestures (click positioning, double/triple
/// click selection, drag selection) onto a wrapper element. The wrapper owns
/// its chrome; these handlers belong to the embedded seat either way.
pub fn text_input_mouse_handlers<E: InteractiveElement>(element: E, input: Entity<TextInput>) -> E {
    element
        .on_mouse_down(MouseButton::Left, {
            let input = input.clone();
            move |event: &gpui::MouseDownEvent, window, cx| {
                input.update(cx, |this, cx| {
                    if this.disabled {
                        return;
                    }
                    this.focus.focus(window);
                    if event.click_count >= 3 {
                        this.draft.select_all();
                        cx.notify();
                    } else if event.click_count == 2 {
                        this.select_at(event.position, false, cx);
                        this.draft.move_caret(Motion::WordLeft, false);
                        this.draft.move_caret(Motion::WordRight, true);
                        cx.notify();
                    } else {
                        this.select_at(event.position, event.modifiers.shift, cx);
                    }
                    this.selecting = true;
                });
            }
        })
        .on_mouse_move({
            let input = input.clone();
            move |event: &gpui::MouseMoveEvent, _, cx| {
                input.update(cx, |this, cx| {
                    if this.selecting {
                        this.select_at(event.position, true, cx);
                    }
                });
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let input = input.clone();
            move |_, _, cx| {
                input.update(cx, |this, _| this.selecting = false);
            }
        })
        .on_mouse_up_out(MouseButton::Left, {
            move |_, _, cx| {
                input.update(cx, |this, _| this.selecting = false);
            }
        })
}
