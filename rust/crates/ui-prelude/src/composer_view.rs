use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, div, fill, point, px, relative, size,
};

use super::{Draft, EnterAction, EnterGesture, Motion};
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerInputEvent {
    DraftChanged,
    Submit { modified: bool },
}

type DraftGate = Box<dyn FnMut(&Draft) -> bool>;

/// Focusable plain-text input. The owner decides if submission is available,
/// handles submit events, and decides when to clear or replace the draft.
pub struct ComposerInput {
    draft: Draft,
    focus: FocusHandle,
    placeholder: SharedString,
    layout: Option<DraftLayout>,
    mouse_selecting: bool,
    preferred_x: Option<Pixels>,
    can_submit: DraftGate,
    claim_enter: DraftGate,
}

impl ComposerInput {
    pub fn new(draft: Draft, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            draft,
            focus: cx.focus_handle(),
            placeholder: placeholder.into(),
            layout: None,
            mouse_selecting: false,
            preferred_x: None,
            can_submit: Box::new(|draft| !draft.text().trim().is_empty()),
            claim_enter: Box::new(|_| false),
        }
    }

    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    pub fn set_draft(&mut self, draft: Draft, cx: &mut Context<Self>) {
        self.draft = draft;
        self.edited(true, cx);
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn set_can_submit(&mut self, gate: impl FnMut(&Draft) -> bool + 'static) {
        self.can_submit = Box::new(gate);
    }

    /// Return true after handling Enter in an open completion or command menu.
    pub fn set_enter_arbitration(&mut self, claim: impl FnMut(&Draft) -> bool + 'static) {
        self.claim_enter = Box::new(claim);
    }

    fn edited(&mut self, changed: bool, cx: &mut Context<Self>) {
        self.preferred_x = None;
        if changed {
            self.layout = None;
            cx.emit(ComposerInputEvent::DraftChanged);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "enter" {
            let mut gesture = EnterGesture {
                shift: mods.shift,
                control: mods.control,
                command: mods.platform,
                alt: mods.alt,
                composing: self.draft.is_composing(),
                repeat: event.is_held,
                ..EnterGesture::default()
            };
            if gesture.resolve() == EnterAction::Consume {
                gesture.claimed_by_overlay = (self.claim_enter)(&self.draft);
                if !gesture.claimed_by_overlay && !gesture.repeat {
                    gesture.can_submit = (self.can_submit)(&self.draft);
                }
            }
            match gesture.resolve() {
                EnterAction::Pass => return,
                EnterAction::Consume => {}
                EnterAction::Newline => {
                    let changed = self.draft.insert("\n");
                    self.edited(changed, cx);
                }
                EnterAction::Submit { modified } => {
                    cx.emit(ComposerInputEvent::Submit { modified })
                }
            }
        } else {
            if self.draft.is_composing() {
                return;
            }
            let mac = cfg!(target_os = "macos");
            let shortcut = if mac {
                mods.platform && !mods.control
            } else {
                mods.control && !mods.platform
            };
            let word = if mac {
                mods.alt && !mods.control && !mods.platform
            } else {
                shortcut && !mods.alt
            };
            let plain = !mods.alt && !mods.control && !mods.platform;
            let horizontal = |left| match (left, word, mac && shortcut) {
                (true, true, _) => Motion::WordLeft,
                (false, true, _) => Motion::WordRight,
                (true, _, true) => Motion::LineStart,
                (false, _, true) => Motion::LineEnd,
                (true, _, _) => Motion::Left,
                (false, _, _) => Motion::Right,
            };
            let mut changed = false;
            let vertical = match key {
                "up" | "down" if plain => {
                    let Some(layout) = &self.layout else { return };
                    let Some(mut caret) = layout.position(self.draft.caret()) else {
                        return;
                    };
                    caret.x = *self.preferred_x.get_or_insert(caret.x);
                    caret.y += if key == "up" {
                        -layout.line_height
                    } else {
                        layout.line_height
                    };
                    self.draft.select_to(layout.index(caret), mods.shift);
                    cx.notify();
                    true
                }
                "left" | "right" if plain || word || (mac && shortcut && !mods.alt) => {
                    self.draft.move_caret(horizontal(key == "left"), mods.shift);
                    false
                }
                "home" | "end" if plain || (shortcut && !mods.alt) => {
                    let motion = match (key, shortcut) {
                        ("home", true) => Motion::DocumentStart,
                        ("home", false) => Motion::LineStart,
                        (_, true) => Motion::DocumentEnd,
                        _ => Motion::LineEnd,
                    };
                    self.draft.move_caret(motion, mods.shift);
                    false
                }
                "backspace" | "delete" if plain || word => {
                    changed = self.draft.delete(horizontal(key == "backspace"));
                    false
                }
                "a" if shortcut && !mods.alt && !mods.shift => {
                    self.draft.select_all();
                    false
                }
                "z" if shortcut && !mods.alt => {
                    changed = if mods.shift {
                        self.draft.redo()
                    } else {
                        self.draft.undo()
                    };
                    false
                }
                "y" if !mac && shortcut && !mods.alt && !mods.shift => {
                    changed = self.draft.redo();
                    false
                }
                "c" | "x" if shortcut && !mods.alt && !mods.shift => {
                    let selection = self.draft.selection();
                    if !selection.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.draft.text()[selection].to_owned(),
                        ));
                        if key == "x" {
                            changed = self.draft.delete(Motion::Left);
                        }
                    }
                    false
                }
                "v" if shortcut && !mods.alt && !mods.shift => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        changed = self.draft.insert(&text);
                    }
                    false
                }
                _ => return,
            };
            if !vertical {
                self.edited(changed, cx);
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.mouse_selecting = true;
        if let Some(layout) = &self.layout {
            self.draft
                .select_to(layout.index(event.position), event.modifiers.shift);
            self.edited(false, cx);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_selecting
            && event.pressed_button == Some(MouseButton::Left)
            && let Some(layout) = &self.layout
        {
            self.draft.select_to(layout.index(event.position), true);
            self.edited(false, cx);
        }
    }
}

impl EventEmitter<ComposerInputEvent> for ComposerInput {}

impl Focusable for ComposerInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ComposerInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut input = div()
            .w_full()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.mouse_selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.mouse_selecting = false),
            )
            .child(DraftElement(cx.entity()));
        if let Some(theme) = cx.try_global::<Theme>() {
            let text = theme.typography.composer();
            input = input
                .text_size(px(text.size))
                .line_height(px(text.line_height));
        }
        input
    }
}

impl EntityInputHandler for ComposerInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.draft.range_from_utf16(range);
        *adjusted = Some(self.draft.range_to_utf16(range.clone()));
        Some(self.draft.text()[range].to_owned())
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
        let changed = self.draft.commit_text(range, text);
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
        let changed = self.draft.mark_text(range, text, selection);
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
        let start = layout.position(range.start)?;
        let end = layout.position(range.end)?;
        let right = if start.y == end.y {
            start.x.max(end.x) + px(1.)
        } else {
            layout.bounds.right()
        };
        Some(Bounds::from_corners(
            point(start.x.min(right), start.y),
            point(right, start.y + layout.line_height),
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

struct DraftLayout {
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    rows: Vec<WrappedLine>,
    empty: bool,
}

impl DraftLayout {
    fn position(&self, index: usize) -> Option<Point<Pixels>> {
        if self.empty {
            return Some(self.bounds.origin);
        }
        let mut origin = self.bounds.origin;
        let mut offset = 0;
        for line in &self.rows {
            if index <= offset + line.len() {
                return line
                    .position_for_index(index - offset, self.line_height)
                    .map(|p| p + origin);
            }
            origin.y += line.size(self.line_height).height;
            offset += line.len() + 1;
        }
        None
    }

    fn index(&self, mut position: Point<Pixels>) -> usize {
        if self.empty || position.y < self.bounds.top() {
            return 0;
        }
        position = position - self.bounds.origin;
        let mut offset = 0;
        for line in &self.rows {
            let height = line.size(self.line_height).height;
            if position.y < height {
                return offset
                    + line
                        .closest_index_for_position(position, self.line_height)
                        .unwrap_or_else(|index| index);
            }
            position.y -= height;
            offset += line.len() + 1;
        }
        offset.saturating_sub(1)
    }

    fn paint_selection(&self, range: Range<usize>, color: Hsla, window: &mut Window) {
        let Some(start) = self.position(range.start) else {
            return;
        };
        let Some(end) = self.position(range.end) else {
            return;
        };
        let mut y = start.y;
        while y <= end.y {
            let left = if y == start.y {
                start.x
            } else {
                self.bounds.left()
            };
            let right = if y == end.y {
                end.x
            } else {
                self.bounds.right()
            };
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(left.min(right), y),
                    point(left.max(right), y + self.line_height),
                ),
                color,
            ));
            y += self.line_height;
        }
    }
}

struct DraftElement(Entity<ComposerInput>);

impl IntoElement for DraftElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for DraftElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<DraftLayout>;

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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.0.read(cx);
        let text: SharedString = if input.draft.text().is_empty() {
            input.placeholder.clone()
        } else {
            input.draft.text().to_owned().into()
        };
        let style = Style {
            size: size(relative(1.).into(), gpui::auto()),
            ..Style::default()
        };
        let text_style = window.text_style();
        let line_height = window.line_height();
        let run = text_run(&text, &text_style, text_style.color);
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let rows = window
                .text_system()
                .shape_text(
                    text.clone(),
                    font_size,
                    std::slice::from_ref(&run),
                    width,
                    None,
                )
                .unwrap_or_default();
            let (max_width, height) = rows.iter().fold((px(0.), px(0.)), |(w, h), row| {
                let row = row.size(line_height);
                (w.max(row.width), h + row.height)
            });
            size(
                width.unwrap_or(max_width),
                known.height.unwrap_or(height.max(line_height)),
            )
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.0.read(cx);
        let empty = input.draft.text().is_empty();
        let (text, color) = if empty {
            let mut muted = window.text_style().color;
            muted.a *= 0.5;
            (input.placeholder.clone(), muted)
        } else {
            (
                SharedString::from(input.draft.text().to_owned()),
                window.text_style().color,
            )
        };
        let text_style = window.text_style();
        let run = text_run(&text, &text_style, color);
        let runs = if let Some(marked) = input.draft.marked() {
            vec![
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
            ]
        } else {
            vec![run]
        };
        let rows = window
            .text_system()
            .shape_text(
                text,
                text_style.font_size.to_pixels(window.rem_size()),
                &runs,
                Some(bounds.size.width),
                None,
            )
            .ok()?
            .into_iter()
            .collect();
        Some(DraftLayout {
            bounds,
            line_height: window.line_height(),
            rows,
            empty,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.0.read(cx);
        let focus = input.focus.clone();
        let selection = input.draft.selection();
        let focused = focus.is_focused(window);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        let Some(layout) = layout.take() else { return };
        let style = window.text_style();
        let mut selection_color = style.color;
        selection_color.a *= 0.25;
        if let Some(theme) = cx.try_global::<Theme>() {
            selection_color = theme.palette.alias_bg_document_selection.into();
        }
        if !selection.is_empty() {
            layout.paint_selection(selection.clone(), selection_color, window);
        }
        let mut origin = bounds.origin;
        for row in &layout.rows {
            let _ = row.paint(
                origin,
                layout.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            origin.y += row.size(layout.line_height).height;
        }
        if focused
            && selection.is_empty()
            && let Some(caret) = layout.position(selection.start)
        {
            window.paint_quad(fill(
                Bounds::new(caret, size(px(1.), layout.line_height)),
                style.color,
            ));
        }
        self.0.update(cx, |input, _| input.layout = Some(layout));
    }
}

fn text_run(text: &str, style: &gpui::TextStyle, color: Hsla) -> TextRun {
    TextRun {
        len: text.len(),
        font: style.font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}
