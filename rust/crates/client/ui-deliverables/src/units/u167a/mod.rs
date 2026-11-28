//! Native GPUI Turn & Session Deliverables (`deliverables`).
//!
//! Mirrors `packages/client/ui-deliverables/src/client`:
//! - Deliverable records (id, title, path, kind, size_bytes, created_at_ms, missing).
//! - Summary / list / empty states and GPUI card renderer (`render_deliverables_list`).

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "deliverables";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliverableRecord {
    pub id: String,
    pub title: String,
    pub path: String,
    pub description: Option<String>,
    pub size_bytes: Option<u64>,
    pub missing: bool,
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliverableAction {
    Preview(String),
    Download(String),
    Reveal(String),
    CopyPath(String),
}

pub type Dispatch = Rc<dyn Fn(DeliverableAction, &mut Window, &mut App)>;

pub fn render_deliverables_list(
    items: &[DeliverableRecord],
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;

    if items.is_empty() {
        return div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .gap(px(8.0))
            .child(icon("deliver-doc").size(24.0).color(p.alias_label_tertiary))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "empty")),
            );
    }

    let mut list = div().flex().flex_col().gap(px(8.0)).w_full();
    for item in items {
        let id_preview = item.id.clone();
        let d_preview = Rc::clone(dispatch);
        let id_dl = item.id.clone();
        let d_dl = Rc::clone(dispatch);

        let mut meta = div().flex().items_center().gap(px(8.0));
        meta = meta.child(
            div()
                .text_size(px(11.0))
                .text_color(p.alias_label_tertiary)
                .truncate()
                .child(SharedString::from(item.path.clone())),
        );
        if let Some(sz) = item.size_bytes {
            meta = meta.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_dimmed)
                    .child(SharedString::from(format_bytes(sz))),
            );
        }

        let card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "deliverable-card-{}",
                item.id
            ))))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .when(!item.missing, |s| {
                s.cursor_pointer()
                    .hover(move |h| h.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_preview(DeliverableAction::Preview(id_preview.clone()), w, cx);
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .min_w_0()
                    .child(icon("deliver-doc").size(18.0).color(if item.missing {
                        p.alias_label_dimmed
                    } else {
                        p.alias_brand_primary
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if item.missing {
                                        p.alias_label_tertiary
                                    } else {
                                        p.alias_label_primary
                                    })
                                    .truncate()
                                    .child(SharedString::from(item.title.clone())),
                            )
                            .child(meta),
                    ),
            )
            .when(!item.missing, |s| {
                s.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "deliverable-dl-{}",
                            item.id
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.0))
                        .h(px(26.0))
                        .rounded(px(radius::SM))
                        .hover(move |h| h.bg(p.alias_interactive_bg_active))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            d_dl(DeliverableAction::Download(id_dl.clone()), w, cx);
                        })
                        .child(
                            icon("save-outline")
                                .size(14.0)
                                .color(p.alias_label_secondary),
                        ),
                )
            });

        list = list.child(card);
    }

    list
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
    fn formats_byte_sizes_human_readably() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
    }
}
