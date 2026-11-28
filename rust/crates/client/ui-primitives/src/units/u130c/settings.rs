//! Settings-form field shells and their validation/override semantics.

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{AnyElement, App, ClickEvent, Div, ElementId, Stateful, Window, prelude::*},
    icon,
    metrics::radius,
    px,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFieldProps {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
    pub overridden_label: String,
    pub reset_label: String,
    pub invalid_label: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFieldHelp {
    pub label: String,
    pub open: bool,
}

/// `aria-describedby`: message first, then open help, with empty parts removed.
pub fn settings_description(id: &str, has_message: bool, help_open: bool) -> Option<String> {
    let mut parts = Vec::new();
    if has_message {
        parts.push(format!("{id}-message"));
    }
    if help_open {
        parts.push(format!("{id}-help"));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn toggle_help(open: bool) -> bool {
    !open
}

fn named_id(value: String) -> ElementId {
    ElementId::Name(value.into())
}

fn field_label(label: &str, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(13.0))
        .line_height(px(19.5))
        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().palette.alias_label_primary)
        .child(label.to_owned())
}

fn tag(text: &str, quiet: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .px(px(6.0))
        .h(px(20.0))
        .rounded(px(radius::XS))
        .bg(if quiet {
            p.alias_bg_layer_3
        } else {
            p.alias_bg_layer_3
        })
        .text_size(px(11.0))
        .line_height(px(18.0))
        .text_color(if quiet {
            p.alias_label_tertiary
        } else {
            p.alias_label_secondary
        })
        .child(text.to_owned())
}

fn reset_button(
    id: impl Into<ElementId>,
    label: &str,
    disabled: bool,
    action: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = div()
        .id(id)
        .flex_none()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(label.to_owned());
    if disabled {
        return control.opacity(0.5);
    }
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(move |style| style.text_color(p.alias_label_primary))
            .on_click(action),
        None => control,
    }
}

/// Render the labelled shell of a staged value field. The input itself is a
/// native editor supplied by its owner so draft ownership stays outside this
/// presentation primitive, exactly as the controlled React component kept it
/// in the parent form.
pub fn settings_value_field(
    props: &SettingsFieldProps,
    help: Option<(&SettingsFieldHelp, AnyElement)>,
    numeric: bool,
    placeholder: &str,
    control: AnyElement,
    on_reset: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    on_help_toggle: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let _ = numeric;
    let _ = placeholder;
    let has_message = props.invalid || !props.hint.is_empty();
    let mut head = div().flex().flex_row().items_center().gap(px(8.0));
    let mut label_group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .child(field_label(&props.label, cx));
    if let Some((help_state, _)) = &help {
        let expanded = help_state.open;
        let button = div()
            .id(named_id(format!("{}-help-button", props.id)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(radius::SM))
            .text_color(if expanded {
                p.alias_label_secondary
            } else {
                p.alias_label_tertiary
            })
            .when(expanded, |button| button.bg(p.alias_bg_layer_3))
            .child(icon("info-outline").size(12.0));
        label_group = label_group.child(match on_help_toggle {
            Some(action) => button
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .hover(move |style| {
                    style
                        .bg(p.alias_bg_layer_3)
                        .text_color(p.alias_label_secondary)
                })
                .on_click(action),
            None => button,
        });
    }
    head = head.child(label_group);
    if props.overridden {
        head = head.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(tag(&props.overridden_label, false, cx))
                .child(reset_button(
                    named_id(format!("{}-reset", props.id)),
                    &props.reset_label,
                    props.disabled,
                    on_reset,
                    cx,
                )),
        );
    }

    let mut field = div()
        .id(named_id(format!("settings-field-{}", props.id)))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(12.0))
        .border_t(px(0.5))
        .border_color(p.alias_border_l2)
        .child(head)
        .child(control);
    if has_message {
        field = field.child(
            div()
                .id(named_id(format!("{}-message", props.id)))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(if props.invalid {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_tertiary
                })
                .child(if props.invalid {
                    props.invalid_label.clone()
                } else {
                    props.hint.clone()
                }),
        );
    }
    if let Some((help_state, content)) = help
        && help_state.open
    {
        field = field.child(
            div()
                .id(named_id(format!("{}-help", props.id)))
                .pt(px(10.0))
                .text_size(px(12.0))
                .line_height(px(19.2))
                .text_color(p.alias_label_secondary)
                .child(content),
        );
    }
    field
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSecretFieldProps {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub text: String,
    pub disabled: bool,
    pub configured: bool,
    pub state_label: String,
}

/// Render the write-only credential shell. A blank draft is meaningful to the
/// owner (it preserves the stored credential); this primitive only presents
/// configured state and never echoes a saved secret.
pub fn settings_secret_field(
    props: &SettingsSecretFieldProps,
    control: AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    div()
        .id(named_id(format!("settings-secret-field-{}", props.id)))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(12.0))
        .border_t(px(0.5))
        .border_color(p.alias_border_l2)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(field_label(&props.label, cx))
                .child(
                    div()
                        .flex_none()
                        .child(tag(&props.state_label, !props.configured, cx)),
                ),
        )
        .child(control)
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(props.hint.clone()),
        )
}

/// Native input chrome shared by owners that wire a GPUI text editor into the shell.
pub fn settings_input_chrome(disabled: bool, invalid: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .h(px(34.0))
        .px(px(12.0))
        .rounded(px(radius::MD))
        .border(px(0.5))
        .border_color(if invalid {
            p.alias_state_error_primary
        } else {
            p.alias_border_l4
        })
        .bg(p.alias_bg_layer_3)
        .text_size(px(13.0))
        .line_height(px(19.5))
        .text_color(if disabled {
            p.alias_label_tertiary
        } else {
            p.alias_label_primary
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describedby_orders_message_before_help_and_omits_empty_parts() {
        assert_eq!(
            settings_description("x", true, true).as_deref(),
            Some("x-message x-help")
        );
        assert_eq!(
            settings_description("x", true, false).as_deref(),
            Some("x-message")
        );
        assert_eq!(
            settings_description("x", false, true).as_deref(),
            Some("x-help")
        );
        assert_eq!(settings_description("x", false, false), None);
        assert!(toggle_help(false));
        assert!(!toggle_help(true));
    }
}
