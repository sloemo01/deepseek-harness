//! Tab-local zoom preferences for zoomable document renderers.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Automatic fit or an explicit actual-size scale selected by the reader.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ZoomPreference {
    FitWidth,
    Fixed { scale: f32 },
}

/// Default preference for a newly opened zoomable preview.
pub const FIT_WIDTH: ZoomPreference = ZoomPreference::FitWidth;
pub const DEFAULT_ZOOM: ZoomPreference = FIT_WIDTH;

impl Default for ZoomPreference {
    fn default() -> Self {
        DEFAULT_ZOOM
    }
}

/// Zoom state isolated by owning tab record.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ZoomState {
    pub by_tab: BTreeMap<String, ZoomPreference>,
}

impl ZoomState {
    pub fn zoom(&mut self, tab_id: impl Into<String>, preference: ZoomPreference) {
        self.by_tab.insert(tab_id.into(), preference);
    }

    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }

    pub fn for_tab(&self, tab_id: &str) -> ZoomPreference {
        self.by_tab.get(tab_id).copied().unwrap_or(DEFAULT_ZOOM)
    }
}

/// Geometry-independent helper for the zoom control's percentage label.
pub fn zoom_percent(preference: ZoomPreference) -> Option<u32> {
    match preference {
        ZoomPreference::FitWidth => None,
        ZoomPreference::Fixed { scale } => Some((scale * 100.0).round() as u32),
    }
}

/// Document-wide zoom limits and step constants.
pub const ZOOM_MINIMUM: f64 = 0.25;
pub const ZOOM_MAXIMUM: f64 = 4.0;
pub const ZOOM_STEP: f64 = 0.25;
pub const ZOOM_PRESETS: [f64; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];
pub const PINCH_SETTLE_MS: u64 = 120;
pub const CONTROLS_HIDE_MS: u64 = 420;
pub const CONTROLS_REVEAL_HEIGHT: f64 = 72.0;

pub fn clamp_zoom(zoom: f64) -> f64 {
    zoom.clamp(ZOOM_MINIMUM, ZOOM_MAXIMUM)
}

/// Normalize browser wheel deltas before the exponential ctrl-zoom formula.
pub fn wheel_delta_pixels(delta: f64, line_mode: bool, page_mode: bool, client_height: f64) -> f64 {
    let unit = if page_mode {
        client_height
    } else if line_mode {
        16.0
    } else {
        1.0
    };
    (delta * unit).clamp(-40.0, 40.0)
}

/// Ctrl-wheel zoom uses the browser source's exponential scale so repeated
/// small wheel events multiply rather than linearly jump.
pub fn ctrl_wheel_zoom(zoom: f64, delta_pixels: f64) -> f64 {
    clamp_zoom(zoom * (-delta_pixels * 0.01).exp())
}

/// Fit-width is capped at 100%; empty or unknown intrinsic width means 100%.
pub fn fit_width_zoom(
    intrinsic_width: Option<f64>,
    viewport_width: f64,
    horizontal_inset: f64,
) -> f64 {
    match intrinsic_width {
        Some(width) if width > 0.0 => {
            (viewport_width - horizontal_inset)
                .max(1.0)
                .min(viewport_width.max(1.0))
                / width
        }
        _ => 1.0,
    }
    .min(1.0)
}

/// Toolbar plus/minus motion. Selection snaps to the next exact preset in the
/// direction; values between presets step by the fixed quarter increment.
pub fn stepped_zoom(zoom: f64, direction: i32) -> f64 {
    let current = clamp_zoom(zoom);
    let exact = ZOOM_PRESETS
        .iter()
        .find(|preset| (**preset - current).abs() < 0.000_001)
        .copied();
    let next = if let Some(exact) = exact {
        let index = ZOOM_PRESETS
            .iter()
            .position(|preset| *preset == exact)
            .unwrap_or(2) as i32;
        ZOOM_PRESETS
            .get((index + direction.signum()).clamp(0, ZOOM_PRESETS.len() as i32 - 1) as usize)
            .copied()
            .unwrap_or(exact)
    } else {
        current + ZOOM_STEP * direction.signum() as f64
    };
    clamp_zoom(next)
}

/// Pointer-anchored scroll compensation after a zoom change.
pub fn anchored_scroll(
    scroll: f64,
    pointer: f64,
    viewport_start: f64,
    old_zoom: f64,
    new_zoom: f64,
) -> f64 {
    if old_zoom == 0.0 {
        return scroll;
    }
    let content_pointer = (scroll + pointer - viewport_start) / old_zoom;
    (content_pointer * new_zoom - pointer + viewport_start).max(0.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoomControlsVisibility {
    #[default]
    Hidden,
    Revealed,
    Pinned,
}

/// Pure reveal/hide decision for the overlay controls.
pub fn zoom_controls_visibility(
    pointer_y: Option<f64>,
    zooming: bool,
    pinned: bool,
    hide_deadline_ms: Option<u64>,
    now_ms: u64,
) -> ZoomControlsVisibility {
    if pinned {
        ZoomControlsVisibility::Pinned
    } else if zooming
        || pointer_y.is_some_and(|y| y <= CONTROLS_REVEAL_HEIGHT)
        || hide_deadline_ms.is_some_and(|deadline| now_ms < deadline)
    {
        ZoomControlsVisibility::Revealed
    } else {
        ZoomControlsVisibility::Hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_tabs_use_fit_width_and_forgetting_restores_it() {
        let mut state = ZoomState::default();
        assert_eq!(state.for_tab("a"), FIT_WIDTH);
        state.zoom("a", ZoomPreference::Fixed { scale: 1.25 });
        assert_eq!(zoom_percent(state.for_tab("a")), Some(125));
        state.forget("a");
        assert_eq!(state.for_tab("a"), FIT_WIDTH);
    }

    #[test]
    fn wheel_fit_step_and_anchor_math_match_viewport_contract() {
        assert_eq!(wheel_delta_pixels(3.0, true, false, 800.0), 40.0);
        assert_eq!(wheel_delta_pixels(2.0, false, true, 300.0), 40.0);
        assert_eq!(fit_width_zoom(Some(1000.0), 500.0, 20.0), 0.48);
        assert_eq!(fit_width_zoom(Some(100.0), 500.0, 20.0), 1.0);
        assert_eq!(fit_width_zoom(None, 500.0, 20.0), 1.0);
        assert_eq!(stepped_zoom(1.0, 1), 1.5);
        assert_eq!(stepped_zoom(1.1, 1), 1.35);
        assert_eq!(stepped_zoom(0.25, -1), 0.25);
        assert_eq!(anchored_scroll(100.0, 50.0, 0.0, 1.0, 2.0), 250.0);
        assert_eq!(
            zoom_controls_visibility(Some(20.0), false, false, None, 0),
            ZoomControlsVisibility::Revealed
        );
        assert_eq!(
            zoom_controls_visibility(None, false, false, None, 0),
            ZoomControlsVisibility::Hidden
        );
    }
}
