//! Native General-Settings preference rows owned by Chat.

use std::rc::Rc;

use crate::units::u115a::locale::t;
use crate::units::u115a::settings::{
    CollapseTiming, FoldedReplies, LinkOpening, PerformanceUsageMode, TranscriptViewMode,
};
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

pub type SettingsSelect = Rc<dyn Fn(&str, &mut Window, &mut App)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferenceOption {
    pub id: String,
    pub label: String,
}

/// Pure presentation choice list for performance/usage detail.
pub fn performance_usage_options(locale: Locale) -> Vec<PreferenceOption> {
    PerformanceUsageMode::ALL
        .iter()
        .map(|mode| PreferenceOption {
            id: mode.as_str().to_owned(),
            label: t(
                locale,
                match mode {
                    PerformanceUsageMode::Compact => "settings.performance.compact",
                    PerformanceUsageMode::Detailed => "settings.performance.detailed",
                },
            ),
        })
        .collect()
}

pub fn link_opening_options(locale: Locale) -> Vec<PreferenceOption> {
    LinkOpening::ALL
        .iter()
        .map(|mode| PreferenceOption {
            id: mode.as_str().to_owned(),
            label: t(
                locale,
                match mode {
                    LinkOpening::Sidebar => "settings.links.sidebar",
                    LinkOpening::NewTab => "settings.links.newTab",
                },
            ),
        })
        .collect()
}

/// Shared two-column preference row. Native menu presentation is supplied by the
/// primitive lane through this callback facade; selection still restores focus
/// because the selector itself retains focus in the window event model.
pub fn render_preference_row(
    title: &str,
    description: &str,
    value: &str,
    selected_label: &str,
    _options: &[PreferenceOption],
    on_select: Option<SettingsSelect>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let value = value.to_owned();
    let selector_body = || {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .bg(p.alias_bg_layer_2)
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(selected_label.to_owned())
            .child(icon("chevron-down-outline").size(14.0))
    };
    let selector: AnyElement = if let Some(on_select) = on_select {
        selector_body()
            .id("preference-selector")
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                // In the full composition the Menu primitive opens here; activation is
                // keyed by the current value so keyboard/menu remount identity remains stable.
                on_select(&value, window, cx);
            })
            .into_any_element()
    } else {
        selector_body().into_any_element()
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(24.0))
        .w_full()
        .py(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(p.alias_label_primary)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(description.to_owned()),
                ),
        )
        .child(selector)
        .into_any_element()
}

pub fn render_performance_usage_row(
    mode: PerformanceUsageMode,
    set_mode: SettingsSelect,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    render_preference_row(
        &t(locale, "settings.performance.title"),
        &t(locale, "settings.performance.description"),
        mode.as_str(),
        &t(
            locale,
            match mode {
                PerformanceUsageMode::Compact => "settings.performance.compact",
                PerformanceUsageMode::Detailed => "settings.performance.detailed",
            },
        ),
        &performance_usage_options(locale),
        Some(set_mode),
        cx,
    )
}

/// Hide the entire link row when the built-in browser is not registered.
pub fn render_link_opening_row(
    destination: LinkOpening,
    browser_available: bool,
    set_destination: SettingsSelect,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    if !browser_available {
        return div().into_any_element();
    }
    render_preference_row(
        &t(locale, "settings.links.title"),
        &t(locale, "settings.links.description"),
        destination.as_str(),
        &t(
            locale,
            match destination {
                LinkOpening::Sidebar => "settings.links.sidebar",
                LinkOpening::NewTab => "settings.links.newTab",
            },
        ),
        &link_opening_options(locale),
        Some(set_destination),
        cx,
    )
}

fn transcript_key(mode: TranscriptViewMode) -> &'static str {
    match mode {
        TranscriptViewMode::Compact => "settings.transcript.compact",
        TranscriptViewMode::Standard => "settings.transcript.standard",
        TranscriptViewMode::Detailed => "settings.transcript.detailed",
        TranscriptViewMode::Verbose => "settings.transcript.verbose",
    }
}

fn collapse_key(timing: CollapseTiming) -> &'static str {
    match timing {
        CollapseTiming::Completion => "settings.collapse.completion",
        CollapseTiming::NextInput => "settings.collapse.nextInput",
    }
}

fn folded_key(replies: FoldedReplies) -> &'static str {
    match replies {
        FoldedReplies::All => "settings.foldedReplies.all",
        FoldedReplies::Final => "settings.foldedReplies.final",
    }
}

fn options_for<T: Copy>(
    ids: &[T],
    key: impl Fn(T) -> &'static str,
    as_str: impl Fn(T) -> &'static str,
    locale: Locale,
) -> Vec<PreferenceOption> {
    ids.iter()
        .map(|id| PreferenceOption {
            id: as_str(*id).into(),
            label: t(locale, key(*id)),
        })
        .collect()
}

/// Render the independent Host-backed transcript rows. Verbose never folds a
/// Turn, so its folded-reply selector is omitted.
pub fn render_transcript_view_rows(
    mode: TranscriptViewMode,
    timing: CollapseTiming,
    replies: FoldedReplies,
    set_mode: SettingsSelect,
    set_timing: SettingsSelect,
    set_replies: SettingsSelect,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let mut rows = div().flex().flex_col();
    rows = rows.child(render_preference_row(
        &t(locale, "settings.transcript.title"),
        &t(locale, "settings.transcript.description"),
        mode.as_str(),
        &t(locale, transcript_key(mode)),
        &options_for(
            &TranscriptViewMode::ALL,
            transcript_key,
            TranscriptViewMode::as_str,
            locale,
        ),
        Some(set_mode),
        cx,
    ));
    rows = rows.child(render_preference_row(
        &t(locale, "settings.collapse.title"),
        &t(locale, "settings.collapse.description"),
        timing.as_str(),
        &t(locale, collapse_key(timing)),
        &options_for(
            &CollapseTiming::ALL,
            collapse_key,
            CollapseTiming::as_str,
            locale,
        ),
        Some(set_timing),
        cx,
    ));
    if mode != TranscriptViewMode::Verbose {
        rows = rows.child(render_preference_row(
            &t(locale, "settings.foldedReplies.title"),
            &t(locale, "settings.foldedReplies.description"),
            replies.as_str(),
            &t(locale, folded_key(replies)),
            &options_for(
                &FoldedReplies::ALL,
                folded_key,
                FoldedReplies::as_str,
                locale,
            ),
            Some(set_replies),
            cx,
        ));
    }
    rows.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_match_wire_ids_and_locale_copy() {
        assert_eq!(performance_usage_options(Locale::En)[0].id, "compact");
        assert_eq!(performance_usage_options(Locale::En)[1].label, "Detailed");
        assert_eq!(link_opening_options(Locale::En)[1].id, "new-tab");
    }
}
