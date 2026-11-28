//! GPUI controls that share the product palette and geometry.

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{self, App, ClickEvent, Div, ElementId, IntoElement, Stateful, Window, prelude::*},
    metrics::radius,
    px,
};

pub use dsh_ui_prelude::{
    components::{InputModality, icon_button, scroll_area, truncated},
    icons::{FishLogo, Icon, IconWeight, artwork, icon},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    #[default]
    Ghost,
    Outline,
    Toolbar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Small,
    #[default]
    Medium,
}

pub fn button(
    id: impl Into<ElementId>,
    kind: ButtonKind,
    size: ButtonSize,
    label: impl IntoElement,
    action: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let (h, lr, font_size, line_height, radius) = match size {
        ButtonSize::Small => (28., 10., 12., 18., radius::SM),
        ButtonSize::Medium => (36., 14., 14., 22., radius::MD),
    };
    let (ink, fill, hover, active) = match kind {
        ButtonKind::Primary => (
            p.alias_label_primary_foreground,
            p.alias_button_primary_fill.into(),
            p.alias_button_primary_hover,
            p.alias_button_primary_hover,
        ),
        ButtonKind::Ghost => (
            p.alias_label_primary,
            gpui::transparent_black(),
            p.alias_interactive_bg_hover,
            p.alias_interactive_bg_active,
        ),
        ButtonKind::Outline => (
            p.alias_label_primary,
            gpui::transparent_black(),
            p.alias_interactive_bg_hover,
            p.alias_interactive_bg_hover,
        ),
        ButtonKind::Toolbar => (
            p.alias_label_primary,
            p.alias_button_tool_bar_fill.into(),
            p.alias_button_tool_bar_hover,
            p.alias_button_tool_bar_hover,
        ),
    };
    let mut control = gpui::div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(px(h))
        .px(px(lr))
        .rounded(px(radius))
        .text_size(px(font_size))
        .line_height(px(line_height))
        .text_color(ink)
        .bg(fill)
        .child(label);
    if kind == ButtonKind::Outline {
        control = control.border(px(0.5)).border_color(p.alias_border_l3);
    }
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(active))
            .on_click(action),
        None => control.opacity(0.4),
    }
}

pub fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    label: impl IntoElement,
    action: Option<impl Fn(bool, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mark = gpui::div()
        .flex()
        .flex_none()
        .size(px(16.))
        .items_center()
        .justify_center()
        .border(px(0.5))
        .rounded(px(radius::XS))
        .border_color(if checked {
            p.alias_button_primary_fill
        } else {
            p.alias_border_l4
        })
        .bg(if checked {
            p.alias_button_primary_fill
        } else {
            p.alias_bg_layer_1
        })
        .text_color(p.alias_label_primary_foreground)
        .when(checked, |element| {
            element.child(icon("check-outline").size(12.))
        });
    let control = gpui::div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(p.alias_label_primary)
        .child(mark)
        .child(label);
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .on_click(move |_, window, cx| action(!checked, window, cx)),
        None => control.opacity(0.5),
    }
}

pub fn switch(
    id: impl Into<ElementId>,
    checked: bool,
    action: Option<impl Fn(bool, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = gpui::div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .rounded_full()
        .bg(if checked {
            p.alias_brand_primary
        } else {
            p.alias_border_l3
        })
        .when(checked, |element| element.justify_end())
        .child(gpui::div().size(px(16.)).rounded_full().bg(if checked {
            p.alias_label_primary_foreground
        } else {
            p.alias_switch_thumb
        }));
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .on_click(move |_, window, cx| action(!checked, window, cx)),
        None => control.opacity(0.5),
    }
}

pub fn menu_surface(theme: &dsh_ui_prelude::Theme, compact: bool) -> Div {
    gpui::div()
        .flex()
        .flex_col()
        .p(px(4.))
        .rounded(px(if compact { radius::MD } else { radius::LG }))
        .bg(theme.palette.menu_surface_fill)
        .shadow(theme.elevation_soft(theme.palette.alias_border_l3))
        .text_color(theme.palette.alias_label_primary)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeTime {
    Now,
    Minutes(u64),
    Hours(u64),
    Days(u64),
    Months(u64),
    Years(u64),
}

pub fn relative_time(at_ms: i64, now_ms: i64) -> RelativeTime {
    let elapsed = now_ms.saturating_sub(at_ms).max(0) as u64;
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    if elapsed < MINUTE {
        RelativeTime::Now
    } else if elapsed < HOUR {
        RelativeTime::Minutes(elapsed / MINUTE)
    } else if elapsed < DAY {
        RelativeTime::Hours(elapsed / HOUR)
    } else if elapsed < 30 * DAY {
        RelativeTime::Days(elapsed / DAY)
    } else if elapsed < 365 * DAY {
        RelativeTime::Months(elapsed / (30 * DAY))
    } else {
        RelativeTime::Years(elapsed / (365 * DAY))
    }
}

pub fn file_size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    let (unit, denominator) = if bytes < (1 << 20) {
        ("KB", 1 << 10)
    } else if bytes < (1 << 30) {
        ("MB", 1 << 20)
    } else {
        ("GB", 1 << 30)
    };
    if bytes < 10 * denominator {
        let tenths = (bytes * 10 + denominator / 2) / denominator;
        format!("{}.{}{unit}", tenths / 10, tenths % 10)
    } else {
        let rounded = (u128::from(bytes) + u128::from(denominator / 2)) / u128::from(denominator);
        format!("{rounded}{unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_keeps_unit_boundaries_and_future_dates() {
        assert_eq!(file_size_text(1023), "1023B");
        assert_eq!(file_size_text(1024), "1.0KB");
        assert_eq!(file_size_text(10_240), "10KB");
        assert_eq!(relative_time(500, 499), RelativeTime::Now);
        assert_eq!(relative_time(0, 60_000), RelativeTime::Minutes(1));
        assert_eq!(relative_time(0, 365 * 86_400_000), RelativeTime::Years(1));
    }
}

pub mod file_type;
pub mod generated_code_artwork;
pub mod geometry;
pub mod hover;
pub mod search;
pub mod styles;

pub use file_type::*;
pub use geometry::*;
pub use hover::*;
pub use search::*;
pub use styles::{JsonTreeColors, json_tree, menu, shadow_lv3};
