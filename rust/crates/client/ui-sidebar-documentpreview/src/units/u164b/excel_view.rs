//! Native GPUI FortuneSheet-equivalent spreadsheet presentation.

use dsh_ui_prelude::gpui::{
    Context, FontWeight, ParentElement, Render, ScrollHandle, Styled, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::locales::{DocumentCopy, EXCEL_NS};
use crate::units::u164b::excel::{ExcelFailureCode, ExcelPreview, ExcelUnsupportedFeature};

pub struct ExcelPreviewView {
    locale: Locale,
    preview: Option<ExcelPreview>,
    active_sheet: usize,
    failure: Option<ExcelFailureCode>,
    scroll: ScrollHandle,
}

impl ExcelPreviewView {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            preview: None,
            active_sheet: 0,
            failure: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_preview(&mut self, preview: ExcelPreview) {
        self.active_sheet = self
            .active_sheet
            .min(preview.sheets.len().saturating_sub(1));
        self.preview = Some(preview);
        self.failure = None;
    }

    pub fn set_failure(&mut self, failure: ExcelFailureCode) {
        self.failure = Some(failure);
        self.preview = None;
    }

    pub fn activate_sheet(&mut self, index: usize) {
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| index < preview.sheets.len())
        {
            self.active_sheet = index;
        }
    }
}

impl Render for ExcelPreviewView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let copy = DocumentCopy::new(EXCEL_NS, self.locale);
        let palette = cx.theme().palette;
        if let Some(failure) = &self.failure {
            let key = match failure {
                ExcelFailureCode::Invalid => "invalid",
                ExcelFailureCode::TooLarge => "tooLarge",
                ExcelFailureCode::Timeout => "timeout",
                ExcelFailureCode::Encoding => "encoding",
            };
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .text_size(px(13.0))
                .child(copy.t(key))
                .child(copy.t("retry"))
                .into_any_element();
        }
        let Some(preview) = &self.preview else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("loading"))
                .into_any_element();
        };
        if preview.sheets.is_empty() {
            return div()
                .size_full()
                .child(copy.t("invalid"))
                .into_any_element();
        }
        let active = self.active_sheet.min(preview.sheets.len() - 1);
        let mut tabs = div()
            .flex_none()
            .h(px(34.0))
            .flex()
            .items_end()
            .gap(px(1.0))
            .px(px(8.0));
        for (index, sheet) in preview.sheets.iter().enumerate() {
            let selected = index == active;
            tabs = tabs.child(
                div()
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded_t(px(6.0))
                    .text_size(px(12.0))
                    .bg(if selected {
                        palette.alias_bg_base
                    } else {
                        palette.alias_bg_layer_2
                    })
                    .text_color(if selected {
                        palette.alias_label_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .border_1()
                    .border_color(palette.alias_border_l2)
                    .child(sheet.name.clone()),
            );
        }
        let mut notice = div().flex_none();
        if !preview.unsupported_features.is_empty() {
            let features = preview
                .unsupported_features
                .iter()
                .map(|feature| match feature {
                    ExcelUnsupportedFeature::Charts => copy.t("charts").to_string(),
                    ExcelUnsupportedFeature::Images => copy.t("images").to_string(),
                    ExcelUnsupportedFeature::Shapes => copy.t("shapes").to_string(),
                    ExcelUnsupportedFeature::ConditionalFormatting => {
                        copy.t("conditionalFormatting").to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(&copy.t("featureSeparator").to_string());
            notice = notice.child(
                div()
                    .m(px(8.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(palette.alias_bg_layer_2)
                    .text_color(palette.alias_label_secondary)
                    .text_size(px(12.0))
                    .child(copy.t_with("unsupportedNotice", &[("features", features.as_str())])),
            );
        }
        let mut grid = div().flex().flex_col().min_w_full().min_h_full();
        let sheet = &preview.sheets[active];
        let rows = sheet
            .celldata
            .iter()
            .map(|cell| cell.r)
            .max()
            .map_or(0, |row| row + 1)
            .max(sheet.config.rowlen.len());
        let columns = sheet
            .celldata
            .iter()
            .map(|cell| cell.c)
            .max()
            .map_or(0, |column| column + 1)
            .max(sheet.config.columnlen.len());
        let row_height = 24.0f32;
        grid = grid.child(
            div()
                .flex()
                .flex_none()
                .h(px(row_height))
                .child(
                    div()
                        .w(px(48.0))
                        .flex_none()
                        .border_r_1()
                        .border_b_1()
                        .border_color(palette.alias_border_l2),
                )
                .children((0..columns).map(|column| {
                    div()
                        .w(px(column_width(sheet, column)))
                        .flex_none()
                        .border_r_1()
                        .border_b_1()
                        .border_color(palette.alias_border_l2)
                        .px(px(5.0))
                        .text_size(px(11.0))
                        .text_color(palette.alias_label_dimmed)
                        .child(column_name(column))
                        .into_any_element()
                })),
        );
        for row in 0..rows {
            if sheet.config.rowhidden.contains_key(&row) {
                continue;
            }
            let height = sheet
                .config
                .rowlen
                .get(&row)
                .copied()
                .unwrap_or(row_height as f64) as f32;
            let mut row_element = div().flex().flex_none().h(px(height.max(8.0))).child(
                div()
                    .w(px(48.0))
                    .flex_none()
                    .border_r_1()
                    .border_b_1()
                    .border_color(palette.alias_border_l2)
                    .px(px(5.0))
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_dimmed)
                    .child((row + 1).to_string()),
            );
            for column in 0..columns {
                if sheet.config.colhidden.contains_key(&column) {
                    continue;
                }
                let cell = sheet
                    .celldata
                    .iter()
                    .find(|cell| cell.r == row && cell.c == column);
                let text = cell
                    .map(|cell| &cell.v)
                    .map(|cell| {
                        if let Some(segments) = cell.ct.as_ref().and_then(|ct| ct.s.as_ref()) {
                            segments
                                .iter()
                                .map(|part| part.v.as_str())
                                .collect::<String>()
                        } else if let Some(markup) = &cell.m {
                            markup.clone()
                        } else {
                            cell.v
                                .as_ref()
                                .map(|value| match value {
                                    dsh_prelude::serde_json::Value::String(text) => text.clone(),
                                    other => other.to_string(),
                                })
                                .unwrap_or_default()
                        }
                    })
                    .unwrap_or_default();
                row_element = row_element.child(
                    div()
                        .w(px(column_width(sheet, column)))
                        .flex_none()
                        .overflow_hidden()
                        .border_r_1()
                        .border_b_1()
                        .border_color(palette.alias_border_l2)
                        .px(px(5.0))
                        .text_size(px(12.0))
                        .line_height(px(height.max(8.0)))
                        .when(cell.map(|cell| cell.v.bl) == Some(Some(1)), |style| {
                            style.font_weight(FontWeight::BOLD)
                        })
                        .child(text),
                );
            }
            grid = grid.child(row_element);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id("excel-preview-scroll")
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().p(px(8.0)).child(grid)),
            )
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(palette.alias_border_l2)
                    .child(notice)
                    .child(tabs),
            )
            .into_any_element()
    }
}

fn column_width(sheet: &crate::units::u164b::excel::Sheet, column: usize) -> f32 {
    sheet
        .config
        .columnlen
        .get(&column)
        .copied()
        .unwrap_or(88.0)
        .max(24.0) as f32
}

pub fn column_name(mut column: usize) -> String {
    let mut out = String::new();
    loop {
        out.insert(
            0,
            char::from_u32((b'A' as usize + column % 26) as u32).unwrap_or('A'),
        );
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_column_names_are_excel_names() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(701), "ZZ");
    }
}
