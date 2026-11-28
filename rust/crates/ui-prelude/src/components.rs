//! Keyboard, focus, scroll and window-chrome helpers shared by migrated components.

use gpui::{
    AnyElement, App, Div, ElementId, Global, InteractiveElement, IntoElement, ListState,
    MouseButton, ParentElement, ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window,
    WindowControlArea, div, prelude::FluentBuilder, px, relative,
};

use crate::icons::icon;
use crate::metrics::{radius, scrollbar};
use crate::theme::{ActiveTheme, Elevation, Theme};

/// Last input modality, replacing the web `data-input-modality` attribute so focus
/// rings appear only for keyboard navigation (`:focus-visible`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputModality {
    #[default]
    Pointer,
    Keyboard,
}

struct ModalityState(InputModality);
impl Global for ModalityState {}

impl InputModality {
    pub fn init(cx: &mut App) {
        cx.set_global(ModalityState(Self::Pointer));
    }

    pub fn current(cx: &App) -> Self {
        cx.try_global::<ModalityState>()
            .map_or(Self::Pointer, |s| s.0)
    }

    /// Record a modality change; returns whether it changed (callers re-render).
    pub fn set(cx: &mut App, modality: Self) -> bool {
        let changed = Self::current(cx) != modality;
        if changed {
            cx.set_global(ModalityState(modality));
        }
        changed
    }
}

/// `:focus-visible` ring for focusable elements.
pub trait FocusRing: InteractiveElement + Styled + Sized {
    /// Outward 2px ring when focused by keyboard.
    fn focus_ring(self, cx: &App) -> Self {
        if InputModality::current(cx) != InputModality::Keyboard {
            return self;
        }
        let ring = cx.theme().focus_ring();
        self.focus(move |style| style.shadow(vec![ring]))
    }

    /// Ring drawn inside the box (`outline-offset: -2px`) for controls flush with a clipping row.
    fn focus_ring_inset(self, cx: &App) -> Self {
        let keyboard = InputModality::current(cx) == InputModality::Keyboard;
        let color = cx.theme().focus_ring_color();
        let base = self
            .border(px(crate::metrics::focus::RING_WIDTH))
            .border_color(gpui::transparent_black());
        if keyboard {
            base.focus(move |style| style.border_color(color))
        } else {
            base
        }
    }
}

impl<T: InteractiveElement + Styled + Sized> FocusRing for T {}

/// Window drag behaviour for custom titlebar regions (`data-window-drag` / `-webkit-app-region: drag`).
pub trait WindowDragRegion: InteractiveElement + Sized {
    fn window_drag_region(self) -> Self {
        self.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else if cfg!(not(target_os = "windows")) {
                    window.start_window_move();
                }
            })
    }
}

impl<T: InteractiveElement + Sized> WindowDragRegion for T {}

/// 28px ghost icon button (`.iconButton`): label-secondary glyph, hover fill, 8px radius.
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    glyph_size: f32,
    cx: &App,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(crate::metrics::sidebar::ICON_BUTTON))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .text_color(p.alias_label_secondary)
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .active(move |s| s.bg(p.alias_interactive_bg_active))
        .child(icon(glyph).size(glyph_size))
}

/// Visual track and thumb of the primitive `Switch` (`Switch.module.css`).
/// Interaction, labelling and disabled state stay on the owning control.
pub fn switch_visual(checked: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .rounded(px(radius::PILL))
        .bg(if checked {
            p.alias_brand_primary
        } else {
            p.alias_border_l3
        })
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .child(
            div()
                .size(px(16.0))
                .rounded(px(radius::PILL))
                .bg(if checked {
                    p.alias_label_primary_foreground
                } else {
                    p.alias_switch_thumb
                }),
        )
}

/// Single-line text that ellipsizes instead of wrapping.
pub fn truncated(text: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

/// Vertical scroll region with the themed 5px overlay thumb (`scrollbar.css`).
/// `handle` must be kept by the owning view so the thumb tracks the offset across frames.
pub fn scroll_area(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    elevation: Elevation,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    scroll_area_rows(div().id(id).child(content), handle, elevation, cx)
}

/// Scroll area whose direct children can be revealed by index with `ScrollHandle::scroll_to_item`.
pub(crate) fn scroll_area_rows(
    scroller: Stateful<Div>,
    handle: &ScrollHandle,
    elevation: Elevation,
    cx: &App,
) -> Div {
    let theme: &Theme = cx.theme();
    let viewport = handle.bounds().size.height;
    let max = handle.max_offset().height;
    let thumb: Option<AnyElement> = (max > px(0.5) && viewport > px(0.0)).then(|| {
        let content_height = viewport + max;
        let ratio = (viewport / content_height).clamp(0.05, 1.0);
        let progress = (-handle.offset().y / max).clamp(0.0, 1.0);
        let thumb_color = theme.scrollbar_thumb(elevation, false);
        let thumb_hover = theme.scrollbar_thumb(elevation, true);
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(scrollbar::WIDTH))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .h(relative(ratio))
                    .top(relative(progress * (1.0 - ratio)))
                    .rounded(px(scrollbar::WIDTH))
                    .bg(thumb_color)
                    .hover(move |s| s.bg(thumb_hover)),
            )
            .into_any_element()
    });
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(
            scroller
                .flex()
                .flex_col()
                .size_full()
                .overflow_y_scroll()
                .track_scroll(handle),
        )
        .children(thumb)
}

/// Vertical variable-height virtualized list region with the same themed
/// overlay thumb as [`scroll_area`]. The [`ListState`] remains view-owned, so
/// item measurement and logical scroll anchors survive frames.
pub fn list_scroll_area(
    state: &ListState,
    elevation: Elevation,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    let theme: &Theme = cx.theme();
    let viewport = state.viewport_bounds().size.height;
    let max = state.max_offset_for_scrollbar().height;
    let thumb: Option<AnyElement> = (max > px(0.5) && viewport > px(0.0)).then(|| {
        let content_height = viewport + max;
        let ratio = (viewport / content_height).clamp(0.05, 1.0);
        let progress = (-state.scroll_px_offset_for_scrollbar().y / max).clamp(0.0, 1.0);
        let thumb_color = theme.scrollbar_thumb(elevation, false);
        let thumb_hover = theme.scrollbar_thumb(elevation, true);
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(scrollbar::WIDTH))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .h(relative(ratio))
                    .top(relative(progress * (1.0 - ratio)))
                    .rounded(px(scrollbar::WIDTH))
                    .bg(thumb_color)
                    .hover(move |s| s.bg(thumb_hover)),
            )
            .into_any_element()
    });
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(div().flex().flex_col().size_full().child(content))
        .children(thumb)
}

/// Re-render the owning view while a pointer scroll moves a [`scroll_area`].
pub fn notify_on_scroll(window: &mut Window) {
    window.refresh();
}
