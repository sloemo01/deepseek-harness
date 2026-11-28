//! WAI-ARIA tab-pattern segmented control.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{Context, FontWeight, IntoElement, Render, SharedString, Window, prelude::*},
    metrics::radius,
    px,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentedOption {
    pub value: String,
    pub label: SharedString,
    pub disabled: bool,
}

impl SegmentedOption {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }
}

/// Wrap-forward/backward walk skipping disabled options. `from` is an index,
/// `step` is ±1; returns `None` when every other candidate is disabled.
pub fn walk_option(options: &[SegmentedOption], from: usize, step: isize) -> Option<usize> {
    let count = options.len();
    if count == 0 {
        return None;
    }
    for offset in 1..count {
        let candidate =
            ((from as isize + step * offset as isize).rem_euclid(count as isize)) as usize;
        if !options[candidate].disabled {
            return Some(candidate);
        }
    }
    None
}

pub fn first_enabled(options: &[SegmentedOption]) -> Option<usize> {
    options.iter().position(|option| !option.disabled)
}

pub fn last_enabled(options: &[SegmentedOption]) -> Option<usize> {
    options.iter().rposition(|option| !option.disabled)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentedKey {
    Next,
    Previous,
    First,
    Last,
    Other,
}

pub fn classify_segmented_key(key: &str) -> SegmentedKey {
    match key {
        "ArrowRight" | "ArrowDown" | "right" | "down" => SegmentedKey::Next,
        "ArrowLeft" | "ArrowUp" | "left" | "up" => SegmentedKey::Previous,
        "Home" | "home" => SegmentedKey::First,
        "End" | "end" => SegmentedKey::Last,
        _ => SegmentedKey::Other,
    }
}

/// Geometry for the animated selection pill. Equal flexible segments are used
/// where native measurement has not yet been supplied by the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentedIndicator {
    pub left: f32,
    pub width: f32,
}

pub fn uniform_indicator(width: f32, count: usize, selected: usize) -> Option<SegmentedIndicator> {
    if count == 0 || selected >= count {
        return None;
    }
    let segment = width / count as f32;
    Some(SegmentedIndicator {
        left: segment * selected as f32,
        width: segment,
    })
}

pub type SegmentedSelect = Arc<dyn Fn(&str) + Send + Sync>;

pub struct SegmentedControlView {
    pub options: Vec<SegmentedOption>,
    pub value: String,
    pub focused: usize,
    pub on_select: Option<SegmentedSelect>,
    pub aria_label: SharedString,
}

impl SegmentedControlView {
    pub fn new(options: Vec<SegmentedOption>, value: impl Into<String>) -> Self {
        let value = value.into();
        let focused = options
            .iter()
            .position(|option| option.value == value)
            .unwrap_or(0);
        Self {
            options,
            value,
            focused,
            on_select: None,
            aria_label: "Segments".into(),
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.options
            .iter()
            .position(|option| option.value == self.value)
    }

    pub fn select_index(&mut self, index: usize) {
        if let Some(option) = self.options.get(index) {
            if !option.disabled {
                self.focused = index;
                self.value = option.value.clone();
                if let Some(select) = &self.on_select {
                    select(&option.value);
                }
            }
        }
    }

    /// Keyboard behavior is roving-tabindex: focus follows selection for arrow
    /// movement, Home and End select first/last enabled entries, and disabled
    /// entries are skipped in both directions.
    pub fn key(&mut self, key: &str) -> bool {
        let target = match classify_segmented_key(key) {
            SegmentedKey::Next => walk_option(&self.options, self.focused, 1),
            SegmentedKey::Previous => walk_option(&self.options, self.focused, -1),
            SegmentedKey::First => first_enabled(&self.options),
            SegmentedKey::Last => last_enabled(&self.options),
            SegmentedKey::Other => None,
        };
        if let Some(index) = target {
            self.select_index(index);
            true
        } else {
            false
        }
    }

    pub fn tab_index(&self, index: usize) -> i32 {
        if index == self.focused { 0 } else { -1 }
    }
}

impl Render for SegmentedControlView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let selected = self.selected_index().unwrap_or(0);
        div()
            .id("segmented-control")
            .flex()
            .items_center()
            .p(px(2.0))
            .rounded(px(radius::MD))
            .bg(p.alias_markdown_code_block)
            .children(self.options.iter().enumerate().map(|(index, option)| {
                let active = index == selected;
                let disabled = option.disabled;
                div()
                    .id(SharedString::from(format!("segment-{index}")))
                    .flex_1()
                    .min_w_0()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(radius::SM))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if disabled {
                        p.alias_label_tertiary
                    } else if active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .when(active, |tab| tab.bg(p.alias_markdown_code_block_banner))
                    .when(!disabled, |tab| tab.cursor_pointer())
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(option.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_index(index);
                        cx.notify();
                    }))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Vec<SegmentedOption> {
        vec![
            SegmentedOption::new("a", "A"),
            SegmentedOption {
                disabled: true,
                ..SegmentedOption::new("b", "B")
            },
            SegmentedOption::new("c", "C"),
        ]
    }

    #[test]
    fn walking_skips_disabled_and_wraps() {
        let options = options();
        assert_eq!(walk_option(&options, 0, 1), Some(2));
        assert_eq!(walk_option(&options, 2, 1), Some(0));
        assert_eq!(walk_option(&options, 0, -1), Some(2));
    }

    #[test]
    fn home_end_and_roving_indices() {
        let mut control = SegmentedControlView::new(options(), "a");
        assert!(control.key("End"));
        assert_eq!(control.value, "c");
        assert_eq!(control.tab_index(2), 0);
        assert_eq!(control.tab_index(0), -1);
        assert!(control.key("Home"));
        assert_eq!(control.value, "a");
    }
}
