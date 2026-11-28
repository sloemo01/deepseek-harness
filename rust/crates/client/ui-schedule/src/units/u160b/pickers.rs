//! Clock/date picker state machines and their native calendar panels.

use dsh_ui_prelude::gpui;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};
use std::rc::Rc;

use crate::units::u148a::text::Translate;
use crate::units::u160b::views::{TextCallback, WEEKDAY_LABEL_KEYS};

/// Padded two-digit values from zero through `count - 1`.
pub fn padded(count: usize) -> Vec<String> {
    (0..count).map(|value| format!("{value:02}")).collect()
}

/// The columns in display order, hour, minute, second.
pub fn clock_columns(seconds: bool) -> Vec<(&'static str, Vec<String>)> {
    let mut columns = vec![("timing.hour", padded(24)), ("timing.minute", padded(60))];
    if seconds {
        columns.push(("timing.second", padded(60)));
    }
    columns
}

/// Whole-second clock a pick composes onto; malformed or absent input is midnight.
pub fn clock_base(value: &str) -> String {
    let bytes = value.as_bytes();
    let two = |index: usize| {
        bytes
            .get(index..index + 2)
            .filter(|part| part.iter().all(|byte| byte.is_ascii_digit()))
            .map(|part| str::from_utf8(part).unwrap().to_owned())
    };
    let valid = bytes.len() >= 5 && bytes.get(2) == Some(&b':');
    if !valid {
        return "00:00:00".into();
    }
    let Some(hour) = two(0) else {
        return "00:00:00".into();
    };
    let Some(minute) = two(3) else {
        return "00:00:00".into();
    };
    let second = if bytes.len() >= 8 && bytes.get(5) == Some(&b':') {
        two(6).unwrap_or_else(|| "00".into())
    } else {
        "00".into()
    };
    format!("{hour}:{minute}:{second}")
}

/// Index of one column's selected option; missing text highlights option zero.
pub fn clock_column_index(clock: &str, column: usize) -> usize {
    let count = if column == 0 { 24 } else { 60 };
    let start = column * 3;
    let text = clock.get(start..start + 2).unwrap_or("");
    (0..count)
        .position(|index| format!("{index:02}") == text)
        .unwrap_or(0)
}

/// One keyboard cursor inside the clock columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockCursor {
    pub column: usize,
    pub index: usize,
}

/// Cursor after a pick or vertical keyboard move, clamped as the oracle does.
pub fn clock_vertical(cursor: ClockCursor, count: usize, step: i32) -> ClockCursor {
    let index = (cursor.index as i32 + step).clamp(0, count as i32 - 1) as usize;
    ClockCursor { index, ..cursor }
}

/// Cursor after horizontal movement, clamping to the destination column length.
pub fn clock_horizontal(cursor: ClockCursor, seconds: bool, right: bool) -> ClockCursor {
    let columns = if seconds { 3 } else { 2 };
    let column = if right {
        cursor.column + 1
    } else {
        cursor.column.wrapping_sub(1)
    };
    if column >= columns {
        return cursor;
    }
    let count = if column == 0 { 24 } else { 60 };
    ClockCursor {
        column,
        index: cursor.index.min(count - 1),
    }
}

/// Replace one component of a clock by zero-padded two-digit text.
pub fn clock_with_component(clock: &str, column: usize, option: &str) -> String {
    let mut parts: Vec<&str> = clock.split(':').collect();
    while parts.len() < 3 {
        parts.push("00");
    }
    parts[column] = option;
    parts[..3].join(":")
}

/// Four-digit year, zero-based month, and day in the date panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthView {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

fn parse_iso_date(date: &str) -> Option<MonthView> {
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    Some(MonthView {
        year,
        month: month - 1,
        day,
    })
}

/// Month and day one stored date opens on, or the supplied device-zone today.
pub fn month_view_of(date: &str, today: MonthView) -> MonthView {
    parse_iso_date(date).unwrap_or(today)
}

/// Leap-aware Gregorian month length.
pub fn days_in_month(year: i32, month_zero: u32) -> u32 {
    match month_zero + 1 {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Same day in another month, clamped to the destination's length.
pub fn shift_month(view: MonthView, step: i32) -> MonthView {
    let months = view.year * 12 + view.month as i32 + step;
    let year = months.div_euclid(12);
    let month = months.rem_euclid(12) as u32;
    let day = view.day.min(days_in_month(year, month));
    MonthView { year, month, day }
}

/// Move inside the current month by one horizontal/vertical keyboard step.
pub fn shift_month_day(view: MonthView, step: i32) -> MonthView {
    let last = days_in_month(view.year, view.month);
    MonthView {
        day: (view.day as i32 + step).clamp(1, last as i32) as u32,
        ..view
    }
}

pub fn iso_of(view: MonthView, day: u32) -> String {
    format!("{:04}-{:02}-{:02}", view.year, view.month + 1, day)
}

/// Monday-first offset and complete displayed week count of a month.
pub fn month_grid_layout(first_iso_weekday: u32, total_days: u32) -> (u32, u32) {
    let offset = first_iso_weekday - 1;
    let cell_count = (offset + total_days).div_ceil(7) * 7;
    (offset, cell_count / 7)
}

/// Anchored dialog position. The browser oracle uses CSS anchor positioning;
/// GPUI receives explicit window/anchor geometry and clamps to the same 12px margins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopoverPlacement {
    pub x: f32,
    pub y: f32,
}

pub fn place_popover(
    anchor_x: f32,
    anchor_bottom: f32,
    width: f32,
    height: f32,
    viewport_width: f32,
    viewport_height: f32,
) -> PopoverPlacement {
    let margin = 12.0;
    let x = anchor_x.clamp(margin, (viewport_width - width - margin).max(margin));
    let y = anchor_bottom.clamp(margin, (viewport_height - height - margin).max(margin));
    PopoverPlacement { x, y }
}

/// A portal-like fixed shell for picker content.
pub fn render_picker_popover(
    placement: PopoverPlacement,
    content: AnyElement,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .id("schedule-picker-popover")
        .absolute()
        .left(px(placement.x))
        .top(px(placement.y))
        .rounded(px(16.0))
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .bg(p.menu_surface_fill)
        .shadow_lg()
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, window, cx| on_close(window, cx))
        .child(content)
        .into_any_element()
}

/// Render the scrollable hour/minute(/second) columns.
pub fn render_clock_picker(
    value: &str,
    seconds: bool,
    cursor: ClockCursor,
    on_pick: Rc<dyn Fn(usize, String, usize, &mut Window, &mut App)>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let base = clock_base(value);
    let mut columns_el = div().flex().gap(px(2.0)).p(px(3.0));
    for (column, (label, options)) in clock_columns(seconds).into_iter().enumerate() {
        let mut column_el = div()
            .id(("clock-column", column))
            .w(px(52.0))
            .max_h(px(216.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let _label = t.t0(label);
        for (index, option) in options.into_iter().enumerate() {
            let selected = clock_with_component(&base, column, &option) == base
                || clock_column_index(&base, column) == index;
            let focused = cursor.column == column && cursor.index == index;
            let pick = on_pick.clone();
            let option_text = option.clone();
            column_el = column_el.child(
                div()
                    .id(("clock-option", column * 100 + index))
                    .min_h(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .bg(if selected {
                        p.alias_button_ghost_active_fill
                    } else if focused {
                        p.alias_interactive_bg_hover
                    } else {
                        gpui::transparent_black().into()
                    })
                    .border(px(0.5))
                    .border_color(if selected {
                        p.alias_button_ghost_active_border
                    } else {
                        gpui::transparent_black().into()
                    })
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        pick(column, option_text.clone(), index, window, cx)
                    })
                    .child(option),
            );
        }
        columns_el = columns_el.child(column_el);
    }
    columns_el.into_any_element()
}

/// Render one month grid. `first_iso_weekday` is Monday=1 as Host calendar data
/// uses, and the panel title has already been localized by the composition root.
pub fn render_date_picker(
    value: &str,
    view: MonthView,
    first_iso_weekday: u32,
    month_title: String,
    on_pick: Rc<dyn Fn(u32, &mut Window, &mut App)>,
    on_month_shift: Rc<dyn Fn(i32, &mut Window, &mut App)>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let total = days_in_month(view.year, view.month);
    let (offset, weeks) = month_grid_layout(first_iso_weekday, total);
    let prev = on_month_shift.clone();
    let next = on_month_shift.clone();
    let head = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .id("date-picker-prev")
                .size(px(26.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |_, window, cx| prev(-1, window, cx))
                .child(icon("chevron-left-outline").size(14.0)),
        )
        .child(
            div()
                .flex_1()
                .text_center()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(month_title),
        )
        .child(
            div()
                .id("date-picker-next")
                .size(px(26.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |_, window, cx| next(1, window, cx))
                .child(icon("chevron-right-outline").size(14.0)),
        );
    let mut grid = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .grid()
                .grid_cols(7)
                .children(WEEKDAY_LABEL_KEYS.iter().map(|key| {
                    div()
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(t.t0(key))
                        .into_any_element()
                })),
        );
    for week in 0..weeks {
        let mut row = div().grid().grid_cols(7);
        for column in 0..7 {
            let day = week as i32 * 7 + column - offset as i32 + 1;
            if day < 1 || day as u32 > total {
                row = row.child(div().h(px(28.0)));
                continue;
            }
            let day = day as u32;
            let selected = iso_of(view, day) == value;
            let focused = day == view.day;
            let pick = on_pick.clone();
            row = row.child(
                div()
                    .id(("date-cell", day as usize))
                    .h(px(28.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .bg(if selected {
                        p.alias_button_ghost_active_fill
                    } else if focused {
                        p.alias_interactive_bg_hover
                    } else {
                        gpui::transparent_black().into()
                    })
                    .border(px(0.5))
                    .border_color(if selected {
                        p.alias_button_ghost_active_border
                    } else {
                        gpui::transparent_black().into()
                    })
                    .cursor_pointer()
                    .on_click(move |_, window, cx| pick(day, window, cx))
                    .child(day.to_string()),
            );
        }
        grid = grid.child(row);
    }
    div()
        .w(px(232.0))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(head)
        .child(grid)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_base_and_columns_match_oracle() {
        assert_eq!(clock_base(""), "00:00:00");
        assert_eq!(clock_base("09:05"), "09:05:00");
        assert_eq!(clock_base("09:05:07.9"), "09:05:07");
        assert_eq!(clock_column_index("09:05:07", 1), 5);
        assert_eq!(clock_with_component("09:05:07", 2, "11"), "09:05:11");
    }

    #[test]
    fn clock_keyboard_movement_clamps() {
        assert_eq!(
            clock_vertical(
                ClockCursor {
                    column: 1,
                    index: 0
                },
                60,
                -1
            )
            .index,
            0
        );
        assert_eq!(
            clock_horizontal(
                ClockCursor {
                    column: 1,
                    index: 59
                },
                true,
                true
            )
            .index,
            59
        );
        assert_eq!(
            clock_horizontal(
                ClockCursor {
                    column: 0,
                    index: 20
                },
                true,
                false
            )
            .column,
            0
        );
    }

    #[test]
    fn month_shift_clamps_to_shorter_months() {
        let january = MonthView {
            year: 2024,
            month: 0,
            day: 31,
        };
        assert_eq!(
            shift_month(january, 1),
            MonthView {
                year: 2024,
                month: 1,
                day: 29
            }
        );
        assert_eq!(
            shift_month(
                MonthView {
                    year: 2024,
                    month: 0,
                    day: 1
                },
                -1
            ),
            MonthView {
                year: 2023,
                month: 11,
                day: 1
            }
        );
    }

    #[test]
    fn month_lengths_are_gregorian() {
        assert_eq!(days_in_month(2024, 1), 29);
        assert_eq!(days_in_month(2100, 1), 28);
        assert_eq!(days_in_month(2000, 1), 29);
    }

    #[test]
    fn popover_clamps_to_viewport_margins() {
        let place = place_popover(0.0, 500.0, 100.0, 50.0, 200.0, 400.0);
        assert_eq!(place.x, 12.0);
        assert_eq!(place.y, 338.0);
    }
}
