use std::{collections::HashSet, future::Future, pin::Pin, rc::Rc};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{
        App, AppContext, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Render,
        Subscription, Window,
    },
    icon,
    metrics::radius,
    px,
    serde::Serialize,
    serde_json::json,
};

use super::{
    ApiKeyField, CatalogChange, CatalogOptions, DeepSeekModelsEditor, FieldChange, FieldInput,
    InputField, ModelDraft, ModelFailure, ModelsCopy,
    controls::{
        SelectInput, Selected, button, check, control, editor_footer, error, field, label, tooltip,
    },
    copy::js_trim,
    validate_models, validate_reasoning,
};

const NAMESPACE: &str = "llm-pi-ai";
const GEMINI: &str = "google-generative-ai";

/// A platform-local asynchronous reply; adapters can bridge to their own RPC reactor.
pub type ModelsReply<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

/// Exact profile shape for the value of the `providers.<route>` set operation.
#[derive(Serialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct NewProviderProfile {
    #[serde(rename = "displayName", skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(rename = "apiKeyEnv", skip_serializing_if = "Option::is_none")]
    pub key_ref: Option<String>,
    pub api: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub models: Vec<ModelDraft>,
}

/// A revision-fenced settings path mutation's visible result.
pub enum ProviderWrite {
    Written,
    Conflict,
    Refused(String),
}

/// Model interrogation of a not-yet-declared provider. The credential is optional and transient.
pub struct DiscoveryRequest {
    pub base_url: String,
    pub api: String,
    pub api_key: Option<String>,
}

/// The catalog data made selectable by endpoint interrogation.
#[derive(Clone)]
pub struct DiscoveredModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    pub max_tokens: Option<u64>,
    pub input_modalities: Option<Vec<String>>,
}

impl DiscoveredModel {
    fn draft(&self) -> ModelDraft {
        let mut model = ModelDraft::default();
        model.set("id", Some(json!(self.id)));
        model.set("name", self.name.as_ref().map(|name| json!(name)));
        model.set("contextWindow", self.context_window.map(|n| json!(n)));
        model.set("maxTokens", self.max_tokens.map(|n| json!(n)));
        model.set(
            "input",
            self.input_modalities.as_ref().map(|items| json!(items)),
        );
        model
    }
}

/// Models writes map to normal settings, credentials and LLM dispatch, not a second store.
pub trait CustomProviderHost {
    /// Use the platform's WHATWG URL parser, accepting only HTTP(S) URLs.
    fn is_http_url(&self, value: &str) -> bool;
    /// Apply one Set operation at this path with the opened-at revision.
    fn write_profile(
        &self,
        namespace: &str,
        path: [&str; 2],
        profile: NewProviderProfile,
        revision: u64,
    ) -> ModelsReply<ProviderWrite>;
    /// Store a literal write-only credential. Errors are Host display diagnostics.
    fn store_credential(&self, reference: String, value: String)
    -> ModelsReply<Result<(), String>>;
    /// Discover models for a transient endpoint, preserving reply order.
    fn discover(
        &self,
        namespace: &str,
        request: DiscoveryRequest,
    ) -> ModelsReply<Result<Vec<DiscoveredModel>, String>>;
    /// Native TextSearchIndex port: search the candidate ID and name as fuzzy fields.
    /// Return indices in the search index's result order.
    fn search_candidates(&self, candidates: &[DiscoveredModel], query: &str) -> Vec<usize>;
}

/// Custom-card lifecycle. Close(true) triggers the owner's shared snapshot reload.
#[derive(Clone, Copy)]
pub enum CustomProviderEvent {
    Busy(bool),
    Close(bool),
}

pub fn valid_route(value: &str) -> bool {
    let mut segments = value.split('-');
    let first = segments.next().unwrap_or_default();
    first.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && first
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && segments.all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

/// UI validation only; the Host independently validates credentials it stores.
pub fn api_key_failure(draft: &str) -> Option<&'static str> {
    if draft.is_empty() {
        return None;
    }
    let value = js_trim(draft);
    if value.is_empty() {
        return Some("keyBlank");
    }
    let quoted = value.len() > 1
        && value.as_bytes().first().is_some_and(|c| {
            matches!(c, b'"' | b'\'' | b'`') && value.as_bytes().last() == Some(c)
        });
    let assignment = value.split_once('=').is_some_and(|(name, rest)| {
        name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && name
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            && rest.as_bytes().first().is_some_and(|c| *c != b'=')
    });
    (quoted || assignment || value.bytes().any(|c| !(0x21..=0x7e).contains(&c)))
        .then_some("keyIllegalCharacters")
}

pub fn protocol_reasoning(protocol: &str, levels: &[String]) -> (Vec<String>, bool) {
    if protocol == GEMINI {
        (
            levels
                .iter()
                .filter(|level| ["minimal", "low", "medium", "high"].contains(&level.as_str()))
                .cloned()
                .collect(),
            true,
        )
    } else {
        (levels.to_vec(), false)
    }
}

fn protocol_label(copy: ModelsCopy, protocol: &str) -> String {
    let key = match protocol {
        "openai-completions" => "protocolOpenAiCompletions",
        "openai-responses" => "protocolOpenAiResponses",
        "anthropic-messages" => "protocolAnthropicMessages",
        GEMINI => "protocolGemini",
        _ => return protocol.to_owned(),
    };
    copy.text(key)
}

fn id(model: &ModelDraft) -> &str {
    model
        .fields
        .get("id")
        .and_then(|id| id.as_str())
        .unwrap_or("")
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

    fn plan(&self, rows: &[ModelDraft]) -> (Vec<bool>, Vec<ModelDraft>) {
        let configured: HashSet<_> = rows.iter().map(id).filter(|x| !x.is_empty()).collect();
        let listed: HashSet<_> = self.candidates.iter().map(|c| c.id.as_str()).collect();
        let keep: Vec<_> = rows
            .iter()
            .map(|model| {
                let id = id(model);
                !listed.contains(id) || self.picked(id, &configured)
            })
            .collect();
        let kept: HashSet<_> = rows
            .iter()
            .zip(&keep)
            .filter(|(_, keep)| **keep)
            .map(|(row, _)| id(row))
            .collect();
        let append = self
            .candidates
            .iter()
            .filter(|c| self.picked(&c.id, &configured) && !kept.contains(c.id.as_str()))
            .map(DiscoveredModel::draft)
            .collect();
        (keep, append)
    }
}

/// Inputs supplied by the add-provider owner, from the live schema and directory snapshot.
pub struct CustomProviderOptions {
    pub taken: Vec<String>,
    pub protocols: Vec<String>,
    pub reasoning_levels: Vec<String>,
    pub revision: u64,
    pub read_only: bool,
}

struct Gates {
    route: Option<&'static str>,
    endpoint: bool,
    key: Option<&'static str>,
    model: Option<ModelFailure>,
    ready: bool,
}

/// Inline creation card. Receipt of the profile write is retained across key-write failures.
pub struct CustomProviderCard {
    host: Rc<dyn CustomProviderHost>,
    options: CustomProviderOptions,
    inputs: [Entity<FieldInput>; 3],
    select: Entity<SelectInput>,
    key: Entity<ApiKeyField>,
    catalog: Entity<DeepSeekModelsEditor>,
    query: Entity<FieldInput>,
    protocol: String,
    busy: bool,
    list_busy: bool,
    committed: bool,
    failure: Option<String>,
    fetch_failure: Option<String>,
    picker: Option<Picker>,
    focuses: [FocusHandle; 6],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CustomProviderEvent> for CustomProviderCard {}

impl CustomProviderCard {
    pub fn new(
        options: CustomProviderOptions,
        host: Rc<dyn CustomProviderHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let protocol = options.protocols.first().cloned().unwrap_or_default();
        let inputs = std::array::from_fn(|_| cx.new(|cx| FieldInput::new("", window, cx)));
        let select = cx.new(|cx| SelectInput::new(window, cx));
        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        let catalog = cx.new(|cx| {
            DeepSeekModelsEditor::new(
                Vec::new(),
                None,
                false,
                CatalogOptions {
                    input_field: InputField::PiAi,
                    ..CatalogOptions::default()
                },
                window,
                cx,
            )
        });
        let query = cx.new(|cx| FieldInput::new("", window, cx));
        let mut subscriptions = Vec::new();
        for input in inputs.iter().chain([&query]) {
            subscriptions.push(cx.subscribe(input, |_, _, event, cx| {
                if *event == FieldChange::Changed {
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.subscribe(&select, |view, _, Selected(protocol), cx| {
            if !view.profile_disabled() {
                view.protocol = protocol.clone();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&key, |_, _, event, cx| {
            if *event == FieldChange::Changed {
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&catalog, |_, _, _: &CatalogChange, cx| cx.notify()));
        Self {
            host,
            options,
            inputs,
            select,
            key,
            catalog,
            query,
            protocol,
            busy: false,
            list_busy: false,
            committed: false,
            failure: None,
            fetch_failure: None,
            picker: None,
            focuses: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: subscriptions,
        }
    }

    /// Update live affordances without replacing the opened-at revision.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.options.read_only = read_only;
        cx.notify();
    }

    fn disabled(&self) -> bool {
        self.options.read_only || self.busy
    }
    fn profile_disabled(&self) -> bool {
        self.disabled() || self.committed
    }

    fn gates(&self, rows: &[ModelDraft], cx: &App) -> Gates {
        let route = self.inputs[0].read(cx).value();
        let route_error = if !route.is_empty() && !valid_route(route) {
            Some("customRouteInvalid")
        } else if self.options.taken.iter().any(|taken| taken == route) {
            Some("customRouteTaken")
        } else {
            None
        };
        let base = self.inputs[2].read(cx).value();
        let endpoint = !base.is_empty() && !self.host.is_http_url(js_trim(base));
        let key_draft = self.key.read(cx).value(cx);
        let key = if self.protocol == GEMINI && js_trim(key_draft).is_empty() {
            Some("keyRequired")
        } else {
            api_key_failure(key_draft).map(|key| {
                if key == "keyBlank" {
                    "keyBlankNew"
                } else {
                    key
                }
            })
        };
        let (levels, fixed) = protocol_reasoning(&self.protocol, &self.options.reasoning_levels);
        let model =
            validate_models(rows).or_else(|| validate_reasoning(rows, fixed.then_some(&levels)));
        let ready = !route.is_empty()
            && route_error.is_none()
            && !js_trim(base).is_empty()
            && !endpoint
            && key.is_none()
            && !rows.is_empty()
            && model.is_none();
        Gates {
            route: route_error,
            endpoint,
            key,
            model,
            ready,
        }
    }

    fn set_busy(&mut self, creating: bool, busy: bool, cx: &mut Context<Self>) {
        let previous = self.busy || self.list_busy;
        if creating {
            self.busy = busy;
        } else {
            self.list_busy = busy;
        }
        let next = self.busy || self.list_busy;
        if previous != next {
            cx.emit(CustomProviderEvent::Busy(next));
        }
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let rows = self.catalog.read(cx).models();
        if self.disabled() || !self.gates(&rows, cx).ready {
            return;
        }
        let route = self.inputs[0].read(cx).value().to_owned();
        let name = self.inputs[1].read(cx).value().to_owned();
        let base_url = js_trim(self.inputs[2].read(cx).value()).to_owned();
        let value = js_trim(self.key.read(cx).value(cx)).to_owned();
        let reference = format!("{}_API_KEY", route.replace('-', "_").to_ascii_uppercase());
        let profile = NewProviderProfile {
            display_name: (!name.is_empty()).then_some(name),
            key_ref: (!value.is_empty()).then(|| reference.clone()),
            api: self.protocol.clone(),
            base_url,
            models: rows,
        };
        let host = self.host.clone();
        let committed = self.committed;
        let revision = self.options.revision;
        self.failure = None;
        self.set_busy(true, true, cx);
        cx.spawn(async move |view, cx| {
            if !committed {
                let reply = host
                    .write_profile(NAMESPACE, ["providers", &route], profile, revision)
                    .await;
                match reply {
                    ProviderWrite::Written => {
                        let _ = view.update(cx, |view, cx| {
                            view.committed = true;
                            cx.notify();
                        });
                    }
                    ProviderWrite::Conflict | ProviderWrite::Refused(_) => {
                        let _ = view.update(cx, |view, cx| {
                            view.failure = Some(match reply {
                                ProviderWrite::Conflict => ModelsCopy::current(cx).text("conflict"),
                                ProviderWrite::Refused(message) => message,
                                ProviderWrite::Written => unreachable!(),
                            });
                            view.set_busy(true, false, cx);
                        });
                        return;
                    }
                }
            }
            let result = if value.is_empty() {
                Ok(())
            } else {
                host.store_credential(reference, value).await
            };
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(()) => cx.emit(CustomProviderEvent::Close(true)),
                    Err(message) => view.failure = Some(message),
                }
                view.set_busy(true, false, cx);
            });
        })
        .detach();
    }

    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profile_disabled() || self.list_busy {
            return;
        }
        let base_url = js_trim(self.inputs[2].read(cx).value()).to_owned();
        let gates = self.gates(&[], cx);
        if base_url.is_empty() || gates.endpoint || gates.key.is_some() {
            return;
        }
        let draft = js_trim(self.key.read(cx).value(cx));
        let request = DiscoveryRequest {
            base_url,
            api: self.protocol.clone(),
            api_key: (!draft.is_empty()).then(|| draft.to_owned()),
        };
        let host = self.host.clone();
        let handle = window.window_handle();
        let previous_focus = window.focused(cx);
        self.fetch_failure = None;
        self.set_busy(false, true, cx);
        cx.spawn(async move |view, cx| {
            let result = host.discover(NAMESPACE, request).await;
            let opened = view
                .update(cx, |view, cx| {
                    view.set_busy(false, false, cx);
                    match result {
                        Err(message) => {
                            view.fetch_failure = Some(message);
                            false
                        }
                        Ok(items) if items.is_empty() => {
                            view.fetch_failure = Some(ModelsCopy::current(cx).text("fetchEmpty"));
                            false
                        }
                        Ok(items) => {
                            let mut candidates: Vec<DiscoveredModel> = Vec::new();
                            for candidate in items {
                                if let Some(prior) =
                                    candidates.iter_mut().find(|prior| prior.id == candidate.id)
                                {
                                    *prior = candidate;
                                } else {
                                    candidates.push(candidate);
                                }
                            }
                            let focuses = (0..candidates.len())
                                .map(|_| cx.focus_handle().tab_stop(true))
                                .collect();
                            view.query.update(cx, |field, cx| field.set_value("", cx));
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
        let visible = if js_trim(query).is_empty() {
            (0..picker.candidates.len()).collect()
        } else {
            self.host.search_candidates(&picker.candidates, query)
        };
        let configured: HashSet<_> = rows.iter().map(id).filter(|x| !x.is_empty()).collect();
        let all = !visible.is_empty()
            && visible
                .iter()
                .all(|index| picker.picked(&picker.candidates[*index].id, &configured));
        let selected: Vec<_> = visible
            .iter()
            .map(|index| {
                let id = picker.candidates[*index].id.clone();
                let flipped = (configured.is_empty() || configured.contains(id.as_str())) == all;
                (id, flipped)
            })
            .collect();
        let weak = cx.weak_entity();
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().child(self.query.clone()))
            .child(button(
                copy.text(if all {
                    "fetchDeselectAll"
                } else {
                    "fetchSelectAll"
                }),
                &self.focuses[3],
                visible.is_empty(),
                false,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if let Some(picker) = &mut view.picker {
                            for (id, flip) in &selected {
                                if *flip {
                                    picker.flipped.insert(id.clone());
                                } else {
                                    picker.flipped.remove(id);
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
                    .line_height(px(20.)),
            );
        }
        for index in visible {
            let candidate = &picker.candidates[index];
            let id = candidate.id.clone();
            let hint = candidate.name.clone().unwrap_or_else(|| id.clone());
            let selected = picker.picked(&id, &configured);
            let weak = cx.weak_entity();
            list = list.child(tooltip(
                check(
                    id.clone(),
                    &picker.focuses[index],
                    selected,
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
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .font_family(dsh_ui_prelude::theme::CODE_FAMILY_STACK[0]),
                hint,
            ));
        }
        let (keep, append) = picker.plan(rows);
        let empty = !rows.is_empty() && !keep.iter().any(|keep| *keep) && append.is_empty();
        let weak = cx.weak_entity();
        let cancel = button(
            copy.text("cancel"),
            &self.focuses[4],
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
            &self.focuses[5],
            empty,
            false,
            cx,
            move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.catalog.update(cx, |catalog, cx| {
                        catalog.adopt(&keep, append.clone(), window, cx)
                    });
                    view.close_picker(window, cx);
                });
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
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

impl Render for CustomProviderCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let disabled = self.disabled();
        let profile_disabled = self.profile_disabled();
        let route = self.inputs[0].read(cx).value().to_owned();
        let base = self.inputs[2].read(cx).value().to_owned();
        let rows = self.catalog.read(cx).models();
        let gates = self.gates(&rows, cx);
        let url_key = match self.protocol.as_str() {
            "anthropic-messages" => "customAnthropicBaseUrlPlaceholder",
            GEMINI => "customGeminiBaseUrlPlaceholder",
            _ => "customBaseUrlPlaceholder",
        };
        let placeholder = if route.is_empty() {
            copy.text("customDisplayName")
        } else {
            route.clone()
        };
        for (i, (placeholder, invalid)) in [
            ("acme-gateway".to_owned(), gates.route.is_some()),
            (placeholder, false),
            (copy.text(url_key), gates.endpoint),
        ]
        .into_iter()
        .enumerate()
        {
            self.inputs[i].update(cx, |field, cx| {
                field.configure(placeholder, profile_disabled, invalid, false, cx)
            });
        }
        let protocols = self
            .options
            .protocols
            .iter()
            .map(|value| (value.clone(), protocol_label(copy, value)))
            .collect();
        self.select.update(cx, |select, cx| {
            select.configure(self.protocol.clone(), protocols, profile_disabled, cx)
        });
        self.key.update(cx, |key, cx| {
            key.configure(
                copy.text("keyPlaceholder"),
                disabled,
                gates.key.is_some_and(|key| key != "keyRequired"),
                cx,
            )
        });
        let (reasoning_levels, reasoning_levels_only) =
            protocol_reasoning(&self.protocol, &self.options.reasoning_levels);
        self.catalog.update(cx, |view, cx| {
            view.configure(
                CatalogOptions {
                    input_field: InputField::PiAi,
                    reasoning_levels,
                    reasoning_levels_only,
                    disabled: profile_disabled,
                    ..CatalogOptions::default()
                },
                cx,
            )
        });
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(radius::LG))
            .py(px(14.))
            .px(px(16.))
            .bg(p.alias_bg_module_platform)
            .child(field(copy.text("customRoute"), self.inputs[0].clone(), cx))
            .child(if let Some(key) = gates.route {
                error(copy.text(key), cx)
            } else {
                label(copy.text("customRouteHint"), cx)
            })
            .child(field(
                copy.text("customDisplayName"),
                self.inputs[1].clone(),
                cx,
            ))
            .child(field(copy.text("baseUrl"), self.inputs[2].clone(), cx));
        if gates.endpoint {
            card = card.child(error(copy.text("customBaseUrlInvalid"), cx));
        }
        let mut key_field = field(copy.text("keyInput"), self.key.clone(), cx);
        if let Some(key) = gates.key {
            key_field = key_field.child(if key == "keyRequired" {
                label(copy.text(key), cx)
            } else {
                error(copy.text(key), cx)
            });
        }
        card = card
            .child(field(copy.text("customApi"), self.select.clone(), cx))
            .child(key_field);
        let weak = cx.weak_entity();
        let blocked = if gates.endpoint {
            Some("customBaseUrlInvalid")
        } else {
            gates
                .key
                .or_else(|| js_trim(&base).is_empty().then_some("fetchNeedsBaseUrl"))
        };
        let mut fetch = control(
            "fetch-models",
            &self.focuses[2],
            profile_disabled || self.list_busy || blocked.is_some(),
            cx,
            move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.fetch(window, cx));
            },
        )
        .absolute()
        .top(px(12.))
        .right(px(0.))
        .rounded(px(radius::SM))
        .h(px(26.))
        .px(px(8.))
        .text_color(p.alias_label_primary)
        .text_size(px(12.))
        .line_height(px(18.))
        .child(copy.text(if self.list_busy {
            "fetching"
        } else {
            "fetchModels"
        }));
        if let Some(key) = blocked {
            fetch = tooltip(fetch, copy.text(key));
        }
        card = card.child(div().relative().child(self.catalog.clone()).child(fetch));
        if let Some(message) = &self.fetch_failure {
            card = card.child(error(message.clone(), cx));
        }
        if let Some(message) = &self.failure {
            card = card.child(error(message.clone(), cx));
        } else if !gates.ready
            && gates.key.is_none()
            && !route.is_empty()
            && gates.route.is_none()
            && !gates.endpoint
        {
            let message = if js_trim(&base).is_empty() {
                copy.text("customNeedsBaseUrl")
            } else if let Some(issue) = gates.model {
                format!(
                    "{} {}: {}",
                    copy.text("model"),
                    issue.index + 1,
                    copy.text(issue.key)
                )
            } else {
                copy.text("customNeedsModels")
            };
            card = card.child(label(message, cx));
        }
        let cancel = cx.weak_entity();
        let submit = cx.weak_entity();
        card = card.child(editor_footer(
            copy,
            ("cancel", "create", "creating"),
            self.busy,
            disabled || !gates.ready,
            [
                (
                    &self.focuses[0],
                    Rc::new(move |_, cx| {
                        let _ = cancel.update(cx, |view, cx| {
                            if !view.busy {
                                cx.emit(CustomProviderEvent::Close(view.committed));
                            }
                        });
                    }),
                ),
                (
                    &self.focuses[1],
                    Rc::new(move |_, cx| {
                        let _ = submit.update(cx, |view, cx| view.create(cx));
                    }),
                ),
            ],
            cx,
        ));
        if let Some(picker) = &self.picker {
            self.query.update(cx, |field, cx| {
                field.configure(copy.text("fetchSearch"), false, false, false, cx)
            });
            let weak = cx.weak_entity();
            let close = control(
                copy.text("close"),
                &self.focuses[4],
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
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(div().text_size(px(20.)).child(copy.text("fetchTitle")))
                        .child(close),
                )
                .child(self.picker_body(picker, &rows, cx));
            let weak = cx.weak_entity();
            card = card.child(super::onboarding::dialog_layer(
                body,
                520.,
                true,
                window,
                cx,
                move |window, cx| {
                    let _ = weak.update(cx, |view, cx| view.close_picker(window, cx));
                },
            ));
        }
        card
    }
}
