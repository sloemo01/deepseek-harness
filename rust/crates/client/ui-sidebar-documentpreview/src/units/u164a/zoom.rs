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
}
