//! Native GPUI presentation adapters for the shared primitive controls.

use std::{cell::RefCell, rc::Rc};

use dsh_ui_prelude::{
    ActiveTheme, FishLogo, FocusRing, div,
    gpui::{
        AnyElement, App, ClickEvent, Div, ElementId, KeyDownEvent, Stateful, Window, img,
        prelude::*,
    },
    icon,
    metrics::radius,
    px,
};

use super::behavior::{
    CommandTextOverflow, ConnectionIndicatorState, FileTypeKind, HoverCardGroupState,
    ReferenceIconKind, brand_wordmark_size, file_type_color_role, reference_icon_glyph,
    supports_highlighting,
};
use crate::units::u129a::{ButtonKind, ButtonSize, button, checkbox};

pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;

fn click_action(action: UiAction) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |_, window, cx| action(window, cx)
}

fn key_action(action: UiAction) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
            cx.stop_propagation();
            action(window, cx);
        }
    }
}

fn close_on_escape(action: UiAction) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        if event.keystroke.key == "escape"
            && !event.keystroke.modifiers.shift
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.platform
            && !event.is_held
        {
            cx.stop_propagation();
            action(window, cx);
        }
    }
}

/// Render the official brand composition at the oracle's 182:24 (or 156:24)
/// aspect. GPUI text stands in for the embedded SVG letter paths; dimensions
/// and the mark/text/badge structure are exact.
pub fn brand_wordmark(size: f32, include_mark: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    let (width, height) = brand_wordmark_size(size, include_mark);
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .w(px(width))
        .h(px(height))
        .overflow_hidden()
        .font_family(cx.theme().typography.brand_family.clone())
        .text_color(p.alias_label_primary);
    if include_mark {
        row = row.child(FishLogo::new(height * 23.16 / 24.0).color(p.alias_label_primary));
    }
    row.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(size * 5.0 / 24.0))
            .ml(px(size * 3.0 / 24.0))
            .child(
                div()
                    .text_size(px(size * 0.58))
                    .line_height(px(size))
                    .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD)
                    .child("DeepSeek"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(size * 14.0 / 24.0))
                    .px(px(size * 3.0 / 24.0))
                    .rounded(px(size * 2.0 / 24.0))
                    .bg(p.alias_label_primary)
                    .text_color(p.alias_label_primary_foreground)
                    .text_size(px(size * 8.0 / 24.0))
                    .line_height(px(size * 12.0 / 24.0))
                    .child("HARNESS"),
            ),
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeToolbarLabels {
    pub code_label: String,
    pub wrap_label: String,
    pub unwrap_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeToolbarProps {
    pub lang: Option<String>,
    pub title: Option<String>,
    pub status: Option<String>,
    pub labels: CodeToolbarLabels,
    pub copy_label: String,
    pub copied_label: String,
    pub copied: bool,
    pub wrapped: bool,
}

/// Shared language, wrapping, and clipboard controls for code cards.
pub fn code_toolbar(
    props: &CodeToolbarProps,
    on_copy: Option<UiAction>,
    on_wrap: Option<UiAction>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let language = if supports_highlighting(props.lang.as_deref()) {
        props.lang.clone().unwrap_or_default()
    } else {
        props.labels.code_label.clone()
    };
    let mut heading = div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(12.0))
        .min_w_0()
        .child(
            div()
                .flex_none()
                .font_family(cx.theme().typography.code_family.clone())
                .text_color(p.alias_label_tertiary)
                .child(language),
        );
    if let Some(title) = &props.title {
        heading = heading.child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(p.alias_label_tertiary)
                .child(title.clone()),
        );
    }
    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_none();
    if let Some(status) = &props.status {
        actions = actions.child(
            div()
                .mr(px(8.0))
                .whitespace_nowrap()
                .text_color(p.alias_label_tertiary)
                .child(status.clone()),
        );
    }
    if let Some(action) = on_wrap {
        actions = actions.child(toolbar_action(
            "code-wrap",
            if props.wrapped {
                "nowrap-fill"
            } else {
                "wrap-fill"
            },
            if props.wrapped {
                &props.labels.unwrap_label
            } else {
                &props.labels.wrap_label
            },
            action,
            cx,
        ));
    }
    if let Some(action) = on_copy {
        actions = actions.child(toolbar_action(
            "code-copy",
            if props.copied {
                "check-outline"
            } else {
                "copy-outline"
            },
            if props.copied {
                &props.copied_label
            } else {
                &props.copy_label
            },
            action,
            cx,
        ));
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .pl(px(22.0))
        .pr(px(18.0))
        .pt(px(10.0))
        .pb(px(8.0))
        .rounded_t(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .text_size(px(11.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(heading)
        .child(actions)
}

fn toolbar_action(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &str,
    action: UiAction,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let _ = label;
    let key = action.clone();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .text_color(p.alias_label_secondary)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .on_click(click_action(action))
        .on_key_down(key_action(key))
        .child(icon(glyph).size(14.0))
}

/// Physical hover-card list container. The exact portal-crossing replacement and
/// warmth state machine lives in [`HoverCardGroupState`]; this adapter maps the
/// container's native hover lifetime into that machine. Card-side implementations
/// call `shown`/`release` on the same shared state.
pub fn hover_card_group(
    state: Rc<RefCell<HoverCardGroupState>>,
    children: Vec<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let _ = cx;
    div()
        .id("hover-card-group")
        .on_hover(move |hovered, _, _| {
            let mut state = state.borrow_mut();
            if *hovered {
                state.enter(false);
            } else {
                state.leave();
            }
        })
        .children(children)
}

/// Selectable command text. The caller supplies the current overflow measurement;
/// keyboard-accessible scrollport semantics are active only when it overflows.
pub fn command_text(
    id: impl Into<ElementId>,
    text: &str,
    label: &str,
    overflow: CommandTextOverflow,
    cx: &App,
) -> Stateful<Div> {
    let _ = label;
    let mut out = div()
        .id(id)
        .min_w_0()
        .overflow_x_scroll()
        .whitespace_nowrap()
        .text_color(cx.theme().palette.alias_label_primary)
        .child(text.to_owned());
    if overflow.keyboard_accessible() {
        out = out.focusable().tab_index(0).focus_ring_inset(cx);
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFieldLabels {
    pub reset: String,
    pub inherited: String,
    pub invalid: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFieldProps {
    pub label: String,
    pub value: String,
    pub secret: bool,
    pub choices: Vec<String>,
    pub disabled: bool,
    pub overridden: bool,
    pub invalid: bool,
    pub labels: ConfigFieldLabels,
}

/// Controlled configuration-field chrome. The owner supplies the native input or
/// choice control so editing, IME, and schema-specific draft state remain controlled.
pub fn config_field(
    props: &ConfigFieldProps,
    control: AnyElement,
    on_reset: Option<UiAction>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mut head = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(props.label.clone()),
        );
    if props.overridden {
        let reset = div()
            .id("config-field-reset")
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_secondary)
            .child(props.labels.reset.clone());
        head = head.child(if props.disabled {
            reset.opacity(0.5)
        } else if let Some(action) = on_reset {
            let key = action.clone();
            reset
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .hover(move |style| style.text_color(p.alias_label_primary))
                .on_click(click_action(action))
                .on_key_down(key_action(key))
        } else {
            reset
        });
    }
    let mut field = div()
        .id("config-field")
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(12.0))
        .child(head)
        .child(control);
    if props.invalid {
        field = field.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(props.labels.invalid.clone()),
        );
    }
    field
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionIndicatorLabels {
    pub disconnected: String,
    pub connecting: String,
    pub recovered: String,
    pub reconnect_action: String,
    pub restart_action: String,
}

/// Inline connection recovery control. Recovery is passive status; outage and
/// retry are one button whose label already names the retry action.
pub fn connection_indicator(
    state: ConnectionIndicatorState,
    labels: &ConnectionIndicatorLabels,
    leaving: bool,
    on_reconnect: UiAction,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    if state == ConnectionIndicatorState::Recovered {
        return div()
            .id("connection-indicator")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(radius::SM))
            .border(px(1.0))
            .border_color(p.alias_state_success_secondary)
            .bg(p.alias_state_success_tertiary)
            .text_color(p.alias_state_success_primary)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
            .when(leaving, |element| element.opacity(0.0))
            .child(icon("check-outline").size(14.0))
            .child(labels.recovered.clone());
    }
    let connecting = state == ConnectionIndicatorState::Connecting;
    let mut control = div()
        .id("connection-indicator")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(radius::SM))
        .border(px(1.0))
        .border_color(p.alias_state_warn_secondary)
        .bg(p.alias_state_warn_tertiary)
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(cx)
        .text_color(p.alias_state_warn_label)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
        .when(leaving, |element| element.opacity(0.0))
        .focusable()
        .on_click(click_action(on_reconnect.clone()))
        .on_key_down(key_action(on_reconnect));
    if connecting {
        control = control.child(
            div()
                .flex_none()
                .size(px(8.0))
                .rounded_full()
                .bg(p.alias_state_warn_primary),
        );
    } else {
        control = control.child(icon("refresh-outline").size(14.0));
    }
    control.child(if connecting {
        format!("{}…", labels.connecting)
    } else {
        labels.disconnected.clone()
    })
}

/// Original-image modal layer. Escape/focus restoration are owned by the window
/// integration; this adapter preserves backdrop press, close control, geometry,
/// and image presentation.
pub fn image_lightbox(
    src: &str,
    alt: &str,
    dialog_label: &str,
    close_label: &str,
    on_close: UiAction,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let _ = (alt, dialog_label, close_label);
    let close = on_close.clone();
    let key_close = on_close.clone();
    div()
        .id("image-lightbox-root")
        .on_key_down(close_on_escape(key_close))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(40.0))
        .child(
            div()
                .id("image-lightbox-mask")
                .absolute()
                .inset_0()
                .bg(p.alias_bg_mask_1)
                .on_click(click_action(on_close)),
        )
        .child(
            img(dsh_ui_prelude::gpui::SharedString::from(src.to_owned()))
                .max_w(px(1600.0))
                .max_h_full()
                .object_fit(dsh_ui_prelude::gpui::ObjectFit::Contain)
                .rounded(px(radius::LG))
                .shadow(cx.theme().elevation_prominent(p.alias_border_l3)),
        )
        .child(
            div()
                .id("image-lightbox-close")
                .absolute()
                .top(px(20.0))
                .right(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.0))
                .rounded_full()
                .border(px(0.5))
                .border_color(p.alias_border_l2_darkmode_thin)
                .bg(p.specific_input_major)
                .text_color(p.alias_label_primary)
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .on_click(click_action(close.clone()))
                .on_key_down(key_action(close))
                .child(icon("close-outline").size(16.0)),
        )
}

/// Single-line-clipped marquee text. `active` is the state produced by
/// `HoverMarqueeState`; native animation uses the measured range/duration where
/// the integration layer applies it.
pub fn marquee_text(text: &str, active: bool, range_px: f32, cx: &App) -> Div {
    let outer = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(cx.theme().palette.alias_label_primary);
    if active {
        let _ = range_px;
        outer
            .text_ellipsis()
            .child(div().overflow_hidden().child(text.to_owned()))
    } else {
        outer.child(div().child(text.to_owned()))
    }
}

pub fn menu_group(label: &str, children: Vec<AnyElement>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .top_0()
                .px(px(8.0))
                .pt(px(8.0))
                .pb(px(3.0))
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(cx.theme().palette.alias_label_tertiary)
                .child(label.to_owned()),
        )
        .children(children)
}

/// Separator or group-label decoration outside the keyboard walk.
pub fn render_menu_decoration(entry: &super::behavior::MenuEntry, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match entry {
        super::behavior::MenuEntry::Separator { .. } => div()
            .h(px(0.5))
            .my(px(3.0))
            .mx(px(8.0))
            .bg(p.alias_border_l2)
            .into_any_element(),
        super::behavior::MenuEntry::Label { text, .. } => div()
            .px(px(8.0))
            .pt(px(8.0))
            .pb(px(3.0))
            .text_size(px(11.0))
            .line_height(px(15.0))
            .text_color(p.alias_label_tertiary)
            .child(text.clone())
            .into_any_element(),
        super::behavior::MenuEntry::Item { .. } => div().into_any_element(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuSelection {
    #[default]
    Check,
    Fill,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuRowProps {
    pub label: String,
    pub icon: Option<&'static str>,
    pub shortcut: Option<String>,
    pub current: bool,
    pub disabled: bool,
    pub disabled_reason: Option<String>,
    pub danger: bool,
    pub separator_before: bool,
    pub selected: bool,
    pub selection: MenuSelection,
    pub reserve_icon: bool,
    pub decorative_icon: bool,
    pub submenu: bool,
}

/// Focus-stable shared menu row. Explained disabled rows remain focusable but
/// receive no activation handler; unexplained disabled rows are inert.
pub fn menu_row(
    id: impl Into<ElementId>,
    props: &MenuRowProps,
    on_click: Option<UiAction>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut wrap = div().flex().flex_col();
    if props.separator_before {
        wrap = wrap.child(
            div()
                .h(px(0.5))
                .my(px(3.0))
                .mx(px(8.0))
                .bg(p.alias_border_l2),
        );
    }
    let selected_fill = props.selected && props.selection == MenuSelection::Fill;
    let mut row = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(34.0))
        .px(px(8.0))
        .rounded(px(radius::SM))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(if props.danger {
            p.alias_state_error_primary
        } else if selected_fill || props.current {
            p.alias_label_primary
        } else {
            p.alias_label_secondary
        })
        .when(selected_fill, |row| row.bg(p.alias_interactive_bg_hover));
    if props.icon.is_some() || props.reserve_icon {
        row = row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .children(
                    props
                        .icon
                        .map(|glyph| icon(glyph).size(14.0).into_any_element()),
                ),
        );
    }
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(props.label.clone()),
    );
    if let Some(shortcut) = &props.shortcut {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_tertiary)
                .child(shortcut.clone()),
        );
    }
    if props.selected && props.selection == MenuSelection::Check {
        row = row.child(icon("check-outline").size(14.0));
    }
    if props.submenu {
        row = row.child(icon("chevron-right-outline").size(14.0));
    }
    let explained = props.disabled && props.disabled_reason.is_some();
    if props.disabled && !explained {
        row = row.opacity(0.45);
    } else if !props.disabled {
        if let Some(action) = on_click {
            let key = action.clone();
            row = row
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .on_click(click_action(action))
                .on_key_down(key_action(key));
        }
    } else {
        row = row.focusable().tab_index(0).focus_ring(cx);
    }
    wrap.child(row)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuPhase {
    #[default]
    Open,
    Enter,
    Dismiss,
    Replace,
}

pub const MENU_TRANSITION_MS: MenuTransitionMs = MenuTransitionMs {
    enter: 40,
    dismiss: 80,
    replace: 10,
    prepare: 20,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuTransitionMs {
    pub enter: u64,
    pub dismiss: u64,
    pub replace: u64,
    pub prepare: u64,
}

/// Shared translucent menu material. Native GPUI windows composite translucently,
/// so the macOS opaque backing portal from Chromium has no browser counterpart.
pub fn menu_surface(children: Vec<AnyElement>, compact: bool, phase: MenuPhase, cx: &App) -> Div {
    let mut surface = div()
        .flex()
        .flex_col()
        .p(px(4.0))
        .rounded(px(if compact { radius::MD } else { radius::LG }))
        .bg(cx.theme().palette.menu_surface_fill)
        .shadow(
            cx.theme()
                .elevation_soft(cx.theme().palette.alias_border_l3),
        )
        .text_color(cx.theme().palette.alias_label_primary)
        .children(children);
    if matches!(phase, MenuPhase::Dismiss | MenuPhase::Replace) {
        surface = surface.opacity(0.0);
    }
    surface
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModalTone {
    #[default]
    Normal,
    Warning,
}

#[derive(Clone, Debug, Default)]
pub struct ModalProps {
    pub title: String,
    pub tone: ModalTone,
    pub description: Option<String>,
    pub close_label: Option<String>,
    pub headless: bool,
    pub width: Option<f32>,
    pub backdrop_blur: bool,
    pub shortcut_modal: Option<String>,
}

/// Centered modal card over a mask. The caller places it in the window overlay
/// layer; mask activation, warning chrome, title/body/footer structure, and
/// headless mode follow the oracle component.
pub fn modal(
    props: &ModalProps,
    children: Option<AnyElement>,
    footer: Option<AnyElement>,
    on_close: UiAction,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let close = on_close.clone();
    let key_close = on_close.clone();
    let mut dialog = div()
        .flex()
        .flex_col()
        .w(px(props.width.unwrap_or(380.0)))
        .max_w_full()
        .max_h_full()
        .gap(px(20.0))
        .pb(px(24.0))
        .rounded(px(radius::PANEL))
        .bg(p.alias_bg_layer_2)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l3))
        .text_color(p.alias_label_primary);
    if props.headless {
        if let Some(children) = children {
            dialog = dialog.child(children);
        }
    } else {
        let mut title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .text_size(px(16.0))
            .line_height(px(24.0))
            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM);
        if props.tone == ModalTone::Warning {
            title = title.child(
                icon("warning-outline")
                    .size(18.0)
                    .color(p.alias_state_warn_primary),
            );
        }
        title = title.child(props.title.clone());
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .pt(px(22.0))
            .px(px(24.0))
            .pb(px(12.0))
            .child(title);
        if props.close_label.is_some() {
            header = header.child(
                div()
                    .id("modal-close")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.0))
                    .rounded(px(radius::SM))
                    .text_color(p.alias_label_secondary)
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_ring(cx)
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_click(click_action(close.clone()))
                    .on_key_down(key_action(close))
                    .child(icon("close-outline").size(14.0)),
            );
        }
        let mut content = div().flex().flex_col().w_full().child(header);
        if let Some(description) = &props.description
            && !description.is_empty()
        {
            content = content.child(
                div()
                    .px(px(24.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_primary)
                    .child(description.clone()),
            );
        }
        if let Some(children) = children {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .mt(px(if props.tone == ModalTone::Warning {
                        0.0
                    } else {
                        8.0
                    }))
                    .px(px(24.0))
                    .child(children),
            );
        }
        dialog = dialog.child(content);
        if let Some(footer) = footer {
            dialog = dialog.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(24.0))
                    .child(footer),
            );
        }
    }
    div()
        .id("modal-root")
        .on_key_down(close_on_escape(key_close))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .child(
            div()
                .id("modal-mask")
                .absolute()
                .inset_0()
                .bg(p.alias_bg_mask_1)
                .on_click(click_action(on_close)),
        )
        .child(dialog)
}

#[derive(Clone, Debug, Default)]
pub struct RiskConfirmationProps {
    pub title: String,
    pub description: String,
    pub acknowledge_label: String,
    pub cancel_label: String,
    pub close_label: String,
    pub confirm_label: String,
    pub acknowledged: bool,
    pub disabled: bool,
}

/// Acknowledgement-gated warning confirmation composed from the native modal,
/// checkbox, and buttons.
pub fn risk_confirmation(
    props: &RiskConfirmationProps,
    on_acknowledged_change: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    on_cancel: UiAction,
    on_confirm: UiAction,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let acknowledge = div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(6.0))
        .mt(px(16.0))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_secondary)
        .child(checkbox(
            "risk-acknowledge",
            props.acknowledged,
            props.acknowledge_label.clone(),
            (!props.disabled).then_some(move |next: bool, window: &mut Window, cx: &mut App| {
                on_acknowledged_change(next, window, cx);
            }),
            cx,
        ))
        .into_any_element();
    let body = div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(p.alias_label_secondary)
                .child(props.description.clone()),
        )
        .child(acknowledge)
        .into_any_element();
    let footer = div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(8.0))
        .child(button(
            "risk-cancel",
            ButtonKind::Outline,
            ButtonSize::Medium,
            props.cancel_label.clone(),
            Some(click_action(on_cancel.clone())),
            cx,
        ))
        .child(button(
            "risk-confirm",
            ButtonKind::Primary,
            ButtonSize::Medium,
            props.confirm_label.clone(),
            (props.acknowledged && !props.disabled).then(|| click_action(on_confirm)),
            cx,
        ))
        .into_any_element();
    modal(
        &ModalProps {
            title: props.title.clone(),
            tone: ModalTone::Warning,
            close_label: Some(props.close_label.clone()),
            width: Some(440.0),
            backdrop_blur: true,
            ..ModalProps::default()
        },
        Some(body),
        Some(footer),
        on_cancel,
        cx,
    )
}

/// Reference-domain glyph with regular or medium stroke weight.
pub fn reference_icon(
    kind: ReferenceIconKind,
    medium: bool,
    size: f32,
    cx: &App,
) -> dsh_ui_prelude::Icon {
    let _ = cx;
    let glyph = reference_icon_glyph(kind);
    if medium {
        icon(glyph).medium().size(size)
    } else {
        icon(glyph).size(size)
    }
}
/// Regular-weight reference icon.
pub fn reference_icon_regular(
    kind: ReferenceIconKind,
    size: f32,
    cx: &App,
) -> dsh_ui_prelude::Icon {
    reference_icon(kind, false, size, cx)
}

/// Medium-weight reference icon.
pub fn reference_icon_medium(kind: ReferenceIconKind, size: f32, cx: &App) -> dsh_ui_prelude::Icon {
    reference_icon(kind, true, size, cx)
}

pub fn file_type_icon_color(kind: FileTypeKind, cx: &App) -> dsh_ui_prelude::gpui::Rgba {
    let p = cx.theme().palette;
    match file_type_color_role(kind) {
        "deepseek-500" => p.static_deepseek_500,
        "green-500" => p.static_green_500,
        "amber-400" => p.static_amber_400,
        "red-600" => p.static_red_600,
        "amber-500" => p.static_amber_500,
        "deepseek-450" => p.static_deepseek_450,
        "violet-139-118-246" => dsh_ui_prelude::gpui::rgb(0x8b76f6),
        _ => p.static_neutral_bluish_300,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_constants_match_the_stylesheet() {
        assert_eq!(MENU_TRANSITION_MS.enter, 40);
        assert_eq!(MENU_TRANSITION_MS.dismiss, 80);
        assert_eq!(MENU_TRANSITION_MS.replace, 10);
        assert_eq!(MENU_TRANSITION_MS.prepare, 20);
    }
}
