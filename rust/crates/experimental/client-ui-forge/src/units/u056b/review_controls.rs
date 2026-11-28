//! Review lens controls, segmented keyboard navigation, hide-tests switch, and viewed progress.

use std::collections::HashMap;
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, Context, Div, ElementId, FocusHandle, KeyDownEvent, SharedString, Stateful, Window,
    canvas, point,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use super::copy::{copy, copy_values};
use super::styles::review_controls as geometry;
use crate::units::u044::types::ForgeFileLayer;
use crate::units::u048a::changes_store::ChangesLens;

/// Lenses in display order.
pub const LENSES: [ChangesLens; 4] = [
    ChangesLens::All,
    ChangesLens::Layer(ForgeFileLayer::Interface),
    ChangesLens::Layer(ForgeFileLayer::Implementation),
    ChangesLens::Layer(ForgeFileLayer::Test),
];

pub fn lens_key(lens: &ChangesLens) -> &'static str {
    match lens {
        ChangesLens::All => "all",
        ChangesLens::Layer(ForgeFileLayer::Interface) => "interface",
        ChangesLens::Layer(ForgeFileLayer::Implementation) => "implementation",
        ChangesLens::Layer(ForgeFileLayer::Test) => "test",
    }
}

pub fn lens_label_key(lens: &ChangesLens) -> &'static str {
    match lens {
        ChangesLens::All => "lens.all",
        ChangesLens::Layer(ForgeFileLayer::Interface) => "lens.interface",
        ChangesLens::Layer(ForgeFileLayer::Implementation) => "lens.implementation",
        ChangesLens::Layer(ForgeFileLayer::Test) => "lens.test",
    }
}

/// File counts for the four lenses after the hide-tests switch has been applied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LensCounts {
    pub all: usize,
    pub interface: usize,
    pub implementation: usize,
    pub test: usize,
}

impl LensCounts {
    pub fn of(&self, lens: &ChangesLens) -> usize {
        match lens {
            ChangesLens::All => self.all,
            ChangesLens::Layer(ForgeFileLayer::Interface) => self.interface,
            ChangesLens::Layer(ForgeFileLayer::Implementation) => self.implementation,
            ChangesLens::Layer(ForgeFileLayer::Test) => self.test,
        }
    }
}

impl LensCounts {
    pub fn from_map(value: &HashMap<String, usize>) -> Self {
        Self {
            all: value.get("all").copied().unwrap_or_default(),
            interface: value.get("interface").copied().unwrap_or_default(),
            implementation: value.get("implementation").copied().unwrap_or_default(),
            test: value.get("test").copied().unwrap_or_default(),
        }
    }
}

impl From<HashMap<String, usize>> for LensCounts {
    fn from(value: HashMap<String, usize>) -> Self {
        Self::from_map(&value)
    }
}

/// One segment of a segmented radio choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment<Value> {
    pub value: Value,
    pub label: String,
    pub count: Option<usize>,
    pub disabled_tip: Option<String>,
}

/// Arrow/Home/End movement across enabled segments, wrapping in both directions.
pub fn move_segment<Value: Clone + PartialEq>(
    values: &[Value],
    current: &Value,
    key: &str,
) -> Option<Value> {
    if values.is_empty() {
        return None;
    }
    let at = values.iter().position(|value| value == current)?;
    let next = match key {
        "ArrowLeft" | "ArrowUp" | "arrowleft" | "arrowup" => (at + values.len() - 1) % values.len(),
        "ArrowRight" | "ArrowDown" | "arrowright" | "arrowdown" => (at + 1) % values.len(),
        "Home" | "home" => 0,
        "End" | "end" => values.len() - 1,
        _ => return None,
    };
    Some(values[next].clone())
}

/// A disabled test lens has no count because hidden tests are not counted.
pub fn lens_segment(
    lens: &ChangesLens,
    locale: &str,
    counts: &LensCounts,
    hide_tests: bool,
) -> Segment<String> {
    let disabled = matches!(lens, ChangesLens::Layer(ForgeFileLayer::Test)) && hide_tests;
    Segment {
        value: lens_key(lens).to_string(),
        label: copy(locale, lens_label_key(lens)),
        count: (!disabled).then(|| counts.of(lens)),
        disabled_tip: disabled.then(|| copy(locale, "lens.testHidden")),
    }
}

pub fn lens_segments(locale: &str, counts: &LensCounts, hide_tests: bool) -> Vec<Segment<String>> {
    LENSES
        .iter()
        .map(|lens| lens_segment(lens, locale, counts, hide_tests))
        .collect()
}

/// Whether count-bearing controls fit, exactly the fractional width comparison of the browser implementation.
pub fn counts_fit(required: f32, available: f32) -> bool {
    available != 0.0 && required <= available
}

/// Width bookkeeping split out from GPUI so hosts can feed text measurements without a browser DOM.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LensMeasurement {
    pub available: f32,
    pub with_counts: f32,
    pub labels_only: f32,
    pub cell_padding: f32,
}

impl LensMeasurement {
    pub fn counted(&self) -> bool {
        counts_fit(self.with_counts, self.available)
    }
    pub fn needed_label_width(&self) -> u32 {
        (self.labels_only + self.cell_padding).ceil() as u32
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SegmentSizing {
    #[default]
    Equal,
    Content,
}

pub type ChooseSegment = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Native GPUI radio-group implementation of `SegmentedChoice`.
pub struct SegmentedChoiceView {
    pub segments: Vec<Segment<String>>,
    pub value: String,
    pub choose: ChooseSegment,
    pub label: String,
    pub sizing: SegmentSizing,
    pub counted: bool,
    focuses: Vec<FocusHandle>,
}

impl SegmentedChoiceView {
    pub fn new(
        segments: Vec<Segment<String>>,
        value: impl Into<String>,
        choose: ChooseSegment,
        label: impl Into<String>,
        sizing: SegmentSizing,
        counted: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focuses: segments.iter().map(|_| cx.focus_handle()).collect(),
            segments,
            value: value.into(),
            choose,
            label: label.into(),
            sizing,
            counted,
        }
    }

    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        self.value = value.into();
        cx.notify();
    }

    fn enabled_values(&self) -> Vec<String> {
        self.segments
            .iter()
            .filter(|segment| segment.disabled_tip.is_none())
            .map(|segment| segment.value.clone())
            .collect()
    }
}

impl Render for SegmentedChoiceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let counted = self.counted;
        let sizing = self.sizing;
        let selected = self.value.clone();
        let children: Vec<_> = self
            .segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                let checked = segment.value == selected;
                let disabled = segment.disabled_tip.is_some();
                let focus = self.focuses[index].clone();
                let choose = self.choose.clone();
                let value = segment.value.clone();
                let tip = segment.disabled_tip.clone().or_else(|| {
                    if counted || segment.count.is_none() {
                        None
                    } else {
                        Some(format!(
                            "{} {}",
                            segment.label,
                            segment.count.unwrap_or_default()
                        ))
                    }
                });
                let mut button = div()
                    .id(("forge-segment", index))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(geometry::SEGMENT_GAP))
                    .h(px(geometry::SEGMENT_HEIGHT))
                    .px(px(geometry::SEGMENT_PADDING_X))
                    .rounded(px(5.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .whitespace_nowrap()
                    .text_color(if disabled {
                        p.alias_label_tertiary
                    } else if checked {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .when(sizing == SegmentSizing::Equal, |element| element.flex_1())
                    .when(checked, |element| {
                        element
                            .bg(p.alias_bg_layer_1)
                            .shadow(cx.theme().elevation_soft(p.alias_border_l3))
                    })
                    .child(
                        div()
                            .overflow_hidden()
                            .text_overflow(gpui::TextOverflow::Truncate("…".into()))
                            .child(SharedString::from(segment.label.clone())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(geometry::COUNT_FONT_SIZE))
                            .text_color(p.alias_label_tertiary)
                            .when(!counted, |element| element.opacity(0.0))
                            .child(
                                segment
                                    .count
                                    .map(|count| count.to_string())
                                    .unwrap_or_default(),
                            ),
                    );
                if !disabled {
                    button = button
                        .track_focus(&focus)
                        .tab_index((checked).then_some(0).unwrap_or(-1))
                        .cursor_pointer()
                        .focus_ring(cx)
                        .hover(|style| style.text_color(p.alias_label_primary))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            focus.focus(window);
                            this.value = value.clone();
                            choose(&value, window, cx);
                            cx.notify();
                        }));
                }
                if let Some(tip) = tip {
                    let tip = SharedString::from(tip);
                    button = button.tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into());
                }
                button.into_any_element()
            })
            .collect();

        div()
            .id("forge-segmented-choice")
            .w_full()
            .h(px(geometry::CONTROL_HEIGHT))
            .p(px(geometry::TRACK_PADDING))
            .flex()
            .gap(px(geometry::TRACK_GAP))
            .rounded(px(7.0))
            .bg(p.alias_interactive_bg_hover)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let enabled = this.enabled_values();
                let Some(next) = move_segment(&enabled, &this.value, &event.keystroke.key) else {
                    return;
                };
                window.prevent_default();
                cx.stop_propagation();
                this.value = next.clone();
                (this.choose)(&next, window, cx);
                if let Some(index) = this
                    .segments
                    .iter()
                    .position(|segment| segment.value == next)
                {
                    this.focuses[index].focus(window);
                }
                cx.notify();
            }))
            .children(children)
    }
}

struct TextTip(SharedString);

impl Render for TextTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

/// Menu entries of the toolbar lens menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensMenuEntry {
    pub id: String,
    pub label: String,
    pub count: Option<usize>,
    pub disabled: bool,
    pub selected: bool,
}

pub fn lens_menu_entries(
    lens: &ChangesLens,
    locale: &str,
    counts: &LensCounts,
    hide_tests: bool,
) -> Vec<LensMenuEntry> {
    LENSES
        .iter()
        .map(|item| {
            let segment = lens_segment(item, locale, counts, hide_tests);
            LensMenuEntry {
                selected: item == lens,
                disabled: segment.disabled_tip.is_some(),
                id: segment.value,
                label: segment.label,
                count: segment.count,
            }
        })
        .collect()
}

/// The compact lens menu trigger. Menu population is supplied separately so hosts can mount
/// it in the owning overlay layer rather than inside the toolbar's clip bounds.
pub fn lens_menu_trigger(
    id: impl Into<ElementId>,
    lens: &ChangesLens,
    locale: &str,
    open: bool,
    action: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let label = copy_values(
        locale,
        "lens.menuAria",
        &[("lens", &copy(locale, lens_label_key(lens)))],
    );
    let mut control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(geometry::CONTROL_HEIGHT))
        .pl(px(geometry::TRIGGER_PADDING_LEFT))
        .pr(px(geometry::TRIGGER_PADDING_RIGHT))
        .rounded(px(5.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .whitespace_nowrap()
        .tooltip(move |_, cx| {
            cx.new(|_| TextTip(SharedString::from(label.clone())))
                .into()
        })
        .child(copy(locale, lens_label_key(lens)))
        .child(
            icon("chevron-down-outline")
                .size(12.0)
                .color(p.alias_label_tertiary),
        );
    if open {
        control = control.bg(p.alias_interactive_bg_hover);
    }
    if let Some(action) = action {
        control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, _, _| action())
    } else {
        control.opacity(0.45)
    }
}

/// Native hide-tests switch and its adjacent label.
pub fn hide_tests_switch(
    id: impl Into<ElementId>,
    hidden: bool,
    locale: &str,
    toggle: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let label = copy(locale, "tests.hide");
    let mut row = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(geometry::SWITCH_GAP))
        .h(px(geometry::CONTROL_HEIGHT))
        .px(px(4.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_secondary)
        .whitespace_nowrap()
        .child(native_switch(
            ("hide-tests-switch", usize::from(hidden)),
            hidden,
            toggle.clone(),
            cx,
        ))
        .child(label.clone());
    let hint = copy(locale, "tests.hideHint");
    row = row.tooltip(move |_, cx| cx.new(|_| TextTip(SharedString::from(hint.clone()))).into());
    if toggle.is_some() {
        row.cursor_pointer()
    } else {
        row.opacity(0.45)
    }
}

fn native_switch(
    id: impl Into<ElementId>,
    checked: bool,
    action: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> Stateful<Div> {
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
    match action {
        Some(action) => control.cursor_pointer().on_click(move |_, _, _| action()),
        None => control,
    }
}

pub const RING_RADIUS: f32 = geometry::RING_RADIUS;
pub const RING_BOX: f32 = geometry::RING_BOX;
pub const RING_STROKE: f32 = geometry::RING_STROKE;

/// Circumference and dash length of the clockwise progress ring beginning at twelve o'clock.
pub fn viewed_ring(viewed: u32, total: u32) -> Option<(f32, f32)> {
    if total == 0 {
        return None;
    }
    let circumference = 2.0 * std::f32::consts::PI * RING_RADIUS;
    Some((
        (viewed as f32 / total as f32) * circumference,
        circumference,
    ))
}

fn arc_path(
    center_x: f32,
    center_y: f32,
    radius: f32,
    start_turns: f32,
    end_turns: f32,
    stroke: gpui::Pixels,
) -> Option<gpui::Path<gpui::Pixels>> {
    if end_turns <= start_turns {
        return None;
    }
    let mut builder = gpui::PathBuilder::stroke(stroke);
    let steps = ((end_turns - start_turns) * 48.0).ceil().max(2.0) as usize;
    for step in 0..=steps {
        let turns = start_turns + (end_turns - start_turns) * step as f32 / steps as f32;
        let angle = turns * 2.0 * std::f32::consts::PI;
        let at = point(
            px(center_x + radius * angle.cos()),
            px(center_y + radius * angle.sin()),
        );
        if step == 0 {
            builder.move_to(at);
        } else {
            builder.line_to(at);
        }
    }
    builder.build().ok()
}

/// Native progress ring and both full/compact count forms.
pub fn viewed_progress(
    viewed: u32,
    total: u32,
    locale: &str,
    compact: bool,
    cx: &App,
) -> Option<impl IntoElement> {
    if total == 0 {
        return None;
    }
    let p = cx.theme().palette;
    let viewed_text = viewed.to_string();
    let total_text = total.to_string();
    let label = copy_values(
        locale,
        "viewed.progress",
        &[("viewed", &viewed_text), ("total", &total_text)],
    );
    let compact_label = copy_values(
        locale,
        "viewed.count",
        &[("viewed", &viewed_text), ("total", &total_text)],
    );
    let fraction = (viewed as f32 / total as f32).clamp(0.0, 1.0);
    let track = p.alias_border_l3;
    let fill = p.alias_state_success_primary;
    let ring = canvas(
        move |_, _, _| (),
        move |bounds, (), window, _| {
            let width: f32 = bounds.size.width.into();
            let scale = width / RING_BOX;
            let center = 7.0 * scale;
            let radius = RING_RADIUS * scale;
            let stroke = px(RING_STROKE * scale);
            if let Some(path) = arc_path(center, center, radius, 0.0, 1.0, stroke) {
                window.paint_path(path, track);
            }
            if fraction > 0.0 {
                if let Some(path) =
                    arc_path(center, center, radius, -0.25, -0.25 + fraction, stroke)
                {
                    window.paint_path(path, fill);
                }
            }
        },
    )
    .size(px(RING_BOX))
    .flex_none();

    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(geometry::PROGRESS_GAP))
            .px(px(4.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_secondary)
            .whitespace_nowrap()
            .child(ring)
            .child(if compact { compact_label } else { label }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_segments() {
        let values = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            move_segment(&values, &"a".to_string(), "ArrowLeft"),
            Some("b".to_string())
        );
        assert_eq!(
            move_segment(&values, &"a".to_string(), "ArrowRight"),
            Some("b".to_string())
        );
        assert_eq!(
            move_segment(&values, &"a".to_string(), "End"),
            Some("b".to_string())
        );
    }

    #[test]
    fn hides_test_count_when_tests_hide() {
        let counts = LensCounts {
            all: 4,
            interface: 1,
            implementation: 2,
            test: 1,
        };
        let segment = lens_segment(
            &ChangesLens::Layer(ForgeFileLayer::Test),
            "en",
            &counts,
            true,
        );
        assert_eq!(segment.count, None);
        assert!(segment.disabled_tip.is_some());
    }

    #[test]
    fn computes_ring_and_fit() {
        assert_eq!(viewed_ring(0, 0), None);
        let (dash, circumference) = viewed_ring(1, 4).unwrap();
        assert!((dash * 4.0 - circumference).abs() < 0.001);
        assert!(!counts_fit(2.0, 0.0));
        assert!(counts_fit(2.0, 2.0));
    }
}
