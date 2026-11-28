//! Completed-turn token usage pill and accounting dialog.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, ElementId, FontWeight, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::format::{format_cache_hit_percent, format_exact_tokens, format_tokens};
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::TurnTokenUsage;
use crate::units::u116b::controls::{RowCallback, action_control};

pub fn format_compact_count(value: u64, locale: Locale) -> String {
    t_with(
        locale,
        "message.turnUsage.count",
        &[("count", format_tokens(value, locale))],
    )
}

pub fn format_exact_count(value: u64, locale: Locale) -> String {
    t_with(
        locale,
        "message.turnUsage.count",
        &[("count", format_exact_tokens(value, locale))],
    )
}

/// One row in the usage details grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnUsageDetailRow {
    pub label: String,
    pub value: String,
    pub route: bool,
    pub reasoning_suffix: bool,
}

/// Exact optional-fact projection used by the dialog. Optional buckets remain
/// absent when any contributing request omitted them; nothing is invented.
pub fn turn_usage_detail_rows(usage: &TurnTokenUsage, locale: Locale) -> Vec<TurnUsageDetailRow> {
    let mut rows = Vec::new();
    let routes = usage
        .routes
        .as_ref()
        .map(|routes| {
            routes
                .iter()
                .map(|route| format!("{}/{}", route.provider, route.model))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if !routes.is_empty() {
        rows.push(TurnUsageDetailRow {
            label: t(locale, "message.turnUsage.model"),
            value: routes,
            route: true,
            reasoning_suffix: false,
        });
    }
    if let Some(cache_read) = usage.cache_read_tokens {
        let prompt_tokens = usage.total_tokens.saturating_sub(usage.output_tokens);
        if let Some(percent) = format_cache_hit_percent(cache_read, prompt_tokens, 1) {
            rows.push(TurnUsageDetailRow {
                label: t(locale, "message.turnUsage.cacheHit"),
                value: format!("{percent}%"),
                route: false,
                reasoning_suffix: false,
            });
        }
    }
    rows.push(TurnUsageDetailRow {
        label: t(locale, "message.turnUsage.input"),
        value: format_exact_count(usage.uncached_input_tokens, locale),
        route: false,
        reasoning_suffix: false,
    });
    if let Some(cache_read) = usage.cache_read_tokens {
        rows.push(TurnUsageDetailRow {
            label: t(locale, "message.turnUsage.cacheRead"),
            value: format_exact_count(cache_read, locale),
            route: false,
            reasoning_suffix: false,
        });
    }
    if let Some(cache_write) = usage.cache_write_tokens {
        rows.push(TurnUsageDetailRow {
            label: t(locale, "message.turnUsage.cacheWrite"),
            value: format_exact_count(cache_write, locale),
            route: false,
            reasoning_suffix: false,
        });
    }
    let mut output = format_exact_count(usage.output_tokens, locale);
    if let Some(reasoning) = usage.reasoning_tokens {
        output.push_str(&t_with(
            locale,
            "message.turnUsage.reasoning",
            &[("tokens", format_exact_count(reasoning, locale))],
        ));
    }
    rows.push(TurnUsageDetailRow {
        label: t(locale, "message.turnUsage.output"),
        value: output,
        route: false,
        reasoning_suffix: usage.reasoning_tokens.is_some(),
    });
    rows
}

fn usage_dialog(usage: &TurnTokenUsage, locale: Locale, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .min_w(px(300.0))
        .max_w(px(440.0))
        .p(px(16.0))
        .rounded(px(12.0))
        .bg(palette.specific_menu)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_secondary)
        .shadow(cx.theme().elevation_prominent(palette.alias_border_l1))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .gap(px(16.0))
                .mb(px(8.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.alias_label_primary)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(icon("database-outline").size(14.0))
                        .child(t(locale, "message.turnUsage.title")),
                )
                .child(format_exact_count(usage.total_tokens, locale)),
        )
        .child(div().h(px(0.5)).mb(px(10.0)).bg(palette.alias_border_l2))
        .child(
            div().flex().flex_col().gap(px(6.0)).children(
                turn_usage_detail_rows(usage, locale)
                    .into_iter()
                    .map(|row| {
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .gap(px(16.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(76.0))
                                    .text_color(palette.alias_label_tertiary)
                                    .child(row.label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(if row.reasoning_suffix {
                                        palette.alias_label_tertiary
                                    } else {
                                        palette.alias_label_secondary
                                    })
                                    .when(!row.route, |element| element.text_right())
                                    .child(row.value),
                            )
                            .into_any_element()
                    }),
            ),
        )
        .into_any_element()
}

/// Render the Turn-usage trigger and, when open, a deferred panel positioned
/// above it. Escape/outside dismissal is owned by the integrating shell focus
/// layer; the pure open state and details projection live here.
pub fn render_turn_usage_panel(
    key: &str,
    usage: &TurnTokenUsage,
    open: bool,
    toggle: RowCallback,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let total = format_compact_count(usage.total_tokens, locale);
    let trigger = action_control(
        ElementId::Name(format!("turn-usage-{key}").into()),
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .min_w_0()
            .h(px(28.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .text_size(px(12.0))
            .line_height(px(24.0))
            .text_color(palette.alias_label_tertiary)
            .when(open, |element| {
                element.bg(palette.alias_interactive_bg_hover)
            })
            .child(div().flex_none().child(icon("database-outline").size(15.0)))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(t_with(
                        locale,
                        "message.turnUsage.consumed",
                        &[("total", total)],
                    )),
            ),
        toggle,
        cx,
    )
    .hover(move |style| style.bg(palette.alias_interactive_bg_hover));
    let mut root = div().relative().flex().flex_row().min_w_0().child(trigger);
    if open {
        let panel = div()
            .absolute()
            .bottom(px(36.0))
            .left(px(0.0))
            .child(usage_dialog(usage, locale, cx));
        root = root.child(gpui::deferred(panel).with_priority(1));
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::TurnTokenUsageRoute;

    #[test]
    fn usage_projection_matches_dialog_facts() {
        let usage = TurnTokenUsage {
            uncached_input_tokens: 5_060,
            cache_read_tokens: Some(4_940),
            cache_write_tokens: Some(0),
            output_tokens: 5_800,
            reasoning_tokens: Some(42),
            total_tokens: 15_800,
            routes: Some(vec![TurnTokenUsageRoute {
                provider: "deepseek".into(),
                model: "deepseek-chat".into(),
            }]),
        };
        assert_eq!(
            format_compact_count(usage.total_tokens, Locale::En),
            "15.8K tok"
        );
        let rows = turn_usage_detail_rows(&usage, Locale::En);
        assert_eq!(rows[0].label, "Provider / model");
        assert_eq!(rows[0].value, "deepseek/deepseek-chat");
        assert_eq!(rows[1].value, "49.4%");
        assert!(rows.iter().any(|row| row.value == "0 tok"));
        assert!(
            rows.iter()
                .any(|row| row.value == "5,800 tok (42 tok reasoning)")
        );
    }

    #[test]
    fn optional_facts_are_omitted() {
        let usage = TurnTokenUsage {
            uncached_input_tokens: 120,
            output_tokens: 30,
            total_tokens: 150,
            ..Default::default()
        };
        let rows = turn_usage_detail_rows(&usage, Locale::En);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Uncached input");
        assert_eq!(rows[1].label, "Output");
    }

    #[test]
    fn partial_cache_hit_does_not_round_to_full() {
        let usage = TurnTokenUsage {
            uncached_input_tokens: 1,
            cache_read_tokens: Some(999),
            output_tokens: 100,
            total_tokens: 1_100,
            ..Default::default()
        };
        let rows = turn_usage_detail_rows(&usage, Locale::En);
        assert!(rows.iter().any(|row| row.value == "99.9%"));
    }
}
