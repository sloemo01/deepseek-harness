//! Scroll-linked sticky Plugins header. Endpoint boxes use native text and control measurements.

use std::{cell::Cell, rc::Rc};

use dsh_ui_prelude::{
    ActiveTheme, WindowDragRegion,
    gpui::{
        AnyElement, App, AvailableSpace, Bounds, Div, ElementId, GlobalElementId,
        InspectorElementId, LayoutId, Pixels, ScrollHandle, Window, div, prelude::*, px, size,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeaderBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl HeaderBox {
    fn above(self) -> Self {
        Self {
            y: -self.height,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum HeaderPart {
    Title,
    Intro,
    Toolbar,
    Tabs,
}

const PARTS: [HeaderPart; 4] = [
    HeaderPart::Title,
    HeaderPart::Intro,
    HeaderPart::Toolbar,
    HeaderPart::Tabs,
];

/// One endpoint measured at the current width, locale, font and platform clearance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeaderEndpoint {
    pub height: f32,
    pub parts: [Option<HeaderBox>; 4],
}

impl HeaderEndpoint {
    /// Measure an endpoint in GPUI's layout phase. Build each part with
    /// `HeaderMeasurement::part` and put it in its natural flex layout.
    /// Measurement copies perform layout only, without hitboxes or focus stops.
    pub fn measure(
        column_width: Pixels,
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(&HeaderMeasurement) -> Div,
    ) -> Self {
        let measurements = HeaderMeasurement::default();
        let mut element = build(&measurements).w(column_width).into_any_element();
        let root = element.request_layout(window, cx);
        let measured = element.layout_as_root(
            size(
                AvailableSpace::Definite(column_width),
                AvailableSpace::MaxContent,
            ),
            window,
            cx,
        );
        let origin = window.layout_bounds(root).origin;
        Self {
            height: f32::from(measured.height),
            parts: measurements.0.each_ref().map(|id| {
                let bounds = window.layout_bounds(id.get()?);
                Some(HeaderBox {
                    x: f32::from(bounds.origin.x - origin.x),
                    y: f32::from(bounds.origin.y - origin.y),
                    width: f32::from(bounds.size.width),
                    height: f32::from(bounds.size.height),
                })
            }),
        }
    }

    pub fn with(mut self, part: HeaderPart, bounds: HeaderBox) -> Self {
        self.parts[part as usize] = Some(bounds);
        self
    }

    pub fn get(&self, part: HeaderPart) -> Option<HeaderBox> {
        self.parts[part as usize]
    }
}

/// Tags the natural layout nodes whose geometry drives the sticky header.
#[derive(Default)]
pub struct HeaderMeasurement([Rc<Cell<Option<LayoutId>>>; 4]);

impl HeaderMeasurement {
    pub fn part(&self, part: HeaderPart, element: impl IntoElement) -> impl IntoElement {
        MeasuredPart {
            layout_id: self.0[part as usize].clone(),
            element: element.into_any_element(),
        }
    }
}

struct MeasuredPart {
    layout_id: Rc<Cell<Option<LayoutId>>>,
    element: AnyElement,
}

impl IntoElement for MeasuredPart {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for MeasuredPart {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let id = self.element.request_layout(window, cx);
        self.layout_id.set(Some(id));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

#[derive(Clone, Copy, Debug)]
struct Travel {
    from: HeaderBox,
    to: HeaderBox,
    distance: f32,
    clip: Option<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintedPart {
    pub bounds: HeaderBox,
    pub clip_top: f32,
    pub inert: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeaderFrame {
    pub paint_height: f32,
    pub compact: bool,
    pub scrolled: bool,
    pub parts: [Option<PaintedPart>; 4],
}

/// Sticky paint moves independently of the header's space in the scroller.
pub struct PluginHeaderLayout {
    rest_height: f32,
    compact_height: f32,
    distance: f32,
    parts: [Option<Travel>; 4],
}

impl PluginHeaderLayout {
    pub fn new(resting: HeaderEndpoint, compact: HeaderEndpoint) -> Self {
        let has_tabs = resting.get(HeaderPart::Tabs).is_some();
        let mut distance = (resting.height - compact.height).max(1.0);
        let parts = PARTS.map(|part| {
            let from = resting.get(part)?;
            let mut to = compact.get(part).unwrap_or(from);
            let mut clip = None;
            if part == HeaderPart::Intro || (part == HeaderPart::Title && has_tabs) {
                to = from.above();
                if part == HeaderPart::Intro
                    && !has_tabs
                    && let Some(title) = compact.get(HeaderPart::Title)
                {
                    let start = (from.y - title.y - title.height).max(0.0);
                    let end = start + from.height;
                    to.y = from.y - end;
                    if end > start {
                        clip = Some((start, end));
                    }
                }
            }
            let travel = (to.y - from.y).abs().max(1.0);
            distance = distance.max(travel);
            Some(Travel {
                from,
                to,
                distance: travel,
                clip,
            })
        });
        Self {
            rest_height: resting.height,
            compact_height: compact.height,
            distance,
            parts,
        }
    }

    pub fn frame(&self, scroll_top: f32) -> HeaderFrame {
        let offset = scroll_top.max(0.0);
        let parts = PARTS.map(|part| {
            let travel = self.parts[part as usize]?;
            let progress = (offset / travel.distance).min(1.0);
            let interpolate = |from, to| from + (to - from) * progress;
            let clip_top = travel.clip.map_or(0.0, |(start, end)| {
                travel.from.height * ((offset - start) / (end - start)).clamp(0.0, 1.0)
            });
            Some(PaintedPart {
                bounds: HeaderBox {
                    x: interpolate(travel.from.x, travel.to.x),
                    y: interpolate(travel.from.y, travel.to.y),
                    width: interpolate(travel.from.width, travel.to.width),
                    height: travel.from.height,
                },
                clip_top,
                inert: part == HeaderPart::Intro
                    && offset >= travel.clip.map_or(travel.distance, |(_, end)| end),
            })
        });
        HeaderFrame {
            paint_height: self.compact_height.max(self.rest_height - offset),
            compact: offset >= self.distance,
            scrolled: offset > 0.0,
            parts,
        }
    }

    pub fn scroll_padding(&self) -> Pixels {
        px(self.compact_height + 8.0)
    }

    /// Reserve the resting footprint inside the page's scroll flow.
    pub fn flow_space(&self) -> Div {
        div().flex_none().w_full().h(px(self.rest_height))
    }

    /// Overlay this element as a sibling above the page scroller. The supplied parts are in
    /// title, intro, toolbar, tabs order. A fully clipped intro is removed from the tab order.
    pub fn overlay(
        &self,
        scroll: &ScrollHandle,
        frame: HeaderViewport,
        parts: [Option<AnyElement>; 4],
        cx: &App,
    ) -> Div {
        let paint = self.frame(f32::from(-scroll.offset().y));
        let p = cx.theme().palette;
        let mut layer = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(paint.paint_height))
            .overflow_hidden()
            .bg(p.alias_bg_base);
        let mut inner = div()
            .absolute()
            .top_0()
            .left(px((frame.width - frame.column_width) / 2.0))
            .w(px(frame.column_width))
            .h(px(paint.paint_height))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .block_mouse_except_scroll()
                    .window_drag_region(),
            );
        for (bounds, element) in paint.parts.into_iter().zip(parts) {
            if let (Some(part), Some(element)) = (bounds, element)
                && !part.inert
            {
                let HeaderBox {
                    x,
                    y,
                    width,
                    height,
                } = part.bounds;
                inner = inner.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y + part.clip_top))
                        .w(px(width))
                        .h(px((height - part.clip_top).max(0.0)))
                        .overflow_hidden()
                        .child(
                            div()
                                .relative()
                                .top(px(-part.clip_top))
                                .w_full()
                                .child(element),
                        ),
                );
            }
        }
        if paint.compact {
            layer = layer.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(0.5))
                    .bg(p.alias_border_l3),
            );
        }
        layer.child(inner)
    }
}

/// Width and inset of the centered 960px header column.
#[derive(Clone, Copy, Debug)]
pub struct HeaderViewport {
    pub width: f32,
    pub column_width: f32,
}

impl HeaderViewport {
    pub fn new(width: f32, window_width: f32, scrollbar_width: f32) -> Self {
        let inset = if window_width <= 767.0 {
            20.0
        } else {
            (window_width * 0.04).clamp(24.0, 48.0)
        };
        let width = width + scrollbar_width;
        Self {
            width,
            column_width: (width - 2.0 * inset).clamp(0.0, 960.0),
        }
    }

    /// The resting top inset uses the frame clearance even with the macOS sidebar open.
    pub fn top_insets(mac: bool, sidebar_collapsed: bool, frame_clearance: f32) -> (f32, f32) {
        (
            28.0 + if mac { frame_clearance } else { 0.0 },
            if mac && sidebar_collapsed {
                8.0 + frame_clearance
            } else {
                16.0
            },
        )
    }
}

/// Notify the current view after the scroller's GPUI offset has changed.
pub fn refresh_header_on_scroll(window: &mut Window) {
    window.request_animation_frame();
}
