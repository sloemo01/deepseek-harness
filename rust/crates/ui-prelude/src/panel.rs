//! Panel chrome and content states for the native workspace.

use gpui::{AnyElement, App, Div, IntoElement, SharedString, div, prelude::*, px, relative};

use crate::components::truncated;
use crate::metrics::{radius, sidebar};
use crate::{ActiveTheme, icon};

/// Panel shell with a fixed header and a shrinking body. Callers supply their
/// own tab strip or action elements; body overflow belongs to the body view.
pub fn panel(
    title: SharedString,
    actions: impl IntoIterator<Item = AnyElement>,
    body: impl IntoElement,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(p.alias_bg_layer_2)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(38.0))
                .pt(px(10.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .gap(px(4.0))
                .text_size(px(13.0))
                .text_color(p.alias_label_primary)
                .child(truncated(title).flex_1())
                .children(actions),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(body),
        )
}

/// Workspace-picker popover chrome. The shell owns its anchor, visibility, and
/// restoration of focus on close. Supply the choices and optional search/footer.
pub fn workspace_picker(
    header: Option<AnyElement>,
    choices: impl IntoElement,
    footer: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let p = theme.palette;
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .max_h_full()
        .overflow_hidden()
        .rounded(px(radius::LG))
        .p(px(4.0))
        .bg(p.alias_bg_layer_2)
        .shadow(theme.elevation_prominent(p.alias_border_l1))
        .children(header.map(|header| div().flex_none().child(header)))
        .child(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .overflow_hidden()
                .child(choices),
        )
        .children(footer.map(|footer| {
            div()
                .flex_none()
                .border_t(px(0.5))
                .border_color(p.alias_border_l2)
                .child(footer)
        }))
}

/// Copy and optional controls come from the owning locale and feature.
pub enum PanelState {
    Empty {
        glyph: &'static str,
        message: SharedString,
    },
    Loading {
        /// Optional text used for loads that name the pending operation.
        message: Option<SharedString>,
        /// One skeleton after partial results, two for an empty search.
        rows: usize,
    },
    Error {
        message: SharedString,
    },
}

impl PanelState {
    pub fn render(self, action: Option<AnyElement>, cx: &App) -> Div {
        let p = cx.theme().palette;
        let shell = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_tertiary);

        match self {
            Self::Empty { glyph, message } => shell
                .items_center()
                .gap(px(8.0))
                .pt(px(80.0))
                .px(px(12.0))
                .text_center()
                .child(icon(glyph).size(24.0).color(p.alias_label_tertiary))
                .child(message)
                .children(action),
            Self::Loading { message, rows } => shell
                .children((0..rows).map(|_| skeleton(cx)))
                .children(message.map(|text| div().px(px(12.0)).py(px(10.0)).child(text))),
            Self::Error { message } => shell
                .gap(px(8.0))
                .p(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(sidebar::LABEL_GAP))
                        .text_color(p.alias_label_primary)
                        .child(
                            icon("warning-outline")
                                .size(16.0)
                                .color(p.alias_state_warn_primary),
                        )
                        .child(div().min_w_0().child(message)),
                )
                .children(action),
        }
    }
}

fn skeleton(cx: &App) -> Div {
    let fill = cx.theme().palette.alias_bg_skeleton;
    div()
        .flex()
        .flex_none()
        .min_h(px(48.0))
        .px(px(sidebar::ROW_PADDING))
        .pt(px(6.0))
        .pb(px(7.0))
        .gap(px(sidebar::LABEL_GAP))
        .child(div().flex_none().size(px(16.0)).rounded_full().bg(fill))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(6.0))
                .child(
                    div()
                        .w(relative(0.65))
                        .h(px(16.0))
                        .rounded(px(radius::XS))
                        .bg(fill),
                )
                .child(
                    div()
                        .w(relative(0.9))
                        .h(px(13.0))
                        .rounded(px(radius::XS))
                        .bg(fill),
                ),
        )
}
