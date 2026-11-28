//! Context-occupancy state, formatting, and native GPUI presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, AppContext, Context, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Render, SharedString, StatefulInteractiveElement, Styled, Window, canvas,
    deferred, div, point, px, relative,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing};

use crate::units::u117a::l10n::t as translate;

use super::styles::context_meter as metrics;

/// Canonical token-meter pressure projection needed by the meter. The UI uses
/// the wire type directly so there is exactly one projection representation.
pub type ContextPressureProjection = dsh_llm_token_meter::units::u090b::ContextPressureProjection;

/// Canonical heuristic context composition in token counts.
pub type ContextBreakdown = dsh_llm_token_meter::units::u090b::ContextBreakdownProjection;

/// Context usage rendered by conversation and Chat status surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextOccupancy {
    pub percent: u64,
    pub used_tokens: u64,
    pub context_window: u64,
}

/// Resolve bounded display occupancy from independently updated pressure fields.
pub fn context_occupancy(pressure: Option<ContextPressureProjection>) -> Option<ContextOccupancy> {
    let pressure = pressure?;
    let used_tokens = pressure.projected_tokens.or(pressure.pressure_tokens)?;
    let context_window = pressure.context_window?;
    let percent = if context_window == 0 {
        100
    } else {
        ((used_tokens as f64 / context_window as f64) * 100.0).round() as u64
    };
    Some(ContextOccupancy {
        percent: percent.min(100),
        used_tokens,
        context_window,
    })
}

fn scaled_compact(candidate: f64) -> String {
    if candidate >= 100.0 {
        format!("{}", candidate.round() as u64)
    } else {
        let rounded = (candidate * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{}", rounded as u64)
        } else {
            format!("{rounded:.1}")
        }
    }
}

fn compact_number_template(language: &str, key: &str, value: &str) -> String {
    let locale = dsh_ui_prelude::Locale::from_tag(language).unwrap_or_default();
    dsh_ui_prelude::locale::Catalog::new(locale)
        .lookup("common", key)
        .unwrap_or(match key {
            "number.thousand" => "{value}K",
            _ => "{value}M",
        })
        .replace("{value}", value)
}

/// Compact localized count using K or M templates when needed.
pub fn format_tokens(value: u64, language: &str) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    if value < 1_000_000 {
        let scaled = scaled_compact(value as f64 / 1_000.0);
        return compact_number_template(language, "number.thousand", &scaled);
    }
    let scaled = scaled_compact(value as f64 / 1_000_000.0);
    compact_number_template(language, "number.million", &scaled)
}

/// One proportional segment in the panel bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextMeterSegment {
    pub key: &'static str,
    pub width_percent: f32,
    pub color: Option<ContextBreakdownColor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextBreakdownColor {
    System,
    Tools,
    Messages,
}

/// Meter data plus its open/closed panel state.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMeterState {
    pub pressure: Option<ContextPressureProjection>,
    pub breakdown: Option<ContextBreakdown>,
    pub open: bool,
}

impl Default for ContextMeterState {
    fn default() -> Self {
        Self {
            pressure: None,
            breakdown: None,
            open: false,
        }
    }
}

impl ContextMeterState {
    pub fn occupancy(&self) -> Option<ContextOccupancy> {
        context_occupancy(self.pressure)
    }

    /// Publish a new projection pair. Losing capacity closes the panel; its
    /// reopening is always a fresh user gesture, matching the oracle.
    pub fn update(
        &mut self,
        pressure: Option<ContextPressureProjection>,
        breakdown: Option<ContextBreakdown>,
    ) {
        self.pressure = pressure;
        self.breakdown = breakdown;
        if self.occupancy().is_none() {
            self.open = false;
        }
    }

    pub fn toggle(&mut self) {
        if self.occupancy().is_some() {
            self.open = !self.open;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Nonzero proportional bar parts. The total width remains the provider-exact
    /// percent; heuristic rows only divide that length.
    pub fn segments(&self) -> Vec<ContextMeterSegment> {
        let Some(occupancy) = self.occupancy() else {
            return Vec::new();
        };
        let percent = occupancy.percent as f32;
        let Some(breakdown) = self.breakdown else {
            return (percent > 0.0)
                .then_some(ContextMeterSegment {
                    key: "total",
                    width_percent: percent,
                    color: None,
                })
                .into_iter()
                .collect();
        };
        let total = breakdown.system_tokens + breakdown.tools_tokens + breakdown.message_tokens;
        if total == 0 {
            return (percent > 0.0)
                .then_some(ContextMeterSegment {
                    key: "total",
                    width_percent: percent,
                    color: None,
                })
                .into_iter()
                .collect();
        }
        [
            (
                "systemTokens",
                ContextBreakdownColor::System,
                breakdown.system_tokens,
            ),
            (
                "toolsTokens",
                ContextBreakdownColor::Tools,
                breakdown.tools_tokens,
            ),
            (
                "messageTokens",
                ContextBreakdownColor::Messages,
                breakdown.message_tokens,
            ),
        ]
        .into_iter()
        .map(|(key, color, tokens)| ContextMeterSegment {
            key,
            width_percent: percent * tokens as f32 / total as f32,
            color: Some(color),
        })
        .filter(|segment| segment.width_percent > 0.0)
        .collect()
    }

    /// Split the localized occupancy sentence around the reading so each locale
    /// owns word order while the percent keeps its stronger tone.
    pub fn headline_parts(&self, language: &str) -> (String, String, String) {
        let Some(occupancy) = self.occupancy() else {
            return (String::new(), String::new(), String::new());
        };
        let reading = format!("{}%", occupancy.percent);
        let sentence = translate(language, "context.aria", &[("percent", "\0")]);
        let mut parts = sentence.split('\0').map(str::trim);
        (
            parts.next().unwrap_or_default().to_owned(),
            reading,
            parts.next().unwrap_or_default().to_owned(),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContextMeterGesture {
    Toggle,
    Close,
}

pub type ContextMeterDispatch = Rc<dyn Fn(ContextMeterGesture, &mut Window, &mut App)>;

fn arc_path(
    center: GpuiPoint,
    radius: f32,
    start_degrees: f32,
    end_degrees: f32,
    stroke: f32,
) -> Option<GpuiPath> {
    let point_at = |degrees: f32| {
        let radians = degrees.to_radians();
        point(
            center.x + px(radius * radians.cos()),
            center.y + px(radius * radians.sin()),
        )
    };
    let mut path = PathBuilder::stroke(px(stroke));
    path.move_to(point_at(start_degrees));
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        end_degrees - start_degrees > 180.0,
        true,
        point_at(end_degrees.min(start_degrees + 359.999)),
    );
    path.build().ok()
}

type GpuiPoint = dsh_ui_prelude::gpui::Point<dsh_ui_prelude::gpui::Pixels>;
type GpuiPath = dsh_ui_prelude::gpui::Path<dsh_ui_prelude::gpui::Pixels>;

fn occupancy_ring(percent: u64, track: Hsla, fill: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let edge = metrics::RING_EDGE;
            let radius = metrics::RING_RADIUS;
            let stroke = metrics::RING_STROKE;
            let center = point(
                bounds.origin.x + px(edge / 2.0),
                bounds.origin.y + px(edge / 2.0),
            );
            if let Some(path) = arc_path(center, radius, 0.0, 360.0, stroke) {
                window.paint_path(path, track);
            }
            let degrees = percent as f32 * 3.6;
            if degrees > 0.0
                && let Some(path) = arc_path(center, radius, -90.0, -90.0 + degrees, stroke)
            {
                window.paint_path(path, fill);
            }
        },
    )
    .w(px(metrics::RING_EDGE))
    .h(px(metrics::RING_EDGE))
    .flex_none()
    .into_any_element()
}

fn row_color(color: Option<ContextBreakdownColor>, cx: &App) -> Hsla {
    let palette = &cx.theme().palette;
    match color {
        Some(ContextBreakdownColor::System) => palette.alias_chart_system.into(),
        Some(ContextBreakdownColor::Tools) => palette.alias_chart_tools.into(),
        Some(ContextBreakdownColor::Messages) => palette.alias_chart_messages.into(),
        None => palette.alias_label_tertiary.into(),
    }
}

struct ContextMeterTooltip(SharedString);

impl Render for ContextMeterTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(self.0.clone())
    }
}

/// Render the compact occupancy trigger and, while open, its trigger-anchored
/// deferred breakdown panel. Outside-pointer and Escape gestures are routed
/// through the shell-owned close reducer.
pub fn render_context_meter(
    state: &ContextMeterState,
    language: &str,
    dispatch: &ContextMeterDispatch,
    cx: &App,
) -> Option<AnyElement> {
    let occupancy = state.occupancy()?;
    let reading = format!("{}%", occupancy.percent);
    let aria = translate(language, "context.aria", &[("percent", &reading)]);
    let palette = &cx.theme().palette;
    let toggle = dispatch.clone();
    let close = dispatch.clone();
    let tooltip_label = SharedString::from(aria.clone());
    let hover_bg = palette.alias_interactive_bg_hover;
    let hover_label = palette.alias_label_secondary;
    let trigger = div()
        .id("context-meter-trigger")
        .flex()
        .items_center()
        .gap(px(metrics::TRIGGER_GAP))
        .px(px(metrics::TRIGGER_PADDING_X))
        .py(px(metrics::TRIGGER_PADDING_Y))
        .rounded(px(8.0))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_label))
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .text_color(if state.open {
            palette.alias_label_secondary
        } else {
            palette.alias_label_tertiary
        })
        .when(state.open, |style| {
            style.bg(palette.alias_interactive_bg_hover)
        })
        .text_size(px(metrics::TRIGGER_FONT_SIZE))
        .line_height(px(metrics::TRIGGER_LINE_HEIGHT))
        .whitespace_nowrap()
        .on_click(move |_, window, cx| toggle(ContextMeterGesture::Toggle, window, cx))
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                close(ContextMeterGesture::Close, window, cx);
            }
        })
        .child(occupancy_ring(
            occupancy.percent,
            palette.alias_border_l3.into(),
            palette.alias_label_tertiary.into(),
        ))
        .child(reading.clone());
    let trigger = if state.open {
        trigger
    } else {
        trigger.tooltip(move |_, cx| {
            cx.new(|_| ContextMeterTooltip(tooltip_label.clone()))
                .into()
        })
    };

    let mut root = div().relative().flex().flex_none().child(trigger);
    if state.open {
        let (before, percent, after) = state.headline_parts(language);
        let figures = format!(
            "~{} / {}",
            format_tokens(occupancy.used_tokens, language),
            format_tokens(occupancy.context_window, language)
        );
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(metrics::HEADER_GAP))
            .text_size(px(metrics::PANEL_FONT_SIZE));
        if !before.is_empty() {
            header = header.child(div().text_color(palette.alias_label_tertiary).child(before));
        }
        header = header.child(
            div()
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .text_color(palette.alias_label_primary)
                .child(percent),
        );
        if !after.is_empty() {
            header = header.child(div().text_color(palette.alias_label_tertiary).child(after));
        }
        header = header.child(
            div()
                .ml_auto()
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .text_color(palette.alias_label_primary)
                .child(figures),
        );

        let bar = div()
            .flex()
            .gap(px(metrics::BAR_GAP))
            .mt(px(metrics::BAR_MARGIN_TOP))
            .mb(px(metrics::BAR_MARGIN_BOTTOM))
            .h(px(metrics::BAR_HEIGHT))
            .rounded_full()
            .overflow_hidden()
            .bg(palette.alias_interactive_bg_hover)
            .children(state.segments().into_iter().map(|segment| {
                div()
                    .flex_none()
                    .h_full()
                    .min_w(px(metrics::SEGMENT_MIN_WIDTH))
                    .w(dsh_ui_prelude::gpui::relative(
                        segment.width_percent / 100.0,
                    ))
                    .rounded(px(1.0))
                    .bg(row_color(segment.color, cx))
                    .into_any_element()
            }));

        let mut panel_children = vec![header.into_any_element(), bar.into_any_element()];
        if let Some(breakdown) = state.breakdown {
            let rows = [
                (
                    "context.system",
                    ContextBreakdownColor::System,
                    breakdown.system_tokens,
                ),
                (
                    "context.tools",
                    ContextBreakdownColor::Tools,
                    breakdown.tools_tokens,
                ),
                (
                    "context.messages",
                    ContextBreakdownColor::Messages,
                    breakdown.message_tokens,
                ),
            ]
            .into_iter()
            .map(|(label_key, color, tokens)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(metrics::ROW_GAP))
                    .py(px(metrics::ROW_PADDING_Y))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(palette.alias_label_secondary)
                            .child(
                                div()
                                    .w(px(metrics::SWATCH_EDGE))
                                    .h(px(metrics::SWATCH_EDGE))
                                    .rounded(px(metrics::SWATCH_RADIUS))
                                    .bg(row_color(Some(color), cx)),
                            )
                            .child(translate(language, label_key, &[])),
                    )
                    .child(
                        div()
                            .text_color(palette.alias_label_primary)
                            .child(format!("~{}", format_tokens(tokens, language))),
                    )
                    .into_any_element()
            });
            panel_children.push(div().mt(px(6.0)).children(rows).into_any_element());
        }
        let close = dispatch.clone();
        let panel = div()
            .id("context-meter-panel")
            .absolute()
            .bottom(relative(1.0))
            .left_0()
            .mb(px(8.0))
            .w(px(metrics::PANEL_WIDTH))
            .max_w(px(metrics::PANEL_WIDTH))
            .p(px(metrics::PANEL_PADDING))
            .rounded(px(metrics::PANEL_RADIUS))
            .bg(palette.specific_menu)
            .shadow(cx.theme().elevation_prominent(palette.alias_border_l1))
            .text_size(px(metrics::PANEL_FONT_SIZE))
            .line_height(px(metrics::PANEL_LINE_HEIGHT))
            .text_color(palette.alias_label_secondary)
            .children(panel_children)
            .on_mouse_down_out(move |_, window, cx| close(ContextMeterGesture::Close, window, cx));
        root = root.child(deferred(panel));
    }
    Some(root.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occupancy_requires_numerator_and_capacity() {
        assert_eq!(
            context_occupancy(Some(ContextPressureProjection {
                pressure_tokens: Some(32_000),
                projected_tokens: Some(6_000),
                context_window: Some(128_000),
            })),
            Some(ContextOccupancy {
                percent: 5,
                used_tokens: 6_000,
                context_window: 128_000,
            })
        );
        assert_eq!(
            context_occupancy(Some(ContextPressureProjection {
                pressure_tokens: Some(32_000),
                projected_tokens: None,
                context_window: Some(128_000),
            }))
            .unwrap()
            .percent,
            25
        );
        assert!(context_occupancy(None).is_none());
    }

    #[test]
    fn compact_counts_round_like_the_oracle() {
        assert_eq!(format_tokens(999, "en"), "999");
        assert_eq!(format_tokens(21_500, "en"), "21.5K");
        assert_eq!(format_tokens(477_000, "en"), "477K");
        assert_eq!(format_tokens(2_300_000, "en"), "2.3M");
    }

    #[test]
    fn zero_occupancy_draws_no_segments_and_missing_breakdown_is_plain() {
        let mut state = ContextMeterState {
            pressure: Some(ContextPressureProjection {
                pressure_tokens: Some(0),
                projected_tokens: None,
                context_window: Some(128_000),
            }),
            breakdown: Some(ContextBreakdown {
                system_tokens: 1,
                tools_tokens: 1,
                message_tokens: 1,
            }),
            open: true,
        };
        assert!(state.segments().is_empty());
        state.pressure.as_mut().unwrap().pressure_tokens = Some(32_000);
        state.breakdown = None;
        assert_eq!(state.segments().len(), 1);
        assert_eq!(state.segments()[0].color, None);
    }

    #[test]
    fn losing_capacity_closes_without_sticky_reopen() {
        let mut state = ContextMeterState {
            pressure: Some(ContextPressureProjection {
                pressure_tokens: Some(1),
                projected_tokens: None,
                context_window: Some(4),
            }),
            breakdown: None,
            open: true,
        };
        state.update(
            Some(ContextPressureProjection {
                pressure_tokens: Some(1),
                projected_tokens: None,
                context_window: None,
            }),
            None,
        );
        assert!(!state.open);
    }
}
