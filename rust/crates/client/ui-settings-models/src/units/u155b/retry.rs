use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{self, Context, Entity, EventEmitter, FocusHandle, Render, Subscription, Window},
    icon, px,
    serde_json::{Map, Value, json},
};

use super::{
    FieldChange, FieldInput, ModelsCopy,
    controls::{SelectInput, Selected, button, check, control, error, field, label},
    copy::{js_trim, json_number},
};

/// Ordered, rehydrated schema node projected by the Settings schema service.
/// `source` identifies the corresponding complete serialized node to that service.
#[derive(Clone)]
pub struct RetryNode {
    pub kind: RetryKind,
    pub source: Value,
    pub default: Option<Value>,
}

#[derive(Clone)]
pub enum RetryKind {
    Object(Vec<(String, RetryNode)>),
    Union(Vec<RetryNode>),
    Array(Box<RetryNode>),
    Const(Value),
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    },
    Other,
}

impl RetryNode {
    fn fields(&self) -> impl Iterator<Item = (&str, &RetryNode)> {
        let fields = match &self.kind {
            RetryKind::Object(fields) => fields.as_slice(),
            _ => &[],
        };
        fields
            .iter()
            .filter(|(key, _)| key != "mode")
            .map(|(key, node)| (key.as_str(), node))
    }

    fn at(&self, key: &str) -> Option<&Self> {
        match &self.kind {
            RetryKind::Object(fields) => fields
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, node)| node),
            _ => None,
        }
    }

    fn mode(&self) -> Option<&str> {
        match &self.at("mode")?.kind {
            RetryKind::Const(mode) => mode.as_str(),
            _ => None,
        }
    }

    fn code_choices(&self) -> Vec<String> {
        let RetryKind::Array(item) = &self.kind else {
            return Vec::new();
        };
        let RetryKind::Union(choices) = &item.kind else {
            return Vec::new();
        };
        choices
            .iter()
            .filter_map(|choice| match &choice.kind {
                RetryKind::Const(Value::String(code)) => Some(code.clone()),
                _ => None,
            })
            .collect()
    }
}

/// Full validation delegates to the native Settings schema service; it returns the same
/// display diagnostic the schema would give to the provider editor.
pub trait RetrySchemaValidator {
    fn validate(&self, schema: &RetryNode, draft: &Value) -> Option<String>;
}

fn path_at<'a>(value: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter()
        .try_fold(value, |owner, key| owner.as_object()?.get(key))
}

/// Inheritance comes from composition first, then the field default of the chosen branch.
pub struct RetryPolicyDefaults<'a> {
    inherited: Option<&'a Value>,
    modes: Vec<(&'a str, &'a RetryNode)>,
}

impl<'a> RetryPolicyDefaults<'a> {
    pub fn new(schema: &'a RetryNode, inherited: Option<&'a Value>) -> Self {
        let mut modes = Vec::new();
        if let RetryKind::Union(branches) = &schema.kind {
            for branch in branches {
                if let Some(mode) = branch.mode() {
                    if let Some(prior) = modes.iter_mut().find(|(name, _)| *name == mode) {
                        *prior = (mode, branch);
                    } else {
                        modes.push((mode, branch));
                    }
                }
            }
        }
        Self { inherited, modes }
    }

    pub fn modes(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.modes.iter().map(|(mode, _)| *mode)
    }

    pub fn mode(&self) -> &str {
        self.inherited
            .and_then(|value| value.get("mode"))
            .and_then(Value::as_str)
            .filter(|mode| self.branch(mode).is_some())
            .or_else(|| self.modes().next())
            .unwrap_or_default()
    }

    pub fn branch(&self, mode: &str) -> Option<&'a RetryNode> {
        self.modes
            .iter()
            .find(|(key, _)| *key == mode)
            .map(|(_, node)| *node)
    }

    pub fn value(&self, branch: &'a RetryNode, path: &[String]) -> Option<&'a Value> {
        self.inherited
            .and_then(|value| path_at(value, path))
            .or_else(|| {
                path.iter()
                    .try_fold(branch, |node, key| node.at(key))?
                    .default
                    .as_ref()
            })
    }
}

/// First rejected field or a whole-schema rejection without a path.
#[derive(Debug, PartialEq, Eq)]
pub struct RetryPolicyFailure {
    pub message: String,
    pub path: Option<Vec<String>>,
}

fn number_failure(kind: &RetryKind, value: &Value, copy: ModelsCopy) -> Option<String> {
    let RetryKind::Number { min, max, step } = *kind else {
        return None;
    };
    let Some(value) = value.as_f64().filter(|value| value.is_finite()) else {
        return Some(copy.text("retryValueNumber"));
    };
    if step == Some(1.) && value.fract() != 0. {
        return Some(copy.text("retryValueInteger"));
    }
    if min == Some(f64::from_bits(1)) && value <= 0. {
        return Some(copy.text("retryValuePositive"));
    }
    if let Some(min) = min.filter(|min| value < *min) {
        return Some(
            copy.text("retryValueMin")
                .replacen("{min}", &min.to_string(), 1),
        );
    }
    if let Some(max) = max.filter(|max| value > *max) {
        return Some(
            copy.text("retryValueMax")
                .replacen("{max}", &max.to_string(), 1),
        );
    }
    None
}

/// Check field bounds in schema order, the cross-field delay order, then the complete schema.
pub fn retry_policy_failure(
    validator: &dyn RetrySchemaValidator,
    schema: &RetryNode,
    policy: Option<&Value>,
    defaults: &RetryPolicyDefaults<'_>,
    copy: ModelsCopy,
) -> Option<RetryPolicyFailure> {
    let policy = policy?;
    let whole = || {
        validator
            .validate(schema, policy)
            .map(|message| RetryPolicyFailure {
                message,
                path: None,
            })
    };
    let Some(branch) = policy
        .get("mode")
        .and_then(Value::as_str)
        .and_then(|mode| defaults.branch(mode))
    else {
        return whole();
    };
    let read = |path: &[String]| {
        path_at(policy, path)
            .filter(|value| !value.is_null())
            .or_else(|| defaults.value(branch, path))
    };
    fn check_branch<'a>(
        owner: &RetryNode,
        base: &[String],
        policy: &Value,
        read: &impl Fn(&[String]) -> Option<&'a Value>,
        validator: &dyn RetrySchemaValidator,
        copy: ModelsCopy,
    ) -> Option<RetryPolicyFailure> {
        for (key, field) in owner.fields() {
            let mut path = base.to_vec();
            path.push(key.into());
            let message = match &field.kind {
                RetryKind::Object(_) => {
                    if let Some(failure) = check_branch(field, &path, policy, read, validator, copy)
                    {
                        return Some(failure);
                    }
                    None
                }
                RetryKind::Number { .. } => {
                    read(&path).and_then(|value| number_failure(&field.kind, value, copy))
                }
                RetryKind::Array(_) => path_at(policy, &path).and_then(|stored| {
                    if validator.validate(field, stored).is_some() {
                        Some(copy.text("retryCodesInvalid"))
                    } else if stored.as_array().is_some_and(|values| {
                        values
                            .iter()
                            .enumerate()
                            .any(|(i, value)| values[..i].contains(value))
                    }) {
                        Some(copy.text("retryCodesDuplicate"))
                    } else {
                        None
                    }
                }),
                _ => None,
            };
            if let Some(message) = message {
                return Some(RetryPolicyFailure {
                    message,
                    path: Some(path),
                });
            }
        }
        None
    }
    if let Some(failure) = check_branch(branch, &[], policy, &read, validator, copy) {
        return Some(failure);
    }
    let lower = vec!["backoff".into(), "initialDelayMs".into()];
    let upper = vec!["backoff".into(), "maxDelayMs".into()];
    if let (Some(lo), Some(hi)) = (
        read(&lower).and_then(Value::as_f64),
        read(&upper).and_then(Value::as_f64),
    ) && lo > hi
    {
        return Some(RetryPolicyFailure {
            message: copy.text("retryDelayOrder"),
            path: Some(lower),
        });
    }
    whole()
}

fn with_field(current: &mut Map<String, Value>, path: &[String], value: Option<Value>) {
    let Some((key, rest)) = path.split_first() else {
        return;
    };
    let value = if rest.is_empty() {
        value
    } else {
        let mut child = current
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        with_field(&mut child, rest, value);
        (!child.is_empty()).then_some(Value::Object(child))
    };
    if let Some(value) = value {
        current.insert(key.clone(), value);
    } else {
        current.remove(key);
    }
}

fn decimal(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let count = |i: &mut usize| {
        let start = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let mut digits = count(&mut i);
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        digits += count(&mut i);
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if count(&mut i) == 0 {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    text.parse::<f64>().ok().filter(|number| number.is_finite())
}

fn number_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.as_f64().map(|n| n.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn field_label(copy: ModelsCopy, key: &str) -> String {
    copy.text(match key {
        "normal" => "retryModeNormal",
        "always" => "retryModeAlways",
        "maxRetries" => "retryMaxRetries",
        "retryableCodes" => "retryCodes",
        "backoff" => "retryBackoff",
        "initialDelayMs" => "retryInitialDelay",
        "maxDelayMs" => "retryMaxDelay",
        "jitterRatio" => "retryJitter",
        _ => key,
    })
}

fn code_label(copy: ModelsCopy, code: &str) -> String {
    copy.text(match code {
        "EMPTY_RESPONSE" => "retryCodeEmptyResponse",
        "RATE_LIMIT" => "retryCodeRateLimit",
        "SERVER" => "retryCodeServer",
        "TIMEOUT" => "retryCodeTimeout",
        "TRANSPORT" => "retryCodeTransport",
        "STREAM_CLOSED" => "retryCodeStreamClosed",
        "MALFORMED_RESPONSE" => "retryCodeMalformedResponse",
        "QUOTA" => "retryCodeQuota",
        _ => code,
    })
}

#[derive(Clone, Copy)]
pub struct RetryPolicyChanged;

struct FieldSeat {
    input: Entity<FieldInput>,
    aux: FocusHandle,
    codes: HashMap<String, FocusHandle>,
    _subscription: Subscription,
}

/// Native schema-driven retry editor. It emits a complete user-layer draft, never
/// writes settings directly, and leaves fields unknown to this renderer intact.
pub struct RetryPolicyEditor {
    schema: RetryNode,
    validator: Rc<dyn RetrySchemaValidator>,
    inherited: Option<Value>,
    draft: Option<Value>,
    disabled: bool,
    show_failure: bool,
    select: Entity<SelectInput>,
    fields: HashMap<Vec<String>, FieldSeat>,
    folds: HashMap<Vec<String>, (bool, FocusHandle)>,
    added_codes: HashMap<Vec<String>, Vec<String>>,
    _selection: Subscription,
}

impl EventEmitter<RetryPolicyChanged> for RetryPolicyEditor {}

impl RetryPolicyEditor {
    pub fn new(
        schema: RetryNode,
        validator: Rc<dyn RetrySchemaValidator>,
        inherited: Option<Value>,
        draft: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let select = cx.new(|cx| SelectInput::new(window, cx));
        let selection = cx.subscribe(&select, |view: &mut Self, _, Selected(mode), cx| {
            view.change_mode(mode, cx)
        });
        Self {
            schema,
            validator,
            inherited,
            draft,
            disabled: false,
            show_failure: true,
            select,
            fields: HashMap::new(),
            folds: HashMap::new(),
            added_codes: HashMap::new(),
            _selection: selection,
        }
    }

    /// Read the complete draft, or None to unset the user-layer retry policy.
    pub fn draft(&self) -> Option<&Value> {
        self.draft.as_ref()
    }

    pub fn failure(&self, copy: ModelsCopy) -> Option<RetryPolicyFailure> {
        retry_policy_failure(
            self.validator.as_ref(),
            &self.schema,
            self.draft(),
            &RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref()),
            copy,
        )
    }

    /// Refresh the inherited composition and form flags while preserving live input.
    pub fn configure(
        &mut self,
        inherited: Option<Value>,
        disabled: bool,
        show_failure: bool,
        cx: &mut Context<Self>,
    ) {
        if (&self.inherited, self.disabled, self.show_failure)
            != (&inherited, disabled, show_failure)
        {
            self.inherited = inherited;
            self.disabled = disabled;
            self.show_failure = show_failure;
            cx.notify();
        }
    }

    fn branch(&self) -> Option<&RetryNode> {
        let mode = self.draft.as_ref()?.get("mode")?.as_str()?;
        RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref()).branch(mode)
    }

    fn change_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let branch = RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref()).branch(mode);
        self.draft = branch.map(|branch| {
            let mut kept = Map::new();
            if let Some(current) = self.draft.as_ref().and_then(Value::as_object) {
                for (key, field) in current {
                    if key != "mode" && branch.at(key).is_some() {
                        kept.insert(key.clone(), field.clone());
                    }
                }
            }
            kept.insert("mode".into(), json!(mode));
            Value::Object(kept)
        });
        self.fields.clear();
        cx.emit(RetryPolicyChanged);
        cx.notify();
    }

    fn write(&mut self, path: &[String], value: Option<Value>, cx: &mut Context<Self>) {
        if !self.disabled
            && let Some(current) = self.draft.as_mut().and_then(Value::as_object_mut)
        {
            with_field(current, path, value);
            cx.emit(RetryPolicyChanged);
            cx.notify();
        }
    }

    fn codes(&self, root: &RetryNode, path: &[String]) -> (Vec<String>, Vec<String>) {
        let defaults = RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref());
        let inherited = strings(defaults.value(root, path));
        let stored = self
            .draft
            .as_ref()
            .and_then(|draft| path_at(draft, path))
            .filter(|value| value.is_array());
        let selected = stored.map_or_else(|| inherited.clone(), |value| strings(Some(value)));
        (inherited, selected)
    }

    fn select_codes(
        &mut self,
        path: &[String],
        selected: Vec<String>,
        inherited: &[String],
        cx: &mut Context<Self>,
    ) {
        let same = selected.len() == inherited.len()
            && selected.iter().all(|code| inherited.contains(code));
        self.write(path, (!same).then(|| json!(selected)), cx);
    }

    fn add_code(&mut self, path: &[String], text: &str, cx: &mut Context<Self>) {
        let code = js_trim(text);
        if code.is_empty() || self.disabled {
            return;
        }
        let Some(root) = self.branch() else {
            return;
        };
        let (inherited, mut selected) = self.codes(root, path);
        let added = self.added_codes.entry(path.to_vec()).or_default();
        if !added.iter().any(|item| item == code) {
            added.push(code.into());
        }
        if let Some(field) = self.fields.get(path) {
            field.input.update(cx, |input, cx| input.set_value("", cx));
        }
        if !selected.iter().any(|item| item == code) {
            selected.push(code.into());
            self.select_codes(path, selected, &inherited, cx);
        }
        cx.notify();
    }

    fn render_fields(
        &mut self,
        root: &RetryNode,
        owner: &RetryNode,
        base: &[String],
        failure: Option<&RetryPolicyFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let mut fields = Vec::new();
        for (key, node) in owner.fields() {
            let mut path = base.to_vec();
            path.push(key.to_owned());
            let stored = self
                .draft
                .as_ref()
                .and_then(|value| path_at(value, &path))
                .cloned();
            let invalid = failure.and_then(|f| f.path.as_deref()) == Some(path.as_slice());
            let title = field_label(copy, key);
            match &node.kind {
                RetryKind::Object(_) => {
                    let (open, focus) = self
                        .folds
                        .entry(path.clone())
                        .or_insert_with(|| {
                            (
                                base.is_empty() && stored.as_ref().is_some_and(Value::is_object),
                                cx.focus_handle().tab_stop(true),
                            )
                        })
                        .clone();
                    let weak = cx.weak_entity();
                    let fold_path = path.clone();
                    let mut fold = div().flex().flex_col().child(
                        control(title.clone(), &focus, false, cx, move |_, cx| {
                            let _ = weak.update(cx, |view, cx| {
                                if let Some((open, _)) = view.folds.get_mut(&fold_path) {
                                    *open = !*open;
                                    cx.notify();
                                }
                            });
                        })
                        .justify_start()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(p.alias_label_secondary)
                        .child(
                            icon(if open {
                                "chevron-down-outline"
                            } else {
                                "chevron-right-outline"
                            })
                            .size(12.)
                            .color(p.alias_label_secondary),
                        )
                        .child(title),
                    );
                    if open {
                        let nested = self.render_fields(root, node, &path, failure, window, cx);
                        fold = fold.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_end()
                                .gap_x(px(8.))
                                .gap_y(px(12.))
                                .pt(px(8.))
                                .children(nested),
                        );
                    }
                    fields.push(fold.into_any_element());
                }
                RetryKind::Number { .. } | RetryKind::Array(_) => {
                    let is_number = matches!(&node.kind, RetryKind::Number { .. });
                    let inherited_text = number_text(
                        RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref())
                            .value(root, &path),
                    );
                    let (inherited, selected) = self.codes(root, &path);
                    let mut seen = HashSet::new();
                    let choices: Vec<_> = node
                        .code_choices()
                        .into_iter()
                        .chain(inherited.iter().cloned())
                        .chain(selected.iter().cloned())
                        .chain(self.added_codes.get(&path).into_iter().flatten().cloned())
                        .filter(|code| seen.insert(code.clone()))
                        .collect();
                    let event_path = path.clone();
                    let seat = self.fields.entry(path.clone()).or_insert_with(|| {
                        let input =
                            cx.new(|cx| FieldInput::new(&number_text(stored.as_ref()), window, cx));
                        let subscription = cx.subscribe(&input, move |view, input, event, cx| {
                            let text = input.read(cx).value().to_owned();
                            if is_number && *event == FieldChange::Changed {
                                let value = js_trim(&text);
                                view.write(
                                    &event_path,
                                    (!value.is_empty()).then(|| {
                                        decimal(value).map_or_else(|| json!(value), json_number)
                                    }),
                                    cx,
                                );
                            } else if !is_number && *event == FieldChange::Enter {
                                view.add_code(&event_path, &text, cx);
                            } else if !is_number && *event == FieldChange::Changed {
                                cx.notify();
                            }
                        });
                        FieldSeat {
                            input,
                            aux: cx.focus_handle().tab_stop(true),
                            codes: HashMap::new(),
                            _subscription: subscription,
                        }
                    });
                    seat.input.update(cx, |input, cx| {
                        input.configure(
                            if is_number {
                                inherited_text
                            } else {
                                copy.text("retryCodeCustom")
                            },
                            self.disabled,
                            invalid && is_number,
                            false,
                            cx,
                        )
                    });
                    if is_number {
                        let numbered = field(title, seat.input.clone(), cx)
                            .min_w(px(112.))
                            .flex_grow()
                            .flex_basis(px(112.));
                        fields.push(if base.is_empty() {
                            numbered
                                .w(gpui::relative(0.333))
                                .max_w(gpui::relative(1.))
                                .into_any_element()
                        } else {
                            numbered.into_any_element()
                        });
                        continue;
                    }
                    let mut checks = div().flex().flex_wrap().gap_x(px(16.)).gap_y(px(6.));
                    for code in &choices {
                        let focus = seat
                            .codes
                            .entry(code.clone())
                            .or_insert_with(|| cx.focus_handle().tab_stop(true))
                            .clone();
                        let checked = selected.contains(code);
                        let next: Vec<_> = choices
                            .iter()
                            .filter(|candidate| {
                                if *candidate == code {
                                    !checked
                                } else {
                                    selected.contains(candidate)
                                }
                            })
                            .cloned()
                            .collect();
                        let action_path = path.clone();
                        let inherited = inherited.clone();
                        let weak = cx.weak_entity();
                        checks = checks.child(
                            check(
                                code_label(copy, code),
                                &focus,
                                checked,
                                self.disabled || (checked && selected.len() == 1),
                                cx,
                                move |_, cx| {
                                    let _ = weak.update(cx, |view, cx| {
                                        view.select_codes(
                                            &action_path,
                                            next.clone(),
                                            &inherited,
                                            cx,
                                        )
                                    });
                                },
                            )
                            .min_w(px(150.))
                            .flex_grow(),
                        );
                    }
                    let weak = cx.weak_entity();
                    let input = seat.input.clone();
                    let empty = js_trim(input.read(cx).value()).is_empty();
                    let action_path = path.clone();
                    let add = button(
                        copy.text("retryCodeAdd"),
                        &seat.aux,
                        self.disabled || empty,
                        false,
                        cx,
                        move |_, cx| {
                            let text = input.read(cx).value().to_owned();
                            let _ =
                                weak.update(cx, |view, cx| view.add_code(&action_path, &text, cx));
                        },
                    );
                    fields.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(label(title, cx))
                            .child(checks)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .mt(px(2.))
                                    .child(div().flex_1().child(seat.input.clone()))
                                    .child(add),
                            )
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }
        fields
    }
}

impl Render for RetryPolicyEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = ModelsCopy::current(cx);
        let defaults = RetryPolicyDefaults::new(&self.schema, self.inherited.as_ref());
        let mode = self
            .draft
            .as_ref()
            .and_then(|policy| policy.get("mode"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let branch = defaults.branch(mode).cloned();
        let selected = if branch.is_some() {
            mode.to_owned()
        } else {
            String::new()
        };
        let mut choices = vec![(
            String::new(),
            copy.text("retryModeDefault").replacen(
                "{mode}",
                &field_label(copy, defaults.mode()),
                1,
            ),
        )];
        choices.extend(
            defaults
                .modes()
                .map(|mode| (mode.to_owned(), field_label(copy, mode))),
        );
        self.select.update(cx, |select, cx| {
            select.configure(selected, choices, self.disabled, cx)
        });
        let failure = self.failure(copy);
        let mut group = field(copy.text("retryPolicy"), self.select.clone(), cx);
        if branch.is_some() && mode == "always" {
            group = group.child(label(copy.text("retryAlwaysHint"), cx));
        }
        if let Some(branch) = branch {
            let fields = self.render_fields(&branch, &branch, &[], failure.as_ref(), window, cx);
            group = group.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .mt(px(4.))
                    .children(fields),
            );
        }
        if self.show_failure
            && let Some(failure) = failure
        {
            group = group.child(error(failure.message, cx));
        }
        group
    }
}
