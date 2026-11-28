//! Anchored dropdown menu of the task manager's rule rows and task header,
//! ported from `TaskMenu.tsx` as a native GPUI view.
//!
//! The oracle is the schedule-local copy of the shared `Menu` implementation;
//! the pinned header and the `data-menu-field` keyboard handover exist for the
//! Time zone row's search box. Native adaptations, all visible behavior
//! preserved:
//!
//! - DOM focus walking becomes the menu's highlight: the oracle's focus fill
//!   and the hover fill are the same token, so the row the keyboard is on
//!   carries exactly the oracle's indication. The walk arithmetic — entry
//!   points, wrap, resume index — is ported verbatim in [`walk_step`].
//! - The CSS anchor positioning becomes GPUI `anchored`/`deferred` placement
//!   for portal menus and absolute positioning inside the anchor's relative
//!   parent otherwise; geometry lives in [`super::menu_geometry`].
//! - `isMobileDevice` is the integrator-supplied [`TaskMenu::set_mobile`]
//!   flag; desktop native builds leave it off, so header fields take the
//!   keyboard once per open exactly like the oracle.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{
        AnyElement, App, Context, EventEmitter, FocusHandle, IntoElement, KeyDownEvent, Render,
        SharedString, Window, anchored, deferred, div, prelude::*, px,
    },
    icon,
    metrics::radius,
};

use super::menu_geometry as geometry;

/// Selectable row of a [`TaskMenu`].
#[derive(Debug, Clone, PartialEq)]
pub struct TaskMenuItem {
    /// Identifier `Select` carries when the row is activated.
    pub id: String,
    /// Visible row label.
    pub label: SharedString,
    /// Whether the row cannot be activated, and is not a step of the arrow walk.
    pub disabled: bool,
    /// Leading icon glyph name (`ui-prelude` artwork).
    pub icon: Option<&'static str>,
    /// Destructive row: error-colored text and icon, and the danger hover fill.
    pub danger: bool,
}

/// Hairline between item groups (not selectable).
#[derive(Debug, Clone, PartialEq)]
pub struct TaskMenuSeparator {
    /// Entry identity.
    pub id: String,
}

/// Non-interactive heading row above a group of items.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskMenuLabel {
    /// Entry identity.
    pub id: String,
    /// Heading text.
    pub text: SharedString,
}

/// One TaskMenu entry: a row, a separator, or a heading label.
#[derive(Debug, Clone, PartialEq)]
pub enum TaskMenuEntry {
    /// Selectable row.
    Item(TaskMenuItem),
    /// Group hairline.
    Separator(TaskMenuSeparator),
    /// Heading label.
    Label(TaskMenuLabel),
}

impl TaskMenuEntry {
    /// One selectable row with the oracle's defaults.
    pub fn item(id: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self::Item(TaskMenuItem {
            id: id.into(),
            label: label.into(),
            disabled: false,
            icon: None,
            danger: false,
        })
    }

    /// One group hairline.
    pub fn separator(id: impl Into<String>) -> Self {
        Self::Separator(TaskMenuSeparator { id: id.into() })
    }

    /// One non-interactive heading row.
    pub fn label(id: impl Into<String>, text: impl Into<SharedString>) -> Self {
        Self::Label(TaskMenuLabel {
            id: id.into(),
            text: text.into(),
        })
    }
}

/// List alignment against the anchor (default `Start`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MenuAlign {
    /// Card's left edge on the anchor's left.
    #[default]
    Start,
    /// Card's right edge on the anchor's right.
    End,
}

/// Events the menu emits to its owner.
#[derive(Debug, Clone, PartialEq)]
pub enum TaskMenuEvent {
    /// A row was activated (never for disabled rows).
    Select(String),
    /// The menu dismissed itself: outside pointer press, Escape, Shift+Tab,
    /// or a window blur. The owner controls `open` and must close it.
    Close,
}

/// The arrow-walk keys the oracle handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkKey {
    /// Step to the next enabled row.
    Down,
    /// Step to the previous enabled row.
    Up,
    /// Jump to the first enabled row.
    Home,
    /// Jump to the last enabled row.
    End,
}

/// One step of the oracle's arrow walk, verbatim.
///
/// `enabled` is the count of enabled rows; `focused` is the enabled-row index
/// the keyboard currently sits on (the oracle's `buttons.indexOf(activeElement)`),
/// and `walked` the index the walk last focused — the resume point when focus
/// left the rows. Returns the enabled-row index to move to, or `None` when the
/// list holds no enabled row.
///
/// A keyboard still on the anchor enters at the end the step comes from —
/// unless it already walked, in which case the walk resumes where it last put
/// focus. The walk resumes from that recorded index, not from the focused
/// element: a row that refused focus would otherwise re-enter at the near end
/// on every press and the walk would alternate between two rows.
pub fn walk_step(
    enabled: usize,
    key: WalkKey,
    focused: Option<usize>,
    walked: Option<usize>,
) -> Option<usize> {
    if enabled == 0 {
        return None;
    }
    let from = focused.or(walked);
    let next = match key {
        WalkKey::Home => 0,
        WalkKey::End => enabled - 1,
        WalkKey::Down => match from {
            None => 0,
            Some(index) => (index + 1) % enabled,
        },
        WalkKey::Up => match from {
            None => enabled - 1,
            Some(index) => (index + enabled - 1) % enabled,
        },
    };
    Some(next)
}

type HeaderRenderer = Rc<dyn Fn(&mut Window, &App) -> AnyElement>;

/// Anchored dropdown menu view. The owner controls `open`, supplies entries,
/// and renders the anchor itself; the menu renders only its list.
pub struct TaskMenu {
    entries: Vec<TaskMenuEntry>,
    selected_id: Option<String>,
    open: bool,
    align: MenuAlign,
    portal: bool,
    /// Index into the enabled rows the walk last focused.
    walk_index: Option<usize>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    /// The `data-menu-field` control of the pinned header, when it has one.
    field_focus: Option<FocusHandle>,
    handed_over: bool,
    mobile: bool,
    header: Option<HeaderRenderer>,
    anchor_height: f32,
}

impl EventEmitter<TaskMenuEvent> for TaskMenu {}

impl TaskMenu {
    /// One closed empty menu.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            entries: Vec::new(),
            selected_id: None,
            open: false,
            align: MenuAlign::Start,
            portal: false,
            walk_index: None,
            focus: cx.focus_handle(),
            return_focus: None,
            field_focus: None,
            handed_over: false,
            mobile: false,
            header: None,
            anchor_height: 0.0,
        }
    }

    /// Replace the entries and the selected row.
    pub fn set_entries(&mut self, entries: Vec<TaskMenuEntry>, selected_id: Option<String>) {
        self.entries = entries;
        self.selected_id = selected_id;
    }

    /// Pin owner content above the scrolling rows. A control whose focus
    /// handle is passed through [`Self::set_field_focus`] takes the keyboard
    /// on desktop when opened, once per open.
    pub fn set_header(&mut self, header: Option<HeaderRenderer>) {
        self.header = header;
    }

    /// Mark the header control the keyboard handover targets.
    pub fn set_field_focus(&mut self, focus: Option<FocusHandle>) {
        self.field_focus = focus;
    }

    /// Phones and tablets require explicit field focus; desktop hands over.
    pub fn set_mobile(&mut self, mobile: bool) {
        self.mobile = mobile;
    }

    /// List alignment against the anchor.
    pub fn set_align(&mut self, align: MenuAlign) {
        self.align = align;
    }

    /// Portal rendering: fixed placement following the anchor through scroll.
    pub fn set_portal(&mut self, portal: bool) {
        self.portal = portal;
    }

    /// Height of the owner's anchor, for the non-portal placement
    /// (`top: calc(100% + 4px)` of the anchor wrapper). The owner renders the
    /// anchor, so it reports the height; the list drops below it by the CSS
    /// 4px gap.
    pub fn set_anchor_height(&mut self, height: f32) {
        self.anchor_height = height;
    }

    /// Whether the list is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the list: the keyboard moves to the menu, and a desktop header
    /// field takes it once per open.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.return_focus = window.focused(cx);
        }
        self.open = true;
        self.walk_index = None;
        self.handed_over = false;
        if !self.mobile
            && let Some(field) = &self.field_focus
        {
            // Header fields take focus once per open; mobile fields require an
            // explicit tap.
            self.handed_over = true;
            window.focus(field);
        } else {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    /// Close the list, handing the keyboard back to whoever had it.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.walk_index = None;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
        cx.emit(TaskMenuEvent::Close);
        cx.notify();
    }

    /// Enabled rows in entry order, the walk's index domain.
    fn enabled_rows(&self) -> Vec<&TaskMenuItem> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                TaskMenuEntry::Item(item) if !item.disabled => Some(item),
                _ => None,
            })
            .collect()
    }

    fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(TaskMenuEvent::Select(id.to_owned()));
    }

    fn settle_highlight(&mut self, cx: &mut Context<Self>) {
        let rows = self.enabled_rows();
        if let Some(index) = self.walk_index
            && let Some(item) = rows.get(index)
        {
            let id = item.id.clone();
            self.select(&id, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        match key {
            "escape" => {
                self.close(window, cx);
            }
            "tab" => {
                if shift {
                    // Shift+Tab leaves like Escape.
                    self.close(window, cx);
                } else {
                    // Tab settles like Enter: it activates the row the walk is
                    // on. With no walked row the key keeps its traversal.
                    self.settle_highlight(cx);
                }
            }
            "enter" | "space" if !event.is_held => self.settle_highlight(cx),
            "up" | "down" | "home" | "end" => {
                let walk_key = match key {
                    "up" => WalkKey::Up,
                    "down" => WalkKey::Down,
                    "home" => WalkKey::Home,
                    _ => WalkKey::End,
                };
                let enabled = self.enabled_rows().len();
                // The keyboard sits on the walked row while the menu holds it;
                // a header field's caret keys stay with the field, so Home and
                // End arrive here only when the walk owns them.
                if let Some(next) = walk_step(enabled, walk_key, self.walk_index, self.walk_index) {
                    self.walk_index = Some(next);
                    cx.notify();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_entry(
        &mut self,
        index: usize,
        entry: &TaskMenuEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let palette = theme.palette;
        match entry {
            TaskMenuEntry::Separator(_) => div()
                .id(("task-menu-separator", index))
                .h(px(geometry::SEPARATOR_HEIGHT))
                .my(px(geometry::SEPARATOR_MARGIN_Y))
                .mx(px(geometry::SEPARATOR_MARGIN_X))
                .bg(palette.alias_border_l2)
                .into_any_element(),
            TaskMenuEntry::Label(label) => div()
                .id(("task-menu-label", index))
                .py(px(geometry::ITEM_PADDING_Y))
                .px(px(geometry::ITEM_PADDING_X))
                .text_size(px(geometry::LABEL_FONT_SIZE))
                .line_height(px(geometry::LABEL_LINE_HEIGHT))
                .text_color(palette.alias_label_tertiary)
                .child(label.text.clone())
                .into_any_element(),
            TaskMenuEntry::Item(item) => {
                let selected = self.selected_id.as_deref() == Some(item.id.as_str());
                let highlighted = self.walk_index.is_some_and(|walked| {
                    self.enabled_rows()
                        .get(walked)
                        .is_some_and(|row| row.id == item.id)
                });
                let ink = if item.danger {
                    palette.alias_state_error_primary
                } else {
                    palette.alias_label_primary
                };
                let hover_fill = if item.danger {
                    palette.alias_interactive_bg_hover_danger
                } else {
                    palette.alias_interactive_bg_hover
                };
                let id = item.id.clone();
                let icon_color: dsh_ui_prelude::gpui::Hsla = if item.danger {
                    palette.alias_state_error_primary.into()
                } else {
                    palette.alias_label_tertiary.into()
                };
                let mut row = div()
                    .id(("task-menu-row", index))
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(px(geometry::ROW_MIN_HEIGHT))
                    .gap(px(geometry::ITEM_GAP))
                    .py(px(geometry::ITEM_PADDING_Y))
                    .px(px(geometry::ITEM_PADDING_X))
                    .rounded(px(radius::MD))
                    .text_size(px(geometry::FONT_SIZE))
                    .line_height(px(geometry::LINE_HEIGHT))
                    .text_color(ink);
                if let Some(glyph) = item.icon {
                    row = row.child(
                        div()
                            .flex_none()
                            .w(px(geometry::ICON_SIZE))
                            .h(px(geometry::ICON_SIZE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(glyph).size(geometry::ICON_SIZE).color(icon_color)),
                    );
                }
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(item.label.clone()),
                );
                if selected {
                    row = row.child(icon("check-outline").size(geometry::ICON_SIZE).color(
                        dsh_ui_prelude::gpui::Hsla::from(palette.alias_label_primary),
                    ));
                }
                if item.disabled {
                    row.opacity(geometry::DISABLED_OPACITY).into_any_element()
                } else {
                    row.cursor_pointer()
                        .when(highlighted, |row| row.bg(hover_fill))
                        .hover(move |style| style.bg(hover_fill))
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.select(&id, cx);
                        }))
                        .into_any_element()
                }
            }
        }
    }
}

impl Render for TaskMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let palette = theme.palette;
        let shadow = theme.elevation_prominent(palette.alias_border_l1);
        let (min_width, max_width) = {
            let viewport_width: f32 = window.viewport_size().width.into();
            geometry::width_bounds(viewport_width)
        };
        let viewport_height: f32 = window.viewport_size().height.into();
        let max_height = geometry::scrollable_max_height(viewport_height, 12.0);
        let entries: Vec<TaskMenuEntry> = self.entries.clone();
        let rows = div().flex().flex_col().min_h(px(0.)).children(
            entries
                .iter()
                .enumerate()
                .map(|(index, entry)| self.render_entry(index, entry, cx)),
        );
        let mut list = div()
            .id("task-menu-list")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .p(px(geometry::CARD_PADDING))
            .min_w(px(min_width))
            .max_w(px(max_width))
            .max_h(px(max_height))
            .rounded(px(radius::LG))
            .bg(palette.specific_menu)
            .shadow(shadow)
            .overflow_y_scroll()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close(window, cx)));
        if let Some(header) = &self.header {
            let content = header(window, cx);
            list = list.child(
                div()
                    .flex_none()
                    .p(px(geometry::HEADER_PADDING))
                    .border_b(px(geometry::HEADER_BORDER_WIDTH))
                    .border_color(palette.alias_border_l2)
                    .child(content),
            );
        }
        list = list.child(rows);
        if self.portal {
            // The portal placement follows the anchor through scroll and resize;
            // `anchored`/`deferred` is the native counterpart of the oracle's
            // CSS anchor positioning with its viewport fallbacks.
            div()
                .child(deferred(
                    anchored()
                        .snap_to_window_with_margin(px(geometry::VIEWPORT_MARGIN))
                        .child(list),
                ))
                .into_any_element()
        } else {
            let aligned = match self.align {
                MenuAlign::Start => list.left(px(0.)),
                MenuAlign::End => list.right(px(0.)),
            };
            // `top: calc(100% + 4px)` of the anchor wrapper: the owner renders
            // this list inside the anchor's relative parent, so the card drops
            // the anchor's height plus the CSS gap.
            div()
                .relative()
                .w_full()
                .h(px(0.))
                .child(
                    aligned
                        .absolute()
                        .top(px(self.anchor_height + geometry::ANCHOR_GAP)),
                )
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_matches_oracle_entry_points_and_wrap() {
        // Empty lists never walk.
        assert_eq!(walk_step(0, WalkKey::Down, None, None), None);
        // From the anchor, a step enters at the end it comes from.
        assert_eq!(walk_step(3, WalkKey::Down, None, None), Some(0));
        assert_eq!(walk_step(3, WalkKey::Up, None, None), Some(2));
        // Home and End jump.
        assert_eq!(walk_step(3, WalkKey::Home, Some(2), Some(2)), Some(0));
        assert_eq!(walk_step(3, WalkKey::End, None, None), Some(2));
        // Steps wrap around both ends.
        assert_eq!(walk_step(3, WalkKey::Down, Some(2), Some(2)), Some(0));
        assert_eq!(walk_step(3, WalkKey::Up, Some(0), Some(0)), Some(2));
        assert_eq!(walk_step(3, WalkKey::Down, Some(0), Some(0)), Some(1));
    }

    #[test]
    fn walk_resumes_from_recorded_index_when_focus_left() {
        // The focused row index wins while focus is on a row; when focus left
        // the rows, the walk resumes where it last put focus rather than at
        // the near end.
        assert_eq!(walk_step(4, WalkKey::Down, None, Some(1)), Some(2));
        assert_eq!(walk_step(4, WalkKey::Up, None, Some(1)), Some(0));
        assert_eq!(walk_step(4, WalkKey::Down, Some(3), Some(1)), Some(0));
    }

    #[test]
    fn entries_cover_item_separator_label() {
        let item = TaskMenuEntry::item("a", "Alpha");
        let TaskMenuEntry::Item(row) = &item else {
            panic!("item entry");
        };
        assert!(!row.disabled && !row.danger && row.icon.is_none());
        assert!(matches!(
            TaskMenuEntry::separator("s"),
            TaskMenuEntry::Separator(_)
        ));
        assert!(matches!(
            TaskMenuEntry::label("l", "Group"),
            TaskMenuEntry::Label(_)
        ));
    }
}
