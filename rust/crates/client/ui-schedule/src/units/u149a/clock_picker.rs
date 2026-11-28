//! Three-column clock picker: exact value arithmetic and keyboard behavior of
//! `ClockPicker.tsx`, plus its native GPUI panel renderer.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, KeyDownEvent, Window, prelude::*},
    metrics::radius,
    px,
};

use crate::units::u148a::text::Translate;

/// Padded two-digit clock values from zero through `count - 1`.
pub fn padded(count: usize) -> Vec<String> {
    (0..count).map(|value| format!("{value:02}")).collect()
}

/// Leading hour/minute/optional whole-second clock a pick composes onto.
/// Fractional seconds drop; a value stating no clock starts at midnight.
pub fn clock_base(value: &str) -> String {
    let bytes = value.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    if value.len() >= 5 && digit(0) && digit(1) && bytes[2] == b':' && digit(3) && digit(4) {
        let seconds = if value.len() >= 8 && bytes[5] == b':' && digit(6) && digit(7) {
            &value[6..8]
        } else {
            "00"
        };
        format!("{}:{}:{seconds}", &value[..2], &value[3..5])
    } else {
        "00:00:00".to_owned()
    }
}

/// Index of one column's option for one clock; unknown values select the first
/// option exactly as `Math.max(0, options.indexOf(...))` does.
pub fn column_index(clock: &str, column: usize) -> usize {
    let count = column_count(column);
    let start = if column == 0 { 0 } else { column * 3 };
    let end = (start + 2).min(clock.len());
    if start >= end {
        return 0;
    }
    let part = &clock[start..end];
    (0..count)
        .position(|value| part == format!("{value:02}"))
        .unwrap_or(0)
}

fn column_count(column: usize) -> usize {
    match column {
        0 => 24,
        1 | 2 => 60,
        _ => 0,
    }
}

/// Column labels in display order.
pub const COLUMN_LABELS: [&str; 3] = ["timing.hour", "timing.minute", "timing.second"];

/// One option the panel shows as highlighted and holds the keyboard on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockCursor {
    pub column: usize,
    pub index: usize,
}

impl ClockCursor {
    /// Opening starts on the clock the row shows.
    pub fn for_clock(clock: &str) -> Self {
        Self {
            column: 0,
            index: column_index(clock, 0),
        }
    }
}

/// Result of handling one option key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockKeyOutcome {
    Unhandled,
    Cursor(ClockCursor),
    Pick { cursor: ClockCursor, time: String },
}

fn available_columns(seconds: bool) -> usize {
    if seconds { 3 } else { 2 }
}

/// Compose one picked option onto the whole-second clock.
pub fn picked_clock(clock: &str, column: usize, option: &str) -> String {
    let base = clock_base(clock);
    let mut picked = [
        base[0..2].to_owned(),
        base[3..5].to_owned(),
        base[6..8].to_owned(),
    ];
    if column < 3 {
        picked[column] = option.to_owned();
    }
    picked.join(":")
}

/// `onOptionKeyDown`: Enter/Space stage the focused option, horizontal arrows
/// move columns with the row clamped, Home/End and vertical arrows walk inside
/// the column, and every other key is inert.
pub fn clock_option_key(
    key: &str,
    clock: &str,
    _cursor: ClockCursor,
    column: usize,
    index: usize,
    seconds: bool,
) -> ClockKeyOutcome {
    let count = column_count(column);
    if count == 0 || index >= count {
        return ClockKeyOutcome::Unhandled;
    }
    if key == "enter" || key == " " || key == "space" {
        let option = format!("{index:02}");
        let cursor = ClockCursor { column, index };
        return ClockKeyOutcome::Pick {
            cursor,
            time: picked_clock(clock, column, &option),
        };
    }
    if key == "arrowleft" || key == "arrowright" {
        let columns = available_columns(seconds);
        let target = if key == "arrowright" {
            column.checked_add(1).filter(|next| *next < columns)
        } else {
            column.checked_sub(1)
        };
        return match target {
            Some(target) => ClockKeyOutcome::Cursor(ClockCursor {
                column: target,
                index: index.min(column_count(target) - 1),
            }),
            None => ClockKeyOutcome::Cursor(ClockCursor { column, index }),
        };
    }
    if key == "home" || key == "end" {
        return ClockKeyOutcome::Cursor(ClockCursor {
            column,
            index: if key == "home" { 0 } else { count - 1 },
        });
    }
    if key == "arrowdown" || key == "arrowup" {
        let index = if key == "arrowdown" {
            (index + 1).min(count - 1)
        } else {
            index.saturating_sub(1)
        };
        return ClockKeyOutcome::Cursor(ClockCursor { column, index });
    }
    ClockKeyOutcome::Unhandled
}

/// Gestures the integration layer applies to picker state and the staged form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockPickerGesture {
    Pick {
        column: usize,
        index: usize,
    },
    Key {
        column: usize,
        index: usize,
        key: String,
    },
    Close,
}

pub type ClockPickerDispatch = Rc<dyn Fn(ClockPickerGesture, &mut Window, &mut App)>;

/// Shared translucent picker surface (`PickerPopover.module.css .panel`). The
/// native overlay owner positions this surface beside the trigger; popover
/// placement is intentionally outside this pure panel renderer.
pub fn picker_surface(cx: &App) -> Div {
    let theme = cx.theme();
    dsh_ui_prelude::div()
        .flex()
        .rounded(px(radius::LG))
        .bg(theme.palette.specific_menu)
        .shadow(theme.elevation_prominent(theme.palette.alias_border_l1))
        .text_color(theme.palette.alias_label_primary)
        .overflow_hidden()
}

/// Render the clock panel: 52px scrolling columns of 32px tabular options.
/// `cursor` is integration-owned state; keyboard and mouse gestures are emitted
/// through `dispatch` in display order exactly as the React tree does.
pub fn render_clock_panel(
    id_prefix: &str,
    value: &str,
    cursor: ClockCursor,
    seconds: bool,
    dispatch: &ClockPickerDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let base = clock_base(value);
    let columns = available_columns(seconds);
    let mut panel = picker_surface(cx).flex_row().gap(px(2.)).p(px(3.));
    for column in 0..columns {
        let count = column_count(column);
        let mut list = dsh_ui_prelude::div()
            .id(ElementId::Name(format!("clock-column-{column}").into()))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(52.))
            .max_h(px(216.))
            .overflow_y_scroll();
        for index in 0..count {
            let option = format!("{index:02}");
            let start = if column == 0 { 0 } else { column * 3 };
            let selected = base.get(start..start + 2) == Some(option.as_str());
            let focused = (if cursor.column == column {
                cursor.index
            } else {
                column_index(&base, column)
            }) == index;
            let click = dispatch.clone();
            let key = dispatch.clone();
            let mut option_el = dsh_ui_prelude::div()
                .id(ElementId::Name(
                    format!("{id_prefix}-{column}-{index}").into(),
                ))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_h(px(32.))
                .rounded(px(10.))
                .text_size(px(13.))
                .line_height(px(20.8))
                .text_color(p.alias_label_primary)
                .cursor_pointer()
                .tab_index(if focused { 0 } else { -1 })
                .focus_ring_inset(cx)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(option.clone());
            if selected {
                option_el = option_el
                    .bg(p.alias_button_ghost_active_fill)
                    .border(px(1.))
                    .border_color(p.alias_button_ghost_active_border);
            }
            list = list.child(
                option_el
                    .on_click(move |_: &ClickEvent, window, cx| {
                        click(ClockPickerGesture::Pick { column, index }, window, cx)
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        cx.stop_propagation();
                        key(
                            ClockPickerGesture::Key {
                                column,
                                index,
                                key: event.keystroke.key.clone(),
                            },
                            window,
                            cx,
                        )
                    }),
            );
        }
        // The listbox accessible label exists in the integration's accessibility
        // tree; the visible panel itself has no heading in the oracle.
        let _accessible_label = t.t0(COLUMN_LABELS[column]);
        panel = panel.child(list);
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_base_matches_the_oracle_prefix_regexp() {
        assert_eq!(clock_base(""), "00:00:00");
        assert_eq!(clock_base("09:30"), "09:30:00");
        assert_eq!(clock_base("09:30:45.123"), "09:30:45");
        assert_eq!(clock_base("x09:30:45"), "00:00:00");
    }

    #[test]
    fn picking_one_column_composes_a_complete_clock() {
        assert_eq!(picked_clock("", 0, "07"), "07:00:00");
        assert_eq!(picked_clock("09:30", 1, "05"), "09:05:00");
        assert_eq!(picked_clock("09:30:45", 2, "12"), "09:30:12");
    }

    #[test]
    fn keyboard_walks_clamps_and_crosses_columns() {
        let cursor = ClockCursor {
            column: 0,
            index: 9,
        };
        assert_eq!(
            clock_option_key("a", "09:30:00", cursor, 0, 9, true),
            ClockKeyOutcome::Unhandled
        );
        assert_eq!(
            clock_option_key("arrowdown", "09:30:00", cursor, 0, 23, true),
            ClockKeyOutcome::Cursor(ClockCursor {
                column: 0,
                index: 23
            })
        );
        assert_eq!(
            clock_option_key("arrowright", "09:30:00", cursor, 0, 23, true),
            ClockKeyOutcome::Cursor(ClockCursor {
                column: 1,
                index: 23
            })
        );
        assert_eq!(
            clock_option_key("arrowright", "09:30", cursor, 1, 59, false),
            ClockKeyOutcome::Cursor(ClockCursor {
                column: 1,
                index: 59
            })
        );
        assert_eq!(
            clock_option_key("enter", "09:30", cursor, 1, 5, false),
            ClockKeyOutcome::Pick {
                cursor: ClockCursor {
                    column: 1,
                    index: 5
                },
                time: "09:05:00".into()
            }
        );
    }
}
