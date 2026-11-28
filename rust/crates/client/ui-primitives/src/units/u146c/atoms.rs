//! Token-styled GPUI atoms replacing the browser primitive elements: Button,
//! Checkbox, Pill, Tag, Input, SearchField, ShortcutKeys, PathLabel,
//! FoldToggle, ImagePreview, UserMessageBubble and JsonBlock. Visual values
//! transcribe each atom's CSS module exactly; behavior arrives via props —
//! the package stays cordis-free.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, CursorStyle, FontWeight, Hsla, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon};

use super::text_input::{TextInput, text_input_mouse_handlers};

/// Visual variant, each backed by its `--dsw-alias-button-*` token family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    Primary,
    #[default]
    Ghost,
    Outline,
    Toolbar,
}

/// `md` 36px control with 12px corners or `sm` 28px control with 8px corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonSize {
    #[default]
    Md,
    Sm,
}

/// Render a token-styled button (`Button.tsx`).
///
/// Outlined buttons use a hairline inset stroke; the transparent border of the
/// browser sheet is layout-neutral in the native port because GPUI borders do
/// not composite the same way, so the outline arm uses the border itself at
/// hairline width.
#[allow(clippy::too_many_arguments)]
pub fn button(
    id: impl Into<gpui::ElementId>,
    label: impl IntoElement,
    variant: ButtonVariant,
    size: ButtonSize,
    icon_node: Option<AnyElement>,
    disabled: bool,
    on_click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let (height, corner, font_size, line_height, padding) = match size {
        ButtonSize::Md => (36.0, radius::MD, 14.0, 22.0, 14.0),
        ButtonSize::Sm => (28.0, radius::SM, 12.0, 18.0, 10.0),
    };
    let (fill, hover_fill, text) = match variant {
        ButtonVariant::Primary => (
            p.alias_button_primary_fill,
            p.alias_button_primary_hover,
            p.alias_label_primary_foreground,
        ),
        ButtonVariant::Ghost | ButtonVariant::Outline => (
            gpui::rgba(0x00000000),
            p.alias_interactive_bg_hover,
            p.alias_label_primary,
        ),
        ButtonVariant::Toolbar => (
            p.alias_button_tool_bar_fill,
            p.alias_button_tool_bar_hover,
            p.alias_label_primary,
        ),
    };
    let mut element = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(height))
        .px(px(padding))
        .rounded(px(corner))
        .text_size(px(font_size))
        .line_height(px(line_height))
        .text_color(text)
        .bg(fill);
    if variant == ButtonVariant::Outline {
        // `box-shadow: inset 0 0 0 var(--dsh-hairline-width, 0.5px) border-l3`.
        element = element.border(px(0.5)).border_color(p.alias_border_l3);
    }
    if disabled {
        element = element.cursor(CursorStyle::Arrow).opacity(0.4);
    } else {
        element = element
            .cursor_pointer()
            .hover(move |style| style.bg(hover_fill));
        if variant == ButtonVariant::Ghost {
            element = element.active(move |style| style.bg(p.alias_interactive_bg_active));
        }
        if let Some(on_click) = on_click {
            element = element.on_click(move |_, window, cx| on_click(window, cx));
        }
    }
    if let Some(icon_node) = icon_node {
        element = element.child(
            div()
                .flex()
                .size(px(16.0))
                .items_center()
                .justify_center()
                .child(icon_node),
        );
    }
    element.child(label)
}

type Div = gpui::Div;

/// Render a labeled checkbox (`Checkbox.tsx`): native keyboard and form
/// semantics become a focusable GPUI control with the same visible structure —
/// a 16px box with the check mark over it, then the caller-owned label.
#[allow(clippy::too_many_arguments)]
pub fn checkbox(
    id: impl Into<gpui::ElementId>,
    checked: bool,
    label: impl IntoElement,
    disabled: bool,
    modal_autofocus: bool,
    on_change: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let _ = modal_autofocus; // modal initial focus is a shell focusManager seat
    let p = cx.theme().palette;
    let mut control = div()
        .flex()
        .flex_none()
        .size(px(16.0))
        .rounded(px(radius::XS))
        .border(px(0.5))
        .border_color(if checked {
            p.alias_button_primary_fill
        } else {
            p.alias_border_l4
        })
        .bg(if checked {
            p.alias_button_primary_fill
        } else {
            p.alias_bg_layer_1
        });
    if checked {
        control = control.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_primary_foreground)
                .child(
                    icon("check-outline")
                        .size(12.0)
                        .color(p.alias_label_primary_foreground),
                ),
        );
    }
    let mut row = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .child(control)
        .child(label);
    if disabled {
        row = row.cursor(CursorStyle::Arrow).opacity(0.5);
    } else {
        row = row
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .on_click(move |_, window, cx| on_change(!checked, window, cx));
    }
    row
}

/// Render a pill chip (`Pill.tsx`). Interactive when `on_click` is supplied
/// (renders as a button); otherwise a static span — TerminalBlock's exit
/// status is the read-only case.
pub fn pill(
    id: impl Into<gpui::ElementId>,
    active: bool,
    interactive: bool,
    disabled: bool,
    label: impl IntoElement,
    on_click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let mut element = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(radius::PILL))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(if active {
            p.alias_label_primary
        } else {
            p.alias_label_secondary
        })
        .bg(if active {
            p.alias_button_ghost_active_fill
        } else {
            p.alias_bg_layer_2
        });
    if active {
        // `box-shadow: inset 0 0 0 1px ghost-active-border`.
        element = element
            .border(px(1.0))
            .border_color(p.alias_button_ghost_active_border);
    }
    if interactive && !disabled {
        let hover = p.alias_interactive_bg_hover;
        element = element.cursor_pointer();
        if !active {
            element = element.hover(move |style| style.bg(hover));
        }
        element = element.focusable().tab_index(0).focus_ring(cx);
        if let Some(on_click) = on_click {
            element = element.on_click(move |_, window, cx| on_click(window, cx));
        }
    } else if interactive {
        element = element.cursor(CursorStyle::Arrow).opacity(0.4);
    }
    element.child(label)
}

/// Palette selector; each tone names one shipped appearance (`Tag.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TagTone {
    /// Hairline outline on tertiary text: the read-only default.
    #[default]
    Outline,
    /// Inverted fill: one tag per group that names the current selection.
    Solid,
    /// Platform-gray fill: a neutral fact with no status meaning.
    Neutral,
    /// Text only, no fill: a fact stated more quietly than `neutral`.
    Quiet,
    /// Tinted green: a healthy or enabled state.
    Success,
    /// Tinted blue: informational classification, not health.
    Info,
    /// Tinted amber: attention needed, not yet a failure.
    Warning,
    /// Tinted red: a failure.
    Danger,
}

/// `color-mix(in srgb, color mix%, transparent)` for the status tone fills.
fn tint(color: impl Into<Hsla>, percent: f32) -> Hsla {
    let color = color.into();
    gpui::hsla(color.h, color.s, color.l, color.a * percent)
}

/// Render a read-only tag (`Tag.tsx`): capsule geometry is fixed, only the
/// palette varies. The warning tint keeps its 12%; the other status tints use 10%.
pub fn tag(tone: TagTone, label: impl IntoElement, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let mut element = div()
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(radius::PILL))
        .py(px(1.0))
        .px(px(8.0))
        .text_size(px(11.0))
        .line_height(px(17.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap();
    element = match tone {
        TagTone::Outline => element
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .text_color(p.alias_label_tertiary),
        TagTone::Solid => element
            .bg(p.alias_label_primary)
            .text_color(p.alias_bg_layer_3),
        TagTone::Neutral => element
            .bg(p.alias_bg_module_platform)
            .text_color(p.alias_label_secondary),
        TagTone::Quiet => element.text_color(p.alias_label_tertiary),
        TagTone::Success => element
            .bg(tint(p.alias_state_success_primary, 0.10))
            .text_color(p.alias_state_success_primary),
        TagTone::Info => element
            .bg(tint(p.alias_state_business_primary, 0.10))
            .text_color(p.alias_state_business_primary),
        TagTone::Warning => element
            .bg(tint(p.alias_state_warn_primary, 0.12))
            .text_color(p.alias_state_warn_primary),
        TagTone::Danger => element
            .bg(tint(p.alias_state_error_primary, 0.10))
            .text_color(p.alias_state_error_primary),
    };
    element.child(label)
}

/// Render the shared head-tail fold control with caller-owned localized copy
/// (`FoldToggle.tsx`). Chrome (font, padding, hover) stays with the render
/// site, exactly as the browser sheet leaves the button unstyled.
pub struct FoldToggleLabels {
    pub collapse_aria: String,
    pub expand_aria: Rc<dyn Fn(u64) -> String>,
    pub collapse: String,
    pub expand: Rc<dyn Fn(u64) -> String>,
}

pub fn fold_toggle(
    id: impl Into<gpui::ElementId>,
    expanded: bool,
    hidden: u64,
    labels: &FoldToggleLabels,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
) -> gpui::Stateful<Div> {
    let text = if expanded {
        labels.collapse.clone()
    } else {
        (labels.expand)(hidden)
    };
    div()
        .id(id)
        .cursor_pointer()
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(text)
}

/// Render one command's keycaps (`ShortcutKeys.tsx`): unboxed keys by default,
/// or tooltip keycaps with plus-separated combinations grouped together.
pub fn shortcut_keys(keys: &[&str], tooltip_variant: bool, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let joined = tooltip_variant && keys.contains(&"+");
    let mut row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if tooltip_variant { 2.0 } else { 3.0 }))
        .text_size(px(if tooltip_variant { 11.0 } else { 12.0 }))
        .line_height(px(if tooltip_variant { 14.0 } else { 16.0 }))
        .whitespace_nowrap()
        .text_color(if tooltip_variant {
            p.alias_label_primary
        } else {
            p.alias_label_tertiary
        });
    if joined {
        row = row
            .h(px(16.0))
            .px(px(4.0))
            .rounded(px(4.0))
            .bg(p.alias_tooltip_key_bg);
    }
    for key in keys {
        let mut cap = div().flex().items_center().justify_center();
        if tooltip_variant && !joined && *key != "+" {
            cap = cap
                .min_w(px(16.0))
                .h(px(16.0))
                .px(px(2.0))
                .rounded(px(4.0))
                .bg(p.alias_tooltip_key_bg);
        }
        row = row.child(cap.child((*key).to_string()));
    }
    row
}

/// The path clipping decision of `PathLabel.tsx`'s layout effect: the fade
/// applies when the inner text is wider than the outer box.
pub fn path_clipped(text_width: f32, box_width: f32) -> bool {
    text_width > box_width
}

/// Split a path into its subdued directory prefix and primary filename, the
/// `pathPartsOf` projection PathLabel renders. Trailing separators split at
/// the final separator; a bare filename has an empty directory.
pub fn path_parts(path: &str) -> (String, String) {
    // Lane-local port of `@deepseek-ai/dsh-util-workspace-path`'s pathPartsOf:
    // the directory keeps its trailing separator; Windows and POSIX separators
    // both split.
    match path.rfind(['/', '\\']) {
        Some(index) => (path[..=index].to_string(), path[index + 1..].to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// Render subdued directories and a primary filename (`PathLabel.tsx`), with
/// the complete path available through the tooltip channel. Fitting text is
/// left-aligned; overflow clips at the left edge — the caller measures with
/// [`path_clipped`] and passes `clipped` so the port can right-align the text,
/// keeping the filename suffix visible.
pub fn path_label(path: &str, clipped: bool, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let (directory, name) = path_parts(path);
    let mut text = div().flex_none();
    if clipped {
        text = text.ml_auto();
    } else {
        text = text.mr_auto();
    }
    if !directory.is_empty() {
        text = text.child(div().text_color(p.alias_label_tertiary).child(directory));
    }
    text = text.child(div().text_color(p.alias_label_primary).child(name));
    div()
        .flex()
        .flex_1()
        .justify_end()
        .min_w(px(0.))
        .overflow_hidden()
        .text_size(px(12.0))
        .whitespace_nowrap()
        .child(text)
}

/// Render user-style message content without row placement or actions
/// (`UserMessageBubble.tsx`): a theme-aware message surface that wraps its content.
pub fn user_message_bubble(content: impl IntoElement, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let typography = cx.theme().typography.clone();
    div()
        .max_w_full()
        .bg(p.specific_bubble)
        .rounded(px(radius::XL))
        .py(px(10.0))
        .px(px(16.0))
        .text_size(px(typography.content_font_size))
        // `calc(22px + var(--dsh-content-font-delta))` with delta = size − 14.
        .line_height(px(22.0 + (typography.content_font_size - 14.0)))
        .text_color(p.alias_label_primary)
        .child(content)
}

/// Render an image without introducing a second activation target
/// (`ImagePreview.tsx`): a contained preview with loading or failure status.
/// The native image loader reports its own state; the frame and overlay carry
/// the exact CSS metrics either way.
pub struct ImagePreviewLabels {
    pub loading: String,
    pub failed: String,
}

/// `ImagePreview`'s loading/ready/failed projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagePreviewState {
    Loading,
    Ready,
    Failed,
}

pub fn image_preview(
    src: &str,
    state: ImagePreviewState,
    labels: &ImagePreviewLabels,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let mut frame = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(180.0))
        .overflow_hidden()
        .rounded(px(radius::SM))
        .bg(p.alias_bg_base);
    if state != ImagePreviewState::Failed {
        let mut image = gpui::img(src.to_string())
            .w_full()
            .h_full()
            .object_fit(gpui::ObjectFit::Contain);
        if state != ImagePreviewState::Ready {
            image = image.opacity(0.0);
        }
        frame = frame.child(image);
    }
    if state != ImagePreviewState::Ready {
        let mut status = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(12.0))
            .text_color(p.alias_label_tertiary)
            .text_size(px(12.0))
            .line_height(px(18.0));
        if state == ImagePreviewState::Loading {
            status = status.child(icon("loading-outline").size(16.0));
        }
        status = status.child(match state {
            ImagePreviewState::Loading => labels.loading.clone(),
            _ => labels.failed.clone(),
        });
        frame = frame.child(status);
    }
    frame
}

/// `MAX_CHARS` of `JsonBlock`.
pub const JSON_BLOCK_MAX_CHARS: usize = 20_000;

/// The body text of an open JsonBlock: pretty-printed JSON (or the value's
/// fallback string), capped with the localized truncation footer
/// (`JsonBlock.tsx`). Returns the exact block body.
pub fn json_block_body(
    payload: &dsh_prelude::serde_json::Value,
    truncated_label: &dyn Fn(usize) -> String,
) -> String {
    let serialized = match dsh_prelude::serde_json::to_string_pretty(payload) {
        Ok(text) => text,
        // stringify only fails on unsupported map keys; String(payload) in the oracle.
        Err(_) => payload.to_string(),
    };
    if serialized.len() > JSON_BLOCK_MAX_CHARS {
        format!(
            "{}\n{}",
            &serialized[..JSON_BLOCK_MAX_CHARS],
            truncated_label(serialized.len())
        )
    } else {
        serialized
    }
}

/// Render a collapsible JSON block (`JsonBlock.tsx`), conversation side.
pub fn json_block(
    id: impl Into<gpui::ElementId>,
    open: bool,
    label: &str,
    body: &str,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let typography = cx.theme().typography.clone();
    let toggle = div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .rounded(px(radius::SM))
        .py(px(2.0))
        .px(px(6.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(format!("{} {label}", if open { "▾" } else { "▸" }));
    let mut root = div().my(px(4.0)).child(toggle);
    if open {
        root = root.child(
            div()
                .id("json-block-body")
                .mt(px(4.0))
                .p(px(8.0))
                .max_h(px(200.0))
                .overflow_y_scroll()
                .bg(p.alias_markdown_code_block)
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .rounded(px(radius::LG))
                .font_family(typography.code_family.clone())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_primary)
                .whitespace_nowrap()
                .child(body.to_string()),
        );
    }
    root
}

/// The wrapper of `Input.tsx`: a 32px single-line control with an optional
/// leading 16px icon. Editing behavior lives in [`TextInput`].
pub fn input(
    input: Entity<TextInput>,
    icon_node: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<Div> {
    use dsh_ui_prelude::gpui::Entity;
    let _ = window;
    let p = cx.theme().palette;
    let mut wrap = div()
        .id("input")
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(32.0))
        .px(px(8.0))
        .border(px(0.5))
        .rounded(px(radius::MD))
        .border_color(p.alias_border_l4)
        .bg(p.alias_bg_layer_1)
        .text_color(p.alias_label_primary)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .cursor(CursorStyle::IBeam)
        .focus(move |style| style.border_color(p.alias_state_business_primary));
    if let Some(icon_node) = icon_node {
        wrap = wrap.child(
            div()
                .flex()
                .size(px(16.0))
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .child(icon_node),
        );
    }
    let entity: Entity<TextInput> = input.clone();
    wrap = text_input_mouse_handlers(wrap, input);
    wrap.child(entity)
}

/// Render a controlled search input (`SearchField.tsx`): bottom-border field
/// with a leading magnifier and an optional clear button.
pub fn search_field(
    input: Entity<TextInput>,
    placeholder: String,
    clear_label: Option<String>,
    on_clear: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &mut App,
) -> gpui::Stateful<Div> {
    use dsh_ui_prelude::gpui::Entity;
    let _ = placeholder;
    let p = cx.theme().palette;
    let entity: Entity<TextInput> = input.clone();
    let mut field = div()
        .id("search-field")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .w_full()
        // height: calc(var(--dsh-search-field-height, 32px) + 3px + 0.5px)
        .h(px(32.0 + 3.0 + 0.5))
        .pb(px(3.0))
        .px(px(8.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .cursor(CursorStyle::IBeam)
        .text_color(p.alias_label_tertiary)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(14.0))
                .text_color(p.alias_menu_icon)
                .child(icon("search-outline").size(14.0)),
        );
    field = text_input_mouse_handlers(field, input);
    field = field.child(entity);
    if let Some(clear_label) = clear_label {
        let _ = clear_label;
        field = field.child(
            div()
                .id("search-field-clear")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .on_click(move |_, window, cx| on_clear(window, cx))
                .child(icon("close-fill").size(16.0)),
        );
    }
    field
}

use dsh_ui_prelude::gpui::Entity;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_parts_split_directory_and_name_at_the_final_separator() {
        assert_eq!(
            path_parts("src/main.rs"),
            ("src/".to_string(), "main.rs".to_string())
        );
        assert_eq!(
            path_parts("main.rs"),
            (String::new(), "main.rs".to_string())
        );
        assert_eq!(
            path_parts("D:\\repo\\x.rs"),
            ("D:\\repo\\".to_string(), "x.rs".to_string())
        );
        assert_eq!(path_parts("/abs/"), ("/abs/".to_string(), String::new()));
    }

    #[test]
    fn json_block_body_pretty_prints_caps_and_appends_the_footer() {
        let payload = dsh_prelude::serde_json::json!({"a": 1});
        assert_eq!(
            json_block_body(&payload, &|_| "x".into()),
            "{\n  \"a\": 1\n}"
        );
        let large = dsh_prelude::serde_json::Value::String("x".repeat(JSON_BLOCK_MAX_CHARS + 100));
        let body = json_block_body(&large, &|total| format!("truncated {total}"));
        assert!(body.ends_with(&format!("truncated {}", JSON_BLOCK_MAX_CHARS + 102)));
        assert!(body.len() > JSON_BLOCK_MAX_CHARS);
    }

    #[test]
    fn path_clipping_follows_inner_versus_outer_width() {
        assert!(path_clipped(200.0, 100.0));
        assert!(!path_clipped(100.0, 100.0));
    }
}
