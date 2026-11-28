//! Native GPUI File Drag-and-Drop Overlay (`fileDrag`).
//!
//! Mirrors `packages/client/ui-file-drag/src/client`:
//! - Drag-enter/drag-leave depth counter so nested child hover events never flicker the overlay.
//! - Drop payload collection (file paths / dropped attachments) and localized drop overlay banner.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{App, Div, FontWeight, SharedString, Window, div, prelude::*, px};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "fileDrag";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDragState {
    pub drag_depth: u32,
    pub hovering_files: bool,
    pub last_dropped_paths: Vec<String>,
}

impl FileDragState {
    pub fn on_drag_enter(&mut self) {
        self.drag_depth = self.drag_depth.saturating_add(1);
        self.hovering_files = true;
    }

    pub fn on_drag_leave(&mut self) {
        self.drag_depth = self.drag_depth.saturating_sub(1);
        if self.drag_depth == 0 {
            self.hovering_files = false;
        }
    }

    pub fn on_drop(&mut self, paths: Vec<String>) -> Vec<String> {
        self.drag_depth = 0;
        self.hovering_files = false;
        self.last_dropped_paths = paths.clone();
        paths
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDragAction {
    Dropped(Vec<String>),
}

pub type Dispatch = Rc<dyn Fn(FileDragAction, &mut Window, &mut App)>;

/// Render the full-container drop overlay when files are dragged over the target surface.
pub fn render_file_drag_overlay(state: &FileDragState, locale: Locale, cx: &App) -> Option<Div> {
    if !state.hovering_files {
        return None;
    }
    let p = cx.theme().palette;
    let hint = t(locale, "dropHint");
    let label = if hint.is_empty() {
        locales::KEYS.first().map(|k| t(locale, k)).unwrap_or("")
    } else {
        hint
    };

    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.alias_bg_mask_drop)
            .p(px(24.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .px(px(28.0))
                    .py(px(20.0))
                    .rounded(px(radius::LG))
                    .bg(p.alias_bg_layer_2)
                    .border_2()
                    .border_color(p.alias_brand_primary)
                    .child(
                        icon("folder-open-outline")
                            .size(28.0)
                            .color(p.alias_brand_primary),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(SharedString::from(label.to_string())),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn drag_depth_prevents_flicker_and_clears_on_drop() {
        let mut s = FileDragState::default();
        s.on_drag_enter();
        s.on_drag_enter();
        s.on_drag_leave();
        assert!(s.hovering_files);
        let dropped = s.on_drop(vec!["/tmp/a.rs".into()]);
        assert!(!s.hovering_files);
        assert_eq!(dropped, vec!["/tmp/a.rs"]);
    }
}
