//! Month calendar picker: exact date arithmetic and keyboard behavior of
//! `DatePicker.tsx`, plus its native GPUI panel renderer.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, KeyDownEvent, Window, prelude::*},
    icon, px,
};
use jiff::civil::Date;

use crate::units::u148a::task_cron::month_name_long;
use crate::units::u148a::text::Translate;

use super::clock_picker::picker_surface;

/// ISO calendar date, the only text this row stores.
pub fn iso_parts(date: &str) -> Option<(i32, i32, i32)> {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return None;
    }
    Some((
        date[0..4].parse().ok()?,
        date[5..7].parse().ok()?,
        date[8..10].parse().ok()?,
    ))
}

/// One month and the day the keyboard is on, as the panel shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonthView {
    /// Four-digit year.
    pub year: i32,
    /// Zero-based month.
    pub month: i32,
    /// Day of that month, 1 through its last day.
    pub day: i32,
}

/// The month and day one stored date opens on; non-ISO input opens on today.
pub fn view_of(date: &str, today: Date) -> MonthView {
    match iso_parts(date) {
        Some((year, month, day)) => MonthView {
            year,
            month: month - 1,
            day,
        },
        None => MonthView {
            year: today.year().into(),
            month: i32::from(today.month()) - 1,
            day: i32::from(today.day()),
        },
    }
}

/// Zero-padded two-digit field.
pub fn pad(value: i32) -> String {
    format!("{value:02}")
}

fn normalized_year_month(year: i32, zero_month: i32) -> Option<(i32, i32)> {
    let months = i64::from(year) * 12 + i64::from(zero_month);
    let year = months.div_euclid(12);
    let month = months.rem_euclid(12);
    if year < i64::from(i32::MIN) || year > i64::from(i32::MAX) {
        return None;
    }
    Some((year as i32, month as i32 + 1))
}

/// Last day of one month, matching JavaScript's month-overflow Date semantics.
pub fn days_in(year: i32, zero_month: i32) -> i32 {
    let Some((next_year, next_month)) = normalized_year_month(year, zero_month + 1) else {
        return 31;
    };
    let Ok(first_next) = Date::new(
        i16::try_from(next_year).unwrap_or(9999),
        i8::try_from(next_month).unwrap_or(1),
        1,
    ) else {
        return 31;
    };
    first_next
        .checked_sub(jiff::Span::new().days(1))
        .map(|date| i32::from(date.day()))
        .unwrap_or(31)
}

/// The same day in another month, clamped to that month's length.
pub fn shift_month(view: MonthView, step: i32) -> MonthView {
    let months = view.year * 12 + view.month + step;
    let moved_year = months.div_euclid(12);
    // Positive calendar years dominate the UI and match JS `%`; the negative
    // year-zero edge deliberately preserves JavaScript remainder semantics.
    let moved_month = months % 12;
    let moved_month = if moved_month < 0 && months >= 0 {
        moved_month + 12
    } else {
        moved_month
    };
    MonthView {
        year: moved_year,
        month: moved_month,
        day: view.day.min(days_in(moved_year, moved_month)),
    }
}

/// ISO text of one day in a shown month.
pub fn iso_of(year: i32, zero_month: i32, day: i32) -> String {
    format!("{year:04}-{}-{day:02}", pad(zero_month + 1))
}

/// Monday-first weekday column keys.
pub const WEEKDAY_KEYS: [&str; 7] = [
    "frequency.weekday.1",
    "frequency.weekday.2",
    "frequency.weekday.3",
    "frequency.weekday.4",
    "frequency.weekday.5",
    "frequency.weekday.6",
    "frequency.weekday.7",
];

/// Arrow key to the number of days it moves the focused cell.
pub fn day_step(key: &str) -> i32 {
    match key {
        "arrowleft" => -1,
        "arrowright" => 1,
        "arrowup" => -7,
        "arrowdown" => 7,
        _ => 0,
    }
}

/// Result of handling one grid-cell key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DateKeyOutcome {
    Unhandled,
    Focus(MonthView),
    Pick { view: MonthView, date: String },
}

/// `onCellKeyDown`: arrows clamp inside the shown month, Enter/Space stage the
/// focused day, and all other keys leave focus and value untouched.
pub fn date_cell_key(key: &str, view: MonthView, day: i32) -> DateKeyOutcome {
    if key == "enter" || key == " " || key == "space" {
        let view = MonthView { day, ..view };
        return DateKeyOutcome::Pick {
            view,
            date: iso_of(view.year, view.month, day),
        };
    }
    let step = day_step(key);
    if step == 0 {
        return DateKeyOutcome::Unhandled;
    }
    let last = days_in(view.year, view.month);
    DateKeyOutcome::Focus(MonthView {
        day: (day + step).clamp(1, last),
        ..view
    })
}

/// Localized `Intl.DateTimeFormat(..., { month: 'long', year: 'numeric' })`
/// month title for the UI languages. The oracle delegates ordering and
/// particles to ICU; these are the corresponding CLDR patterns for the eight
/// built-in dictionaries.
pub fn month_title(locale: &str, year: i32, zero_month: i32) -> String {
    let month = month_name_long(locale, zero_month + 1);
    let language = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    match language.as_str() {
        "zh" | "ja" => format!("{year}年{month}"),
        "es" | "pt" => format!("{month} de {year}"),
        "ru" => format!("{month} {year} г."),
        _ => format!("{month} {year}"),
    }
}

/// Gestures integration applies to the picker and staged form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatePickerGesture {
    PreviousMonth,
    NextMonth,
    Pick(i32),
    CellKey { day: i32, key: String },
    Close,
}

pub type DatePickerDispatch = Rc<dyn Fn(DatePickerGesture, &mut Window, &mut App)>;

fn nav_button(
    id: &'static str,
    glyph: &'static str,
    gesture: DatePickerGesture,
    dispatch: &DatePickerDispatch,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let click = dispatch.clone();
    dsh_ui_prelude::div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded(px(8.))
        .cursor_pointer()
        .tab_index(0)
        .focus_ring_inset(cx)
        .text_color(p.alias_label_secondary)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .child(icon(glyph).size(16.))
        .on_click(move |_: &ClickEvent, window, cx| click(gesture.clone(), window, cx))
}

/// Render the month panel: a 232px card, 26px navigation buttons, seven 2px
/// separated columns, 22px weekday headers and 28px day cells.
pub fn render_date_panel(
    id_prefix: &str,
    value: &str,
    view: MonthView,
    today: Date,
    locale: &str,
    dispatch: &DatePickerDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let title = month_title(locale, view.year, view.month);
    let today_iso = iso_of(
        today.year().into(),
        i32::from(today.month()) - 1,
        today.day().into(),
    );
    let total = days_in(view.year, view.month);
    let first = Date::new(
        i16::try_from(view.year).unwrap_or(9999),
        i8::try_from(view.month + 1).unwrap_or(1),
        1,
    )
    .ok()
    .map(|date| i32::from(date.weekday().to_sunday_zero_offset()))
    .unwrap_or(0);
    let offset = (first + 6) % 7;
    let cell_count = (offset + total + 6) / 7 * 7;

    let mut weekday_row = dsh_ui_prelude::div().grid().grid_cols(7).gap(px(2.));
    for key in WEEKDAY_KEYS {
        weekday_row = weekday_row.child(
            dsh_ui_prelude::div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(22.))
                .text_size(px(11.))
                .line_height(px(17.6))
                .text_color(p.alias_label_tertiary)
                .child(t.t0(key)),
        );
    }

    let mut weeks = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(weekday_row);
    for week in 0..cell_count / 7 {
        let mut row = dsh_ui_prelude::div().grid().grid_cols(7).gap(px(2.));
        for column in 0..7 {
            let day = week * 7 + column - offset + 1;
            if day < 1 || day > total {
                row = row.child(dsh_ui_prelude::div().h(px(28.)));
                continue;
            }
            let iso = iso_of(view.year, view.month, day);
            let selected = iso == value;
            let is_today = iso == today_iso;
            let focused = day == view.day;
            let click = dispatch.clone();
            let key = dispatch.clone();
            let mut cell = dsh_ui_prelude::div()
                .id(ElementId::Name(format!("{id_prefix}-day-{day}").into()))
                .flex()
                .items_center()
                .justify_center()
                .h(px(28.))
                .rounded(px(8.))
                .text_size(px(13.))
                .line_height(px(20.8))
                .text_color(p.alias_label_primary)
                .cursor_pointer()
                .tab_index(if focused { 0 } else { -1 })
                .focus_ring_inset(cx)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(day.to_string());
            if is_today {
                cell = cell.border(px(0.5)).border_color(p.alias_border_l3);
            }
            if selected {
                cell = cell
                    .bg(p.alias_button_ghost_active_fill)
                    .border(px(1.))
                    .border_color(p.alias_button_ghost_active_border);
            }
            row = row.child(
                cell.on_click(move |_: &ClickEvent, window, cx| {
                    click(DatePickerGesture::Pick(day), window, cx)
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    cx.stop_propagation();
                    key(
                        DatePickerGesture::CellKey {
                            day,
                            key: event.keystroke.key.clone(),
                        },
                        window,
                        cx,
                    )
                }),
            );
        }
        weeks = weeks.child(row);
    }

    picker_surface(cx)
        .flex_col()
        .gap(px(4.))
        .w(px(232.))
        .p(px(8.))
        .child(
            dsh_ui_prelude::div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .child(nav_button(
                    "schedule-date-prev",
                    "chevron-left-outline",
                    DatePickerGesture::PreviousMonth,
                    dispatch,
                    cx,
                ))
                .child(
                    dsh_ui_prelude::div()
                        .flex_1()
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(20.8))
                        .text_color(p.alias_label_primary)
                        .child(title),
                )
                .child(nav_button(
                    "schedule-date-next",
                    "chevron-right-outline",
                    DatePickerGesture::NextMonth,
                    dispatch,
                    cx,
                )),
        )
        .child(weeks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i16, m: i8, d: i8) -> Date {
        Date::new(y, m, d).unwrap()
    }

    #[test]
    fn invalid_input_opens_on_today_and_iso_opens_on_itself() {
        assert_eq!(
            view_of("", date(2026, 10, 15)),
            MonthView {
                year: 2026,
                month: 9,
                day: 15
            }
        );
        assert_eq!(
            view_of("2026-02-03", date(2026, 10, 15)),
            MonthView {
                year: 2026,
                month: 1,
                day: 3
            }
        );
    }

    #[test]
    fn month_lengths_and_shifts_clamp() {
        assert_eq!(days_in(2024, 1), 29);
        assert_eq!(days_in(2025, 1), 28);
        assert_eq!(days_in(2026, 3), 30);
        assert_eq!(
            shift_month(
                MonthView {
                    year: 2026,
                    month: 0,
                    day: 31
                },
                1
            ),
            MonthView {
                year: 2026,
                month: 1,
                day: 28
            }
        );
        assert_eq!(
            shift_month(
                MonthView {
                    year: 2026,
                    month: 0,
                    day: 31
                },
                -1
            ),
            MonthView {
                year: 2025,
                month: 11,
                day: 31
            }
        );
    }

    #[test]
    fn keys_pick_or_clamp_inside_the_month() {
        let view = MonthView {
            year: 2026,
            month: 9,
            day: 15,
        };
        assert_eq!(date_cell_key("a", view, 15), DateKeyOutcome::Unhandled);
        assert_eq!(
            date_cell_key("enter", view, 20),
            DateKeyOutcome::Pick {
                view: MonthView { day: 20, ..view },
                date: "2026-10-20".into()
            }
        );
        assert_eq!(
            date_cell_key("arrowleft", view, 1),
            DateKeyOutcome::Focus(MonthView { day: 1, ..view })
        );
        assert_eq!(
            date_cell_key("arrowdown", view, 29),
            DateKeyOutcome::Focus(MonthView { day: 31, ..view })
        );
    }

    #[test]
    fn localized_month_titles_match_cldr_shapes() {
        assert_eq!(month_title("en-US", 2026, 9), "October 2026");
        assert_eq!(month_title("zh-CN", 2026, 9), "2026年十月");
    }
}
