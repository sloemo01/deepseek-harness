//! Full native provider profile editor composed from the shared Models controls.
//!
//! Profile writes are minimal path operations against the user settings layer.
//! Credential literals only cross the write-only credentials seam; discovery receives
//! an unsaved key transiently and never stores it.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use dsh_prelude::serde_json::{Map, Value, json};
use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{
        self, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Render,
        Subscription as GpuiSubscription, Window, prelude::*, px,
    },
    metrics::radius,
};

use super::{
    CredentialInfo, ModelsWriteHost, NativeAuth, SettingsNamespaceView, SettingsPathOp,
    SettingsSchemaOperations, api_key_failure, derive_key_ref, protocol_choices, protocol_label,
    protocol_reasoning_levels, provider_path_ops, reasoning_level_choices,
};
use crate::units::{
    u150a::{ModelListEditor, ModelListEvent, ModelListHost, ModelListOptions, ProbeTarget},
    u155b::{
        ApiKeyField, CatalogChange, CatalogOptions, DeepSeekModelsEditor, FieldChange, FieldInput,
        InputField, ModelDraft, ModelsCopy, RetryKind, RetryNode, RetryPolicyChanged,
        RetryPolicyDefaults, RetryPolicyEditor, RetrySchemaValidator, SelectInput, Selected,
        editor_footer, validate_models, validate_reasoning,
    },
};

fn trim(value: &str) -> &str {
    value.trim()
}

fn object_at(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn string_at<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value?.as_object()?.get(key)?.as_str()
}

fn model_drafts(value: Option<&Value>) -> Vec<ModelDraft> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|fields| ModelDraft {
            fields: fields.clone(),
            efforts: None,
        })
        .collect()
}

fn models_value(models: &[ModelDraft]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|model| dsh_prelude::serde_json::to_value(model).unwrap_or(Value::Null))
            .collect(),
    )
}

fn retry_node(source: &Value) -> RetryNode {
    let kind = match source.get("type").and_then(Value::as_str) {
        Some("object") => RetryKind::Object(
            source
                .get("dict")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(key, value)| (key.clone(), retry_node(value)))
                .collect(),
        ),
        Some("union") => RetryKind::Union(
            source
                .get("list")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(retry_node)
                .collect(),
        ),
        Some("array") => RetryKind::Array(Box::new(
            source
                .get("inner")
                .map(retry_node)
                .unwrap_or_else(|| retry_node(&json!({ "type": "any" }))),
        )),
        Some("const") => RetryKind::Const(source.get("value").cloned().unwrap_or(Value::Null)),
        Some("number") => {
            let meta = source.get("meta").and_then(Value::as_object);
            RetryKind::Number {
                min: meta
                    .and_then(|meta| meta.get("min"))
                    .and_then(Value::as_f64),
                max: meta
                    .and_then(|meta| meta.get("max"))
                    .and_then(Value::as_f64),
                step: meta
                    .and_then(|meta| meta.get("step"))
                    .and_then(Value::as_f64),
            }
        }
        _ => RetryKind::Other,
    };
    RetryNode {
        kind,
        source: source.clone(),
        default: source
            .get("meta")
            .and_then(|meta| meta.get("default"))
            .cloned(),
    }
}

struct SchemaValidator {
    schema: Arc<dyn SettingsSchemaOperations>,
}

impl RetrySchemaValidator for SchemaValidator {
    fn validate(&self, schema: &RetryNode, draft: &Value) -> Option<String> {
        self.schema.validate(&schema.source, draft)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorLayout {
    DeepSeek,
    PiAi,
    Unknown,
}

fn layout_of(ns: &str) -> EditorLayout {
    match ns {
        "llm-deepseek" => EditorLayout::DeepSeek,
        "llm-pi-ai" => EditorLayout::PiAi,
        _ => EditorLayout::Unknown,
    }
}

/// Constructor-time projection of one joined provider row.
pub struct ProviderProfileEditorOptions {
    pub provider: String,
    pub display_name: String,
    pub declared: Option<bool>,
    pub namespace: SettingsNamespaceView,
    pub settings_path: Vec<String>,
    pub default_base_url: Option<String>,
    pub base_url_env: Vec<String>,
    pub native_auth: Option<NativeAuth>,
    pub credential: Option<CredentialInfo>,
    pub credential_checks: HashMap<String, CredentialInfo>,
    pub read_only: bool,
    pub credential_only: bool,
    pub credential_required: bool,
    pub auto_focus_credential: bool,
    pub cancel_label_key: Option<&'static str>,
    pub submit_label_key: Option<&'static str>,
    pub submit_busy_label_key: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub enum ProviderProfileEditorEvent {
    Close(bool),
    Busy(bool),
}

#[derive(Clone)]
enum KeyDraft {
    Untouched,
    Text(String),
    Removal { reference: String, removed: bool },
}

struct CredentialFacts {
    key_hint: Option<String>,
    visible_refs: Vec<String>,
    detected_ref: Option<String>,
    detected_visible_ref: Option<String>,
    missing_refs: bool,
    saved: Option<(String, bool)>,
}

enum CatalogEditor {
    DeepSeek(Entity<DeepSeekModelsEditor>),
    PiAi(Entity<ModelListEditor>),
}

/// Controlled profile editor. Nested catalog editors own row/focus state while mounted.
pub struct ProviderProfileEditor {
    schema: Arc<dyn SettingsSchemaOperations>,
    write: Arc<dyn ModelsWriteHost>,
    options: ProviderProfileEditorOptions,
    root: Value,
    path_resolved: bool,
    draft: Value,
    committed_original: Option<Value>,
    expected_revision: u64,
    key_draft: KeyDraft,
    key: Entity<ApiKeyField>,
    display_name_input: Entity<FieldInput>,
    base_url_input: Entity<FieldInput>,
    protocol_select: Entity<SelectInput>,
    retry_editor: Option<Entity<RetryPolicyEditor>>,
    catalog: Option<CatalogEditor>,
    customized_open: bool,
    busy: bool,
    list_busy: bool,
    failure: Option<String>,
    focuses: [FocusHandle; 2],
    _subscriptions: Vec<GpuiSubscription>,
}

impl EventEmitter<ProviderProfileEditorEvent> for ProviderProfileEditor {}

impl ProviderProfileEditor {
    pub fn new(
        options: ProviderProfileEditorOptions,
        schema: Arc<dyn SettingsSchemaOperations>,
        write: Arc<dyn ModelsWriteHost>,
        model_host: Rc<dyn ModelListHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let namespace = options.namespace.clone();
        let settings_path = options.settings_path.clone();
        let root = schema.rehydrate(&namespace.schema);
        let path_refs = settings_path.iter().map(String::as_str).collect::<Vec<_>>();
        let path_resolved = schema.node_at_path(&root, &path_refs).is_some();
        let committed_original = namespace
            .user
            .as_ref()
            .and_then(|user| schema.get_path(user, &settings_path))
            .cloned();
        let mut draft = Value::Object(object_at(committed_original.as_ref()));
        let mut retry_path = settings_path.clone();
        retry_path.push("retryPolicy".into());
        let retry_refs = retry_path.iter().map(String::as_str).collect::<Vec<_>>();
        let retry_schema = schema.node_at_path(&root, &retry_refs).map(retry_node);
        let retry_inherited = namespace
            .base
            .as_ref()
            .and_then(|base| schema.get_path(base, &retry_path))
            .cloned();
        if let Some(policy) = draft.get_mut("retryPolicy").and_then(Value::as_object_mut) {
            if policy.get("mode").is_none()
                && let Some(node) = retry_schema.as_ref()
            {
                let mode = RetryPolicyDefaults::new(node, retry_inherited.as_ref())
                    .mode()
                    .to_owned();
                if !mode.is_empty() {
                    policy.insert("mode".into(), json!(mode));
                }
            }
        }
        let expected_revision = namespace.revision;
        let layout = layout_of(&namespace.ns);
        let fallback = schema.get_path(&namespace.value, &settings_path).cloned();
        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        let display_name_input = cx.new(|cx| {
            FieldInput::new(
                string_at(Some(&draft), "displayName").unwrap_or_default(),
                window,
                cx,
            )
        });
        let base_url_input = cx.new(|cx| {
            FieldInput::new(
                string_at(Some(&draft), "baseURL").unwrap_or_default(),
                window,
                cx,
            )
        });
        let protocol_select = cx.new(|cx| SelectInput::new(window, cx));
        let retry_editor = retry_schema.map(|node| {
            cx.new(|cx| {
                RetryPolicyEditor::new(
                    node,
                    Rc::new(SchemaValidator {
                        schema: schema.clone(),
                    }),
                    retry_inherited.clone(),
                    draft.get("retryPolicy").cloned(),
                    window,
                    cx,
                )
            })
        });
        let inherited_models = inherited_models(&schema, &namespace, &root, &settings_path);
        let has_override = draft
            .as_object()
            .is_some_and(|object| object.contains_key("models"));
        let override_models = has_override.then(|| model_drafts(draft.get("models")));
        let catalog = match layout {
            EditorLayout::DeepSeek => {
                let editor = cx.new(|cx| {
                    DeepSeekModelsEditor::new(
                        inherited_models.clone(),
                        override_models.clone(),
                        true,
                        CatalogOptions {
                            input_field: InputField::DeepSeek,
                            default_context_window: fallback
                                .as_ref()
                                .and_then(|value| value.get("defaultContextWindow"))
                                .and_then(Value::as_f64),
                            default_max_tokens: fallback
                                .as_ref()
                                .and_then(|value| value.get("maxTokens"))
                                .and_then(Value::as_f64),
                            disabled: options.read_only,
                            ..CatalogOptions::default()
                        },
                        window,
                        cx,
                    )
                });
                Some(CatalogEditor::DeepSeek(editor))
            }
            EditorLayout::PiAi => {
                let levels = reasoning_level_choices(Some(&namespace), schema.as_ref());
                let probe_api = string_at(Some(&draft), "api")
                    .or_else(|| string_at(fallback.as_ref(), "api"))
                    .map(str::to_owned);
                let (supported, fixed) = protocol_reasoning_levels(probe_api.as_deref(), &levels);
                let editor = cx.new(|cx| {
                    ModelListEditor::new(
                        inherited_models.clone(),
                        override_models.clone(),
                        true,
                        ModelListOptions {
                            catalog_provider: (options.declared != Some(true))
                                .then(|| options.provider.clone()),
                            reasoning_levels: supported
                                .iter()
                                .map(|level| (*level).to_owned())
                                .collect(),
                            reasoning_levels_only: fixed,
                            default_input: fallback
                                .as_ref()
                                .and_then(|value| value.get("defaultInput"))
                                .and_then(Value::as_array)
                                .map(|items| {
                                    items
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .map(str::to_owned)
                                        .collect()
                                }),
                            probe: ProbeTarget {
                                settings_ns: namespace.ns.clone(),
                                provider: Some(options.provider.clone()),
                                base_url: string_at(Some(&draft), "baseURL")
                                    .or_else(|| string_at(fallback.as_ref(), "baseURL"))
                                    .map(str::to_owned),
                                api: probe_api.clone(),
                                api_key: None,
                            },
                            probe_blocked: None,
                            disabled: options.read_only,
                        },
                        model_host,
                        window,
                        cx,
                    )
                });
                Some(CatalogEditor::PiAi(editor))
            }
            EditorLayout::Unknown => None,
        };

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&key, |view, input, event, cx| {
            match event {
                FieldChange::ClearSaved => {
                    let reference = view.key_reference();
                    view.key_draft = KeyDraft::Removal {
                        reference,
                        removed: false,
                    };
                }
                FieldChange::Changed => {
                    let value = input.read(cx).value(cx).to_owned();
                    view.key_draft = if value.is_empty() && view.saved_credential().is_some() {
                        KeyDraft::Removal {
                            reference: view.key_reference(),
                            removed: false,
                        }
                    } else {
                        KeyDraft::Text(value)
                    };
                }
                _ => return,
            }
            view.failure = None;
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(&display_name_input, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let value = input.read(cx).value().to_owned();
                view.set_string_field("displayName", &value);
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&base_url_input, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let value = input.read(cx).value().to_owned();
                view.set_string_field("baseURL", &value);
                cx.notify();
            }
        }));
        subscriptions.push(
            cx.subscribe(&protocol_select, |view, _, Selected(value), cx| {
                view.set_string_field("api", value);
                cx.notify();
            }),
        );
        if let Some(editor) = &retry_editor {
            subscriptions.push(
                cx.subscribe(editor, |view, editor, _: &RetryPolicyChanged, cx| {
                    let next = editor.read(cx).draft().cloned();
                    view.set_value_field("retryPolicy", next);
                    cx.notify();
                }),
            );
        }
        if let Some(catalog) = &catalog {
            match catalog {
                CatalogEditor::DeepSeek(editor) => {
                    subscriptions.push(cx.subscribe(editor, |view, editor, event, cx| {
                        match event {
                            CatalogChange::Changed => {
                                let models = editor.read(cx).models();
                                view.set_value_field("models", Some(models_value(&models)));
                            }
                            CatalogChange::Reset => view.set_value_field("models", None),
                        }
                        cx.notify();
                    }));
                }
                CatalogEditor::PiAi(editor) => {
                    subscriptions.push(cx.subscribe(editor, |view, _, event, cx| {
                        match event {
                            ModelListEvent::Changed(models) => {
                                view.set_value_field("models", Some(models_value(models)));
                            }
                            ModelListEvent::Reset => view.set_value_field("models", None),
                            ModelListEvent::Busy(busy) => {
                                view.list_busy = *busy;
                                cx.emit(ProviderProfileEditorEvent::Busy(
                                    view.busy || view.list_busy,
                                ));
                            }
                        }
                        cx.notify();
                    }));
                }
            }
        }
        if options.auto_focus_credential {
            let focus = key.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _| focus.focus(window));
        }
        let this = Self {
            schema,
            write,
            options,
            root,
            path_resolved,
            draft,
            committed_original,
            expected_revision,
            key_draft: KeyDraft::Untouched,
            key,
            display_name_input,
            base_url_input,
            protocol_select,
            retry_editor,
            catalog,
            customized_open: false,
            busy: false,
            list_busy: false,
            failure: None,
            focuses: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: subscriptions,
        };
        if let Some(saved) = this.credential_facts().saved {
            this.key
                .update(cx, |key, cx| key.set_saved_preview(Some(saved), cx));
        }
        this
    }

    fn namespace(&self) -> &SettingsNamespaceView {
        &self.options.namespace
    }

    fn fallback(&self) -> Option<&Value> {
        self.schema
            .get_path(&self.namespace().value, &self.options.settings_path)
    }

    fn key_reference(&self) -> String {
        string_at(self.fallback(), "apiKeyEnv")
            .map(str::to_owned)
            .unwrap_or_else(|| derive_key_ref(&self.options.provider))
    }

    fn saved_credential(&self) -> Option<(String, bool)> {
        self.credential_facts().saved
    }

    fn key_text(&self) -> String {
        match &self.key_draft {
            KeyDraft::Text(text) => text.clone(),
            _ => String::new(),
        }
    }

    fn key_value(&self) -> String {
        trim(&self.key_text()).to_owned()
    }

    fn protocol_probe(&self) -> Option<String> {
        string_at(Some(&self.draft), "api")
            .or_else(|| string_at(self.fallback(), "api"))
            .map(str::to_owned)
    }

    fn clears_derived_ref(&self) -> bool {
        matches!(self.key_draft, KeyDraft::Removal { .. })
            && layout_of(&self.namespace().ns) == EditorLayout::PiAi
            && self.options.native_auth.is_some()
            && string_at(Some(&self.draft), "apiKeyEnv")
                == Some(derive_key_ref(&self.options.provider).as_str())
    }

    fn credential_facts(&self) -> CredentialFacts {
        let named_ref = if self.clears_derived_ref() {
            self.namespace()
                .base
                .as_ref()
                .and_then(|base| self.schema.get_path(base, &self.options.settings_path))
                .and_then(|profile| string_at(Some(profile), "apiKeyEnv"))
                .map(str::to_owned)
        } else {
            string_at(self.fallback(), "apiKeyEnv").map(str::to_owned)
        };
        let native_auth = named_ref
            .is_none()
            .then_some(self.options.native_auth.as_ref())
            .flatten();
        let auth_refs = if let Some(named) = named_ref.clone() {
            vec![named]
        } else {
            native_auth
                .map(|auth| {
                    auth.env
                        .iter()
                        .filter(|reference| !self.options.base_url_env.contains(*reference))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let visible_refs = auth_refs
            .iter()
            .filter(|reference| !reference.to_lowercase().contains("oauth"))
            .cloned()
            .collect::<Vec<_>>();
        let checked = auth_refs
            .iter()
            .map(|reference| {
                (
                    reference.clone(),
                    self.options.credential_checks.get(reference).or(
                        if Some(reference) == named_ref.as_ref() {
                            self.options.credential.as_ref()
                        } else {
                            None
                        },
                    ),
                )
            })
            .collect::<Vec<_>>();
        let detected = checked
            .iter()
            .find(|(_, info)| info.is_some_and(|info| info.configured));
        let detected_ref = detected.map(|(reference, _)| reference.clone());
        let detected_visible_ref = detected_ref
            .as_ref()
            .filter(|reference| visible_refs.contains(*reference))
            .cloned();
        let missing_refs = !checked.is_empty()
            && checked
                .iter()
                .all(|(_, info)| info.is_some_and(|info| !info.configured));
        let saved = detected
            .and_then(|(_, info)| *info)
            .filter(|info| info.source.as_deref() == Some("file") && detected_visible_ref.is_some())
            .map(|info| (info.masked.clone().unwrap_or_default(), info.writable));
        CredentialFacts {
            key_hint: visible_refs.first().cloned(),
            visible_refs,
            detected_ref,
            detected_visible_ref,
            missing_refs,
            saved,
        }
    }

    fn set_string_field(&mut self, key: &str, next: &str) {
        if trim(next).is_empty() {
            self.set_value_field(key, None);
        } else {
            self.set_value_field(key, Some(json!(next)));
        }
    }

    fn set_value_field(&mut self, key: &str, value: Option<Value>) {
        let path = vec![key.to_owned()];
        self.draft = match value {
            Some(value) => self
                .schema
                .set_path(&self.draft, &path, value)
                .unwrap_or_else(|_| self.draft.clone()),
            None => self
                .schema
                .delete_path(&self.draft, &path)
                .unwrap_or_else(|_| self.draft.clone()),
        };
    }

    fn model_failure(&self) -> Option<crate::units::u155b::ModelFailure> {
        let layout = layout_of(&self.namespace().ns);
        let schema_levels = if layout == EditorLayout::PiAi {
            reasoning_level_choices(Some(self.namespace()), self.schema.as_ref())
        } else {
            Vec::new()
        };
        let probe_api = self.protocol_probe();
        let (levels, fixed) = protocol_reasoning_levels(probe_api.as_deref(), &schema_levels);
        let custom = self.draft.get("models");
        let source = if custom.is_some() {
            custom
        } else if fixed {
            self.fallback().and_then(|value| value.get("models"))
        } else {
            None
        };
        let models = model_drafts(source);
        if let failure @ Some(_) = validate_models(&models) {
            return failure;
        }
        if !levels.is_empty() {
            let level_names = levels
                .iter()
                .map(|level| (*level).to_owned())
                .collect::<Vec<_>>();
            return validate_reasoning(&models, fixed.then_some(level_names.as_slice()));
        }
        None
    }

    fn retry_failure(&self, copy: ModelsCopy, cx: &App) -> Option<String> {
        self.retry_editor
            .as_ref()
            .and_then(|editor| editor.read(cx).failure(copy))
            .map(|failure| failure.message)
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.emit(ProviderProfileEditorEvent::Busy(busy || self.list_busy));
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            cx.emit(ProviderProfileEditorEvent::Close(false));
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.options.read_only {
            return;
        }
        let copy = ModelsCopy::current(cx);
        if !self.options.credential_only
            && let Some(failure) = self.model_failure()
        {
            self.failure = Some(format!(
                "{} {}: {}",
                copy.text("model"),
                failure.index + 1,
                copy.text(failure.key)
            ));
            cx.notify();
            return;
        }
        if !self.options.credential_only
            && let Some(message) = self.retry_failure(copy, cx)
        {
            self.failure = Some(message);
            cx.notify();
            return;
        }
        let key_text = self.key_text();
        let key_value = self.key_value();
        if let Some(failure) = api_key_failure(&key_text) {
            self.failure = Some(copy.text(failure.copy_key()));
            cx.notify();
            return;
        }
        if self.options.credential_required && key_value.is_empty() {
            self.failure = Some(copy.text("keyRequired"));
            cx.notify();
            return;
        }
        let layout = layout_of(&self.namespace().ns);
        let key_ref = self.key_reference();
        let mut next = if self.clears_derived_ref() {
            self.schema
                .delete_path(&self.draft, &["apiKeyEnv".to_owned()])
                .unwrap_or_else(|_| self.draft.clone())
        } else {
            self.draft.clone()
        };
        let base_key_ref = self
            .namespace()
            .base
            .as_ref()
            .and_then(|base| self.schema.get_path(base, &self.options.settings_path))
            .and_then(|profile| string_at(Some(profile), "apiKeyEnv"));
        if layout == EditorLayout::PiAi
            && string_at(Some(&next), "apiKeyEnv").is_none()
            && base_key_ref.is_none()
            && !key_value.is_empty()
        {
            next = self
                .schema
                .set_path(&next, &["apiKeyEnv".to_owned()], json!(key_ref.clone()))
                .unwrap_or(next);
        }
        if !self.options.credential_only
            && self.options.settings_path.is_empty()
            && let Some(node) = self.schema.node_at_path(&self.root, &[])
            && let Some(message) = self.schema.validate(node, &next)
        {
            self.failure = Some(message);
            cx.notify();
            return;
        }
        let materializes_native_profile = layout == EditorLayout::PiAi
            && self.fallback().is_none()
            && self.committed_original.is_none()
            && next.as_object().is_some_and(Map::is_empty);
        let ops = if self.options.credential_only {
            Vec::new()
        } else if materializes_native_profile {
            vec![SettingsPathOp::Set {
                path: self.options.settings_path.clone(),
                value: json!({}),
            }]
        } else {
            provider_path_ops(
                &self.options.settings_path,
                self.committed_original.as_ref(),
                &next,
            )
        };
        let removal = match &self.key_draft {
            KeyDraft::Removal { reference, removed } => Some((reference.clone(), *removed)),
            _ => None,
        };
        let write = self.write.clone();
        let schema = self.schema.clone();
        let ns = self.namespace().ns.clone();
        let settings_path = self.options.settings_path.clone();
        let expected_revision = self.expected_revision;
        let conflict = copy.text("conflict");
        self.failure = None;
        self.set_busy(true, cx);
        cx.spawn(async move |view, cx| {
            let mut failure = None;
            let mut removed_now = false;
            if let Some((reference, already_removed)) = removal {
                if !already_removed {
                    match write.unset_credential(&reference).await {
                        Ok(Ok(())) => removed_now = true,
                        Ok(Err(error)) => failure = Some(error.message),
                        Err(error) => failure = Some(error.to_string()),
                    }
                }
            }
            let mut written = None;
            if failure.is_none() && !ops.is_empty() {
                match write.mutate(&ns, &ops, Some(expected_revision)).await {
                    Ok(Ok(value)) => written = Some(value),
                    Ok(Err(error)) if error.code == "settings/conflict" => failure = Some(conflict),
                    Ok(Err(error)) => failure = Some(error.message),
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            if failure.is_none() && !key_value.is_empty() {
                match write.set_credential(&key_ref, &key_value).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => failure = Some(error.message),
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.set_busy(false, cx);
                if let Some(message) = failure {
                    if removed_now && let KeyDraft::Removal { removed, .. } = &mut view.key_draft {
                        *removed = true;
                    }
                    view.failure = Some(message);
                    cx.notify();
                    return;
                }
                if let Some(written) = written {
                    view.expected_revision = written.revision;
                    view.committed_original = written
                        .user
                        .as_ref()
                        .and_then(|user| schema.get_path(user, &settings_path))
                        .cloned();
                }
                view.draft = next;
                view.key_draft = KeyDraft::Text(String::new());
                cx.emit(ProviderProfileEditorEvent::Close(true));
            });
        })
        .detach();
    }
}

fn inherited_models(
    schema: &Arc<dyn SettingsSchemaOperations>,
    namespace: &SettingsNamespaceView,
    root: &Value,
    settings_path: &[String],
) -> Vec<ModelDraft> {
    let mut path = settings_path.to_vec();
    path.push("models".into());
    if let Some(value) = namespace
        .base
        .as_ref()
        .and_then(|base| schema.get_path(base, &path))
    {
        return model_drafts(Some(value));
    }
    let refs = path.iter().map(String::as_str).collect::<Vec<_>>();
    model_drafts(
        schema
            .node_at_path(root, &refs)
            .and_then(|node| node.get("meta"))
            .and_then(|meta| meta.get("default")),
    )
}

fn field_label(text: String, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(text)
}

fn labeled(text: String, input: impl IntoElement, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .gap(px(6.))
        .child(field_label(text, cx))
        .child(input)
}

fn hint(text: String, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
}

fn error_text(text: String, cx: &App) -> gpui::Div {
    hint(text, cx).text_color(cx.theme().palette.alias_state_error_primary)
}

fn small_button(
    id: &'static str,
    label: String,
    disabled: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let p = cx.theme().palette;
    let action = Rc::new(action);
    let click = action.clone();
    let key = action.clone();
    let node = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(radius::MD))
        .text_size(px(13.))
        .line_height(px(20.))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .text_color(p.alias_label_primary)
        .child(label);
    if disabled {
        return node.opacity(0.4);
    }
    node.cursor_pointer()
        .focusable()
        .tab_stop(true)
        .focus_ring(cx)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| click(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(window, cx);
            }
        })
}

impl Render for ProviderProfileEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let layout = layout_of(&self.namespace().ns);
        if !self.path_resolved {
            return div().child(error_text(
                format!(
                    "{}: {}",
                    self.options.provider,
                    copy.text("settingsPathUnresolvable")
                ),
                cx,
            ));
        }
        let disabled = self.options.read_only || self.busy;
        let fallback = self.fallback().cloned();
        let probe_api = self.protocol_probe();
        let protocols = if layout == EditorLayout::PiAi {
            protocol_choices(Some(self.namespace()), self.schema.as_ref())
        } else {
            Vec::new()
        };
        let reasoning_schema = if layout == EditorLayout::PiAi {
            reasoning_level_choices(Some(self.namespace()), self.schema.as_ref())
        } else {
            Vec::new()
        };
        let (levels, fixed) = protocol_reasoning_levels(probe_api.as_deref(), &reasoning_schema);
        let key_failure = api_key_failure(&self.key_text()).map(|failure| failure.copy_key());
        let protocol_key_missing = layout == EditorLayout::PiAi
            && probe_api.as_deref() == Some("google-generative-ai")
            && string_at(Some(&self.draft), "apiKeyEnv").is_none()
            && string_at(fallback.as_ref(), "apiKeyEnv").is_none()
            && self.key_value().is_empty();
        let shown_key_failure = if protocol_key_missing {
            Some("keyRequired")
        } else {
            key_failure
        };
        let credential_facts = self.credential_facts();
        let key_placeholder =
            if credential_facts.key_hint.is_none() || self.options.credential_required {
                copy.text("keyPlaceholder")
            } else {
                copy.text("keyPlaceholderFallback").replacen(
                    "{hint}",
                    credential_facts.key_hint.as_deref().unwrap_or_default(),
                    1,
                )
            };
        self.key.update(cx, |key, cx| {
            key.configure(key_placeholder, disabled, shown_key_failure.is_some(), cx)
        });
        self.display_name_input.update(cx, |input, cx| {
            let placeholder = self
                .namespace()
                .base
                .as_ref()
                .and_then(|base| self.schema.get_path(base, &self.options.settings_path))
                .and_then(|profile| string_at(Some(profile), "displayName"))
                .unwrap_or(&self.options.provider)
                .to_owned();
            input.configure(placeholder, disabled, false, false, cx)
        });
        self.base_url_input.update(cx, |input, cx| {
            let base_fallback = string_at(fallback.as_ref(), "baseURL")
                .or(self.options.default_base_url.as_deref())
                .unwrap_or_default();
            let placeholder = if layout == EditorLayout::DeepSeek {
                copy.text("deepSeekBaseUrl")
            } else if base_fallback.is_empty() {
                copy.text(if self.options.base_url_env.is_empty() {
                    "baseUrlDefault"
                } else {
                    "baseUrlConfigured"
                })
            } else {
                copy.text("baseUrlPlaceholder")
                    .replacen("{url}", base_fallback, 1)
            };
            input.configure(placeholder, disabled, false, false, cx)
        });
        self.protocol_select.update(cx, |select, cx| {
            select.configure(
                probe_api.clone().unwrap_or_default(),
                protocols
                    .iter()
                    .map(|choice| (choice.clone(), protocol_label(copy.0, choice).to_owned()))
                    .collect(),
                disabled,
                cx,
            )
        });
        if let Some(retry) = &self.retry_editor {
            let mut path = self.options.settings_path.clone();
            path.push("retryPolicy".into());
            let inherited = self
                .namespace()
                .base
                .as_ref()
                .and_then(|base| self.schema.get_path(base, &path))
                .cloned();
            retry.update(cx, |retry, cx| {
                retry.configure(inherited, disabled, self.customized_open, cx)
            });
        }
        if let Some(catalog) = &self.catalog {
            match catalog {
                CatalogEditor::DeepSeek(editor) => {
                    editor.update(cx, |editor, cx| {
                        editor.configure(
                            CatalogOptions {
                                input_field: InputField::DeepSeek,
                                default_context_window: fallback
                                    .as_ref()
                                    .and_then(|value| value.get("defaultContextWindow"))
                                    .and_then(Value::as_f64),
                                default_max_tokens: fallback
                                    .as_ref()
                                    .and_then(|value| value.get("maxTokens"))
                                    .and_then(Value::as_f64),
                                disabled,
                                ..CatalogOptions::default()
                            },
                            cx,
                        )
                    });
                }
                CatalogEditor::PiAi(editor) => {
                    let key_value = self.key_value();
                    editor.update(cx, |editor, cx| {
                        editor.configure(
                            ModelListOptions {
                                catalog_provider: (self.options.declared != Some(true))
                                    .then(|| self.options.provider.clone()),
                                reasoning_levels: levels
                                    .iter()
                                    .map(|level| (*level).to_owned())
                                    .collect(),
                                reasoning_levels_only: fixed,
                                default_input: fallback
                                    .as_ref()
                                    .and_then(|value| value.get("defaultInput"))
                                    .and_then(Value::as_array)
                                    .map(|items| {
                                        items
                                            .iter()
                                            .filter_map(Value::as_str)
                                            .map(str::to_owned)
                                            .collect()
                                    }),
                                probe: ProbeTarget {
                                    settings_ns: self.namespace().ns.clone(),
                                    provider: Some(self.options.provider.clone()),
                                    base_url: string_at(Some(&self.draft), "baseURL")
                                        .or_else(|| string_at(fallback.as_ref(), "baseURL"))
                                        .map(str::to_owned),
                                    api: probe_api.clone(),
                                    api_key: (!key_value.is_empty()).then_some(key_value),
                                },
                                probe_blocked: if matches!(self.key_draft, KeyDraft::Removal { .. })
                                {
                                    Some("keyRemovePending")
                                } else {
                                    shown_key_failure
                                },
                                disabled,
                            },
                            cx,
                        )
                    });
                }
            }
        }

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .mt(px(10.))
            .p(px(14.))
            .rounded(px(radius::LG))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_module_platform);
        if self.options.provider != self.options.display_name {
            card = card.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(self.options.display_name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.alias_label_tertiary)
                            .child(self.options.provider.clone()),
                    ),
            );
        }
        if layout == EditorLayout::Unknown {
            card = card.child(hint(
                format!("{} ({})", copy.text("advancedHint"), self.namespace().ns),
                cx,
            ));
        } else {
            let keyless = self
                .options
                .native_auth
                .as_ref()
                .is_some_and(|auth| auth.env.is_empty() && auth.oauth);
            if !keyless {
                let mut key_field = labeled(copy.text("keyInput"), self.key.clone(), cx);
                let credential_hint = if self.options.credential_required {
                    None
                } else if !self.key_text().is_empty() {
                    credential_facts
                        .saved
                        .as_ref()
                        .map(|_| copy.text("keyReplacePending"))
                } else {
                    match &self.key_draft {
                        KeyDraft::Removal { removed, .. } if *removed => {
                            Some(copy.text("keyRemoveApplied"))
                        }
                        KeyDraft::Removal { .. } => Some(
                            credential_facts
                                .key_hint
                                .as_ref()
                                .map(|hint| {
                                    copy.text("keyRemovePendingEnvironment")
                                        .replacen("{hint}", hint, 1)
                                })
                                .unwrap_or_else(|| copy.text("keyRemovePending")),
                        ),
                        _ => credential_facts.key_hint.as_ref().map(|hint| {
                            if credential_facts.saved.is_some() {
                                copy.text("keySaved")
                            } else {
                                let key = if credential_facts.detected_ref.is_none() {
                                    if credential_facts.missing_refs {
                                        "keyFallbackMissing"
                                    } else {
                                        "keyFallbackUnchecked"
                                    }
                                } else if credential_facts.detected_visible_ref.is_none() {
                                    "keyFallbackDetectedHidden"
                                } else {
                                    "keyFallbackDetected"
                                };
                                copy.text(key).replacen(
                                    "{hint}",
                                    credential_facts
                                        .detected_visible_ref
                                        .as_deref()
                                        .unwrap_or(hint),
                                    1,
                                )
                            }
                        }),
                    }
                };
                if let Some(message) = credential_hint {
                    key_field = key_field.child(hint(message, cx));
                }
                if let Some(key) = shown_key_failure {
                    key_field = key_field.child(error_text(copy.text(key), cx));
                }
                if !credential_facts.visible_refs.is_empty() {
                    key_field = key_field.child(hint(
                        copy.text("keyHelp").replacen(
                            "{env}",
                            &credential_facts.visible_refs.join(" / "),
                            1,
                        ),
                        cx,
                    ));
                }
                card = card.child(key_field);
            }
        }

        if !self.options.credential_only && layout != EditorLayout::Unknown {
            let weak = cx.weak_entity();
            card = card.child(small_button(
                "provider-customized-toggle",
                copy.text("customized"),
                false,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.customized_open = !view.customized_open;
                        cx.notify();
                    });
                },
            ));
            if self.customized_open {
                let mut body = div().flex().flex_col().gap(px(12.)).pl(px(8.));
                if layout == EditorLayout::PiAi && self.options.declared == Some(true) {
                    body = body.child(labeled(
                        copy.text("customDisplayName"),
                        self.display_name_input.clone(),
                        cx,
                    ));
                }
                body = body.child(labeled(
                    copy.text("baseUrl"),
                    self.base_url_input.clone(),
                    cx,
                ));
                if layout == EditorLayout::PiAi && self.options.declared == Some(true) {
                    body = body.child(labeled(
                        copy.text("customApi"),
                        self.protocol_select.clone(),
                        cx,
                    ));
                }
                if let Some(retry) = &self.retry_editor {
                    body = body.child(retry.clone());
                }
                if let Some(catalog) = &self.catalog {
                    body = body.child(match catalog {
                        CatalogEditor::DeepSeek(editor) => editor.clone().into_any_element(),
                        CatalogEditor::PiAi(editor) => editor.clone().into_any_element(),
                    });
                }
                card = card.child(body);
            }
        }
        if let Some(failure) = &self.failure {
            card = card.child(error_text(failure.clone(), cx));
        }
        if !self.options.credential_only
            && let Some(failure) = self.model_failure()
        {
            card = card.child(error_text(
                format!(
                    "{} {}: {}",
                    copy.text("model"),
                    failure.index + 1,
                    copy.text(failure.key)
                ),
                cx,
            ));
        }
        let retry_failure = self.retry_failure(copy, cx);
        if !self.customized_open
            && let Some(message) = retry_failure.clone()
        {
            card = card.child(error_text(message, cx));
        }
        let cancel = cx.weak_entity();
        let submit = cx.weak_entity();
        let submit_disabled = disabled
            || layout == EditorLayout::Unknown
            || (!self.options.credential_only && self.model_failure().is_some())
            || (!self.options.credential_only && retry_failure.is_some())
            || shown_key_failure.is_some()
            || (self.options.credential_required && self.key_value().is_empty());
        card.child(editor_footer(
            copy,
            (
                if matches!(self.key_draft, KeyDraft::Removal { removed: true, .. }) {
                    "close"
                } else {
                    self.options.cancel_label_key.unwrap_or("cancel")
                },
                self.options.submit_label_key.unwrap_or("apply"),
                self.options.submit_busy_label_key.unwrap_or("applying"),
            ),
            self.busy,
            submit_disabled,
            [
                (
                    &self.focuses[0],
                    Rc::new(move |_, cx| {
                        let _ = cancel.update(cx, |view, cx| view.cancel(cx));
                    }),
                ),
                (
                    &self.focuses[1],
                    Rc::new(move |_, cx| {
                        let _ = submit.update(cx, |view, cx| view.apply(cx));
                    }),
                ),
            ],
            cx,
        ))
    }
}
