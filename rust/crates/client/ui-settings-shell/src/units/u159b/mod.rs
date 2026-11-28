//! Shell executor settings page (`packages/client/ui-settings-shell`).
//!
//! Edits `timeoutMs` and `maxOutputBytes` over whichever shell executor entry
//! (`bash-sandbox` or `pwsh-sandbox`) the Host serves, registering into the
//! Plugins page's `plugins.item` slot at order 40.

pub mod locales;

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Div, FontWeight, Rgba, Window, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, div, px};

pub const BASH_NS: &str = "bash-sandbox";
pub const PWSH_NS: &str = "pwsh-sandbox";
pub const LOCALE_NAMESPACE: &str = "settings.shell";
pub const SLOT: &str = "plugins.item";
pub const ENTRY_ID: &str = "shell";
pub const ORDER: i32 = 40;
pub const TIMEOUT_INPUT_ID: &str = "plugin-config-shell-timeout";
pub const OUTPUT_INPUT_ID: &str = "plugin-config-shell-output";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellField {
    TimeoutMs,
    MaxOutputBytes,
}

impl ShellField {
    pub const fn key(self) -> &'static str {
        match self {
            Self::TimeoutMs => "timeoutMs",
            Self::MaxOutputBytes => "maxOutputBytes",
        }
    }

    pub const fn input_id(self) -> &'static str {
        match self {
            Self::TimeoutMs => TIMEOUT_INPUT_ID,
            Self::MaxOutputBytes => OUTPUT_INPUT_ID,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FieldSnapshot {
    pub value: Option<f64>,
    pub base: Option<f64>,
    pub user_has_field: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShellSnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub timeout_ms: FieldSnapshot,
    pub max_output_bytes: FieldSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Set(f64),
    Unset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mutation {
    pub path: [&'static str; 1],
    pub op: Operation,
    pub expected_revision: Option<u64>,
}

#[derive(Clone, Debug)]
struct Draft {
    text: String,
    clear: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldState {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
    pub dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCardState {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub timeout_ms: FieldState,
    pub max_output_bytes: FieldState,
}

fn format_number(value: Option<f64>) -> String {
    match value {
        Some(v) if v == 0.0 => "0".into(),
        Some(v) if v.abs() >= 1e21 || v.abs() < 1e-6 => {
            let exp = format!("{v:e}");
            if let Some((base, e)) = exp.split_once('e').filter(|(_, e)| !e.starts_with('-')) {
                format!("{base}e+{e}")
            } else {
                exp
            }
        }
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

fn ecmascript_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn parse_number(text: &str) -> Option<Operation> {
    let trimmed = text.trim_matches(ecmascript_whitespace);
    if trimmed.is_empty() {
        return Some(Operation::Unset);
    }
    let radix = match trimmed.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => Some(16),
        Some(b"0b" | b"0B") => Some(2),
        Some(b"0o" | b"0O") => Some(8),
        _ => None,
    };
    let value = if let Some(radix) = radix {
        let digits = &trimmed[2..];
        if digits.is_empty() {
            return None;
        }
        digits.chars().try_fold(0.0, |acc, d| {
            Some(acc * f64::from(radix) + f64::from(d.to_digit(radix)?))
        })?
    } else {
        trimmed.parse::<f64>().ok()?
    };
    value.is_finite().then_some(Operation::Set(value))
}

#[derive(Default)]
pub struct ShellCardController {
    accepted: ShellSnapshot,
    timeout_draft: Option<Draft>,
    output_draft: Option<Draft>,
    baseline: Option<u64>,
    saving: bool,
    failed: bool,
}

impl ShellCardController {
    pub fn new(accepted: ShellSnapshot) -> Self {
        Self {
            accepted,
            ..Self::default()
        }
    }

    pub fn publish_accepted(&mut self, snapshot: ShellSnapshot) {
        self.accepted = snapshot;
    }

    fn has_any_draft(&self) -> bool {
        self.timeout_draft.is_some() || self.output_draft.is_some()
    }

    fn stage(&mut self, field: ShellField, draft: Draft) {
        if !self.has_any_draft() {
            self.baseline = self.accepted.revision;
        }
        match field {
            ShellField::TimeoutMs => self.timeout_draft = Some(draft),
            ShellField::MaxOutputBytes => self.output_draft = Some(draft),
        }
        self.failed = false;
    }

    pub fn edit(&mut self, field: ShellField, text: String) {
        self.stage(field, Draft { text, clear: false });
    }

    pub fn reset_field(&mut self, field: ShellField) {
        let base = match field {
            ShellField::TimeoutMs => self.accepted.timeout_ms.base,
            ShellField::MaxOutputBytes => self.accepted.max_output_bytes.base,
        };
        self.stage(
            field,
            Draft {
                text: format_number(base),
                clear: true,
            },
        );
    }

    pub fn discard(&mut self) {
        self.timeout_draft = None;
        self.output_draft = None;
        self.baseline = None;
        self.failed = false;
    }

    fn plan_field(snap: FieldSnapshot, draft: Option<&Draft>) -> Option<Option<Operation>> {
        let draft = draft?;
        if draft.clear {
            return snap.user_has_field.then_some(Some(Operation::Unset));
        }
        (draft.text != format_number(snap.value)).then(|| parse_number(&draft.text))
    }

    fn field_state(snap: FieldSnapshot, draft: Option<&Draft>) -> FieldState {
        let plan = Self::plan_field(snap, draft);
        let (text, overridden) = match draft {
            None => (format_number(snap.value), snap.user_has_field),
            Some(d) => (
                d.text.clone(),
                !d.clear && matches!(parse_number(&d.text), Some(Operation::Set(_))),
            ),
        };
        FieldState {
            text,
            overridden,
            invalid: plan == Some(None),
            dirty: plan.is_some(),
        }
    }

    pub fn state(&self) -> ShellCardState {
        let timeout_ms = Self::field_state(self.accepted.timeout_ms, self.timeout_draft.as_ref());
        let max_output_bytes =
            Self::field_state(self.accepted.max_output_bytes, self.output_draft.as_ref());
        ShellCardState {
            available: self.accepted.availability == Availability::Ready,
            writable: self.accepted.writable,
            dirty: timeout_ms.dirty || max_output_bytes.dirty,
            invalid: timeout_ms.invalid || max_output_bytes.invalid,
            saving: self.saving,
            failed: self.failed,
            timeout_ms,
            max_output_bytes,
        }
    }

    pub fn begin_save(&mut self) -> Option<Vec<Mutation>> {
        if self.saving || !self.accepted.writable {
            return None;
        }
        let mut mutations = Vec::new();
        for (field, snap, draft) in [
            (
                ShellField::TimeoutMs,
                self.accepted.timeout_ms,
                self.timeout_draft.as_ref(),
            ),
            (
                ShellField::MaxOutputBytes,
                self.accepted.max_output_bytes,
                self.output_draft.as_ref(),
            ),
        ] {
            match Self::plan_field(snap, draft) {
                Some(Some(op)) => mutations.push(Mutation {
                    path: [field.key()],
                    op,
                    expected_revision: self.baseline,
                }),
                Some(None) => return None,
                None => {}
            }
        }
        if mutations.is_empty() {
            return None;
        }
        self.saving = true;
        self.failed = false;
        Some(mutations)
    }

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

/// Select whichever shell namespace (`pwsh-sandbox` or `bash-sandbox`) is served.
pub fn active_namespace(served: &BTreeSet<&str>) -> Option<&'static str> {
    if served.contains(PWSH_NS) {
        Some(PWSH_NS)
    } else if served.contains(BASH_NS) {
        Some(BASH_NS)
    } else {
        None
    }
}

pub trait Registry {
    type Registration;
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Self::Registration;
    fn bind_scope(&mut self, namespace: &'static str) -> Self::Registration;
    fn while_served_any(
        &mut self,
        namespaces: &'static [&'static str],
        entry: Entry,
    ) -> Self::Registration;
}

pub struct Entry {
    pub slot: &'static str,
    pub id: &'static str,
    pub order: i32,
    pub locale: &'static str,
    pub label: fn(Locale) -> &'static str,
}

pub fn mount<R: Registry>(registry: &mut R) -> [R::Registration; 4] {
    static SERVED: [&str; 2] = [BASH_NS, PWSH_NS];
    [
        registry.register_locale(LOCALE_NAMESPACE, locales::lookup),
        registry.bind_scope(BASH_NS),
        registry.bind_scope(PWSH_NS),
        registry.while_served_any(
            &SERVED,
            Entry {
                slot: SLOT,
                id: ENTRY_ID,
                order: ORDER,
                locale: LOCALE_NAMESPACE,
                label: |locale| copy(locale, "title"),
            },
        ),
    ]
}

fn copy(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key).expect("owned shell settings copy")
}

pub fn render_summary(locale: Locale) -> &'static str {
    copy(locale, "description")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    Edit { field: ShellField, text: String },
    Reset(ShellField),
    Save,
    Discard,
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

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
    pub field: ShellField,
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

fn action_button(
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

fn render_field(
    field: ShellField,
    field_state: &FieldState,
    writable: bool,
    locale: Locale,
    input: &impl Input,
    dispatch: &Dispatch,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let p = cx.theme().palette;
    let (label_key, hint_key, reset_id) = match field {
        ShellField::TimeoutMs => ("timeoutMs", "timeoutMsHint", "shell-timeout-reset"),
        ShellField::MaxOutputBytes => {
            ("maxOutputBytes", "maxOutputBytesHint", "shell-output-reset")
        }
    };
    let label = copy(locale, label_key);
    let hint = copy(locale, hint_key);

    let mut header = div().flex().items_center().gap(px(8.0)).child(
        div()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.alias_label_primary)
            .child(label),
    );

    if field_state.overridden {
        header = header.child(
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(999.0))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "overridden")),
        );
        if writable {
            header = header.child(action_button(
                reset_id,
                div()
                    .ml_auto()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .child(copy(locale, "reset")),
                Gesture::Reset(field),
                dispatch,
                cx,
            ));
        }
    }

    let input_el = input.render(
        InputSpec {
            field,
            id: field.input_id(),
            label,
            description: hint,
            text: &field_state.text,
            writable,
            invalid: field_state.invalid,
            height: 36.0,
            padding_x: 10.0,
            radius: 8.0,
            font_size: 14.0,
            line_height: 20.0,
            border_width: 1.0,
            border: if field_state.invalid {
                p.alias_state_error_primary
            } else {
                p.alias_border_l1
            },
            focused_border: p.alias_brand_primary,
            fill: p.alias_bg_layer_2,
            ink: p.alias_label_primary,
        },
        dispatch,
        window,
        cx,
    );

    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(header)
        .child(input_el)
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(hint),
        );

    if field_state.invalid {
        column = column.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "invalidNumber")),
        );
    }

    column
}

pub fn render_page(
    state: &ShellCardState,
    locale: Locale,
    input: &impl Input,
    dispatch: &Dispatch,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let p = cx.theme().palette;
    let labels = locales::form_labels(locale);

    if !state.available {
        return div()
            .p(px(16.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_tertiary)
            .child(labels.unavailable);
    }

    let mut root = div().flex().flex_col().gap(px(16.0)).w_full();

    if !state.writable {
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_secondary)
                .child(labels.read_only),
        );
    }

    root = root
        .child(render_field(
            ShellField::TimeoutMs,
            &state.timeout_ms,
            state.writable,
            locale,
            input,
            dispatch,
            window,
            cx,
        ))
        .child(render_field(
            ShellField::MaxOutputBytes,
            &state.max_output_bytes,
            state.writable,
            locale,
            input,
            dispatch,
            window,
            cx,
        ));

    if state.failed {
        root = root.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(labels.save_failed),
        );
    }

    if state.writable {
        let can_save = state.dirty && !state.invalid && !state.saving;
        let save_label = if state.saving {
            labels.saving
        } else {
            labels.save
        };
        let save_btn = div()
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .font_weight(FontWeight::MEDIUM)
            .bg(if can_save {
                p.alias_brand_primary
            } else {
                p.alias_interactive_bg_hover
            })
            .text_color(if can_save {
                p.alias_label_on_color
            } else {
                p.alias_label_tertiary
            })
            .child(save_label);

        let save_el: AnyElement = if can_save {
            action_button("shell-settings-save", save_btn, Gesture::Save, dispatch, cx)
                .into_any_element()
        } else {
            save_btn.into_any_element()
        };

        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(save_el),
        );
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        let all = [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ];
        for locale in all {
            for key in locales::KEYS {
                assert!(
                    locales::lookup(locale, key).is_some(),
                    "missing {key} for {locale:?}"
                );
            }
            let labels = locales::form_labels(locale);
            assert!(!labels.save.is_empty());
        }
    }

    #[test]
    fn controller_stages_validates_and_saves_both_fields() {
        let mut ctrl = ShellCardController::new(ShellSnapshot {
            availability: Availability::Ready,
            writable: true,
            revision: Some(7),
            timeout_ms: FieldSnapshot {
                value: Some(30_000.0),
                base: Some(30_000.0),
                user_has_field: false,
            },
            max_output_bytes: FieldSnapshot {
                value: Some(65_536.0),
                base: Some(65_536.0),
                user_has_field: true,
            },
        });

        let initial = ctrl.state();
        assert!(initial.available && initial.writable && !initial.dirty && !initial.invalid);
        assert_eq!(initial.timeout_ms.text, "30000");
        assert!(!initial.timeout_ms.overridden);
        assert!(initial.max_output_bytes.overridden);

        ctrl.edit(ShellField::TimeoutMs, "not-a-num".into());
        assert!(ctrl.state().invalid);
        assert!(ctrl.begin_save().is_none());

        ctrl.edit(ShellField::TimeoutMs, "60000".into());
        ctrl.reset_field(ShellField::MaxOutputBytes);
        let st = ctrl.state();
        assert!(st.dirty && !st.invalid);
        assert!(st.timeout_ms.overridden);
        assert!(!st.max_output_bytes.overridden);

        let mutations = ctrl.begin_save().expect("valid mutations");
        assert_eq!(mutations.len(), 2);
        assert_eq!(mutations[0].path, ["timeoutMs"]);
        assert_eq!(mutations[0].op, Operation::Set(60_000.0));
        assert_eq!(mutations[0].expected_revision, Some(7));
        assert_eq!(mutations[1].path, ["maxOutputBytes"]);
        assert_eq!(mutations[1].op, Operation::Unset);

        ctrl.finish_save(false);
        assert!(ctrl.state().failed && !ctrl.state().saving);
        assert!(ctrl.state().dirty);

        assert!(ctrl.begin_save().is_some());
        ctrl.finish_save(true);
        assert!(!ctrl.state().failed && !ctrl.state().dirty);
    }

    #[test]
    fn selects_pwsh_over_bash_when_served() {
        let mut served = BTreeSet::new();
        assert_eq!(active_namespace(&served), None);
        served.insert(BASH_NS);
        assert_eq!(active_namespace(&served), Some(BASH_NS));
        served.insert(PWSH_NS);
        assert_eq!(active_namespace(&served), Some(PWSH_NS));
    }
}
