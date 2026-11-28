//! Transcript width axis: persistence parsing, adaptive clamps, drag state, and wheel forwarding.

use dsh_prelude::serde::{Deserialize, Serialize};

/// localStorage key for the dragged transcript width preference (px).
pub const WIDTH_PREF_KEY: &str = "dsh.conversation.contentWidth";
pub const CONTENT_MIN: f32 = 640.0;
pub const CONTENT_EDGE_BUDGET: f32 = 176.0;
pub const FALLBACK_WHEEL_LINE_PX: f32 = 16.0;

/// Key/value backing store corresponding to browser `localStorage`.
pub trait WidthPreferenceStorage {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&mut self, key: &str, value: &str);
    fn remove(&mut self, key: &str);
}

/// In-memory storage useful for tests and for a shell before settings storage attaches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryWidthPreferenceStorage {
    value: Option<String>,
}

impl WidthPreferenceStorage for MemoryWidthPreferenceStorage {
    fn get(&self, key: &str) -> Option<String> {
        (key == WIDTH_PREF_KEY)
            .then(|| self.value.clone())
            .flatten()
    }

    fn set(&mut self, key: &str, value: &str) {
        if key == WIDTH_PREF_KEY {
            self.value = Some(value.to_owned());
        }
    }

    fn remove(&mut self, key: &str) {
        if key == WIDTH_PREF_KEY {
            self.value = None;
        }
    }
}

/// Read a valid persisted width preference, or `None` when absent or corrupt.
pub fn read_width_preference(raw: Option<&str>) -> Option<f32> {
    let value: f32 = raw?.trim().parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Resolve the width displayed for one measured Conversation column.
pub fn resolve_content_width(column_width: f32, preference: Option<f32>) -> f32 {
    let max = CONTENT_MIN.max(column_width - CONTENT_EDGE_BUDGET);
    if let Some(preference) = preference {
        return preference.max(CONTENT_MIN).min(max);
    }
    (column_width * 0.64).min(880.0).max(680.0)
}

/// Width change per outward pointer pixel: 1 while the scrollport has an end reserve, otherwise 2.
pub fn width_per_pixel(scrollport_padding_inline_end: Option<f32>) -> f32 {
    if scrollport_padding_inline_end.unwrap_or(0.0) > 0.0 {
        1.0
    } else {
        2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthHandleSide {
    Left,
    Right,
}

/// Pointer-captured width drag state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidthDrag {
    pub side: WidthHandleSide,
    pub origin_x: f32,
    pub latest_x: f32,
    applied_x: f32,
    width: f32,
    dragging: bool,
}

impl WidthDrag {
    pub fn start(side: WidthHandleSide, pointer_x: f32, start_width: f32) -> Self {
        Self {
            side,
            origin_x: pointer_x,
            latest_x: pointer_x,
            applied_x: pointer_x,
            width: start_width,
            dragging: true,
        }
    }

    /// Advance to a newly delivered pointer x and return the unclamped width.
    pub fn outward_width(&mut self, scale: f32) -> f32 {
        let dx = self.latest_x - self.applied_x;
        self.applied_x = self.latest_x;
        let outward = if self.side == WidthHandleSide::Right {
            dx
        } else {
            -dx
        };
        self.width += outward * scale;
        self.width
    }

    pub fn move_to(&mut self, pointer_x: f32, scale: f32) -> f32 {
        if !self.dragging {
            return self.width;
        }
        self.latest_x = pointer_x;
        self.outward_width(scale)
    }

    /// Finish the drag. A press-only gesture does not overwrite a wider stored
    /// preference with its window-clamped display value.
    pub fn finish(mut self, pointer_x: f32, scale: f32) -> Option<f32> {
        if !self.dragging {
            return None;
        }
        self.dragging = false;
        self.latest_x = pointer_x;
        let width = self.outward_width(scale);
        (self.latest_x != self.origin_x).then_some(width)
    }

    /// Cancellation abandons persistence and restores the saved width through resize publication.
    pub fn cancel(mut self) {
        self.dragging = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthWheelDeltaMode {
    Pixel,
    Line,
    Page,
}

/// Convert a wheel event's vertical delta to scrollport pixels.
pub fn wheel_delta_y(
    delta_y: f32,
    delta_mode: WidthWheelDeltaMode,
    line_height: Option<f32>,
    scrollport_client_height: f32,
) -> f32 {
    match delta_mode {
        WidthWheelDeltaMode::Pixel => delta_y,
        WidthWheelDeltaMode::Line => {
            delta_y
                * line_height
                    .filter(|value| value.is_finite())
                    .unwrap_or(FALLBACK_WHEEL_LINE_PX)
        }
        WidthWheelDeltaMode::Page => delta_y * scrollport_client_height,
    }
}

/// CSS-variable values the axis publishes for one measured column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublishedWidths {
    pub column_width: f32,
    pub user_width: Option<f32>,
}

pub fn publish_widths(column_width: f32, preference: Option<f32>) -> PublishedWidths {
    PublishedWidths {
        column_width,
        user_width: preference
            .map(|preference| resolve_content_width(column_width, Some(preference))),
    }
}

/// Stateful native owner for the width controls occurrence.
#[derive(Debug)]
pub struct ConversationWidthControls<S: WidthPreferenceStorage> {
    pub phase: ConversationPhase,
    pub column_width: Option<f32>,
    pub storage: S,
}

/// Conversation presentation phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationPhase {
    #[default]
    Settling,
    Hero,
    Active,
}

impl<S: WidthPreferenceStorage> ConversationWidthControls<S> {
    pub fn new(phase: ConversationPhase, storage: S) -> Self {
        Self {
            phase,
            column_width: None,
            storage,
        }
    }

    pub fn preference(&self) -> Option<f32> {
        read_width_preference(self.storage.get(WIDTH_PREF_KEY).as_deref())
    }

    pub fn resize(&mut self, column_width: f32) -> PublishedWidths {
        let rounded = column_width.round();
        self.column_width = Some(rounded);
        publish_widths(rounded, self.preference())
    }

    pub fn start_width(&self) -> f32 {
        resolve_content_width(self.column_width.unwrap_or(0.0), self.preference())
    }

    pub fn drag_width(&self, width: f32) -> f32 {
        resolve_content_width(self.column_width.unwrap_or(0.0), Some(width))
    }

    pub fn commit_width(&mut self, width: f32) -> f32 {
        let resolved = self.drag_width(width);
        self.storage.set(WIDTH_PREF_KEY, &format_number(resolved));
        resolved
    }

    /// Handles exist only in the active phase.
    pub fn handles_visible(&self) -> bool {
        self.column_width.is_some() && self.phase == ConversationPhase::Active
    }
}

fn format_number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as u64)
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_accepts_positive_finite_numbers_only() {
        assert_eq!(read_width_preference(None), None);
        assert_eq!(read_width_preference(Some("930")), Some(930.0));
        assert_eq!(read_width_preference(Some("0")), None);
        assert_eq!(read_width_preference(Some("NaN")), None);
        assert_eq!(read_width_preference(Some("junk")), None);
    }

    #[test]
    fn adaptive_width_and_preference_clamp_match_the_oracle() {
        assert_eq!(resolve_content_width(1600.0, None), 880.0);
        assert_eq!(resolve_content_width(1600.0, Some(930.0)), 930.0);
        assert_eq!(resolve_content_width(900.0, Some(930.0)), 724.0);
        assert_eq!(resolve_content_width(500.0, Some(10.0)), 640.0);
    }

    #[test]
    fn drag_scales_centered_and_reserved_edges() {
        assert_eq!(width_per_pixel(Some(176.0)), 1.0);
        assert_eq!(width_per_pixel(Some(0.0)), 2.0);
        let drag = WidthDrag::start(WidthHandleSide::Right, 800.0, 880.0);
        assert_eq!(drag.finish(825.0, 2.0), Some(930.0));
        let drag = WidthDrag::start(WidthHandleSide::Left, 400.0, 880.0);
        assert_eq!(drag.finish(375.0, 1.0), Some(905.0));
        let press = WidthDrag::start(WidthHandleSide::Right, 800.0, 724.0);
        assert_eq!(press.finish(800.0, 2.0), None);
    }

    #[test]
    fn wheel_modes_convert_to_pixels() {
        assert_eq!(
            wheel_delta_y(120.0, WidthWheelDeltaMode::Pixel, None, 480.0),
            120.0
        );
        assert_eq!(
            wheel_delta_y(3.0, WidthWheelDeltaMode::Line, Some(20.0), 480.0),
            60.0
        );
        assert_eq!(
            wheel_delta_y(3.0, WidthWheelDeltaMode::Line, None, 480.0),
            48.0
        );
        assert_eq!(
            wheel_delta_y(-1.0, WidthWheelDeltaMode::Page, None, 480.0),
            -480.0
        );
    }
}

use std::rc::Rc;

use dsh_ui_prelude::ActiveTheme;
use dsh_ui_prelude::gpui::{
    AnyElement, App, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

/// Geometry of one width-handle strip in body coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidthHandleMetrics {
    pub side: WidthHandleSide,
    pub x: f32,
    pub width: f32,
}

/// Resolve both hit-strip geometries from the same CSS arithmetic as the oracle.
pub fn width_handle_metrics(
    container_width: f32,
    content_width: f32,
    end_inset: f32,
) -> [WidthHandleMetrics; 2] {
    let left_width = ((container_width - end_inset - content_width) / 2.0 - 48.0).min(10.0);
    let right_width = ((container_width + end_inset - content_width) / 2.0 - 48.0).min(10.0);
    let left_right_edge =
        container_width - (container_width / 2.0 + end_inset / 2.0 + content_width / 2.0 + 24.0);
    let right_left_edge = container_width / 2.0 - end_inset / 2.0 + content_width / 2.0 + 24.0;
    [
        WidthHandleMetrics {
            side: WidthHandleSide::Left,
            x: left_right_edge - left_width.max(0.0),
            width: left_width.max(0.0),
        },
        WidthHandleMetrics {
            side: WidthHandleSide::Right,
            x: right_left_edge,
            width: right_width.max(0.0),
        },
    ]
}

/// Native gestures emitted by the two hit strips. Integration owns capture,
/// frame coalescing, persistence, and wheel retargeting to the scrollport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthGesture {
    Press {
        side: WidthHandleSide,
        x: f32,
    },
    Move {
        side: WidthHandleSide,
        x: f32,
        y_in_strip: f32,
    },
    Release {
        side: WidthHandleSide,
        x: f32,
    },
    Cancel {
        side: WidthHandleSide,
    },
    Wheel {
        side: WidthHandleSide,
        delta_y: f32,
        ctrl_key: bool,
    },
}

pub type WidthGestureDispatch = Rc<dyn Fn(WidthGesture, &mut Window, &mut App)>;

/// Render the two active-phase hit strips. The strips are invisible; their
/// 2px pointer-following glow is represented by a native child while hovered
/// or dragged by integration state.
pub fn render_width_handles(
    container_width: f32,
    content_width: f32,
    end_inset: f32,
    active: bool,
    dragging: Option<WidthHandleSide>,
    hovered: Option<WidthHandleSide>,
    pointer_y: Option<f32>,
    dispatch: &WidthGestureDispatch,
    cx: &App,
) -> Option<AnyElement> {
    if !active {
        return None;
    }
    let palette = &cx.theme().palette;
    let mut root = div().absolute().inset_0().w_full().h_full();
    for metrics in width_handle_metrics(container_width, content_width, end_inset) {
        if metrics.width <= 0.0 {
            continue;
        }
        let side = metrics.side;
        let press = dispatch.clone();
        let movement = dispatch.clone();
        let release = dispatch.clone();
        let wheel = dispatch.clone();
        let glow_x = if side == WidthHandleSide::Left {
            metrics.width - 6.0
        } else {
            4.0
        };
        let mut strip = div()
            .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                "conversation-width-handle:{}",
                match side {
                    WidthHandleSide::Left => "left",
                    WidthHandleSide::Right => "right",
                }
            )))
            .absolute()
            .top(px(0.0))
            .bottom(px(0.0))
            .left(px(metrics.x))
            .w(px(metrics.width))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                press(
                    WidthGesture::Press {
                        side,
                        x: f32::from(event.position.x),
                    },
                    window,
                    cx,
                )
            })
            .on_mouse_move(move |event, window, cx| {
                if event.dragging() {
                    movement(
                        WidthGesture::Move {
                            side,
                            x: f32::from(event.position.x),
                            y_in_strip: pointer_y.unwrap_or(f32::from(event.position.y)),
                        },
                        window,
                        cx,
                    )
                }
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                release(
                    WidthGesture::Release {
                        side,
                        x: f32::from(event.position.x),
                    },
                    window,
                    cx,
                )
            })
            .on_scroll_wheel(move |event, window, cx| {
                let delta_y = match event.delta {
                    dsh_ui_prelude::gpui::ScrollDelta::Pixels(point) => f32::from(point.y),
                    dsh_ui_prelude::gpui::ScrollDelta::Lines(point) => {
                        point.y * FALLBACK_WHEEL_LINE_PX
                    }
                };
                wheel(
                    WidthGesture::Wheel {
                        side,
                        delta_y,
                        ctrl_key: event.modifiers.control,
                    },
                    window,
                    cx,
                )
            });
        if dragging == Some(side) || hovered == Some(side) {
            strip = strip.child(
                div()
                    .absolute()
                    .top(px(pointer_y.unwrap_or(0.0) - 36.0))
                    .left(px(glow_x))
                    .w(px(2.0))
                    .h(px(72.0))
                    .rounded(px(2.0))
                    .bg(palette.alias_scrollbar_bg_l1),
            );
        }
        root = root.child(strip);
    }
    Some(root.into_any_element())
}
