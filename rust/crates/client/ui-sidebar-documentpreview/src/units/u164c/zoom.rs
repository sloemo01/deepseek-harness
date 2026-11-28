//! Shared zoom viewport state, gesture arithmetic, controls, and native GPUI presentation.

use std::collections::HashMap;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, ParentElement, Render,
    ScrollHandle, SharedString, Styled, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::locales::{DocumentCopy, PDF_NS};

pub const PINCH_SETTLE_DELAY_MS: u64 = 120;
pub const CONTROLS_HIDE_DELAY_MS: u64 = 420;
pub const CONTROLS_REVEAL_HEIGHT_PX: f32 = 72.0;
pub const DOCUMENT_ZOOM_MINIMUM: f32 = 0.25;
pub const DOCUMENT_ZOOM_MAXIMUM: f32 = 4.0;
pub const DOCUMENT_ZOOM_PRESETS: &[f32] = &[0.25, 0.5, 1.0, 1.5, 2.0];

/// Automatic fit or an explicit actual-size scale selected by the reader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoomPreference {
    FitWidth,
    Fixed { scale: f32 },
}

impl Default for ZoomPreference {
    fn default() -> Self {
        Self::FitWidth
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZoomLabels {
    pub controls: String,
    pub menu: String,
    pub out: String,
    pub into: String,
    pub fit_width: String,
    pub value_template: String,
}

impl ZoomLabels {
    pub fn localized(namespace: &'static str, locale: Locale) -> Self {
        let copy = DocumentCopy::new(namespace, locale);
        Self {
            controls: copy.t("zoomControls").to_string(),
            menu: copy.t("zoomMenu").to_string(),
            out: copy.t("zoomOut").to_string(),
            into: copy.t("zoomIn").to_string(),
            fit_width: copy.t("zoomFitWidth").to_string(),
            value_template: copy.t("zoomValue").to_string(),
        }
    }

    pub fn value(&self, percent: f32) -> String {
        crate::units::u164a::locales::interpolate(
            &self.value_template,
            &[("percent", format!("{percent:.0}").as_str())],
        )
    }
}

impl Default for ZoomLabels {
    fn default() -> Self {
        Self {
            controls: "Zoom controls".into(),
            menu: "Choose zoom".into(),
            out: "Zoom out".into(),
            into: "Zoom in".into(),
            fit_width: "Fit width".into(),
            value_template: "{percent}%".into(),
        }
    }
}

/// An actual-size scale that only shrinks content wider than the viewport.
pub fn fit_width_zoom(
    viewport_width: f32,
    intrinsic_width: Option<f32>,
    horizontal_inset: f32,
) -> f32 {
    match intrinsic_width {
        Some(width) if width > 0.0 => {
            (1.0f32).min((1.0f32).max(viewport_width - horizontal_inset) / width)
        }
        _ => 1.0,
    }
}

pub fn clamp_zoom(scale: f32) -> f32 {
    scale.clamp(DOCUMENT_ZOOM_MINIMUM, DOCUMENT_ZOOM_MAXIMUM)
}

/// Wheel normalization and exponential pinch arithmetic from ZoomViewport.
pub fn pinch_zoom(
    current: f32,
    delta_y: f32,
    delta_mode: WheelDeltaMode,
    viewport_height: f32,
) -> f32 {
    let unit = match delta_mode {
        WheelDeltaMode::Pixel => 1.0,
        WheelDeltaMode::Line => 16.0,
        WheelDeltaMode::Page => viewport_height,
    };
    let delta = (delta_y * unit).clamp(-40.0, 40.0);
    clamp_zoom(current * (-delta * 0.01).exp())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WheelDeltaMode {
    Pixel,
    Line,
    Page,
}

/// Scroll anchoring for a zoom transition when no document surface is hit.
pub fn anchored_scroll_without_surface(
    scroll: (f32, f32),
    viewport_point: (f32, f32),
    previous_zoom: f32,
    next_zoom: f32,
) -> (f32, f32) {
    let ratio = next_zoom / previous_zoom;
    (
        (scroll.0 + viewport_point.0) * ratio - viewport_point.0,
        (scroll.1 + viewport_point.1) * ratio - viewport_point.1,
    )
}

/// Anchoring when the pointer is over a scalable surface. `surface_delta` is the surface's
/// top-left displacement caused by surrounding layout before applying the point scale.
pub fn anchored_scroll_on_surface(
    scroll: (f32, f32),
    surface_delta: (f32, f32),
    surface_point: (f32, f32),
    pointer: (f32, f32),
    previous_zoom: f32,
    next_zoom: f32,
) -> (f32, f32) {
    let ratio = next_zoom / previous_zoom;
    (
        scroll.0 + surface_delta.0 + surface_point.0 * ratio - pointer.0,
        scroll.1 + surface_delta.1 + surface_point.1 * ratio - pointer.1,
    )
}

/// Zoom state isolated by owning tab identity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoomState {
    pub by_tab: HashMap<String, ZoomPreference>,
}

impl ZoomState {
    pub fn zoom(&mut self, tab_id: impl Into<String>, preference: ZoomPreference) {
        self.by_tab.insert(tab_id.into(), preference);
    }
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
    pub fn get(&self, tab_id: &str) -> ZoomPreference {
        self.by_tab.get(tab_id).copied().unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ZoomViewportEvent {
    Preference(ZoomPreference),
    RenderZoom(f32),
}

#[derive(Clone, Debug)]
pub struct ZoomViewportSnapshot {
    pub preference: ZoomPreference,
    pub intrinsic_width: Option<f32>,
    pub horizontal_inset: f32,
    pub labels: ZoomLabels,
}

impl Default for ZoomViewportSnapshot {
    fn default() -> Self {
        Self {
            preference: ZoomPreference::FitWidth,
            intrinsic_width: None,
            horizontal_inset: 0.0,
            labels: ZoomLabels::default(),
        }
    }
}

/// Native viewport presenter. Content remains renderer-owned: callers place this
/// component around their native body and receive preference events for store updates.
pub struct ZoomViewport {
    focus_handle: FocusHandle,
    snapshot: ZoomViewportSnapshot,
    scroll: ScrollHandle,
    controls_visible: bool,
    menu_open: bool,
    rendered_zoom: f32,
}

impl EventEmitter<ZoomViewportEvent> for ZoomViewport {}
impl Focusable for ZoomViewport {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ZoomViewport {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            snapshot: ZoomViewportSnapshot::default(),
            scroll: ScrollHandle::new(),
            controls_visible: false,
            menu_open: false,
            rendered_zoom: 1.0,
        }
    }

    pub fn update_snapshot(&mut self, snapshot: ZoomViewportSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        let zoom = self.current_zoom();
        if zoom != self.rendered_zoom {
            self.rendered_zoom = zoom;
            cx.emit(ZoomViewportEvent::RenderZoom(zoom));
        }
        cx.notify();
    }

    pub fn current_zoom(&self) -> f32 {
        match self.snapshot.preference {
            ZoomPreference::FitWidth => fit_width_zoom(
                f32::from(self.scroll.bounds().size.width),
                self.snapshot.intrinsic_width,
                self.snapshot.horizontal_inset,
            ),
            ZoomPreference::Fixed { scale } => clamp_zoom(scale),
        }
    }

    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    fn set_fixed(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = clamp_zoom(scale);
        self.rendered_zoom = scale;
        self.menu_open = false;
        cx.emit(ZoomViewportEvent::Preference(ZoomPreference::Fixed {
            scale,
        }));
        cx.emit(ZoomViewportEvent::RenderZoom(scale));
        cx.notify();
    }

    fn fit_width(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        cx.emit(ZoomViewportEvent::Preference(ZoomPreference::FitWidth));
        cx.notify();
    }

    fn control_button(
        &self,
        id: &'static str,
        label: SharedString,
        active: bool,
        cx: &mut Context<Self>,
        event: ZoomControlAction,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        div()
            .id(id)
            .h(px(28.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(if active {
                palette.alias_label_primary
            } else {
                palette.alias_label_secondary
            })
            .bg(if active {
                palette.alias_interactive_bg_active
            } else {
                gpui_transparent()
            })
            .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.activate_control(event, cx)))
            .child(label)
            .into_any_element()
    }

    fn activate_control(&mut self, action: ZoomControlAction, cx: &mut Context<Self>) {
        match action {
            ZoomControlAction::ToggleMenu => {
                self.menu_open = !self.menu_open;
                self.controls_visible = true;
            }
            ZoomControlAction::Fit => self.fit_width(cx),
            ZoomControlAction::Fixed(scale) => self.set_fixed(scale, cx),
            ZoomControlAction::Out => {
                let current = self.current_zoom();
                self.set_fixed(clamp_zoom(current / 1.25), cx);
            }
            ZoomControlAction::In => {
                let current = self.current_zoom();
                self.set_fixed(clamp_zoom(current * 1.25), cx);
            }
        }
        cx.notify();
    }

    /// Wrap renderer-owned content in the measured native scroll surface.
    pub fn frame(&mut self, content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let zoom = self.current_zoom();
        let percent = self.snapshot.labels.value(zoom * 100.0);
        let mut controls = div()
            .absolute()
            .bottom(px(12.0))
            .left_1_2()
            .flex()
            .items_center()
            .gap(px(2.0))
            .rounded(px(8.0))
            .bg(palette.alias_bg_layer_2)
            .border_1()
            .border_color(palette.alias_border_l2)
            .p(px(2.0));
        controls = controls.child(self.control_button(
            "zoom-out",
            self.snapshot.labels.out.clone().into(),
            false,
            cx,
            ZoomControlAction::Out,
        ));
        controls = controls.child(self.control_button(
            "zoom-menu",
            percent.into(),
            self.menu_open,
            cx,
            ZoomControlAction::ToggleMenu,
        ));
        controls = controls.child(self.control_button(
            "zoom-in",
            self.snapshot.labels.into.clone().into(),
            false,
            cx,
            ZoomControlAction::In,
        ));
        if self.menu_open {
            let mut menu = div()
                .absolute()
                .bottom(px(44.0))
                .left_1_2()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .rounded(px(8.0))
                .bg(palette.alias_bg_layer_2)
                .border_1()
                .border_color(palette.alias_border_l2)
                .p(px(4.0));
            menu = menu.child(self.control_button(
                "zoom-fit",
                self.snapshot.labels.fit_width.clone().into(),
                matches!(self.snapshot.preference, ZoomPreference::FitWidth),
                cx,
                ZoomControlAction::Fit,
            ));
            for preset in DOCUMENT_ZOOM_PRESETS {
                let label = self.snapshot.labels.value(preset * 100.0);
                menu = menu.child(self.control_button("zoom-preset", label.into(), matches!(self.snapshot.preference, ZoomPreference::Fixed { scale } if (scale - preset).abs() < f32::EPSILON), cx, ZoomControlAction::Fixed(*preset)));
            }
            controls = controls.child(menu);
        }
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .id("document-zoom-scrollport")
                    .size_full()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(CONTROLS_REVEAL_HEIGHT_PX)),
            )
            .when(self.snapshot.intrinsic_width.is_some(), |style| {
                style.child(controls)
            })
            .into_any_element()
    }
}

fn gpui_transparent() -> dsh_ui_prelude::gpui::Rgba {
    dsh_ui_prelude::gpui::transparent_black().into()
}

#[derive(Clone, Copy, Debug)]
enum ZoomControlAction {
    ToggleMenu,
    Fit,
    Fixed(f32),
    Out,
    In,
}

impl Render for ZoomViewport {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        self.frame(div().into_any_element(), cx)
    }
}

pub fn pdf_zoom_labels(locale: Locale) -> ZoomLabels {
    ZoomLabels::localized(PDF_NS, locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_width_never_upscales_missing_or_small_content() {
        assert_eq!(fit_width_zoom(200.0, None, 24.0), 1.0);
        assert_eq!(fit_width_zoom(200.0, Some(0.0), 24.0), 1.0);
        assert_eq!(fit_width_zoom(200.0, Some(100.0), 24.0), 1.0);
        assert_eq!(fit_width_zoom(500.0, Some(1000.0), 20.0), 0.48);
    }

    #[test]
    fn pinch_uses_normalized_deltas_and_clamps() {
        assert!(pinch_zoom(1.0, 40.0, WheelDeltaMode::Pixel, 500.0) < 1.0);
        assert_eq!(
            pinch_zoom(4.0, -10_000.0, WheelDeltaMode::Pixel, 500.0),
            4.0
        );
        assert_eq!(
            pinch_zoom(0.25, 10_000.0, WheelDeltaMode::Pixel, 500.0),
            0.25
        );
    }

    #[test]
    fn surfaceless_anchor_scales_around_viewport_point() {
        assert_eq!(
            anchored_scroll_without_surface((10.0, 20.0), (100.0, 50.0), 1.0, 2.0),
            (210.0, 120.0)
        );
    }

    #[test]
    fn zoom_store_forgets_only_closed_tab() {
        let mut state = ZoomState::default();
        state.zoom("one", ZoomPreference::Fixed { scale: 1.5 });
        state.zoom("two", ZoomPreference::FitWidth);
        state.forget("one");
        assert_eq!(state.get("two"), ZoomPreference::FitWidth);
        assert_eq!(state.get("one"), ZoomPreference::FitWidth);
    }
}
