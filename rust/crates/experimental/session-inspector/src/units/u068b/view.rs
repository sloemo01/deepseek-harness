//! Native GPUI presentation of the Session Inspector's table/details layout.

use dsh_ui_prelude::FluentBuilder;
use dsh_ui_prelude::components::scroll_area;
use dsh_ui_prelude::gpui::{
    App, Div, InteractiveElement, IntoElement, MouseButton, ParentElement, Render, ScrollHandle,
    SharedString, Stateful, Styled, Window, div, px,
};
use dsh_ui_prelude::theme::{ActiveTheme, Elevation};

use super::format::{inspector_json, inspector_preview};
use super::table::{InspectorRecord, InspectorRow, InspectorTableHierarchy, InspectorTypeFilter};
use crate::units::u068a::localize;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InspectorDetailsMode {
    RawJson,
    #[default]
    Table,
}

/// Stateful native Inspector surface. The view consumes only its own stable keys and records;
/// event objects never cross into target-owned models.
pub struct SessionInspectorView {
    pub language: String,
    pub source_rows: Vec<InspectorRow>,
    pub records: Vec<(String, InspectorRecord)>,
    pub disclosure: std::collections::HashMap<String, super::table::InspectorDisclosure>,
    pub selected: Option<String>,
    pub filter: InspectorTypeFilter,
    pub details_mode: InspectorDetailsMode,
    pub follow_latest: bool,
    scroll: ScrollHandle,
}

impl Default for SessionInspectorView {
    fn default() -> Self {
        Self::new("en".to_owned())
    }
}

impl SessionInspectorView {
    pub fn new(language: String) -> Self {
        Self {
            language,
            source_rows: Vec::new(),
            records: Vec::new(),
            disclosure: Default::default(),
            selected: None,
            filter: InspectorTypeFilter::new(""),
            details_mode: InspectorDetailsMode::Table,
            follow_latest: true,
            scroll: ScrollHandle::new(),
        }
    }

    /// Replace the projected rows and jump to the newest row while Follow is enabled.
    pub fn update(
        &mut self,
        rows: Vec<super::table::InspectorRow>,
        records: Vec<(String, InspectorRecord)>,
    ) {
        self.source_rows = rows;
        self.records = records;
        if self.follow_latest {
            self.scroll.set_offset(gpui_point_bottom());
        }
    }

    fn label<'a>(&self, key: &'a str) -> &'a str {
        localize(&self.language, key)
    }
}

fn gpui_point_bottom() -> dsh_ui_prelude::gpui::Point<dsh_ui_prelude::gpui::Pixels> {
    dsh_ui_prelude::gpui::point(px(0.0), dsh_ui_prelude::gpui::px(-1_000_000.0))
}

fn header(label: &'static str, width: f32, cx: &App) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(24.0))
        .flex()
        .items_center()
        .px(px(8.0))
        .text_size(px(12.0))
        .text_color(cx.theme().palette.alias_label_primary)
        .child(SharedString::from(label))
}

fn row_element(
    key: &str,
    record: &InspectorRecord,
    depth: usize,
    selected: bool,
    open: bool,
    disclosure: Option<super::table::InspectorDisclosureState>,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let arrow = match disclosure {
        Some(super::table::InspectorDisclosureState::Open) => "▾",
        Some(super::table::InspectorDisclosureState::Closed) => "▸",
        None => "",
    };
    let selected_bg = palette.alias_bg_document_selection;
    div()
        .id(SharedString::from(format!("session-inspector-row-{key}")))
        .h(px(super::table::INSPECTOR_ROW_HEIGHT))
        .flex()
        .items_center()
        .pl(px(8.0 + depth as f32 * 14.0))
        .pr(px(8.0))
        .gap(px(5.0))
        .text_size(px(12.0))
        .text_color(palette.alias_label_primary)
        .when(selected, |row| row.bg(selected_bg))
        .hover(move |row| row.bg(selected_bg))
        .child(
            div()
                .w(px(14.0))
                .flex_none()
                .text_center()
                .when(!open, |text| text.opacity(1.0))
                .child(SharedString::from(arrow)),
        )
        .child(
            div()
                .w(px(62.0))
                .flex_none()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(record.location.clone())),
        )
        .child(
            div()
                .w(px(76.0))
                .flex_none()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(record.kind.clone())),
        )
        .child(
            div()
                .w(px(102.0))
                .flex_none()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(record.identity.clone())),
        )
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(inspector_preview(&record.value, &[]))),
        )
}

impl Render for SessionInspectorView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut dsh_ui_prelude::gpui::Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let palette = cx.theme().palette;
        let records: std::collections::HashMap<&str, &InspectorRecord> = self
            .records
            .iter()
            .map(|(key, record)| (key.as_str(), record))
            .collect();
        let types = self.filter.apply(&self.source_rows, |key| {
            records.get(key).map(|record| record.kind.clone())
        });
        let hierarchy = InspectorTableHierarchy::new(&types.rows, &self.disclosure);
        let mut rows: Vec<dsh_ui_prelude::gpui::AnyElement> = Vec::new();
        for row in &hierarchy.rows {
            let Some(record) = records.get(row.key.as_str()).copied() else {
                continue;
            };
            let selected = self.selected.as_deref() == Some(row.key.as_str());
            let key = row.key.clone();
            let disclosure_state = row.disclosure;
            let element = row_element(
                &row.key,
                record,
                row.depth,
                selected,
                matches!(
                    row.disclosure,
                    Some(super::table::InspectorDisclosureState::Open)
                ),
                row.disclosure,
                cx,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _event, _window, cx| {
                    view.selected = Some(key.clone());
                    if let Some(disclosure) = disclosure_state {
                        if let Some(choice) = view.disclosure.get_mut(&key) {
                            if choice.state == Some(disclosure) {
                                choice.collapsed = !choice.collapsed;
                            }
                        } else {
                            view.disclosure.insert(
                                key.clone(),
                                super::table::InspectorDisclosure {
                                    state: Some(disclosure),
                                    collapsed: disclosure
                                        != super::table::InspectorDisclosureState::Open,
                                },
                            );
                        }
                    }
                    cx.notify();
                }),
            )
            .into_any_element();
            rows.push(element);
        }
        let selected_record = self
            .selected
            .as_ref()
            .and_then(|key| records.get(key.as_str()).copied());
        let details: dsh_ui_prelude::gpui::AnyElement = match selected_record {
            None => div()
                .child(SharedString::from(self.label("empty")))
                .into_any_element(),
            Some(record) if self.details_mode == InspectorDetailsMode::RawJson => {
                let result = inspector_json(&record.value);
                div()
                    .p(px(8.0))
                    .text_size(px(12.0))
                    .when(result.failed, |details| {
                        details.text_color(palette.alias_label_primary)
                    })
                    .child(SharedString::from(result.text))
                    .into_any_element()
            }
            Some(record) => div()
                .p(px(8.0))
                .text_size(px(12.0))
                .child(SharedString::from(inspector_preview(&record.value, &[])))
                .into_any_element(),
        };
        let table = div().flex().flex_col().children(rows);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary)
            .child(
                div()
                    .h(px(31.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(7.0))
                    .border_b(px(1.0))
                    .border_color(palette.alias_border_l2)
                    .child(SharedString::from(self.label("filter.placeholder")))
                    .child(div().flex_1())
                    .child(SharedString::from(self.label("follow"))),
            )
            .child(
                div()
                    .h(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .border_b(px(1.0))
                    .border_color(palette.alias_border_l2)
                    .children([
                        header("Seq", 62.0, cx).into_any_element(),
                        header("Type", 76.0, cx).into_any_element(),
                        header("Id", 102.0, cx).into_any_element(),
                        header("Data", 400.0, cx).into_any_element(),
                    ]),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h(px(0.0))
                    .child(div().flex_1().min_w(px(0.0)).child(scroll_area(
                        "session-inspector-table",
                        &self.scroll,
                        Elevation::L1,
                        table,
                        cx,
                    )))
                    .child(
                        div()
                            .w(px(320.0))
                            .flex_none()
                            .border_l(px(1.0))
                            .border_color(palette.alias_border_l2)
                            .child(details),
                    ),
            )
    }
}
