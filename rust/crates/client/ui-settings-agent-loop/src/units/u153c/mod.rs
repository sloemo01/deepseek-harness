//! Agent loop settings: the parallel tool-call limit.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Div, FontWeight, Rgba, Window, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, div, px};

pub const NAMESPACE: &str = "agent-loop";
pub const LOCALE_NAMESPACE: &str = "settings.agentLoop";
pub const SLOT: &str = "plugins.item";
pub const ORDER: i32 = 30;
pub const FIELD: &str = "maxParallelToolCalls";
pub const INPUT_ID: &str = "plugin-config-agent-loop-parallel";

/// Whether the Host supplies this namespace and its snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

/// The accepted value and its two layers. Override marking is presence in
/// the raw user layer, not equality or inequality to the composed value.
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub value: Option<f64>,
    pub base: Option<f64>,
    pub user_has_field: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Set(f64),
    Unset,
}

/// A single atomic Host mutation against the revision at the first draft edit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mutation {
    pub path: [&'static str; 1],
    pub op: Operation,
    pub expected_revision: Option<u64>,
}

struct Draft {
    text: String,
    clear: bool,
}

/// One controller per plugin effect; the page discards drafts on unmount.
#[derive(Default)]
pub struct Controller {
    accepted: Snapshot,
    staged: Option<Draft>,
    baseline: Option<u64>,
    saving: bool,
    failed: bool,
}

/// The card's combined accepted and staged view.
pub struct State {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub text: String,
    pub overridden: bool,
}

fn format(value: Option<f64>) -> String {
    match value {
        Some(0.) => "0".into(),
        Some(value) if value.abs() >= 1e21 || value.abs() < 1e-6 => {
            let exponent = format!("{value:e}");
            if let Some((base, exp)) = exponent
                .split_once('e')
                .filter(|(_, exp)| !exp.starts_with('-'))
            {
                format!("{base}e+{exp}")
            } else {
                exponent
            }
        }
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

fn ecmascript_whitespace(ch: char) -> bool {
    matches!(ch, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
        | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

fn parse(text: &str) -> Option<Operation> {
    let text = text.trim_matches(ecmascript_whitespace);
    if text.is_empty() {
        return Some(Operation::Unset);
    }
    let radix = match text.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => Some(16),
        Some(b"0b" | b"0B") => Some(2),
        Some(b"0o" | b"0O") => Some(8),
        _ => None,
    };
    let value = if let Some(radix) = radix {
        let digits = &text[2..];
        if digits.is_empty() {
            return None;
        }
        digits.chars().try_fold(0.0, |total, digit| {
            Some(total * f64::from(radix) + f64::from(digit.to_digit(radix)?))
        })?
    } else {
        text.parse::<f64>().ok()?
    };
    value.is_finite().then_some(Operation::Set(value))
}

impl Controller {
    pub fn new(accepted: Snapshot) -> Self {
        Self {
            accepted,
            ..Self::default()
        }
    }

    /// Replace the accepted snapshot, without changing the revision of an in-flight draft.
    pub fn publish_accepted(&mut self, snapshot: Snapshot) {
        self.accepted = snapshot;
    }

    fn stage(&mut self, draft: Draft) {
        if self.staged.is_none() {
            self.baseline = self.accepted.revision;
        }
        self.staged = Some(draft);
        self.failed = false;
    }

    pub fn edit(&mut self, text: String) {
        self.stage(Draft { text, clear: false });
    }

    pub fn reset(&mut self) {
        self.stage(Draft {
            text: format(self.accepted.base),
            clear: true,
        });
    }

    pub fn discard(&mut self) {
        self.staged = None;
        self.baseline = None;
        self.failed = false;
    }

    fn plan(&self) -> Option<Option<Operation>> {
        let draft = self.staged.as_ref()?;
        if draft.clear {
            return self
                .accepted
                .user_has_field
                .then_some(Some(Operation::Unset));
        }
        (draft.text != format(self.accepted.value)).then(|| parse(&draft.text))
    }

    pub fn state(&self) -> State {
        let plan = self.plan();
        let (text, overridden) = match &self.staged {
            None => (format(self.accepted.value), self.accepted.user_has_field),
            Some(draft) => (
                draft.text.clone(),
                !draft.clear && matches!(parse(&draft.text), Some(Operation::Set(_))),
            ),
        };
        State {
            available: self.accepted.availability == Availability::Ready,
            writable: self.accepted.writable,
            dirty: plan.is_some(),
            invalid: plan == Some(None),
            saving: self.saving,
            failed: self.failed,
            text,
            overridden,
        }
    }

    /// Begin saving only when there is a valid write and the Host is writable.
    pub fn begin_save(&mut self) -> Option<Mutation> {
        let op = self.plan().flatten()?;
        if self.saving || !self.accepted.writable {
            return None;
        }
        self.saving = true;
        self.failed = false;
        Some(Mutation {
            path: [FIELD],
            op,
            expected_revision: self.baseline,
        })
    }

    /// Settle after the Host's acceptance or recovery read, not speculatively.
    pub fn finish_save(&mut self, accepted: bool) {
        if !self.saving {
            return;
        }
        if accepted {
            self.discard();
        }
        self.saving = false;
        self.failed = !accepted;
    }
}

/// Lifetime owner of the locale, form subscription and served-only slot registration.
pub trait Registry {
    type Registration;
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Self::Registration;
    fn bind_scope(&mut self, namespace: &'static str) -> Self::Registration;
    fn while_served(&mut self, namespace: &'static str, entry: Entry) -> Self::Registration;
}

/// Ordered contribution rendered either as a summary or a page by Plugins.
pub struct Entry {
    pub slot: &'static str,
    pub id: &'static str,
    pub order: i32,
    pub locale: &'static str,
    pub label: fn(Locale) -> &'static str,
}

pub fn mount<R: Registry>(registry: &mut R) -> [R::Registration; 3] {
    [
        registry.register_locale(LOCALE_NAMESPACE, locales::lookup),
        registry.bind_scope(NAMESPACE),
        registry.while_served(
            NAMESPACE,
            Entry {
                slot: SLOT,
                id: NAMESPACE,
                order: ORDER,
                locale: LOCALE_NAMESPACE,
                label: |locale| copy(locale, "title"),
            },
        ),
    ]
}

fn copy(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key).expect("owned agent loop copy")
}

pub fn render_summary(locale: Locale) -> &'static str {
    copy(locale, "description")
}

#[derive(Clone)]
pub enum Gesture {
    Edit(String),
    Reset,
    Save,
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

/// The cross-unit single-line input seat. It owns text editing, selection, IME
/// and focus; the field view supplies the accepted/staged value and appearance.
pub trait Input {
    fn render(
        &self,
        spec: InputSpec<'_>,
        dispatch: &Dispatch,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

pub struct InputSpec<'a> {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub text: &'a str,
    pub writable: bool,
    pub invalid: bool,
    pub height: f32,
    pub padding_x: f32,
    pub radius: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub border_width: f32,
    pub border: Rgba,
    pub focused_border: Rgba,
    pub fill: Rgba,
    pub ink: Rgba,
}

fn action(
    id: &'static str,
    body: Div,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch.clone();
    let key_gesture = gesture.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_gesture.clone(), window, cx);
            }
        })
}

/// Render the Plugins detail's native form. The enclosing page owns scroll and title chrome.
pub fn render_page(
    state: &State,
    locale: Locale,
    input: &impl Input,
    dispatch: &Dispatch,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let p = cx.theme().palette;
    let t = |key| copy(locale, key);
    let secondary = |text| {
        div()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.alias_label_tertiary)
            .child(text)
    };
    if !state.available {
        return secondary(t("unavailable")).mb(px(12.));
    }
    let message = if state.invalid {
        t("invalidNumber")
    } else {
        t("maxParallelHint")
    };
    let input = input.render(
        InputSpec {
            id: INPUT_ID,
            label: t("maxParallel"),
            description: message,
            text: &state.text,
            writable: state.writable,
            invalid: state.invalid,
            height: 34.,
            padding_x: 12.,
            radius: 12.,
            font_size: 13.,
            line_height: 19.5,
            border_width: 0.5,
            border: if state.invalid {
                p.alias_state_error_primary
            } else {
                p.alias_border_l4
            },
            focused_border: if state.invalid {
                p.alias_state_error_primary
            } else {
                p.alias_state_business_primary
            },
            fill: p.alias_bg_layer_3,
            ink: if state.writable {
                p.alias_label_primary
            } else {
                p.alias_label_tertiary
            },
        },
        dispatch,
        window,
        cx,
    );
    let mut head = div().flex().items_center().gap(px(8.)).child(
        div()
            .flex_1()
            .min_w_0()
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.))
            .line_height(px(19.5))
            .child(t("maxParallel")),
    );
    if state.overridden {
        let reset = div()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.alias_label_secondary)
            .child(t("reset"));
        head = head.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(6.))
                        .rounded_full()
                        .bg(p.alias_bg_module_platform)
                        .text_size(px(11.))
                        .child(t("overridden")),
                )
                .child(if state.writable {
                    action("agent-loop-reset", reset, Gesture::Reset, dispatch, cx)
                        .hover(move |s| s.text_color(p.alias_label_primary))
                        .into_any_element()
                } else {
                    reset.into_any_element()
                }),
        );
    }
    let save = div()
        .flex()
        .items_center()
        .justify_center()
        .px(px(15.))
        .h(px(32.))
        .rounded(px(12.))
        .text_size(px(13.))
        .line_height(px(19.5))
        .bg(p.alias_label_primary)
        .text_color(p.alias_bg_layer_3)
        .child(t(if state.saving { "saving" } else { "save" }));
    let save = if !state.dirty || state.invalid || state.saving {
        save.opacity(0.4).into_any_element()
    } else {
        action("agent-loop-save", save, Gesture::Save, dispatch, cx).into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .when(!state.writable, |d| {
            d.child(secondary(t("readOnly")).mb(px(12.)))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .py(px(12.))
                .child(head)
                .child(input)
                .child(
                    secondary(message)
                        .when(state.invalid, |d| d.text_color(p.alias_state_error_primary)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .pt(px(16.))
                .when(state.failed, |d| {
                    d.child(
                        secondary(t("saveFailed"))
                            .flex_1()
                            .min_w_0()
                            .text_color(p.alias_state_error_primary),
                    )
                })
                .child(save),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_is_captured_at_edit_and_a_refusal_preserves_the_draft() {
        let settings = Snapshot {
            availability: Availability::Ready,
            writable: true,
            revision: Some(4),
            value: Some(8.),
            base: Some(8.),
            user_has_field: false,
        };
        let mut form = Controller::new(settings);
        form.edit("12".into());
        form.publish_accepted(Snapshot {
            revision: Some(5),
            ..settings
        });
        let write = form.begin_save().unwrap();
        assert_eq!(write.expected_revision, Some(4));
        assert_eq!(write.op, Operation::Set(12.));
        form.finish_save(false);
        assert!(form.state().failed);
        assert_eq!(form.state().text, "12");
        form.discard();
        assert_eq!(form.state().text, "8");
    }

    #[test]
    fn reset_previews_composition_and_clears_the_user_layer_on_save() {
        let mut form = Controller::new(Snapshot {
            writable: true,
            value: Some(3.),
            base: Some(8.),
            user_has_field: true,
            ..Snapshot::default()
        });
        assert!(form.state().overridden);
        form.reset();
        assert_eq!(form.state().text, "8");
        assert!(!form.state().overridden);
        assert_eq!(form.begin_save().unwrap().op, Operation::Unset);
    }
}
