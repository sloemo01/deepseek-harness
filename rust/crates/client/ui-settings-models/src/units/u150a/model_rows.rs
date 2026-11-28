use std::collections::HashMap;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{
        self, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
        Pixels, Render, Subscription, Window,
    },
    icon,
    metrics::radius,
    px,
    serde_json::json,
};

use super::{
    FieldChange, FieldInput, InputField, ModelDraft, ModelsCopy, append_effort,
    catalog::{accepts_effort, default_effort, effort_failure},
    change_effort,
    controls::{SelectInput, Selected, check, control, error, label, tooltip},
    copy::{js_trim, json_number},
    effort_choices, format_capacity, initial_efforts, parse_capacity,
};

/// Configuration supplied by the catalog's owning provider editor.
#[derive(Clone, PartialEq)]
pub struct CatalogOptions {
    pub input_field: InputField,
    pub default_context_window: Option<f64>,
    pub default_max_tokens: Option<f64>,
    /// Route-level input types for rows the installed catalog does not disclose.
    pub default_input: Option<Vec<String>>,
    /// Installed-catalog input types keyed by model id.
    pub input_fallbacks: HashMap<String, Vec<String>>,
    /// Disable modality selection while the inherited catalog answer is pending.
    pub input_loading: bool,
    pub reasoning_levels: Vec<String>,
    pub reasoning_levels_only: bool,
    pub disabled: bool,
    /// Optional endpoint-interrogation action rendered after Reset in the header.
    pub fetch: Option<FetchAction>,
}

impl Default for CatalogOptions {
    fn default() -> Self {
        Self {
            input_field: InputField::DeepSeek,
            default_context_window: None,
            default_max_tokens: None,
            default_input: None,
            input_fallbacks: HashMap::new(),
            input_loading: false,
            reasoning_levels: Vec::new(),
            reasoning_levels_only: false,
            disabled: false,
            fetch: None,
        }
    }
}

/// Header state of the endpoint-interrogation action.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchAction {
    pub busy: bool,
    pub disabled: bool,
    pub title: Option<String>,
}

/// Use Changed to write the complete override; Reset unsets the override path.
/// Fetch asks the owning list editor to interrogate the live endpoint.
#[derive(Clone, Copy)]
pub enum CatalogChange {
    Changed,
    Reset,
    Fetch,
}

const FIELDS: [&str; 4] = ["id", "name", "contextWindow", "maxTokens"];
const FIELD_COPY: [&str; 4] = ["modelId", "modelName", "contextWindow", "maxTokens"];

struct EffortControls {
    select: Entity<SelectInput>,
    value: Entity<FieldInput>,
    remove: FocusHandle,
    _subscriptions: [Subscription; 2],
}

struct Row {
    key: usize,
    model: ModelDraft,
    expanded: bool,
    inputs: Vec<Entity<FieldInput>>,
    controls: [FocusHandle; 8],
    efforts: Vec<EffortControls>,
    _subscriptions: Vec<Subscription>,
}

impl Row {
    fn text(&self, index: usize) -> String {
        field_text(&self.model, index)
    }
}

fn field_text(model: &ModelDraft, index: usize) -> String {
    let Some(value) = model.fields.get(FIELDS[index]) else {
        return String::new();
    };
    if index >= 2 {
        value.as_f64().map(format_capacity).unwrap_or_default()
    } else {
        value.as_str().unwrap_or_default().to_owned()
    }
}

#[derive(Clone, Copy)]
struct DraggedModel(gpui::EntityId, usize);

struct ModelGhost(String);

impl Render for ModelGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .px(px(12.))
            .py(px(6.))
            .rounded(px(radius::LG))
            .bg(palette.alias_bg_module_platform)
            .text_color(palette.alias_label_primary)
            .text_size(px(14.))
            .child(self.0.clone())
    }
}

/// Controlled list editor for DeepSeek and custom-provider models. Stable row identities retain
/// draft/focus state across a reordering or candidate adoption.
pub struct ModelRowsEditor {
    rows: Vec<Row>,
    inherited: Vec<ModelDraft>,
    overridden: bool,
    show_layer: bool,
    options: CatalogOptions,
    next_key: usize,
    add: FocusHandle,
    reset: FocusHandle,
    fetch: FocusHandle,
    row_width: Pixels,
    drop: Option<(usize, bool)>,
}

impl EventEmitter<CatalogChange> for ModelRowsEditor {}

impl ModelRowsEditor {
    /// Create an inherited or overridden catalog. Custom cards pass `show_layer: false`.
    pub fn new(
        inherited: Vec<ModelDraft>,
        override_models: Option<Vec<ModelDraft>>,
        show_layer: bool,
        options: CatalogOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let overridden = override_models.is_some();
        let rows = override_models.unwrap_or_else(|| inherited.clone());
        let mut this = Self {
            rows: Vec::new(),
            inherited,
            overridden,
            show_layer,
            options,
            next_key: 0,
            add: cx.focus_handle().tab_stop(true),
            reset: cx.focus_handle().tab_stop(true),
            fetch: cx.focus_handle().tab_stop(true),
            row_width: px(500.),
            drop: None,
        };
        this.replace_rows(rows, window, cx);
        this
    }

    /// Snapshot effective rows without mutating inheritance.
    pub fn models(&self) -> Vec<ModelDraft> {
        self.rows.iter().map(|row| row.model.clone()).collect()
    }

    pub fn overridden(&self) -> bool {
        self.overridden
    }

    /// Focus seat of the Fetch header action. It is the control that opened the picker.
    pub fn fetch_focus(&self) -> FocusHandle {
        self.fetch.clone()
    }

    /// Apply current read-only and protocol constraints without replacing the draft.
    pub fn configure(&mut self, options: CatalogOptions, cx: &mut Context<Self>) {
        if self.options != options {
            self.options = options;
            cx.notify();
        }
    }

    /// Refresh the effective defaults without disturbing a customized catalog.
    pub fn set_inherited(
        &mut self,
        inherited: Vec<ModelDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if inherited != self.inherited {
            self.inherited = inherited;
            if !self.overridden {
                self.replace_rows(self.inherited.clone(), window, cx);
                cx.notify();
            }
        }
    }

    /// Reconcile an authoritative external draft. Call this only for changes
    /// that did not originate in this editor; normal edits are already held here.
    pub fn reconcile(
        &mut self,
        inherited: Vec<ModelDraft>,
        override_models: Option<Vec<ModelDraft>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let overridden = override_models.is_some();
        let rows = override_models.unwrap_or_else(|| inherited.clone());
        if self.inherited == inherited && self.overridden == overridden && self.models() == rows {
            return;
        }
        self.inherited = inherited;
        self.overridden = overridden;
        self.replace_rows(rows, window, cx);
        cx.notify();
    }

    /// Apply a candidate selection; retained rows keep their identity and visible draft.
    pub fn adopt(
        &mut self,
        retain: &[bool],
        append: Vec<ModelDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.options.disabled || retain.len() != self.rows.len() {
            return;
        }
        let mut indices = retain.iter();
        self.rows
            .retain(|_| *indices.next().expect("one retain flag per row"));
        for model in append {
            self.push(model, window, cx);
        }
        self.changed(cx);
    }

    fn replace_rows(
        &mut self,
        models: Vec<ModelDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rows.clear();
        for model in models {
            self.push(model, window, cx);
        }
    }

    fn push(&mut self, model: ModelDraft, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.next_key;
        self.next_key += 1;
        let mut subscriptions = Vec::new();
        let inputs = (0..FIELDS.len())
            .map(|index| {
                let value = field_text(&model, index);
                let input = cx.new(|cx| FieldInput::new(&value, window, cx));
                subscriptions.push(cx.subscribe(&input, move |view, input, event, cx| {
                    let value = input.read(cx).value().to_owned();
                    view.input_event(key, index, *event, value, cx);
                }));
                input
            })
            .collect();
        let controls = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        self.rows.push(Row {
            key,
            model,
            expanded: false,
            inputs,
            controls,
            efforts: Vec::new(),
            _subscriptions: subscriptions,
        });
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.overridden = true;
        cx.emit(CatalogChange::Changed);
        cx.notify();
    }

    fn row_mut(&mut self, key: usize) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.key == key)
    }

    fn input_event(
        &mut self,
        key: usize,
        index: usize,
        event: FieldChange,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if self.options.disabled {
            return;
        }
        let Some(row) = self.row_mut(key) else {
            return;
        };
        match event {
            FieldChange::Focus if index == 1 => {
                row.expanded = true;
                cx.notify();
            }
            FieldChange::Changed => {
                let value = match index {
                    0 => Some(json!(text)),
                    1 => (!text.is_empty()).then(|| json!(text)),
                    _ => parse_capacity(&text).map(json_number),
                };
                row.model.set(FIELDS[index], value);
                self.changed(cx);
            }
            FieldChange::Blur if index == 0 => {
                let value = js_trim(&text);
                if value != text {
                    row.model.set("id", Some(json!(value)));
                    row.inputs[0].update(cx, |input, cx| input.set_value(value, cx));
                    self.changed(cx);
                }
            }
            FieldChange::Blur if index >= 2 => {
                if parse_capacity(&text).is_none_or(|value| !value.is_nan()) {
                    let display = row.text(index);
                    row.inputs[index].update(cx, |input, cx| input.set_value(&display, cx));
                }
            }
            _ => {}
        }
    }

    fn modify(&mut self, key: usize, cx: &mut Context<Self>, apply: impl FnOnce(&mut Row)) {
        if !self.options.disabled
            && let Some(row) = self.row_mut(key)
        {
            apply(row);
            self.changed(cx);
        }
    }

    fn keyboard_move(&mut self, key: usize, delta: isize, cx: &mut Context<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.key == key) else {
            return;
        };
        let Some(next) = index
            .checked_add_signed(delta)
            .filter(|next| *next < self.rows.len())
        else {
            return;
        };
        if !self.options.disabled {
            let row = self.rows.remove(index);
            self.rows.insert(next, row);
            self.changed(cx);
        }
    }

    fn drop_row(&mut self, source: usize, target: usize, after: bool, cx: &mut Context<Self>) {
        self.drop = None;
        let target_index = self.rows.iter().position(|row| row.key == target);
        if !self.options.disabled
            && source != target
            && let Some(from) = self.rows.iter().position(|row| row.key == source)
            && let Some(to) = target_index
        {
            let next = to + usize::from(after) - usize::from(from < to);
            if next != from {
                let row = self.rows.remove(from);
                self.rows.insert(next, row);
                self.changed(cx);
                return;
            }
        }
        cx.notify();
    }

    fn change_effort_value(
        &mut self,
        key: usize,
        index: usize,
        value: String,
        event: FieldChange,
        cx: &mut Context<Self>,
    ) {
        if self.options.disabled || self.options.reasoning_levels_only {
            return;
        }
        let Some(row) = self.row_mut(key) else {
            return;
        };
        let Some(mut entries) = row.model.reasoning() else {
            return;
        };
        let Some((level, wire)) = entries.get_mut(index) else {
            return;
        };
        if level == "off" {
            return;
        }
        if event == FieldChange::Changed {
            let trimmed = js_trim(&value);
            *wire = if trimmed.is_empty() {
                default_effort(level)
            } else {
                json!(trimmed)
            };
        } else if event == FieldChange::Blur {
            let repair = !accepts_effort(level, wire);
            if repair {
                *wire = default_effort(level);
            }
            if let Some(ctrl) = row.efforts.get(index) {
                let display = wire.as_str().unwrap_or_default();
                ctrl.value
                    .update(cx, |input, cx| input.set_value(display, cx));
            }
            if !repair {
                return;
            }
        } else {
            return;
        }
        row.model.set_reasoning(Some(entries));
        self.changed(cx);
    }

    fn prepare_efforts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for row in &mut self.rows {
            let key = row.key;
            let entries = row.model.reasoning().unwrap_or_default();
            row.efforts.truncate(entries.len());
            for index in row.efforts.len()..entries.len() {
                let select = cx.new(|cx| SelectInput::new(window, cx));
                let value = cx.new(|cx| FieldInput::new("", window, cx));
                let selected = cx.subscribe(&select, move |view, _, Selected(to), cx| {
                    let fixed = view.options.reasoning_levels_only;
                    view.modify(key, cx, |row| {
                        if let Some(mut entries) = row.model.reasoning() {
                            change_effort(&mut entries, index, to.clone(), fixed);
                            row.model.set_reasoning(Some(entries));
                        }
                    });
                });
                let typed = cx.subscribe(&value, move |view, input, event, cx| {
                    let text = input.read(cx).value().to_owned();
                    view.change_effort_value(key, index, text, *event, cx);
                });
                row.efforts.push(EffortControls {
                    select,
                    value,
                    remove: cx.focus_handle().tab_stop(true),
                    _subscriptions: [selected, typed],
                });
            }
        }
    }

    fn row_element(
        &self,
        row: &Row,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let key = row.key;
        let owner = cx.entity_id();
        let disabled = self.options.disabled;
        let narrow = self.row_width <= px(440.);
        let element = |index: usize, fallback: String, cx: &mut Context<Self>| {
            row.inputs[index].update(cx, |input, cx| {
                input.configure(fallback, disabled, false, false, cx)
            });
            row.inputs[index].clone()
        };
        let icon_control =
            |index: usize,
             word: &str,
             glyph: &'static str,
             size: f32,
             blocked,
             danger,
             action: fn(&mut Self, usize, &mut Window, &mut Context<Self>)| {
                let weak = cx.weak_entity();
                let color = if danger {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_tertiary
                };
                let control = control(
                    format!("{} {position}", copy.text(word)),
                    &row.controls[index],
                    blocked,
                    cx,
                    move |window, cx| {
                        let _ = weak.update(cx, |view, cx| action(view, key, window, cx));
                    },
                )
                .size(px(28.))
                .flex_none()
                .rounded(px(radius::SM))
                .child(icon(glyph).size(size).color(color));
                if blocked {
                    control
                } else {
                    control.hover(move |style| {
                        style.bg(if danger {
                            p.alias_interactive_bg_hover_danger
                        } else {
                            p.alias_interactive_bg_hover
                        })
                    })
                }
            };
        let mut drag = icon_control(
            0,
            "reorderModel",
            "drag-handle-outline",
            14.,
            disabled,
            false,
            |_, _, _, _| {},
        );
        if !disabled {
            let preview = row.text(0);
            drag = drag
                .cursor(gpui::CursorStyle::OpenHand)
                .on_key_down(cx.listener(move |view, e: &KeyDownEvent, _, cx| {
                    let delta = match e.keystroke.key.as_str() {
                        "up" => -1,
                        "down" => 1,
                        _ => return,
                    };
                    view.keyboard_move(key, delta, cx);
                    cx.stop_propagation();
                }))
                .on_drag(DraggedModel(owner, key), move |_, _, _, cx| {
                    cx.new(|_| ModelGhost(preview.clone()))
                });
            drag = tooltip(drag, copy.text("reorderModelHelp"));
        }
        let toggle = icon_control(
            1,
            "modelAdvanced",
            if row.expanded {
                "chevron-down-outline"
            } else {
                "chevron-right-outline"
            },
            16.,
            false,
            false,
            |view, key, _, cx| {
                if let Some(row) = view.row_mut(key) {
                    row.expanded = !row.expanded;
                    cx.notify();
                }
            },
        );
        let remove = icon_control(
            2,
            "removeModel",
            "trash-outline",
            14.,
            disabled,
            true,
            |view, key, window, cx| {
                if view.options.disabled {
                    return;
                }
                let Some(index) = view.rows.iter().position(|row| row.key == key) else {
                    return;
                };
                view.rows.remove(index);
                if let Some(next) = view.rows.get(index).or_else(|| view.rows.last()) {
                    next.controls[2].focus(window);
                } else {
                    view.add.focus(window);
                }
                view.changed(cx);
            },
        );
        let mut line = div().flex().items_center().gap(px(6.)).child(drag).child(
            div()
                .min_w(px(0.))
                .flex_grow()
                .flex_basis(px(0.))
                .child(element(0, copy.text("modelId"), cx)),
        );
        if !narrow {
            line = line.child(
                div()
                    .min_w(px(0.))
                    .flex_basis(px(0.))
                    .flex_grow()
                    .child(element(1, copy.text("modelName"), cx)),
            );
        }
        line = line.child(toggle).child(remove);
        let mut node = div()
            .id(("model-row", key))
            .relative()
            .flex()
            .flex_col()
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .rounded(px(radius::LG))
            .p(px(6.))
            .child(line);
        if !disabled {
            node = node
                .on_drag_move(cx.listener(
                    move |view, e: &gpui::DragMoveEvent<DraggedModel>, _, cx| {
                        let dragged = *e.drag(cx);
                        if dragged.0 != owner || dragged.1 == key {
                            return;
                        }
                        if e.bounds.contains(&e.event.position) {
                            let target = Some((
                                key,
                                e.event.position.y >= e.bounds.top() + e.bounds.size.height / 2.,
                            ));
                            if view.drop != target {
                                view.drop = target;
                                cx.notify();
                            }
                        } else if view.drop.is_some_and(|(target, _)| target == key) {
                            view.drop = None;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(move |view, drag: &DraggedModel, _, cx| {
                    if drag.0 == owner {
                        view.drop_row(
                            drag.1,
                            key,
                            view.drop
                                .is_some_and(|(target, after)| target == key && after),
                            cx,
                        );
                    }
                }));
        }
        if let Some((_, after)) = self.drop.filter(|(target, _)| *target == key)
            && cx.has_active_drag()
        {
            node = node.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(2.))
                    .when(after, |line| line.bottom(px(-7.)))
                    .when(!after, |line| line.top(px(-7.)))
                    .bg(p.alias_state_business_primary),
            );
        }
        if row.expanded {
            if narrow {
                node = node.child(div().px(px(4.)).pt(px(2.)).child(field_column(
                    copy.text("modelName"),
                    element(1, copy.text("modelName"), cx),
                    cx,
                )));
            }
            let mut capacities = div().flex().gap(px(6.));
            for index in 2..4 {
                let fallback = if index == 2 {
                    self.options.default_context_window
                } else {
                    self.options.default_max_tokens
                };
                let hint = fallback.map(format_capacity).unwrap_or_else(|| {
                    copy.text(if index == 2 {
                        "contextWindowPlaceholder"
                    } else {
                        "maxTokensPlaceholder"
                    })
                });
                capacities = capacities.child(
                    field_column(copy.text(FIELD_COPY[index]), element(index, hint, cx), cx)
                        .flex_1(),
                );
            }
            let field = self.options.input_field;
            let fallback = self
                .options
                .input_fallbacks
                .get(row.text(0).as_str())
                .or(self.options.default_input.as_ref())
                .cloned();
            let selected = field.selected(&row.model, fallback.as_deref());
            let input_loading = self.options.input_loading;
            let mut choices = div()
                .flex()
                .flex_wrap()
                .items_center()
                .min_h(px(32.))
                .gap(px(16.));
            for (index, (modality, key_copy)) in
                [("text", "modelInputText"), ("image", "modelInputImage")]
                    .into_iter()
                    .enumerate()
            {
                let on = selected.iter().any(|value| value == modality);
                let weak = cx.weak_entity();
                let input_fallback = fallback.clone();
                choices = choices.child(check(
                    copy.text(key_copy),
                    &row.controls[3 + index],
                    on,
                    disabled || input_loading || (on && selected.len() == 1),
                    cx,
                    move |_, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            view.modify(key, cx, |row| {
                                field.set(&mut row.model, input_fallback.as_deref(), modality, !on)
                            })
                        });
                    },
                ));
            }
            let mut advanced = div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .pt(px(16.))
                .pb(px(6.))
                .when(!narrow, |body| body.pl(px(34.)).pr(px(68.)))
                .child(capacities)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label(copy.text("modelInputTypes"), cx))
                        .child(choices),
                );
            if !self.options.reasoning_levels.is_empty() {
                advanced = advanced.child(self.reasoning_element(row, window, cx));
            }
            node = node.child(advanced);
        }
        node
    }

    fn reasoning_element(&self, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let key = row.key;
        let levels = &self.options.reasoning_levels;
        let fixed = self.options.reasoning_levels_only;
        let disabled = self.options.disabled;
        let entries = row.model.reasoning();
        let enabled = entries.is_some();
        let weak = cx.weak_entity();
        let toggle = control(
            copy.text("modelReasoning"),
            &row.controls[5],
            disabled,
            cx,
            move |_, cx| {
                let _ = weak.update(cx, |view, cx| {
                    let initial =
                        (!enabled).then(|| initial_efforts(&view.options.reasoning_levels));
                    view.modify(key, cx, |row| row.model.set_reasoning(initial));
                });
            },
        )
        .relative()
        .w(px(32.))
        .h(px(18.))
        .rounded(px(radius::PILL))
        .bg(if enabled {
            p.alias_state_business_primary
        } else {
            p.alias_border_l3
        })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if enabled { 16. } else { 2. }))
                .size(px(14.))
                .rounded(px(radius::PILL))
                .bg(p.alias_switch_thumb),
        );
        let help = tooltip(
            control(
                copy.text("modelReasoningHelp"),
                &row.controls[7],
                false,
                cx,
                |_, _| {},
            )
            .size(px(16.))
            .rounded(px(radius::PILL))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(p.alias_label_tertiary)
            .text_size(px(10.))
            .child("?"),
            copy.text("modelReasoningHelpText"),
        );
        let mut group = div().flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(label(copy.text("modelReasoning"), cx))
                        .child(help),
                )
                .child(toggle),
        );
        let Some(entries) = entries else {
            return group;
        };
        if !entries.is_empty() {
            group = group.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(label(copy.text("modelReasoningLevel"), cx).flex_1())
                    .child(label(copy.text("modelReasoningValue"), cx).flex_1())
                    .child(div().w(px(28.))),
            );
        }
        for (index, ((level, wire), input)) in entries.iter().zip(&row.efforts).enumerate() {
            let choices = effort_choices(&entries, levels, level)
                .into_iter()
                .map(|value| (value.clone(), value))
                .collect();
            input.select.update(cx, |select, cx| {
                select.configure(level.clone(), choices, disabled, cx)
            });
            input.value.update(cx, |field, cx| {
                if !field.focus_handle(cx).is_focused(window) {
                    field.set_value(wire.as_str().unwrap_or_default(), cx);
                }
                field.configure(
                    if level == "off" {
                        copy.text("modelReasoningOffValuePlaceholder")
                    } else {
                        level.clone()
                    },
                    disabled || fixed || level == "off",
                    !accepts_effort(level, wire),
                    true,
                    cx,
                );
            });
            let weak = cx.weak_entity();
            let remove = control(
                format!("{} {level}", copy.text("modelReasoningRemove")),
                &input.remove,
                disabled,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.modify(key, cx, |row| {
                            if let Some(mut entries) = row.model.reasoning()
                                && index < entries.len()
                            {
                                entries.remove(index);
                                row.model.set_reasoning(Some(entries));
                            }
                        })
                    });
                },
            )
            .size(px(28.))
            .rounded(px(radius::SM))
            .child(
                icon("trash-outline")
                    .size(14.)
                    .color(p.alias_label_tertiary),
            );
            let remove = if disabled {
                remove
            } else {
                remove.hover(move |style| style.bg(p.alias_interactive_bg_hover_danger))
            };
            group = group.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w(px(0.)).child(input.select.clone()))
                    .child(div().flex_1().min_w(px(0.)).child(input.value.clone()))
                    .child(remove),
            );
        }
        if let Some(key) = effort_failure(&entries, fixed.then_some(levels)) {
            group = group.child(error(copy.text(key), cx));
        }
        let all_used = levels
            .iter()
            .all(|level| entries.iter().any(|(used, _)| used == level));
        let weak = cx.weak_entity();
        group.child(add_button(
            copy.text("modelReasoningAdd"),
            &row.controls[6],
            disabled || all_used,
            cx,
            move |_, cx| {
                let _ = weak.update(cx, |view, cx| {
                    let levels = view.options.reasoning_levels.clone();
                    view.modify(key, cx, |row| {
                        if let Some(mut entries) = row.model.reasoning() {
                            append_effort(&mut entries, &levels);
                            row.model.set_reasoning(Some(entries));
                        }
                    });
                });
            },
        ))
    }
}

fn field_column(text: String, input: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .gap(px(6.))
        .child(label(text, cx))
        .child(input)
}

fn add_button(
    text: String,
    focus: &FocusHandle,
    disabled: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let mut node = control(text.clone(), focus, disabled, cx, action)
        .mt(px(4.))
        .h(px(32.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(radius::MD))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(p.alias_label_primary)
        .child(icon("plus-outline").size(14.).color(p.alias_label_primary))
        .child(text);
    node.style().align_self = Some(gpui::AlignSelf::Start);
    if disabled {
        node
    } else {
        node.hover(move |style| style.bg(p.alias_interactive_bg_hover))
    }
}

impl Render for ModelRowsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_efforts(window, cx);
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let mut heading = div().flex().flex_col().gap(px(2.)).child(
            label(copy.text("models"), cx)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.alias_label_secondary),
        );
        if self.show_layer {
            heading = heading.child(label(
                copy.text(if self.overridden {
                    "modelsCustomized"
                } else {
                    "modelsInherited"
                }),
                cx,
            ));
        }
        let mut actions = div().flex().items_center().gap(px(12.));
        if self.show_layer && self.overridden {
            let weak = cx.weak_entity();
            actions = actions.child(
                control(
                    copy.text("resetModels"),
                    &self.reset,
                    self.options.disabled,
                    cx,
                    move |window, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            if view.options.disabled {
                                return;
                            }
                            let rows = view.rows.iter().map(|row| row.model.clone()).collect();
                            view.replace_rows(rows, window, cx);
                            view.add.focus(window);
                            cx.emit(CatalogChange::Reset);
                            cx.notify();
                        });
                    },
                )
                .text_size(px(12.))
                .line_height(px(18.))
                .child(copy.text("resetModels")),
            );
        }
        if let Some(fetch) = self.options.fetch.clone() {
            let weak = cx.weak_entity();
            let label_key = if fetch.busy {
                "fetching"
            } else {
                "fetchModels"
            };
            let disabled = self.options.disabled || fetch.disabled;
            let mut action = control(
                copy.text(label_key),
                &self.fetch,
                disabled,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |_, cx| cx.emit(CatalogChange::Fetch));
                },
            )
            .text_size(px(12.))
            .line_height(px(18.))
            .child(copy.text(label_key));
            if let Some(title) = fetch.title {
                action = tooltip(action, title);
            }
            actions = actions.child(action);
        }
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(heading)
            .child(actions);
        let mut catalog = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.))
            .pt(px(16.))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(header);
        if self.rows.is_empty() {
            catalog = catalog.child(
                label(copy.text("modelsEmpty"), cx)
                    .text_center()
                    .border(px(1.))
                    .border_color(p.alias_border_l3)
                    .rounded(px(radius::LG))
                    .p(px(12.)),
            );
        } else {
            for (index, row) in self.rows.iter().enumerate() {
                catalog = catalog.child(self.row_element(row, index + 1, window, cx));
            }
        }
        let weak = cx.weak_entity();
        let width_owner = weak.clone();
        catalog
            .child(add_button(
                copy.text("addModel"),
                &self.add,
                self.options.disabled,
                cx,
                move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.options.disabled {
                            return;
                        }
                        view.push(ModelDraft::blank(), window, cx);
                        view.changed(cx);
                    });
                },
            ))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let owner = width_owner.clone();
                        window.defer(cx, move |_, cx| {
                            let _ = owner.update(cx, |editor, cx| {
                                let next = bounds.size.width - px(13.);
                                if (next <= px(440.)) != (editor.row_width <= px(440.)) {
                                    cx.notify();
                                }
                                editor.row_width = next;
                            });
                        });
                    },
                )
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w_full()
                .h(px(0.)),
            )
    }
}
