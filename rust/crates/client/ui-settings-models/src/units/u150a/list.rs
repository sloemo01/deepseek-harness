//! Controlled pi-ai model list with provider interrogation and candidate picking.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    rc::Rc,
};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{
        self, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
        MouseButton, Render, Subscription, Window,
    },
    icon,
    metrics::radius,
    px,
    serde_json::json,
};

use super::{
    CatalogChange, CatalogOptions, FetchAction, InputField, ModelDraft, ModelRowsEditor,
    ModelsCopy,
    controls::{button, check, control, error, label, tooltip},
    copy::js_trim,
};
use crate::units::u155c::{DiscoveredModel, ModelDiscoveryRequest};

/// A platform-local asynchronous reply; adapters may bridge their RPC reactor into it.
pub type ModelListReply<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

/// Endpoint interrogation result as the list renders it.
#[derive(Clone, Debug, PartialEq)]
pub enum DiscoveryOutcome {
    Found(Vec<DiscoveredModel>),
    Refused(String),
    /// A transport or adapter failure that produced no usable Host diagnostic.
    Failed(String),
}

/// Host operations needed by this component. Implementations must treat
/// `api_key` as transient request data and never persist or log it.
pub trait ModelListHost {
    fn discover_models(
        &self,
        settings_ns: &str,
        request: ModelDiscoveryRequest,
    ) -> ModelListReply<DiscoveryOutcome>;
    /// Native TextSearchIndex port over candidate id and name. Empty-query
    /// handling remains in the component; this method receives nonempty text.
    fn search_candidates(&self, candidates: &[DiscoveredModel], query: &str) -> Vec<usize>;
}

/// What an interrogation needs, taken from the live form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbeTarget {
    pub settings_ns: String,
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub api: Option<String>,
    /// Unsaved form text. It is write-only request data, never a stored credential preview.
    pub api_key: Option<String>,
}

impl ProbeTarget {
    fn askable(&self) -> bool {
        self.provider.is_some() || self.base_url.as_deref().is_some_and(|url| !url.is_empty())
    }

    fn request(&self) -> ModelDiscoveryRequest {
        ModelDiscoveryRequest {
            provider: self.provider.clone(),
            base_url: self
                .base_url
                .as_deref()
                .filter(|url| !url.is_empty())
                .map(str::to_owned),
            api: self.api.clone(),
            api_key: self.api_key.clone(),
        }
    }
}

/// Live configuration supplied by the owning provider card.
#[derive(Clone, Default, PartialEq)]
pub struct ModelListOptions {
    /// Installed provider whose catalog supplies input defaults without endpoint I/O.
    pub catalog_provider: Option<String>,
    pub reasoning_levels: Vec<String>,
    pub reasoning_levels_only: bool,
    pub default_input: Option<Vec<String>>,
    pub probe: ProbeTarget,
    /// Copy key naming why interrogation is unavailable.
    pub probe_blocked: Option<&'static str>,
    /// Disable every control (read-only deployment or a pending write).
    pub disabled: bool,
}

/// Controlled-model notifications consumed by the provider-card owner.
pub enum ModelListEvent {
    Changed(Vec<ModelDraft>),
    Reset,
    Busy(bool),
}

struct Picker {
    candidates: Vec<DiscoveredModel>,
    flipped: HashSet<String>,
    focuses: Vec<FocusHandle>,
    previous_focus: Option<FocusHandle>,
}

impl Picker {
    fn picked(&self, id: &str, configured: &HashSet<&str>) -> bool {
        (configured.is_empty() || configured.contains(id)) != self.flipped.contains(id)
    }

    /// Compute retained rows and adopted candidates exactly as the oracle modal:
    /// configured rows absent from the listing stay, tuned rows win over the
    /// provider's disclosed capacities, and duplicate candidate ids appear once.
    fn plan(&self, rows: &[ModelDraft]) -> (Vec<bool>, Vec<ModelDraft>) {
        let configured: HashSet<_> = rows
            .iter()
            .map(model_id)
            .filter(|id| !id.is_empty())
            .collect();
        let listed: HashSet<_> = self
            .candidates
            .iter()
            .map(|candidate| candidate.id.as_str())
            .collect();
        let keep: Vec<_> = rows
            .iter()
            .map(|model| {
                let id = model_id(model);
                !listed.contains(id) || self.picked(id, &configured)
            })
            .collect();
        let kept: HashSet<_> = rows
            .iter()
            .zip(&keep)
            .filter(|(_, keep)| **keep)
            .map(|(model, _)| model_id(model))
            .collect();
        let append = self
            .candidates
            .iter()
            .filter(|candidate| {
                self.picked(&candidate.id, &configured) && !kept.contains(candidate.id.as_str())
            })
            .map(adopt_candidate)
            .collect();
        (keep, append)
    }
}

/// Compact ghost button used by the candidate toolbar (`size="sm"` in the oracle).
fn small_ghost_button(
    text: String,
    focus: &FocusHandle,
    disabled: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let node = control(text.clone(), focus, disabled, cx, action)
        .h(px(28.))
        .px(px(10.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(p.alias_label_primary)
        .child(text);
    if disabled {
        node
    } else {
        node.hover(move |style| style.bg(p.alias_interactive_bg_hover))
    }
}

fn model_id(model: &ModelDraft) -> &str {
    model
        .fields
        .get("id")
        .and_then(|id| id.as_str())
        .unwrap_or("")
}

fn adopt_candidate(candidate: &DiscoveredModel) -> ModelDraft {
    let mut model = ModelDraft::default();
    model.set("id", Some(json!(candidate.id)));
    model.set("name", candidate.name.as_ref().map(|name| json!(name)));
    model.set(
        "contextWindow",
        candidate.context_window.map(|value| json!(value)),
    );
    model.set("maxTokens", candidate.max_tokens.map(|value| json!(value)));
    model.set(
        "input",
        candidate
            .input_modalities
            .as_ref()
            .map(|items| json!(items)),
    );
    model
}

fn dedupe_candidates(models: Vec<DiscoveredModel>) -> Vec<DiscoveredModel> {
    let mut result: Vec<DiscoveredModel> = Vec::new();
    for candidate in models {
        if let Some(prior) = result.iter_mut().find(|prior| prior.id == candidate.id) {
            *prior = candidate;
        } else {
            result.push(candidate);
        }
    }
    result
}

/// Generic model-list editor used by pi-ai provider profiles. The owner keeps
/// the authoritative settings draft; this entity keeps row identity, unfinished
/// text, picker selection, focus, and asynchronous interrogation state.
pub struct ModelListEditor {
    host: Rc<dyn ModelListHost>,
    options: ModelListOptions,
    rows: Entity<ModelRowsEditor>,
    query: Entity<super::FieldInput>,
    busy: bool,
    failure: Option<String>,
    inherited_catalog: Option<(String, Vec<DiscoveredModel>)>,
    catalog_generation: u64,
    picker: Option<Picker>,
    window_handle: gpui::AnyWindowHandle,
    focuses: [FocusHandle; 4],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ModelListEvent> for ModelListEditor {}

impl ModelListEditor {
    /// Create a controlled editor. `inherited` is the effective base/schema
    /// catalog; `override_models` is `Some` only when the user layer owns the
    /// array. `show_layer` corresponds to the oracle's optional `overridden`.
    pub fn new(
        inherited: Vec<ModelDraft>,
        override_models: Option<Vec<ModelDraft>>,
        show_layer: bool,
        options: ModelListOptions,
        host: Rc<dyn ModelListHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = cx.new(|cx| {
            ModelRowsEditor::new(
                inherited,
                override_models,
                show_layer,
                CatalogOptions {
                    input_field: InputField::PiAi,
                    default_context_window: Some(1_000_000.),
                    default_max_tokens: Some(128_000.),
                    fetch: Some(FetchAction {
                        busy: false,
                        disabled: true,
                        title: None,
                    }),
                    ..CatalogOptions::default()
                },
                window,
                cx,
            )
        });
        let query = cx.new(|cx| super::FieldInput::new("", window, cx));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&rows, |view, rows, event, cx| {
            match event {
                CatalogChange::Changed => {
                    let models = rows.read(cx).models();
                    cx.emit(ModelListEvent::Changed(models));
                }
                CatalogChange::Reset => cx.emit(ModelListEvent::Reset),
                CatalogChange::Fetch => view.fetch(cx),
            }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(&query, |_, _, event, cx| {
            if *event == super::FieldChange::Changed {
                cx.notify();
            }
        }));
        let mut this = Self {
            host,
            options,
            rows,
            query,
            busy: false,
            failure: None,
            inherited_catalog: None,
            catalog_generation: 0,
            picker: None,
            window_handle: window.window_handle(),
            focuses: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: subscriptions,
        };
        this.refresh_inherited_catalog(cx);
        this
    }

    /// Update live form/schema facts. Endpoint identity changes retire any
    /// stale inherited-catalog answer through a generation guard.
    pub fn configure(&mut self, options: ModelListOptions, cx: &mut Context<Self>) {
        let inherited_key = (
            self.options.catalog_provider.clone(),
            self.options.probe.settings_ns.clone(),
        );
        let next_key = (
            options.catalog_provider.clone(),
            options.probe.settings_ns.clone(),
        );
        if self.options == options {
            return;
        }
        self.options = options;
        if inherited_key != next_key {
            self.refresh_inherited_catalog(cx);
        }
        cx.notify();
    }

    /// Reconcile an external authoritative draft. Do not call this in direct
    /// response to `Changed`; the editor already holds that draft and its row state.
    pub fn reconcile(
        &mut self,
        inherited: Vec<ModelDraft>,
        override_models: Option<Vec<ModelDraft>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rows.update(cx, |rows, cx| {
            rows.reconcile(inherited, override_models, window, cx)
        });
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    fn catalog(&self) -> Option<&[DiscoveredModel]> {
        let provider = self.options.catalog_provider.as_deref()?;
        self.inherited_catalog
            .as_ref()
            .filter(|(owner, _)| owner == provider)
            .map(|(_, models)| models.as_slice())
    }

    fn input_fallbacks(&self) -> HashMap<String, Vec<String>> {
        self.catalog()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                model
                    .input_modalities
                    .clone()
                    .map(|input| (model.id.clone(), input))
            })
            .collect()
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.emit(ModelListEvent::Busy(busy));
        }
        cx.notify();
    }

    fn refresh_inherited_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = self.options.catalog_provider.clone() else {
            return;
        };
        self.catalog_generation += 1;
        let generation = self.catalog_generation;
        let host = self.host.clone();
        let settings_ns = self.options.probe.settings_ns.clone();
        let request = ModelDiscoveryRequest {
            provider: Some(provider.clone()),
            ..ModelDiscoveryRequest::default()
        };
        cx.spawn(async move |view, cx| {
            let answer = host.discover_models(&settings_ns, request).await;
            let _ = view.update(cx, |view, cx| {
                if generation != view.catalog_generation {
                    return;
                }
                match answer {
                    DiscoveryOutcome::Found(models) => {
                        view.inherited_catalog = Some((provider, models));
                        view.failure = None;
                    }
                    DiscoveryOutcome::Refused(message) | DiscoveryOutcome::Failed(message) => {
                        view.inherited_catalog = Some((provider, Vec::new()));
                        view.failure = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.options.disabled
            || self.busy
            || self.options.probe_blocked.is_some()
            || !self.options.probe.askable()
        {
            return;
        }
        let host = self.host.clone();
        let settings_ns = self.options.probe.settings_ns.clone();
        let request = self.options.probe.request();
        let handle = self.window_handle;
        let previous_focus = Some(self.rows.read(cx).fetch_focus());
        self.failure = None;
        self.set_busy(true, cx);
        cx.spawn(async move |view, cx| {
            let answer = host.discover_models(&settings_ns, request).await;
            let opened = view
                .update(cx, |view, cx| {
                    view.set_busy(false, cx);
                    match answer {
                        DiscoveryOutcome::Refused(message) | DiscoveryOutcome::Failed(message) => {
                            view.failure = Some(message);
                            false
                        }
                        DiscoveryOutcome::Found(found) if found.is_empty() => {
                            view.failure = Some(ModelsCopy::current(cx).text("fetchEmpty"));
                            false
                        }
                        DiscoveryOutcome::Found(found) => {
                            if let Some(provider) = view.options.catalog_provider.clone() {
                                view.inherited_catalog = Some((provider, found.clone()));
                            }
                            let candidates = dedupe_candidates(found);
                            let focuses = (0..candidates.len())
                                .map(|_| cx.focus_handle().tab_stop(true))
                                .collect();
                            view.query.update(cx, |query, cx| query.set_value("", cx));
                            view.picker = Some(Picker {
                                candidates,
                                flipped: HashSet::new(),
                                focuses,
                                previous_focus,
                            });
                            true
                        }
                    }
                })
                .unwrap_or(false);
            if opened {
                let _ = cx.update_window(handle, |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.query.read(cx).focus_handle(cx).focus(window);
                    });
                });
            }
        })
        .detach();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.take()
            && let Some(focus) = picker.previous_focus
        {
            focus.focus(window);
        }
        cx.notify();
    }

    fn picker_body(&self, picker: &Picker, rows: &[ModelDraft], cx: &mut Context<Self>) -> Div {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let query = self.query.read(cx).value();
        let visible: Vec<usize> = if js_trim(query).is_empty() {
            (0..picker.candidates.len()).collect()
        } else {
            self.host.search_candidates(&picker.candidates, query)
        };
        let configured: HashSet<_> = rows
            .iter()
            .map(model_id)
            .filter(|id| !id.is_empty())
            .collect();
        let all_visible_picked = !visible.is_empty()
            && visible
                .iter()
                .all(|index| picker.picked(&picker.candidates[*index].id, &configured));
        let visible_ids: Vec<String> = visible
            .iter()
            .map(|index| picker.candidates[*index].id.clone())
            .collect();
        let weak = cx.weak_entity();
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mb(px(6.))
            .child(div().flex_1().min_w(px(0.)).child(self.query.clone()))
            .child(small_ghost_button(
                copy.text(if all_visible_picked {
                    "fetchDeselectAll"
                } else {
                    "fetchSelectAll"
                }),
                &self.focuses[0],
                visible.is_empty(),
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if let Some(picker) = &mut view.picker {
                            let target = !all_visible_picked;
                            let current_rows = view.rows.read(cx).models();
                            let configured: HashSet<_> = current_rows
                                .iter()
                                .map(model_id)
                                .filter(|id| !id.is_empty())
                                .collect();
                            for id in &visible_ids {
                                let by_default =
                                    configured.is_empty() || configured.contains(id.as_str());
                                if by_default == target {
                                    picker.flipped.remove(id);
                                } else {
                                    picker.flipped.insert(id.clone());
                                }
                            }
                            cx.notify();
                        }
                    });
                },
            ));
        let mut list = div()
            .id("models-discovery-list")
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.));
        if visible.is_empty() {
            list = list.child(
                label(copy.text("fetchNoMatches"), cx)
                    .my(px(24.))
                    .text_center()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(p.alias_label_secondary),
            );
        }
        for index in visible {
            let candidate = &picker.candidates[index];
            let id = candidate.id.clone();
            let hint = candidate.name.clone().unwrap_or_else(|| id.clone());
            let picked = picker.picked(&id, &configured);
            let weak = cx.weak_entity();
            list = list.child(tooltip(
                check(
                    id.clone(),
                    &picker.focuses[index],
                    picked,
                    false,
                    cx,
                    move |_, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            if let Some(picker) = &mut view.picker
                                && !picker.flipped.remove(&id)
                            {
                                picker.flipped.insert(id.clone());
                            }
                            cx.notify();
                        });
                    },
                )
                .px(px(8.))
                .py(px(6.))
                .truncate()
                .rounded(px(radius::MD))
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .font_family(dsh_ui_prelude::theme::CODE_FAMILY_STACK[0]),
                hint,
            ));
        }
        let (keep, append) = picker.plan(rows);
        let empties_list = !rows.is_empty() && !keep.iter().any(|keep| *keep) && append.is_empty();
        let weak = cx.weak_entity();
        let cancel = button(
            copy.text("cancel"),
            &self.focuses[1],
            false,
            false,
            cx,
            move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.close_picker(window, cx));
            },
        );
        let weak = cx.weak_entity();
        let adopt = button(
            copy.text("fetchAdopt"),
            &self.focuses[2],
            empties_list,
            false,
            cx,
            move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.rows.update(cx, |editor, cx| {
                        editor.adopt(&keep, append.clone(), window, cx)
                    });
                    view.close_picker(window, cx);
                });
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label(copy.text("fetchDescription"), cx))
            .child(toolbar)
            .child(list)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(cancel)
                    .child(adopt),
            )
    }
}

/// Blocking modal chrome matching the Models dialogs. The shell keeps the
/// underlay inert; this layer restores focus through `close_picker`.
fn dialog_layer(
    content: impl IntoElement,
    width: f32,
    window: &Window,
    cx: &App,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let viewport = window.viewport_size();
    let p = cx.theme().palette;
    let close = Rc::new(close);
    let backdrop = close.clone();
    let panel = div()
        .id("models-fetch-dialog-panel")
        .w(px(width).min((viewport.width - px(48.)).max(px(0.))))
        .max_h((viewport.height - px(48.)).max(px(0.)))
        .overflow_hidden()
        .rounded(px(radius::PANEL))
        .pb(px(24.))
        .bg(p.alias_bg_layer_2)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l3))
        .text_color(p.alias_label_primary)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(content);
    let screen = div()
        .id("models-fetch-dialog-layer")
        .w(viewport.width)
        .h(viewport.height)
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .occlude()
        .tab_group()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            backdrop(window, cx);
            cx.stop_propagation();
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "escape" => close(window, cx),
                "tab" => {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
        })
        .child(panel);
    div().absolute().top(px(0.)).left(px(0.)).child(
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(screen),
        )
        .with_priority(4),
    )
}

impl Render for ModelListEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let input_fallbacks = self.input_fallbacks();
        let input_loading = self.options.catalog_provider.is_some() && self.catalog().is_none();
        let probe_blocked = self.options.probe_blocked;
        let askable = self.options.probe.askable();
        self.rows.update(cx, |rows, cx| {
            rows.configure(
                CatalogOptions {
                    input_field: InputField::PiAi,
                    default_context_window: Some(1_000_000.),
                    default_max_tokens: Some(128_000.),
                    default_input: self.options.default_input.clone(),
                    input_fallbacks,
                    input_loading,
                    reasoning_levels: self.options.reasoning_levels.clone(),
                    reasoning_levels_only: self.options.reasoning_levels_only,
                    disabled: self.options.disabled,
                    fetch: Some(FetchAction {
                        busy: self.busy,
                        disabled: self.busy || !askable || probe_blocked.is_some(),
                        title: probe_blocked
                            .map(str::to_owned)
                            .or_else(|| (!askable).then(|| copy.text("fetchNeedsBaseUrl"))),
                    }),
                },
                cx,
            )
        });
        let rows = self.rows.read(cx).models();
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.rows.clone());
        if let Some(message) = &self.failure {
            content = content.child(error(message.clone(), cx));
        }
        let mut root = div().flex().flex_col().child(content);
        if let Some(picker) = &self.picker {
            self.query.update(cx, |query, cx| {
                query.configure(copy.text("fetchSearch"), false, false, false, cx)
            });
            let weak = cx.weak_entity();
            let close = control(
                copy.text("close"),
                &self.focuses[3],
                false,
                cx,
                move |window, cx| {
                    let _ = weak.update(cx, |view, cx| view.close_picker(window, cx));
                },
            )
            .size(px(28.))
            .child(
                icon("close-outline")
                    .size(14.)
                    .color(p.alias_label_secondary),
            );
            let body = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(24.))
                .pt(px(22.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .pb(px(4.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .line_height(px(24.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(copy.text("fetchTitle")),
                        )
                        .child(close),
                )
                .child(self.picker_body(picker, &rows, cx));
            let weak = cx.weak_entity();
            root = root.child(dialog_layer(body, 380., window, cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.close_picker(window, cx));
            }));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discovered(id: &str) -> DiscoveredModel {
        DiscoveredModel {
            id: id.into(),
            name: None,
            context_window: None,
            max_tokens: None,
            input_modalities: None,
        }
    }

    #[test]
    fn probe_omits_only_empty_base_url_and_preserves_other_explicit_values() {
        let probe = ProbeTarget {
            settings_ns: "llm-pi-ai".into(),
            provider: Some("route".into()),
            base_url: Some(String::new()),
            api: Some("openai-completions".into()),
            api_key: Some(String::new()),
        };
        let request = probe.request();
        assert_eq!(request.provider.as_deref(), Some("route"));
        assert_eq!(request.base_url, None);
        assert_eq!(request.api.as_deref(), Some("openai-completions"));
        assert_eq!(request.api_key.as_deref(), Some(""));
    }

    #[test]
    fn picker_plan_keeps_unlisted_rows_and_adopts_only_new_checked_candidates() {
        let mut configured = ModelDraft::default();
        configured.set("id", Some(json!("keep")));
        configured.set("name", Some(json!("tuned")));
        let mut unlisted = ModelDraft::default();
        unlisted.set("id", Some(json!("offline")));
        let picker = Picker {
            candidates: vec![discovered("keep"), discovered("new")],
            flipped: HashSet::from(["new".to_owned()]),
            focuses: Vec::new(),
            previous_focus: None,
        };
        let (keep, append) = picker.plan(&[configured.clone(), unlisted]);
        assert_eq!(keep, vec![true, true]);
        assert_eq!(append.len(), 1);
        assert_eq!(model_id(&append[0]), "new");
    }

    #[test]
    fn duplicate_candidate_ids_keep_first_position_with_latest_details() {
        let mut first = discovered("one");
        first.name = Some("first".into());
        let mut second = discovered("one");
        second.name = Some("second".into());
        let deduped = dedupe_candidates(vec![first, second, discovered("two")]);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].name.as_deref(), Some("second"));
        assert_eq!(deduped[1].id, "two");
    }
}
