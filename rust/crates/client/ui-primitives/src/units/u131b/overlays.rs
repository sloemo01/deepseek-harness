//! Placement arithmetic, transient overlays, submenu facades, and zoom controls.

use std::{rc::Rc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{self, App, ClickEvent, ElementId, SharedString, Window, prelude::*},
    icon,
    metrics::radius,
    px,
};

use crate::units::u129a::{ButtonKind, ButtonSize, button, menu_surface};

/// Bubble placement relative to the anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TooltipSide {
    Right,
    Left,
    Bottom,
    Top,
}

impl TooltipSide {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Bottom => "bottom",
            Self::Top => "top",
        }
    }

    const fn opposite(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementAnchor {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipAlign {
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementInput {
    pub anchor: PlacementAnchor,
    pub width: f64,
    pub height: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub side: TooltipSide,
    pub align: TooltipAlign,
    pub gap: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipPlacement {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub side: TooltipSide,
    /// No complete side fits, so placement is bounded by the viewport instead.
    pub overflow: bool,
}

/// Prefer the requested side, its opposite, then perpendicular sides without covering the anchor.
/// Horizontal gaps remain 10px, exactly as `tooltip-placement.ts`.
pub fn place_tooltip(input: PlacementInput) -> TooltipPlacement {
    let anchor = input.anchor;
    let viewport_width = input.viewport_width;
    let viewport_height = input.viewport_height;
    let side = input.side;
    let align = input.align;
    let gap = input.gap;
    let margin = 12.0;
    let max_width = (viewport_width - margin * 2.0).max(0.0);
    let max_height = (viewport_height - margin * 2.0).max(0.0);
    let width = input.width.min(max_width);
    let height = input.height.min(max_height);
    let clamp_x = |x: f64| x.max(margin).min(viewport_width - margin - width);
    let clamp_y = |y: f64| y.max(margin).min(viewport_height - margin - height);
    let horizontal = matches!(side, TooltipSide::Right | TooltipSide::Left);
    let mut candidates = [side, side.opposite(), TooltipSide::Bottom, TooltipSide::Top];
    if horizontal {
        candidates[2] = TooltipSide::Bottom;
        candidates[3] = TooltipSide::Top;
    } else {
        candidates[2] = TooltipSide::Right;
        candidates[3] = TooltipSide::Left;
    }
    let position = |candidate: TooltipSide| -> (f64, f64) {
        match candidate {
            TooltipSide::Right => (
                anchor.right + 10.0,
                clamp_y((anchor.top + anchor.bottom - height) / 2.0),
            ),
            TooltipSide::Left => (
                anchor.left - 10.0 - width,
                clamp_y((anchor.top + anchor.bottom - height) / 2.0),
            ),
            TooltipSide::Bottom => (
                clamp_x(if align == TooltipAlign::End {
                    anchor.right - width
                } else {
                    (anchor.left + anchor.right - width) / 2.0
                }),
                anchor.bottom + gap,
            ),
            TooltipSide::Top => (
                clamp_x(if align == TooltipAlign::End {
                    anchor.right - width
                } else {
                    (anchor.left + anchor.right - width) / 2.0
                }),
                anchor.top - gap - height,
            ),
        }
    };
    for candidate in candidates {
        let (left, top) = position(candidate);
        if left >= margin
            && top >= margin
            && left + width <= viewport_width - margin
            && top + height <= viewport_height - margin
        {
            return TooltipPlacement {
                left,
                top,
                side: candidate,
                width,
                height,
                overflow: false,
            };
        }
    }
    let (left, top) = position(side);
    TooltipPlacement {
        left: clamp_x(left),
        top: clamp_y(top),
        side,
        width,
        height,
        overflow: true,
    }
}

/// Full-opacity hold before the fade starts, when the owner names none.
pub const TOAST_HOLD_MS: u64 = 3000;
/// Fade duration. Must agree with the stylesheet's 1000ms toast-fade duration.
pub const TOAST_FADE_MS: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastPhase {
    Entering,
    Holding,
    Fading,
    Done,
}

/// Toast lifetime clock. Parent rerenders with unchanged `hold` do not extend it;
/// completion fires once at `hold + 1000ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastClock {
    hold: Duration,
    elapsed: Duration,
    done_reported: bool,
}

impl ToastClock {
    pub fn new(hold_ms: Option<u64>) -> Self {
        Self {
            hold: Duration::from_millis(hold_ms.unwrap_or(TOAST_HOLD_MS)),
            elapsed: Duration::ZERO,
            done_reported: false,
        }
    }

    pub fn advance(&mut self, delta: Duration) {
        self.elapsed += delta;
    }

    pub fn phase(&self) -> ToastPhase {
        if self.elapsed >= self.hold + Duration::from_millis(TOAST_FADE_MS) {
            ToastPhase::Done
        } else if self.elapsed >= self.hold {
            ToastPhase::Fading
        } else if self.elapsed >= Duration::from_millis(160) {
            ToastPhase::Holding
        } else {
            ToastPhase::Entering
        }
    }

    /// Latest-owner completion callback boundary. Returns true only once.
    pub fn finish_if_due(&mut self) -> bool {
        if self.done_reported || self.phase() != ToastPhase::Done {
            return false;
        }
        self.done_reported = true;
        true
    }

    pub fn opacity(&self) -> f32 {
        match self.phase() {
            ToastPhase::Entering => (self.elapsed.as_millis() as f32 / 160.0).clamp(0.0, 1.0),
            ToastPhase::Holding => 1.0,
            ToastPhase::Fading => {
                1.0 - ((self.elapsed - self.hold).as_millis() as f32 / TOAST_FADE_MS as f32)
                    .clamp(0.0, 1.0)
            }
            ToastPhase::Done => 0.0,
        }
    }
}

#[derive(Clone)]
pub struct ToastAction {
    pub label: SharedString,
    pub prefix: Option<SharedString>,
    pub on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
}

/// Native toast body. Top-center/fixed anchoring is supplied by the overlay host;
/// `anchor_center_x` reproduces the measured owner-anchor x coordinate when present.
pub fn toast_body(
    text: impl Into<SharedString>,
    success: bool,
    leading_icon: Option<gpui::AnyElement>,
    actions: Vec<ToastAction>,
    opacity: f32,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .max_w(px(640.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .bg(p.alias_toast_bg)
        .text_color(p.alias_toast_label)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .shadow(crate::units::u129a::shadow_lv3())
        .opacity(opacity);
    if success {
        row = row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .text_color(p.alias_state_success_primary)
                .child(icon("check-circle-outline").size(16.0)),
        );
    } else if let Some(icon) = leading_icon {
        row = row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .text_color(p.alias_state_warn_label)
                .child(icon),
        );
    }
    let mut sentence = div().min_w_0().child(text.into());
    for action in actions {
        if let Some(prefix) = action.prefix {
            sentence = sentence.child(prefix);
        }
        let label = action.label.clone();
        sentence = sentence.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "toast-action-{label}"
                ))))
                .mx(px(3.0))
                .text_color(p.alias_toast_action)
                .cursor_pointer()
                .hover(|style| style.opacity(0.8))
                .on_click(move |event, window, cx| (action.on_click)(event, window, cx))
                .child(label),
        );
    }
    row.child(sentence)
}

/** Shared fixed document scales used by preview surfaces and their controls. */
pub const DOCUMENT_ZOOM_MINIMUM: f64 = 0.25;
pub const DOCUMENT_ZOOM_MAXIMUM: f64 = 4.0;
pub const DOCUMENT_ZOOM_STEP: f64 = 0.25;
pub const DOCUMENT_ZOOM_PRESETS: &[f64] = &[0.25, 0.5, 1.0, 1.5, 2.0];

/// Step to the next fixed increment in the oracle's direction-sensitive way.
pub fn stepped_zoom(zoom: f64, direction: i8) -> f64 {
    let step = if direction < 0 {
        (zoom / DOCUMENT_ZOOM_STEP).ceil() - 1.0
    } else {
        (zoom / DOCUMENT_ZOOM_STEP).floor() + 1.0
    };
    (step * DOCUMENT_ZOOM_STEP).clamp(DOCUMENT_ZOOM_MINIMUM, DOCUMENT_ZOOM_MAXIMUM)
}

#[derive(Clone)]
pub struct DocumentZoomLabels {
    pub controls: SharedString,
    pub menu: SharedString,
    pub out: SharedString,
    pub into: SharedString,
    pub value: Rc<dyn Fn(f64) -> SharedString>,
}

/// Live percentage display updated independently from the document tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomControlsModel {
    committed: f64,
    transient: Option<f64>,
    pub open: bool,
    pub hovered: bool,
    pub focused: bool,
}

impl ZoomControlsModel {
    pub fn new(zoom: f64) -> Self {
        Self {
            committed: zoom,
            transient: None,
            open: false,
            hovered: false,
            focused: false,
        }
    }

    /// Committed zoom replacement drops the shown gesture scale even when the
    /// committed value later returns to the transient number.
    pub fn commit_zoom(&mut self, zoom: f64) {
        if self.committed != zoom {
            self.committed = zoom;
            self.transient = None;
        }
    }

    pub fn show_zoom(&mut self, zoom: f64) {
        self.transient = Some(zoom);
    }

    pub fn display_zoom(&self) -> f64 {
        self.transient.unwrap_or(self.committed)
    }

    pub fn active(&self) -> bool {
        self.open || self.hovered || self.focused
    }

    pub fn selected_menu_id(&self, fit_selected: bool) -> Option<String> {
        if fit_selected {
            return Some("fit".into());
        }
        let display = self.display_zoom();
        DOCUMENT_ZOOM_PRESETS
            .iter()
            .find(|preset| **preset == display)
            .map(|preset| preset.to_string())
    }
}

/// Render the floating zoom toolbar. Menu popup behavior is intentionally owned
/// by the menu lane; this adapter exposes exact zoom buttons and percentage state.
pub fn zoom_controls_toolbar(
    model: ZoomControlsModel,
    labels: DocumentZoomLabels,
    visible: bool,
    on_zoom: Rc<dyn Fn(f64, &mut Window, &mut App)>,
    on_menu: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let display = model.display_zoom();
    let zoom_out = on_zoom.clone();
    let zoom_in = on_zoom.clone();
    let out_value = stepped_zoom(display, -1);
    let in_value = stepped_zoom(display, 1);
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .px(px(6.0))
        .py(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .rounded(px(radius::LG))
        .bg(p.alias_bg_layer_1)
        .text_color(p.alias_label_primary)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .opacity(if visible || model.active() { 1.0 } else { 0.0 })
        .child(button(
            "document-zoom-out",
            ButtonKind::Ghost,
            ButtonSize::Small,
            "−",
            (display > DOCUMENT_ZOOM_MINIMUM).then_some(
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    zoom_out(out_value, window, cx)
                },
            ),
            cx,
        ))
        .child(
            div()
                .id("document-zoom-menu")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .min_w(px(58.0))
                .px(px(6.0))
                .h(px(28.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .focus_ring(cx)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .on_click(move |_, window, cx| on_menu(window, cx))
                .child((labels.value)((display * 100.0).round()))
                .child(icon("chevron-down-outline").size(12.0)),
        )
        .child(button(
            "document-zoom-in",
            ButtonKind::Ghost,
            ButtonSize::Small,
            "+",
            (display < DOCUMENT_ZOOM_MAXIMUM).then_some(
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    zoom_in(in_value, window, cx)
                },
            ),
            cx,
        ))
}

/// Narrow cross-lane menu row facade. `MenuRow.tsx` and `useMenuSubmenu.ts` are
/// owned by another ui-primitives unit; this mirrors the data needed by the portaled
/// child panel without claiming their implementation.
#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuRow {
    pub id: String,
    pub label: SharedString,
    pub disabled: bool,
    pub danger: bool,
    pub shortcut: Option<SharedString>,
    pub has_icon: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SubmenuEntry {
    Row(SubmenuRow),
    Separator,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubmenuLayout {
    #[default]
    Side,
    Page,
}

#[derive(Clone, Debug)]
pub struct SubmenuPanelModel {
    pub parent_anchor: String,
    pub hidden: bool,
    pub measured: bool,
    pub layout: SubmenuLayout,
}

impl SubmenuPanelModel {
    /// CSS custom property pair from `anchors` in the oracle.
    pub fn anchors(&self) -> Vec<(String, String)> {
        let mut values = vec![(
            "--dsh-submenu-parent".to_string(),
            self.parent_anchor.clone(),
        )];
        if self.hidden {
            values.push(("visibility".to_string(), "hidden".to_string()));
        }
        values
    }
}

/// Render one child menu list with a non-selecting back row in single-page placement.
pub fn submenu_panel(
    rows: &[SubmenuEntry],
    model: &SubmenuPanelModel,
    compact: bool,
    dense: bool,
    back_label: Option<SharedString>,
    on_select: Rc<dyn Fn(String, &mut Window, &mut App)>,
    on_back: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let mut surface = menu_surface(cx.theme(), compact);
    if model.hidden {
        surface = surface.opacity(0.0);
    }
    if model.layout == SubmenuLayout::Page {
        let back = on_back.clone();
        surface = surface
            .child(
                div()
                    .id("submenu-back")
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(if dense { 28.0 } else { 32.0 }))
                    .px(px(8.0))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_click(move |_, window, cx| back(window, cx))
                    .child(icon("chevron-left-outline").size(16.0))
                    .child(back_label.unwrap_or_else(|| "Back".into())),
            )
            .child(div().h(px(1.0)).bg(p.alias_border_l3));
    }
    let mut viewport = div().flex().flex_col().min_h_0();
    for row in rows {
        match row {
            SubmenuEntry::Separator => {
                viewport = viewport.child(div().h(px(1.0)).my(px(4.0)).bg(p.alias_border_l3));
            }
            SubmenuEntry::Row(row) => {
                let choose = on_select.clone();
                let id = row.id.clone();
                let color = if row.danger {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_primary
                };
                let mut item = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "submenu-row-{}",
                        row.id
                    ))))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(if dense { 28.0 } else { 32.0 }))
                    .px(px(8.0))
                    .rounded(px(radius::SM))
                    .text_color(color)
                    .child(row.label.clone());
                if let Some(shortcut) = &row.shortcut {
                    item = item.child(
                        div()
                            .ml_auto()
                            .text_color(p.alias_label_tertiary)
                            .child(shortcut.clone()),
                    );
                }
                if row.disabled {
                    item = item.opacity(0.45);
                } else {
                    item = item
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .on_click(move |_, window, cx| choose(id.clone(), window, cx));
                }
                viewport = viewport.child(item);
            }
        }
    }
    surface.child(viewport)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> PlacementInput {
        PlacementInput {
            anchor: PlacementAnchor {
                left: 400.0,
                right: 422.0,
                top: 400.0,
                bottom: 422.0,
            },
            width: 118.0,
            height: 26.0,
            viewport_width: 1280.0,
            viewport_height: 900.0,
            side: TooltipSide::Right,
            align: TooltipAlign::Center,
            gap: 8.0,
        }
    }

    #[test]
    fn tooltip_placement_matches_oracle_snapshots() {
        assert_eq!(
            place_tooltip(input()),
            TooltipPlacement {
                left: 432.0,
                top: 398.0,
                width: 118.0,
                height: 26.0,
                side: TooltipSide::Right,
                overflow: false,
            }
        );
        let right_edge = PlacementInput {
            anchor: PlacementAnchor {
                left: 1150.5,
                right: 1172.5,
                top: 736.08,
                bottom: 758.08,
            },
            ..input()
        };
        assert_eq!(
            place_tooltip(right_edge),
            TooltipPlacement {
                left: 1022.5,
                top: 734.08,
                width: 118.0,
                height: 26.0,
                side: TooltipSide::Left,
                overflow: false,
            }
        );
        let huge = PlacementInput {
            width: 4000.0,
            height: 8000.0,
            ..input()
        };
        assert_eq!(
            place_tooltip(huge),
            TooltipPlacement {
                left: 12.0,
                top: 12.0,
                width: 1256.0,
                height: 876.0,
                side: TooltipSide::Right,
                overflow: true,
            }
        );
    }

    #[test]
    fn zoom_steps_and_transient_commit_match_oracle() {
        assert_eq!(stepped_zoom(1.13, -1), 1.0);
        assert_eq!(stepped_zoom(0.8, -1), 0.75);
        assert_eq!(stepped_zoom(0.8, 1), 1.0);
        assert_eq!(stepped_zoom(4.0, 1), 4.0);
        let mut model = ZoomControlsModel::new(1.0);
        model.show_zoom(0.8);
        assert_eq!(model.display_zoom(), 0.8);
        model.commit_zoom(2.0);
        model.commit_zoom(1.0);
        assert_eq!(model.display_zoom(), 1.0);
    }

    #[test]
    fn toast_clock_reports_done_once() {
        let mut clock = ToastClock::new(None);
        clock.advance(Duration::from_millis(3999));
        assert!(!clock.finish_if_due());
        clock.advance(Duration::from_millis(1));
        assert!(clock.finish_if_due());
        assert!(!clock.finish_if_due());
    }
}
