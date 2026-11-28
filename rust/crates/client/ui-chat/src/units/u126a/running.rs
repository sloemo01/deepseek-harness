//! Running Turn clock and whale-tail indicator.

use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, img, px};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u115a::format::format_run_duration;
use crate::units::u115a::locale::{t, t_with};

pub const LIVE_RUN_CLOCK_INTERVAL_MS: u64 = 1000;
pub const RUNNING_WHALE_ASSET: &str = "assets/ui-chat/running-whale@2x.png";
pub const RUNNING_WHALE_REST_PATH: &str = "M8.844 13.742C8.967 12.328 8.45 10.4 8.45 9.65C8.45 8.94 8.88 8.43 9.6 8.43C11.285 8.43 12.106 8.281 12.685 8.104C13.71 7.791 14.585 6.768 15.055 5.945C15.137 5.803 14.99 5.641 14.829 5.671C13.829 5.86 12.828 5.376 11.827 4.978C10.659 4.514 9.491 4.707 8.935 4.876C8.805 4.915 8.658 4.819 8.636 4.686C8.468 3.643 7.405 2.615 5.498 2.238C4.54 2.048 3.748 1.574 3.347 1.202C3.252 1.113 3.088 1.125 3.03 1.242C2.628 2.059 2.168 3.82 5.248 6.115C5.82 6.494 6.31 6.785 6.574 7.637C6.72 8.104 6.157 9.168 6.061 9.368C5.157 11.27 5.089 12.19 4.926 13.742";

/// Exact label decision in `RunningStatus`: no start uses the bare status; a
/// start clamps negative elapsed time through duration formatting and its minimum
/// visible duration is one second.
pub fn running_status_label(start_time_ms: Option<i64>, now_ms: i64, locale: Locale) -> String {
    let Some(start) = start_time_ms else {
        return t(locale, "chat.deepDiving");
    };
    let duration: String = format_run_duration((now_ms - start).max(1000), locale)
        .into_iter()
        .map(|part| part.text)
        .collect();
    t_with(locale, "chat.deepDivingFor", &[("duration", duration)])
}

/// Decorative running icon. GPUI renders the original APNG asset directly; the
/// vector rest path is exported for reduced-motion integrations that install an
/// SVG-capable static renderer.
pub fn render_running_whale_tail(_cx: &App) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .size(px(14.0))
        .overflow_hidden()
        .child(img(RUNNING_WHALE_ASSET).size(px(14.0)))
        .into_any_element()
}

/// Show live elapsed time after the current Turn's content without announcing ticks.
pub fn render_running_status(
    start_time_ms: Option<i64>,
    now_ms: i64,
    holding: bool,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    if holding {
        // The web keeps the slot invisible so the tail does not shrink before the
        // actions row arrives. Native layout retains the same 32px slot.
        return div().h(px(32.0)).opacity(0.0).into_any_element();
    }
    let label = running_status_label(start_time_ms, now_ms, locale);
    let p = cx.theme().palette;
    div()
        .relative()
        .flex()
        .flex_col()
        .items_start()
        .text_size(px(12.0))
        .line_height(px(22.0))
        .text_color(p.alias_label_deep_diving)
        .child(
            div()
                .absolute()
                .top(px(-4.0))
                .left_0()
                .right_0()
                .h(px(0.5))
                .bg(p.alias_border_l1),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .mt(px(4.0))
                .h(px(28.0))
                .child(render_running_whale_tail(cx))
                .child(div().min_w_0().child(label)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_label_waits_for_start_and_clamps_duration() {
        assert_eq!(running_status_label(None, 0, Locale::En), "Deep diving");
        assert!(!running_status_label(Some(6_000), 5_000, Locale::En).contains('-'));
    }
}
