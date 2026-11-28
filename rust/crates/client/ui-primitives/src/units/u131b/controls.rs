//! Controlled primitive controls and their exact state/color/geometry rules.

use std::{
    cell::Cell,
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, App, ElementId, Hsla, IntoElement, SharedString,
        Styled, Window, canvas, point, prelude::*, px, relative,
    },
    icon,
    metrics::{motion, radius},
};

/// Equal-width controlled tab metadata. `label` is presentational and owned by the caller.
pub struct SegmentedTab {
    pub value: String,
    pub label: SegmentedLabel,
    pub id: String,
    pub panel_id: String,
}

impl SegmentedTab {
    pub fn text(
        value: impl Into<String>,
        label: impl Into<SharedString>,
        id: impl Into<String>,
        panel_id: impl Into<String>,
    ) -> Self {
        Self {
            value: value.into(),
            label: SegmentedLabel::Text(label.into()),
            id: id.into(),
            panel_id: panel_id.into(),
        }
    }
}

pub enum SegmentedLabel {
    Text(SharedString),
    Element(AnyElement),
}

impl IntoElement for SegmentedLabel {
    type Element = AnyElement;

    fn into_element(self) -> <SegmentedLabel as IntoElement>::Element {
        match self {
            Self::Text(text) => div().child(text).into_any_element(),
            Self::Element(element) => element,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SegmentedSize {
    Small,
    #[default]
    Medium,
}

/// Roving-tab keyboard navigation: Left/Right wrap and Home/End move to edges.
pub fn segmented_index_after_key(key: &str, index: usize, len: usize) -> Option<usize> {
    if len == 0 || index >= len {
        return None;
    }
    match key {
        "arrowleft" | "ArrowLeft" => Some((index + len - 1) % len),
        "arrowright" | "ArrowRight" => Some((index + 1) % len),
        "home" | "Home" => Some(0),
        "end" | "End" => Some(len - 1),
        _ => None,
    }
}

/// Render the controlled tab list. Panels remain caller-owned exactly as in the web contract.
pub fn segmented_tabs(
    items: Vec<SegmentedTab>,
    value: &str,
    on_change: Rc<dyn Fn(String, &mut Window, &mut App)>,
    size: SegmentedSize,
    cx: &App,
) -> gpui::Div {
    segmented_tabs_with_values(items, value, on_change, size, cx)
}

/// Fully exact controlled-keyboard form. Unlike [`segmented_tabs`] it receives all
/// values, so keyboard navigation selects the item at the oracle-computed index.
pub fn segmented_tabs_with_values(
    items: Vec<SegmentedTab>,
    value: &str,
    on_change: Rc<dyn Fn(String, &mut Window, &mut App)>,
    size: SegmentedSize,
    cx: &App,
) -> gpui::Div {
    let values = Rc::new(
        items
            .iter()
            .map(|item| item.value.clone())
            .collect::<Vec<_>>(),
    );
    let p = cx.theme().palette;
    let count = items.len().max(1);
    let selected = items
        .iter()
        .position(|item| item.value == value)
        .unwrap_or(0);
    let inset = match size {
        SegmentedSize::Small => 2.0,
        SegmentedSize::Medium => 4.0,
    };
    let tab_height = match size {
        SegmentedSize::Small => 30.0,
        SegmentedSize::Medium => 34.0,
    };
    let outer_radius = match size {
        SegmentedSize::Small => radius::MD + inset,
        SegmentedSize::Medium => radius::LG,
    };
    let fraction = 1.0 / count as f32;
    let mut root = div()
        .relative()
        .flex()
        .w_full()
        .p(px(inset))
        .rounded(px(outer_radius))
        .bg(p.alias_bg_module_platform)
        .child(
            div()
                .absolute()
                .top(px(inset))
                .bottom(px(inset))
                .left(relative(selected as f32 * fraction))
                .w(relative(fraction))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .rounded(px(radius::MD))
                .bg(p.alias_bg_layer_3),
        );
    for (index, item) in items.into_iter().enumerate() {
        let selected_item = item.value == value;
        let click_change = on_change.clone();
        let key_change = on_change.clone();
        let item_value = item.value.clone();
        let key_values = values.clone();
        root = root.child(
            div()
                .id(ElementId::Name(SharedString::from(item.id)))
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .h(px(tab_height))
                .px(px(12.0))
                .rounded(px(radius::MD))
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(if selected_item {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if selected_item {
                    p.alias_label_primary
                } else {
                    p.alias_label_secondary
                })
                .tab_index(if selected_item { 0 } else { -1 })
                .focus_ring_inset(cx)
                .cursor_pointer()
                .hover(move |style| style.text_color(p.alias_label_primary))
                .on_click(move |_, window, cx| click_change(item_value.clone(), window, cx))
                .on_key_down(move |event, window, cx| {
                    let Some(next) = segmented_index_after_key(
                        event.keystroke.key.as_str(),
                        index,
                        key_values.len(),
                    ) else {
                        return;
                    };
                    cx.stop_propagation();
                    key_change(key_values[next].clone(), window, cx);
                })
                .child(item.label),
        );
    }
    root
}

/** State semantic: green done / amber user-attention / tertiary-grey loading /
red error / neutral-grey idle. */
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StateDotState {
    Done,
    Warning,
    Ongoing,
    Error,
    Idle,
}

impl StateDotState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Warning => "warning",
            Self::Ongoing => "ongoing",
            Self::Error => "error",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateDotAppearance {
    #[default]
    Dot,
    Step,
}

pub fn state_dot_color(state: StateDotState, cx: &App) -> gpui::Rgba {
    let p = cx.theme().palette;
    match state {
        StateDotState::Done => p.alias_state_success_primary,
        StateDotState::Warning => p.alias_state_warn_primary,
        StateDotState::Ongoing => p.alias_label_tertiary,
        StateDotState::Error => p.alias_state_error_primary,
        StateDotState::Idle => p.alias_state_idle_primary,
    }
}

pub fn state_dot_edge(state: StateDotState, size: Option<f32>) -> f32 {
    size.unwrap_or(if state == StateDotState::Ongoing {
        14.0
    } else {
        10.0
    })
}

fn spinner_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn circle_point(
    bounds: gpui::Bounds<gpui::Pixels>,
    radius: f32,
    degrees: f32,
) -> gpui::Point<gpui::Pixels> {
    let radians = degrees.to_radians();
    point(
        bounds.origin.x + bounds.size.width / 2.0 + px(radius * radians.cos()),
        bounds.origin.y + bounds.size.height / 2.0 + px(radius * radians.sin()),
    )
}

fn paint_state_spinner(
    bounds: gpui::Bounds<gpui::Pixels>,
    progress: f32,
    reduced: bool,
    color: Hsla,
    window: &mut Window,
) {
    let width: f32 = bounds.size.width.into();
    let scale = width / 24.0;
    let radius = 9.5 * scale;
    let stroke = 2.0 * scale;
    let point_at = |degrees| circle_point(bounds, radius, degrees);
    let track_color = Hsla {
        a: color.a * 0.25,
        ..color
    };
    let mut track = gpui::PathBuilder::stroke(px(stroke));
    track.move_to(point_at(0.0));
    track.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        true,
        true,
        point_at(180.0),
    );
    track.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        true,
        true,
        point_at(360.0),
    );
    if let Ok(path) = track.build() {
        window.paint_path(path, track_color);
    }

    let circumference = 2.0 * std::f32::consts::PI * 9.5;
    let dash_units = if reduced {
        18.0
    } else {
        let eased = if progress < 0.5 {
            motion::cubic_bezier((0.42, 0.0, 0.58, 1.0), progress * 2.0)
        } else {
            1.0 - motion::cubic_bezier((0.42, 0.0, 0.58, 1.0), (progress - 0.5) * 2.0)
        };
        12.0 + 12.0 * eased
    };
    let arc_degrees = dash_units / circumference * 360.0;
    let center_degrees = if reduced {
        6.0 / circumference * 360.0
    } else {
        progress * 360.0 + 6.0 / circumference * 360.0
    };
    let start = center_degrees - arc_degrees / 2.0;
    let end = start + arc_degrees.min(359.999);
    let mut arc = gpui::PathBuilder::stroke(px(stroke));
    arc.move_to(point_at(start));
    arc.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        arc_degrees > 180.0,
        true,
        point_at(end),
    );
    if let Ok(path) = arc.build() {
        window.paint_path(path, color);
    }
    // Round line caps; GPUI's stroke builder does not expose cap style.
    for degrees in [start, end] {
        let center = point_at(degrees);
        let cap_radius = stroke / 2.0;
        let mut cap = gpui::PathBuilder::fill();
        cap.move_to(point(center.x + px(cap_radius), center.y));
        cap.arc_to(
            point(px(cap_radius), px(cap_radius)),
            px(0.0),
            true,
            true,
            point(center.x - px(cap_radius), center.y),
        );
        cap.arc_to(
            point(px(cap_radius), px(cap_radius)),
            px(0.0),
            true,
            true,
            point(center.x + px(cap_radius), center.y),
        );
        if let Ok(path) = cap.build() {
            window.paint_path(path, color);
        }
    }
}

fn static_spinner(edge: f32, reduced: bool, color: Hsla, progress: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            paint_state_spinner(bounds, progress, reduced, color, window);
        },
    )
    .size(px(edge))
    .flex_none()
}

/// Render the state dot. The ongoing spinner phase derives from one process-wide
/// epoch, the native equivalent of pinning CSS animations to document time zero.
pub fn state_dot(
    state: StateDotState,
    size: Option<f32>,
    appearance: StateDotAppearance,
    reduced_motion: bool,
    id: impl Into<ElementId>,
    cx: &App,
) -> AnyElement {
    let edge = state_dot_edge(state, size);
    let color: Hsla = state_dot_color(state, cx).into();
    if state == StateDotState::Ongoing {
        if reduced_motion {
            return static_spinner(edge, true, color, 0.0).into_any_element();
        }
        let progress = Rc::new(Cell::new(0.0_f32));
        let paint_progress = progress.clone();
        return canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                paint_state_spinner(bounds, paint_progress.get(), false, color, window);
            },
        )
        .size(px(edge))
        .flex_none()
        .with_animation(
            id.into(),
            Animation::new(Duration::from_millis(1500)).repeat(),
            move |element, _delta| {
                let elapsed = spinner_epoch().elapsed().as_secs_f32() % 1.5;
                progress.set(elapsed / 1.5);
                element
            },
        )
        .into_any_element();
    }

    let p = cx.theme().palette;
    if appearance == StateDotAppearance::Step {
        let filled = matches!(state, StateDotState::Done | StateDotState::Error);
        let mut element = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(edge))
            .rounded_full()
            .border(px(1.5))
            .border_color(match state {
                StateDotState::Done => p.alias_state_success_primary,
                StateDotState::Error => p.alias_state_error_primary,
                StateDotState::Warning => p.alias_state_warn_primary,
                _ => p.alias_label_tertiary,
            })
            .text_color(p.alias_label_primary_foreground);
        if filled {
            element = element.bg(color);
        }
        if state == StateDotState::Done {
            element = element.child(icon("check-outline").size(edge - 2.0));
        }
        element.into_any_element()
    } else {
        // A 10px layout slot paints a centered 6px core (`inset: 20%`).
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(edge))
            .child(div().size(px(edge * 0.6)).rounded_full().bg(color))
            .into_any_element()
    }
}

/// Fully controlled native switch with the oracle's 36×20 capsule and 16px thumb.
pub fn switch_control(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let p = cx.theme().palette;
    let control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .rounded_full()
        .bg(if checked {
            p.alias_brand_primary
        } else {
            p.alias_border_l3
        })
        .when(checked, |element| element.justify_end())
        .child(div().size(px(16.0)).rounded_full().bg(if checked {
            p.alias_label_primary_foreground
        } else {
            p.alias_switch_thumb
        }));
    if disabled {
        control.opacity(0.5)
    } else {
        control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .on_click(move |_, window, cx| on_change(!checked, window, cx))
    }
}

/// Tag tones and capsule geometry from `Tag.module.css`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagTone {
    Outline,
    Solid,
    Neutral,
    Quiet,
    Success,
    Info,
    Warning,
    Danger,
}

fn tint(color: gpui::Rgba, amount: f32) -> gpui::Rgba {
    gpui::Rgba { a: amount, ..color }
}

pub fn tag(tone: TagTone, label: impl IntoElement, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let mut element = div()
        .flex()
        .flex_none()
        .items_center()
        .rounded_full()
        .px(px(8.0))
        .py(px(1.0))
        .text_size(px(11.0))
        .line_height(px(17.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label);
    element = match tone {
        TagTone::Outline => element
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .text_color(p.alias_label_tertiary),
        TagTone::Solid => element
            .bg(p.alias_label_primary)
            .text_color(p.alias_bg_layer_3),
        TagTone::Neutral => element
            .bg(p.alias_bg_module_platform)
            .text_color(p.alias_label_secondary),
        TagTone::Quiet => element.text_color(p.alias_label_tertiary),
        TagTone::Success => element
            .bg(tint(p.alias_state_success_primary, 0.10))
            .text_color(p.alias_state_success_primary),
        TagTone::Info => element
            .bg(tint(p.alias_state_business_primary, 0.10))
            .text_color(p.alias_state_business_primary),
        TagTone::Warning => element
            .bg(tint(p.alias_state_warn_primary, 0.12))
            .text_color(p.alias_state_warn_primary),
        TagTone::Danger => element
            .bg(tint(p.alias_state_error_primary, 0.10))
            .text_color(p.alias_state_error_primary),
    };
    element
}

/// Text shimmer presentation. The base text remains selectable/presented; the
/// overlay is decorative, clipped, and uses the theme shimmer tint. GPUI does not
/// expose CSS masks, so the 105° linear mask is represented by the tint's alpha.
pub fn text_shimmer(
    text: impl Into<SharedString>,
    active: bool,
    reduced_motion: bool,
    cx: &App,
) -> gpui::Div {
    let text = text.into();
    let base = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.clone());
    if !active || reduced_motion {
        return div().relative().flex().min_w_0().child(base);
    }
    let shimmer: Hsla = cx.theme().palette.alias_label_shimmer.into();
    div().relative().flex().min_w_0().child(base).child(
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .text_color(shimmer)
            .child(text)
            .with_animation(
                ElementId::Name("dsh-text-shimmer".into()),
                Animation::new(Duration::from_millis(1500)).repeat(),
                |element, delta| element.opacity(delta),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segmented_keyboard_navigation_wraps_and_hits_edges() {
        assert_eq!(segmented_index_after_key("ArrowLeft", 0, 3), Some(2));
        assert_eq!(segmented_index_after_key("ArrowRight", 2, 3), Some(0));
        assert_eq!(segmented_index_after_key("Home", 2, 3), Some(0));
        assert_eq!(segmented_index_after_key("End", 0, 3), Some(2));
        assert_eq!(segmented_index_after_key("x", 0, 3), None);
    }

    #[test]
    fn state_sizes_match_the_oracle_defaults() {
        assert_eq!(state_dot_edge(StateDotState::Ongoing, None), 14.0);
        assert_eq!(state_dot_edge(StateDotState::Done, None), 10.0);
        assert_eq!(state_dot_edge(StateDotState::Idle, Some(12.0)), 12.0);
    }
}
