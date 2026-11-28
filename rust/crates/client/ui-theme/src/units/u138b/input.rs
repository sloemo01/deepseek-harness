//! Single-line text field for the font-family rows, mirroring the oracle's
//! `Input` usage: uncontrolled draft seeded from the persisted list, commit
//! on blur or Enter (IME composition never commits), `maxLength` 200,
//! spellcheck and autocomplete off. Editing internals follow the same
//! shaped-line/caret/IME pattern as the other native single-line seats.

use std::ops::Range;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    composer::{Draft, Motion},
    div,
    gpui::{
        self, App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId,
        ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
        GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId, MouseButton, Pixels, Point,
        Render, ShapedLine, Style, Styled, TextRun, UTF16Selection, UnderlineStyle, Window, fill,
        point, prelude::*, size,
    },
    px,
};

/// `--dsw-radius-md` — field chrome radius (the Input primitive's rounding).
use dsh_ui_prelude::metrics::radius;

/// `maxLength` of the oracle field.
pub const MAX_LENGTH: usize = 200;

/// Field notifications; the row commits on `Enter` and `Blur`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FamilyFieldEvent {
    Changed,
    Enter,
    Blur,
}

pub fn single_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect()
}

/// Single-line editing seat with IME, clipboard, selection painting and the
/// persisted-list reset semantics of the oracle (`key={value}` remounts the
/// field when the persisted list changes — [`Self::set_value`]).
pub struct FamilyFieldInput {
    draft: Draft,
    placeholder: String,
    focus: FocusHandle,
    layout: Option<FieldLayout>,
    selecting: bool,
    offset: Pixels,
    _focus_events: [gpui::Subscription; 2],
}

impl FamilyFieldInput {
    pub fn new(value: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let events = [
            cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
            cx.on_blur(&focus, window, |_, _, cx| {
                cx.emit(FamilyFieldEvent::Blur);
                cx.notify();
            }),
        ];
        Self {
            draft: Draft::new(&single_line(value)),
            focus,
            placeholder: String::new(),
            layout: None,
            selecting: false,
            offset: px(0.),
            _focus_events: events,
        }
    }

    pub fn value(&self) -> &str {
        self.draft.text()
    }

    /// Controlled reset matching the oracle's keyed remount.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        if value != self.value() {
            self.draft = Draft::new(&single_line(value));
            self.offset = px(0.);
            cx.notify();
        }
    }

    pub fn set_placeholder(&mut self, placeholder: String, cx: &mut Context<Self>) {
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    fn display_text(&self) -> String {
        if self.draft.text().is_empty() {
            self.placeholder.clone()
        } else {
            self.draft.text().to_owned()
        }
    }

    fn insert_bounded(&mut self, text: &str) -> bool {
        let mut changed = self.draft.insert(&single_line(text));
        if self.value().chars().count() > MAX_LENGTH {
            let truncated: String = self.value().chars().take(MAX_LENGTH).collect();
            let caret = truncated.len();
            self.draft = Draft::new(&truncated);
            self.draft.select_to(caret, false);
            changed = true;
        }
        changed
    }

    fn edited(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            cx.emit(FamilyFieldEvent::Changed);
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
        if self.draft.is_composing() {
            // Some IMEs report composition only through keyCode 229; while a
            // composition runs, Enter belongs to the IME, never to the commit.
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
                    changed = self.insert_bounded(&value);
                }
            }
            "z" if shortcut && !mods.alt => {
                changed = if mods.shift {
                    self.draft.redo()
                } else {
                    self.draft.undo()
                };
            }
            "y" if !mac && shortcut && !mods.alt => changed = self.draft.redo(),
            "enter" if plain => cx.emit(FamilyFieldEvent::Enter),
            _ => return,
        }
        self.edited(changed, cx);
        cx.stop_propagation();
    }
}

impl EventEmitter<FamilyFieldEvent> for FamilyFieldInput {}

impl Focusable for FamilyFieldInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FamilyFieldInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .id("font-family-field")
            .flex()
            .items_center()
            .w_full()
            .min_w(px(0.))
            .h(px(36.))
            .px(px(10.))
            .border(px(0.5))
            .rounded(px(radius::MD))
            .border_color(p.alias_border_l4)
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(22.))
            .track_focus(&self.focus)
            .focus_ring(cx)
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
            )
            .child(FieldElement(cx.entity()))
    }
}

struct FieldLayout {
    line: ShapedLine,
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
    empty: bool,
}

impl FieldLayout {
    fn x(&self, index: usize) -> Pixels {
        self.origin.x + self.line.x_for_index(if self.empty { 0 } else { index })
    }

    fn index(&self, position: Point<Pixels>) -> usize {
        if self.empty {
            return 0;
        }
        self.line.closest_index_for_x(position.x - self.origin.x)
    }
}

struct FieldElement(Entity<FamilyFieldInput>);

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
            size: size(gpui::relative(1.).into(), px(22.).into()),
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
            .shape_line(text.into(), px(14.), &runs, None);
        let mut layout = FieldLayout {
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
        layout: &mut FieldLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.0.read(cx);
        let focus = input.focus.clone();
        let focused = focus.is_focused(window);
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
                empty: layout.empty,
            });
        });
    }
}

impl EntityInputHandler for FamilyFieldInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.draft.range_from_utf16(range);
        *adjusted = Some(self.draft.range_to_utf16(range.clone()));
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
        let mut changed = self.draft.commit_text(range, &single_line(text));
        // maxLength enforcement: the field never holds more than 200 chars.
        if self.value().chars().count() > MAX_LENGTH {
            let truncated: String = self.value().chars().take(MAX_LENGTH).collect();
            let caret = truncated.len();
            self.draft = Draft::new(&truncated);
            self.draft.select_to(caret, false);
            changed = true;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_strips_newlines() {
        assert_eq!(single_line("a\nb\rc"), "abc");
    }

    #[test]
    fn max_length_is_the_oracle_limit() {
        assert_eq!(MAX_LENGTH, 200);
    }
}
