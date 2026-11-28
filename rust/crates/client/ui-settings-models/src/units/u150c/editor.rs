//! One provider's editor card, ported from `ProviderEditor.tsx`.
//!
//! The card edits a user-layer draft object and commits it as minimal
//! `settings.mutate` path ops against the stored section; the credential field
//! is write-only and stores through `credentials/set` under the profile's
//! reference. Child editors (retry policy, model catalog, pi-ai model list)
//! are the sibling units' native entities; this card owns their composition,
//! validation gates, and the exact apply ordering of the oracle.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use dsh_prelude::serde_json::{self, Value};
use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{
        App, AsyncApp, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
        Render, Subscription, Window,
    },
    icon,
    metrics::radius,
    px,
};

use crate::units::u150a::{ModelListEditor, ModelListEvent, ModelListHost, ModelListOptions};
use crate::units::u155b::{
    ApiKeyField, CatalogChange, CatalogOptions, DeepSeekModelsEditor, FieldChange, FieldInput,
    InputField, ModelDraft, ModelsCopy, RetryNode, RetryPolicyChanged, RetryPolicyDefaults,
    RetryPolicyEditor, RetrySchemaValidator, editor_footer, validate_models, validate_reasoning,
};
use crate::units::u155c::{
    CredentialInfo, NativeAuth, SettingsNamespaceView, SettingsSchemaOperations,
    SettingsWriteOutcome, api_key_failure, derive_key_ref, protocol_choices, protocol_label,
    protocol_needs_key, protocol_reasoning_levels, reasoning_level_choices,
};

use super::controls::{SelectInput, Selected, control, error, tooltip};
use super::host::ProviderEditorHost;
use super::logic::{
    EditorLayout, draft_at, layout_of, path_ops, retry_node_projection, set_field, string_at,
};

/// Borrow a string path as the str slice the schema operations expect.
fn path_refs(path: &[String]) -> Vec<&str> {
    path.iter().map(String::as_str).collect()
}

/// Props of the provider editor, mirroring `ProviderEditorProps`.
pub struct ProviderEditorConfig {
    /// Provider route id.
    pub provider: String,
    /// Display name for the card title.
    pub display_name: String,
    /// Hide the title row (the add card renders its own provider select).
    pub hide_title: bool,
    /// The adapter reports this route as one it does not ship.
    pub declared: bool,
    /// The owning namespace view (schema, layers, secrets), captured at mount.
    pub namespace: SettingsNamespaceView,
    /// Path from the section root to this provider's profile.
    pub settings_path: Vec<String>,
    /// Endpoint the route uses when its profile sets no `baseURL`.
    pub default_base_url: Option<String>,
    /// Environment variables used by the provider to construct its endpoint.
    pub base_url_env: Option<Vec<String>>,
    /// Authentication the route performs when its profile names no credential reference.
    pub native_auth: Option<NativeAuth>,
    /// Redacted state of the profile's named credential reference.
    pub credential: Option<CredentialInfo>,
    /// Redacted checks for the profile's named reference or the provider's native variables.
    pub credential_checks: Option<HashMap<String, CredentialInfo>>,
    /// Disable writes (read-only settings provider).
    pub read_only: bool,
    /// Render only the credential field and actions, without provider settings.
    pub credential_only: bool,
    /// Require a newly entered credential before this editor can submit.
    pub credential_required: bool,
    /// Give the credential field initial focus when this editor mounts.
    pub auto_focus_credential: bool,
    /// Override the dismiss action copy key.
    pub cancel_label_key: Option<String>,
    /// Override the idle commit action copy key.
    pub submit_label_key: Option<String>,
    /// Override the in-flight commit action copy key.
    pub submit_busy_label_key: Option<String>,
    /// Strip the module chrome: the add card and the setup card already carry it
    /// (`.addCard .editor, .setupCard .editor { background: none; padding: 0 }`).
    pub chromeless: bool,
}

/// Lifecycle the owner mirrors into its own surface state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderEditorEvent {
    /// Close the editor; the flag reports whether an Apply committed.
    Close(bool),
    /// The apply or the model list's endpoint interrogation changed flight state.
    Busy(bool),
    /// A credential form submission started.
    SubmitCredential,
}

/// The staged credential removal: `removed` advances once the delete lands so a
/// later settings failure cannot restore a secret that was deleted.
#[derive(Clone)]
struct KeyRemoval {
    reference: String,
    removed: bool,
}

/// Schema validation delegated to the Settings schema service operations.
struct Validator(Arc<dyn SettingsSchemaOperations>);

impl RetrySchemaValidator for Validator {
    fn validate(&self, schema: &RetryNode, draft: &Value) -> Option<String> {
        self.0.validate(&schema.source, draft)
    }
}

/// Convert a schema-shaped catalog value into ordered model drafts, preserving
/// hidden fields exactly like the oracle's `modelDrafts`.
pub fn model_drafts(value: Option<&Value>) -> Vec<ModelDraft> {
    let Some(Value::Array(entries)) = value else {
        return Vec::new();
    };
    entries
        .iter()
        .map(|entry| {
            let mut model = ModelDraft::default();
            if let Some(object) = entry.as_object() {
                for (key, value) in object {
                    model.fields.insert(key.clone(), value.clone());
                }
            }
            model
        })
        .collect()
}

enum Catalog {
    Deepseek(Entity<DeepSeekModelsEditor>),
    PiAi(Entity<ModelListEditor>),
}

/// Native provider editor card. Mount one per opening; the owner keys it by
/// provider identity so a target switch remounts with a fresh draft.
pub struct ProviderEditor {
    host: Rc<dyn ProviderEditorHost>,
    schema: Arc<dyn SettingsSchemaOperations>,
    config: ProviderEditorConfig,
    layout: EditorLayout,
    /// Rehydrated profile schema node at the settings path; absent is host inconsistency.
    node: Option<Value>,
    /// Inherited catalog rows: the composition pin or else the schema default.
    draft: Value,
    key_removal: Option<KeyRemoval>,
    busy: bool,
    list_busy: bool,
    failure: Option<String>,
    customized_open: bool,
    committed_original: Option<Value>,
    expected_revision: u64,
    key: Entity<ApiKeyField>,
    display_name: Entity<FieldInput>,
    base_url: Entity<FieldInput>,
    api: Entity<SelectInput>,
    retry: Option<Entity<RetryPolicyEditor>>,
    catalog: Option<Catalog>,
    customized_toggle: FocusHandle,
    help: FocusHandle,
    footer: [FocusHandle; 2],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProviderEditorEvent> for ProviderEditor {}

/// The catalog beneath the user layer: what the composition entry pinned, or
/// else the schema default that `resolve` would supply.
fn inherited_models_value(
    schema: &dyn SettingsSchemaOperations,
    namespace: &SettingsNamespaceView,
    settings_path: &[String],
    root: &Value,
) -> Option<Value> {
    let mut path = settings_path.to_vec();
    path.push("models".into());
    namespace
        .base
        .as_ref()
        .and_then(|base| schema.get_path(base, &path))
        .cloned()
        .or_else(|| {
            schema
                .node_at_path(root, &path_refs(&path))
                .and_then(|node| node.get("meta"))
                .and_then(|meta| meta.get("default"))
                .cloned()
        })
}

impl ProviderEditor {
    pub fn new(
        config: ProviderEditorConfig,
        schema: Arc<dyn SettingsSchemaOperations>,
        host: Rc<dyn ProviderEditorHost>,
        list_host: Rc<dyn ModelListHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let layout = layout_of(&config.namespace.ns);
        let root = schema.rehydrate(&config.namespace.schema);
        let node = schema
            .node_at_path(&root, &path_refs(&config.settings_path))
            .cloned();

        // The initial draft, with a stored retry policy missing its mode
        // editing under the mode it inherits.
        let mut draft = Value::Object(draft_at(
            schema.as_ref(),
            &config.namespace,
            &config.settings_path,
        ));
        if let Some(policy) = draft.get("retryPolicy").filter(|p| p.is_object()) {
            if policy.get("mode").is_none() {
                let mut path = config.settings_path.clone();
                path.push("retryPolicy".into());
                if let Some(node) = schema.node_at_path(&root, &path_refs(&path)) {
                    let retry = retry_node_projection(node);
                    let base = config
                        .namespace
                        .base
                        .as_ref()
                        .and_then(|base| schema.get_path(base, &path));
                    let mode = RetryPolicyDefaults::new(&retry, base).mode().to_owned();
                    if !mode.is_empty()
                        && let Some(object) =
                            draft.get_mut("retryPolicy").and_then(Value::as_object_mut)
                    {
                        object.insert("mode".into(), Value::String(mode));
                    }
                }
            }
        }

        let committed_original = config
            .namespace
            .user
            .as_ref()
            .and_then(|user| schema.get_path(user, &config.settings_path))
            .cloned();
        let expected_revision = config.namespace.revision;
        let inherited_models = model_drafts(
            inherited_models_value(
                schema.as_ref(),
                &config.namespace,
                &config.settings_path,
                &root,
            )
            .as_ref(),
        );

        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        let initial = |field: &str| {
            string_at(schema.as_ref(), Some(&draft), field)
                .unwrap_or_default()
                .to_owned()
        };
        let display_name = cx.new(|cx| FieldInput::new(&initial("displayName"), window, cx));
        let base_url = cx.new(|cx| FieldInput::new(&initial("baseURL"), window, cx));
        let api = cx.new(|cx| SelectInput::new(window, cx));

        // The retry editor mounts when the schema names a policy for a known family.
        let retry = if layout == EditorLayout::Unknown {
            None
        } else {
            let mut path = config.settings_path.clone();
            path.push("retryPolicy".into());
            schema.node_at_path(&root, &path_refs(&path)).map(|node| {
                let projection = retry_node_projection(node);
                let inherited = config
                    .namespace
                    .base
                    .as_ref()
                    .and_then(|base| schema.get_path(base, &path))
                    .cloned();
                let draft_policy = draft.get("retryPolicy").cloned();
                cx.new(|cx| {
                    RetryPolicyEditor::new(
                        projection,
                        Rc::new(Validator(schema.clone())),
                        inherited,
                        draft_policy,
                        window,
                        cx,
                    )
                })
            })
        };

        let catalog = if config.credential_only || layout == EditorLayout::Unknown {
            None
        } else {
            let override_models = draft.get("models").map(|models| model_drafts(Some(models)));
            match layout {
                EditorLayout::Deepseek => {
                    let editor = cx.new(|cx| {
                        DeepSeekModelsEditor::new(
                            inherited_models.clone(),
                            override_models,
                            true,
                            CatalogOptions {
                                input_field: InputField::DeepSeek,
                                ..CatalogOptions::default()
                            },
                            window,
                            cx,
                        )
                    });
                    Some(Catalog::Deepseek(editor))
                }
                EditorLayout::PiAi => {
                    let editor = cx.new(|cx| {
                        ModelListEditor::new(
                            inherited_models.clone(),
                            override_models,
                            true,
                            ModelListOptions::default(),
                            list_host,
                            window,
                            cx,
                        )
                    });
                    Some(Catalog::PiAi(editor))
                }
                EditorLayout::Unknown => None,
            }
        };

        let mut subscriptions: Vec<Subscription> = Vec::new();
        subscriptions.push(cx.subscribe(&key, |view, _, event, cx| {
            view.key_event(*event, cx);
        }));
        subscriptions.push(cx.subscribe(&display_name, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let value = input.read(cx).value().to_owned();
                view.field_edited("displayName", Some(value.as_str()), cx);
            }
        }));
        subscriptions.push(cx.subscribe(&base_url, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let value = input.read(cx).value().to_owned();
                // The oracle clears baseURL on empty text rather than storing blank.
                let next = (!value.is_empty()).then_some(value);
                view.field_edited("baseURL", next.as_deref(), cx);
            }
        }));
        subscriptions.push(cx.subscribe(&api, |view, _, Selected(value), cx| {
            let value = value.clone();
            view.field_edited("api", Some(value.as_str()), cx);
        }));
        if let Some(retry) = &retry {
            subscriptions.push(
                cx.subscribe(retry, |view, retry, _: &RetryPolicyChanged, cx| {
                    let next = retry.read(cx).draft().cloned();
                    view.retry_edited(next, cx);
                }),
            );
        }
        match &catalog {
            Some(Catalog::Deepseek(editor)) => {
                subscriptions.push(cx.subscribe(editor, |view, editor, event, cx| match event {
                    CatalogChange::Changed => {
                        let models = editor.read(cx).models();
                        view.models_edited(Some(models), cx);
                    }
                    CatalogChange::Reset => view.models_edited(None, cx),
                }));
            }
            Some(Catalog::PiAi(editor)) => {
                subscriptions.push(cx.subscribe(editor, |view, _, event, cx| match event {
                    ModelListEvent::Changed(models) => {
                        let models = models.clone();
                        view.models_edited(Some(models), cx);
                    }
                    ModelListEvent::Reset => view.models_edited(None, cx),
                    ModelListEvent::Busy(busy) => {
                        view.set_list_busy(*busy, cx);
                    }
                }));
            }
            None => {}
        }

        let this = Self {
            host,
            schema,
            layout,
            node,
            draft,
            key_removal: None,
            busy: false,
            list_busy: false,
            failure: None,
            customized_open: false,
            committed_original,
            expected_revision,
            key,
            display_name,
            base_url,
            api,
            retry,
            catalog,
            customized_toggle: cx.focus_handle().tab_stop(true),
            help: cx.focus_handle().tab_stop(true),
            footer: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: subscriptions,
            config,
        };
        // The saved-key preview enters once at mount, never as typed text.
        if this.saved_credential().is_some() && !this.config.credential_required {
            if let Some((reference, info)) = this.detected() {
                if info.source.as_deref() == Some("file")
                    && this.visible_refs().contains(&reference)
                {
                    let preview = (info.masked.clone().unwrap_or_default(), info.writable);
                    this.key
                        .update(cx, |key, cx| key.set_saved_preview(Some(preview), cx));
                }
            }
        }
        if this.config.auto_focus_credential {
            let focus = this.key.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _cx| focus.focus(window));
        }
        this
    }

    /// Refresh the namespace snapshot after a pushed invalidation, keeping the draft.
    /// The settings namespace this editor writes into.
    pub fn namespace_id(&self) -> &str {
        &self.config.namespace.ns
    }

    pub fn update_namespace(&mut self, namespace: SettingsNamespaceView, cx: &mut Context<Self>) {
        if self.config.namespace != namespace {
            let root = self.schema.rehydrate(&namespace.schema);
            self.node = self
                .schema
                .node_at_path(&root, &path_refs(&self.config.settings_path))
                .cloned();
            self.config.namespace = namespace;
            cx.notify();
        }
    }

    pub fn busy(&self) -> bool {
        self.busy || self.list_busy
    }

    fn fallback(&self) -> Option<&Value> {
        self.schema
            .get_path(&self.config.namespace.value, &self.config.settings_path)
    }

    fn key_ref(&self) -> String {
        super::logic::ref_for(
            self.schema.as_ref(),
            &self.config.namespace,
            &self.config.settings_path,
            &self.config.provider,
        )
    }

    fn disabled(&self) -> bool {
        self.config.read_only || self.busy
    }

    fn clears_derived_ref(&self) -> bool {
        self.key_removal.is_some()
            && self.layout == EditorLayout::PiAi
            && self.config.native_auth.is_some()
            && string_at(self.schema.as_ref(), Some(&self.draft), "apiKeyEnv")
                == Some(derive_key_ref(&self.config.provider).as_str())
    }

    fn named_ref(&self) -> Option<String> {
        if self.clears_derived_ref() {
            let profile = self
                .config
                .namespace
                .base
                .as_ref()
                .and_then(|base| self.schema.get_path(base, &self.config.settings_path));
            return string_at(self.schema.as_ref(), profile, "apiKeyEnv").map(str::to_owned);
        }
        string_at(self.schema.as_ref(), self.fallback(), "apiKeyEnv").map(str::to_owned)
    }

    fn native_auth_in_effect(&self) -> Option<&NativeAuth> {
        if self.named_ref().is_some() {
            return None;
        }
        self.config.native_auth.as_ref()
    }

    /// Display method-neutral references without changing the adapter's lookup.
    fn auth_refs(&self) -> Vec<String> {
        let endpoint_env = self.config.base_url_env.clone().unwrap_or_default();
        match self.named_ref() {
            Some(reference) => vec![reference],
            None => self
                .native_auth_in_effect()
                .map(|auth| {
                    auth.env
                        .iter()
                        .filter(|reference| !endpoint_env.contains(reference))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn visible_refs(&self) -> Vec<String> {
        self.auth_refs()
            .into_iter()
            .filter(|reference| !reference.to_lowercase().contains("oauth"))
            .collect()
    }

    fn checked_refs(&self) -> Vec<(String, Option<CredentialInfo>)> {
        let named = self.named_ref();
        self.auth_refs()
            .into_iter()
            .map(|reference| {
                let info = self
                    .config
                    .credential_checks
                    .as_ref()
                    .and_then(|checks| checks.get(&reference))
                    .cloned()
                    .or_else(|| {
                        (Some(&reference) == named.as_ref())
                            .then(|| self.config.credential.clone())
                            .flatten()
                    });
                (reference, info)
            })
            .collect()
    }

    fn detected(&self) -> Option<(String, CredentialInfo)> {
        self.checked_refs()
            .into_iter()
            .find(|(_, info)| info.as_ref().is_some_and(|info| info.configured))
            .map(|(reference, info)| (reference, info.expect("configured checked")))
    }

    /// A key saved in the file store, named by a method-neutral visible reference.
    fn saved_credential(&self) -> Option<(String, CredentialInfo)> {
        let (reference, info) = self.detected()?;
        if info.source.as_deref() != Some("file") || !self.visible_refs().contains(&reference) {
            return None;
        }
        Some((reference, info))
    }

    fn key_event(&mut self, event: FieldChange, cx: &mut Context<Self>) {
        match event {
            FieldChange::ClearSaved => {
                if let Some((reference, info)) = self.detected() {
                    if info.writable {
                        self.key_removal = Some(KeyRemoval {
                            reference,
                            removed: false,
                        });
                    }
                }
            }
            FieldChange::Changed => {
                let empty = self.key.read(cx).value(cx).is_empty();
                if empty && self.saved_credential().is_some() {
                    // Emptying the field over a writable saved key stages its removal.
                    self.key_removal = if self
                        .saved_credential()
                        .is_some_and(|(_, info)| info.writable)
                    {
                        self.detected().map(|(reference, _)| KeyRemoval {
                            reference,
                            removed: false,
                        })
                    } else {
                        None
                    };
                } else if !empty {
                    self.key_removal = None;
                }
            }
            _ => {}
        }
        self.failure = None;
        cx.notify();
    }

    fn field_edited(&mut self, key: &str, value: Option<&str>, cx: &mut Context<Self>) {
        self.draft = set_field(self.schema.as_ref(), &self.draft, key, value);
        cx.notify();
    }

    fn retry_edited(&mut self, policy: Option<Value>, cx: &mut Context<Self>) {
        self.draft = match policy {
            Some(policy) => self
                .schema
                .set_path(&self.draft, &["retryPolicy".into()], policy)
                .unwrap_or_else(|_| self.draft.clone()),
            None => self
                .schema
                .delete_path(&self.draft, &["retryPolicy".into()])
                .unwrap_or_else(|_| self.draft.clone()),
        };
        cx.notify();
    }

    fn models_edited(&mut self, models: Option<Vec<ModelDraft>>, cx: &mut Context<Self>) {
        self.draft = match models {
            Some(models) => {
                let value = serde_json::to_value(models).unwrap_or(Value::Array(Vec::new()));
                self.schema
                    .set_path(&self.draft, &["models".into()], value)
                    .unwrap_or_else(|_| self.draft.clone())
            }
            None => self
                .schema
                .delete_path(&self.draft, &["models".into()])
                .unwrap_or_else(|_| self.draft.clone()),
        };
        cx.notify();
    }

    fn set_list_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        let previous = self.busy || self.list_busy;
        self.list_busy = busy;
        if previous != (self.busy || self.list_busy) {
            cx.emit(ProviderEditorEvent::Busy(self.busy || self.list_busy));
        }
        cx.notify();
    }

    fn probe_api(&self) -> Option<String> {
        string_at(self.schema.as_ref(), Some(&self.draft), "api")
            .or_else(|| string_at(self.schema.as_ref(), self.fallback(), "api"))
            .map(str::to_owned)
    }

    /// The levels the form's protocol accepts and whether their values are fixed.
    fn reasoning(&self) -> (Vec<String>, bool) {
        let schema_levels = if self.layout == EditorLayout::PiAi {
            reasoning_level_choices(Some(&self.config.namespace), self.schema.as_ref())
        } else {
            Vec::new()
        };
        let (levels, fixed) =
            protocol_reasoning_levels(self.probe_api().as_deref(), &schema_levels);
        (levels.into_iter().map(str::to_owned).collect(), fixed)
    }

    /// Validate exactly the value the oracle validates: the draft's override,
    /// or the effective inherited rows only when the protocol narrows their levels.
    fn model_failure(&self) -> Option<(usize, &'static str)> {
        if self.config.credential_only {
            return None;
        }
        self.catalog.as_ref()?;
        let (levels, levels_only) = self.reasoning();
        let models_key: [String; 1] = ["models".into()];
        let value = self.schema.get_path(&self.draft, &models_key).or_else(|| {
            if levels_only {
                self.fallback()
                    .and_then(|fallback| self.schema.get_path(fallback, &models_key))
            } else {
                None
            }
        });
        let rows = model_drafts(value);
        validate_models(&rows)
            .or_else(|| {
                if levels.is_empty() {
                    None
                } else {
                    validate_reasoning(&rows, levels_only.then_some(levels.as_slice()))
                }
            })
            .map(|failure| (failure.index, failure.key))
    }

    fn key_text<'a>(&self, cx: &'a App) -> &'a str {
        self.key.read(cx).value(cx)
    }

    fn emit_busy(&mut self, cx: &mut Context<Self>) {
        cx.emit(ProviderEditorEvent::Busy(self.busy || self.list_busy));
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.emit(ProviderEditorEvent::SubmitCredential);
        self.busy = true;
        self.failure = None;
        self.emit_busy(cx);
        cx.notify();

        let copy = ModelsCopy::current(cx);
        let schema = self.schema.clone();
        let settings_path = self.config.settings_path.clone();

        // The write for this card, computed from the live form: every edit
        // travels as path ops against the STORED section.
        let clears = self.clears_derived_ref();
        let profile_draft = if clears {
            schema
                .delete_path(&self.draft, &["apiKeyEnv".into()])
                .unwrap_or_else(|_| self.draft.clone())
        } else {
            self.draft.clone()
        };
        let base_profile = self
            .config
            .namespace
            .base
            .as_ref()
            .and_then(|base| schema.get_path(base, &settings_path));
        let key_ref = self.key_ref();
        let key_value = self.key_text(cx).trim().to_owned();
        let next = if self.layout == EditorLayout::PiAi
            && string_at(schema.as_ref(), Some(&profile_draft), "apiKeyEnv").is_none()
            && string_at(schema.as_ref(), base_profile, "apiKeyEnv").is_none()
            && !key_value.is_empty()
        {
            schema
                .set_path(
                    &profile_draft,
                    &["apiKeyEnv".into()],
                    Value::String(key_ref.clone()),
                )
                .unwrap_or_else(|_| profile_draft.clone())
        } else {
            profile_draft
        };

        // Pre-write validation; the same failures already gate the submit control.
        if !self.config.credential_only
            && let Some((index, key)) =
                validate_value_reasoning(schema.as_ref(), &next, self.reasoning())
        {
            self.failure = Some(format!(
                "{} {}: {}",
                copy.text("model"),
                index + 1,
                copy.text(key)
            ));
            self.busy = false;
            self.emit_busy(cx);
            cx.notify();
            return;
        }
        if !self.config.credential_only && self.config.settings_path.is_empty() {
            if let Some(node) = &self.node {
                if let Some(message) = schema.validate(node, &next) {
                    self.failure = Some(message);
                    self.busy = false;
                    self.emit_busy(cx);
                    cx.notify();
                    return;
                }
            }
        }

        let materializes_native_profile = self.layout == EditorLayout::PiAi
            && self.fallback().is_none()
            && self.committed_original.is_none()
            && next.as_object().is_some_and(|object| object.is_empty());
        let ops = if self.config.credential_only {
            Vec::new()
        } else if materializes_native_profile {
            vec![crate::units::u155c::SettingsPathOp::Set {
                path: settings_path.clone(),
                value: Value::Object(Default::default()),
            }]
        } else {
            let empty = Default::default();
            let after = next.as_object().unwrap_or(&empty);
            path_ops(&settings_path, self.committed_original.as_ref(), after)
        };

        let host = self.host.clone();
        let ns = self.config.namespace.ns.clone();
        let key_removal = self.key_removal.clone();
        let expected_revision = self.expected_revision;
        let conflict_copy = ModelsCopy::current(cx).text("conflict");
        cx.spawn(async move |view, cx| {
            let fail = |message: String, cx: &mut AsyncApp| {
                let _ = view.update(cx, |view, cx| {
                    view.failure = Some(message);
                    view.busy = false;
                    view.emit_busy(cx);
                    cx.notify();
                });
            };
            if let Some(removal) = key_removal.as_ref().filter(|removal| !removal.removed) {
                if let Some(message) = host.remove_credential(removal.reference.clone()).await {
                    fail(message, cx);
                    return;
                }
                // A later settings failure cannot restore a secret that was deleted.
                let _ = view.update(cx, |view, cx| {
                    if let Some(staged) = view.key_removal.as_mut() {
                        staged.removed = true;
                    }
                    cx.notify();
                });
            }
            if !ops.is_empty() {
                match host
                    .write_settings(ns.clone(), ops, Some(expected_revision))
                    .await
                {
                    SettingsWriteOutcome::Written(written) => {
                        let committed = written
                            .user
                            .as_ref()
                            .and_then(|user| schema.get_path(user, &settings_path))
                            .cloned();
                        let revision = written.revision;
                        let _ = view.update(cx, |view, _cx| {
                            view.committed_original = committed;
                            view.expected_revision = revision;
                            view.draft = next.clone();
                        });
                    }
                    SettingsWriteOutcome::Conflict(_) => {
                        fail(conflict_copy.clone(), cx);
                        return;
                    }
                    SettingsWriteOutcome::Refused(message) => {
                        fail(message, cx);
                        return;
                    }
                }
            }
            if !key_value.is_empty()
                && let Some(message) = host.store_credential(key_ref, key_value).await
            {
                fail(message, cx);
                return;
            }
            let _ = view.update(cx, |view, cx| {
                view.key
                    .update(cx, |key, cx| key.set_saved_preview(None, cx));
                view.busy = false;
                view.emit_busy(cx);
                cx.emit(ProviderEditorEvent::Close(true));
                cx.notify();
            });
        })
        .detach();
    }
}

/// The combined model validation of a value about to be written.
fn validate_value_reasoning(
    schema: &dyn SettingsSchemaOperations,
    next: &Value,
    reasoning: (Vec<String>, bool),
) -> Option<(usize, &'static str)> {
    let rows = model_drafts(schema.get_path(next, &["models".into()]));
    let (levels, levels_only) = reasoning;
    validate_models(&rows)
        .or_else(|| {
            if levels.is_empty() {
                None
            } else {
                validate_reasoning(&rows, levels_only.then_some(levels.as_slice()))
            }
        })
        .map(|failure| (failure.index, failure.key))
}

/// Which hint styling the credential line carries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HintStyle {
    /// `.notice` — the warn label color.
    Notice,
    /// `.savedNotice` — the success color.
    Saved,
    /// `.advancedHint` — the tertiary label color.
    Hint,
}

impl ProviderEditor {
    /// The credential guidance chain of the oracle, text and style decided apart.
    fn credential_hint(&self, cx: &App) -> Option<(String, HintStyle)> {
        let copy = ModelsCopy::current(cx);
        let key_text = self.key_text(cx);
        let visible = self.visible_refs();
        let key_hint = visible.first();
        let checked = self.checked_refs();
        let detected = self.detected();
        let detected_visible = detected
            .as_ref()
            .and_then(|(reference, _)| visible.contains(reference).then_some(reference.clone()));
        let missing_refs = !checked.is_empty()
            && checked
                .iter()
                .all(|(_, info)| info.as_ref().is_some_and(|info| !info.configured));
        let saved = self.saved_credential();
        let replace = |template: String, hint: &str| template.replacen("{hint}", hint, 1);

        let text = if self.config.credential_required {
            None
        } else if !key_text.is_empty() {
            saved.map(|_| copy.text("keyReplacePending"))
        } else if let Some(removal) = &self.key_removal {
            Some(if removal.removed {
                copy.text("keyRemoveApplied")
            } else {
                match key_hint {
                    None => copy.text("keyRemovePending"),
                    Some(hint) => replace(copy.text("keyRemovePendingEnvironment"), hint),
                }
            })
        } else {
            match key_hint {
                None => None,
                Some(hint) => {
                    if saved.is_some() {
                        Some(copy.text("keySaved"))
                    } else {
                        let key = match &detected {
                            None => {
                                if missing_refs {
                                    "keyFallbackMissing"
                                } else {
                                    "keyFallbackUnchecked"
                                }
                            }
                            Some(_) => {
                                if detected_visible.is_none() {
                                    "keyFallbackDetectedHidden"
                                } else {
                                    "keyFallbackDetected"
                                }
                            }
                        };
                        let shown = detected_visible.as_deref().unwrap_or(hint);
                        Some(replace(copy.text(key), shown))
                    }
                }
            }
        }?;
        let style = if self.key_removal.is_some() || missing_refs {
            HintStyle::Notice
        } else if !key_text.is_empty() || detected.is_none() {
            HintStyle::Hint
        } else {
            HintStyle::Saved
        };
        Some((text, style))
    }

    /// The endpoint guidance line beneath the base URL input.
    fn endpoint_hint(&self, copy: ModelsCopy, base_url: Option<&str>) -> Option<String> {
        let endpoint_env = self.config.base_url_env.clone().unwrap_or_default();
        if self.layout == EditorLayout::Deepseek {
            return Some(copy.text("deepSeekEndpointHint"));
        }
        if base_url.is_none() && !endpoint_env.is_empty() {
            return Some(copy.text("baseUrlEnvironment").replacen(
                "{env}",
                &endpoint_env.join(", "),
                1,
            ));
        }
        None
    }

    fn hint_paragraph(text: String, style: HintStyle, cx: &App) -> Div {
        let p = cx.theme().palette;
        let color = match style {
            HintStyle::Notice => p.alias_state_warn_label,
            HintStyle::Saved => p.alias_state_success_primary,
            HintStyle::Hint => p.alias_label_tertiary,
        };
        div()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(color)
            .child(text)
    }
}

impl Render for ProviderEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let disabled = self.disabled();

        // A directory entry addressing a position its schema cannot resolve is a
        // host-side inconsistency; showing it beats a blank card.
        if self.node.is_none() {
            return div().child(error(
                format!(
                    "{}: {}",
                    self.config.provider,
                    copy.text("settingsPathUnresolvable")
                ),
                cx,
            ));
        }

        let key_text = self.key_text(cx).to_owned();
        let key_value = key_text.trim().to_owned();
        let probe_api = self.probe_api();
        let protocol_needs_key_here = self.layout == EditorLayout::PiAi
            && protocol_needs_key(probe_api.as_deref())
            && string_at(self.schema.as_ref(), Some(&self.draft), "apiKeyEnv").is_none()
            && string_at(self.schema.as_ref(), self.fallback(), "apiKeyEnv").is_none();
        let protocol_key_missing = protocol_needs_key_here && key_value.is_empty();
        let key_failure = api_key_failure(&key_text).map(|failure| failure.copy_key());
        let credential_required_failure =
            (self.config.credential_required && !key_text.is_empty() && key_value.is_empty())
                || protocol_key_missing;
        let shown_key_failure = if credential_required_failure {
            Some("keyRequired")
        } else {
            key_failure
        };
        let removed = self
            .key_removal
            .as_ref()
            .is_some_and(|removal| removal.removed);

        let mut root = div().flex().flex_col().min_w(px(0.));
        if self.config.credential_only {
            root = root.gap(px(12.));
        } else {
            root = root.gap(px(14.));
            if !self.config.chromeless {
                root = root
                    .rounded(px(radius::LG))
                    .bg(p.alias_bg_module_platform)
                    .py(px(14.))
                    .px(px(16.));
            }
        }

        if !self.config.hide_title {
            let mut header = div().flex().items_baseline().gap(px(8.)).child(
                div()
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alias_label_primary)
                    .child(self.config.display_name.clone()),
            );
            if self.config.provider != self.config.display_name {
                header = header.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(p.alias_label_tertiary)
                        .child(self.config.provider.clone()),
                );
            }
            root = root.child(header);
        }

        if self.layout == EditorLayout::Unknown {
            root = root.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_label_tertiary)
                    .child(format!(
                        "{} ({})",
                        copy.text("advancedHint"),
                        self.config.namespace.ns
                    )),
            );
        } else {
            root = root.child(self.curated(cx));
        }

        if let Some(failure) = &self.failure {
            root = root.child(error(failure.clone(), cx));
        }

        if !self.config.credential_only
            && let Some((index, key)) = self.model_failure()
        {
            root = root.child(Self::hint_paragraph(
                format!("{} {}: {}", copy.text("model"), index + 1, copy.text(key)),
                HintStyle::Hint,
                cx,
            ));
        }

        // A closed fold hides the fields, so a refused stored policy still
        // explains a disabled Apply.
        if !self.customized_open
            && !self.config.credential_only
            && let Some(retry) = &self.retry
            && let Some(failure) = retry.read(cx).failure(copy)
        {
            root = root.child(error(failure.message, cx));
        }

        // Footer actions.
        let retry_failure = self
            .retry
            .as_ref()
            .and_then(|retry| retry.read(cx).failure(copy));
        let model_failure = if self.config.credential_only {
            None
        } else {
            self.model_failure()
        };
        let submit_disabled = disabled
            || self.layout == EditorLayout::Unknown
            || model_failure.is_some()
            || retry_failure.is_some()
            || shown_key_failure.is_some()
            || (self.config.credential_required && key_value.is_empty());
        let cancel_label = if removed {
            "close"
        } else {
            self.config.cancel_label_key.as_deref().unwrap_or("cancel")
        };
        let submit_label = self.config.submit_label_key.as_deref().unwrap_or("apply");
        let busy_label = self
            .config
            .submit_busy_label_key
            .as_deref()
            .unwrap_or("applying");
        let cancel = cx.weak_entity();
        let submit = cx.weak_entity();
        let footer = editor_footer(
            copy,
            (cancel_label, submit_label, busy_label),
            self.busy,
            submit_disabled,
            [
                (
                    &self.footer[0],
                    Rc::new(move |_, cx| {
                        let _ = cancel.update(cx, |_, cx| {
                            cx.emit(ProviderEditorEvent::Close(false));
                        });
                    }),
                ),
                (
                    &self.footer[1],
                    Rc::new(move |_, cx| {
                        let _ = submit.update(cx, |view, cx| view.apply(cx));
                    }),
                ),
            ],
            cx,
        );
        if self.config.credential_only {
            root = root.child(div().mt(px(12.)).child(footer));
        } else {
            root = root.child(footer);
        }
        root
    }
}

impl ProviderEditor {
    /// The curated fields of one known adapter family.
    fn curated(&mut self, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let disabled = self.disabled();
        let owns_identity = self.layout == EditorLayout::PiAi && self.config.declared;
        let fallback_base_url = string_at(self.schema.as_ref(), self.fallback(), "baseURL");
        let base_url_effective = fallback_base_url
            .map(str::to_owned)
            .or_else(|| self.config.default_base_url.clone());
        let endpoint_env = self.config.base_url_env.clone().unwrap_or_default();
        let probe_api = self.probe_api();

        let mut body = div().flex().flex_col().gap(px(14.)).min_w(px(0.));

        // ---- The credential field ----
        let keyless_native = self
            .native_auth_in_effect()
            .is_some_and(|auth| auth.env.is_empty() && auth.oauth);
        if !keyless_native {
            let key_text = self.key_text(cx).to_owned();
            let key_value = key_text.trim().to_owned();
            let protocol_needs_key_here = self.layout == EditorLayout::PiAi
                && protocol_needs_key(probe_api.as_deref())
                && string_at(self.schema.as_ref(), Some(&self.draft), "apiKeyEnv").is_none()
                && string_at(self.schema.as_ref(), self.fallback(), "apiKeyEnv").is_none();
            let protocol_key_missing = protocol_needs_key_here && key_value.is_empty();
            let key_failure = api_key_failure(&key_text).map(|failure| failure.copy_key());
            let credential_required_failure =
                (self.config.credential_required && !key_text.is_empty() && key_value.is_empty())
                    || protocol_key_missing;
            let shown_key_failure = if credential_required_failure {
                Some("keyRequired")
            } else {
                key_failure
            };

            let visible = self.visible_refs();
            let key_hint = visible.first().cloned();
            let key_placeholder = if key_hint.is_none() || self.config.credential_required {
                copy.text("keyPlaceholder")
            } else {
                copy.text("keyPlaceholderFallback").replacen(
                    "{hint}",
                    key_hint.as_deref().unwrap_or_default(),
                    1,
                )
            };
            let removed = self
                .key_removal
                .as_ref()
                .is_some_and(|removal| removal.removed);
            self.key.update(cx, |key, cx| {
                key.configure(
                    key_placeholder,
                    disabled || removed,
                    shown_key_failure.is_some() && !protocol_key_missing,
                    cx,
                )
            });

            // The field label row, with the environment help affordance.
            let mut label_row = div().flex().items_center().gap(px(10.)).child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("keyInput")),
            );
            if !visible.is_empty() {
                let tip = copy
                    .text("keyHelp")
                    .replacen("{env}", &visible.join(" / "), 1);
                let help = tooltip(
                    control(copy.text("authHelp"), &self.help, false, cx, |_, _| {})
                        .size(px(16.))
                        .rounded(px(radius::PILL))
                        .border(px(0.5))
                        .border_color(p.alias_border_l3)
                        .text_color(p.alias_label_tertiary)
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .child("?"),
                    tip,
                );
                label_row = label_row.child(help);
            }

            let mut key_field = div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .gap(px(6.))
                .child(label_row)
                .child(self.key.clone());
            if let Some((text, style)) = self.credential_hint(cx) {
                key_field = key_field.child(Self::hint_paragraph(text, style, cx));
            }
            // A key the protocol requires is a requirement still to meet, not a fault.
            if let Some(failure) = shown_key_failure {
                let style = if protocol_key_missing {
                    HintStyle::Hint
                } else {
                    HintStyle::Notice
                };
                if protocol_key_missing {
                    key_field =
                        key_field.child(Self::hint_paragraph(copy.text(failure), style, cx));
                } else {
                    key_field = key_field.child(error(copy.text(failure), cx));
                }
            }
            body = body.child(key_field);
        }

        if self.config.credential_only {
            return body;
        }

        // ---- The collapsed custom settings ----
        let mut customized = div()
            .flex()
            .flex_col()
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .pt(px(10.));

        let chevron = if self.customized_open {
            icon("chevron-down-outline")
        } else {
            icon("chevron-right-outline")
        };
        let summary = control(
            copy.text("customized"),
            &self.customized_toggle,
            false,
            cx,
            {
                let view = cx.weak_entity();
                move |_, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.customized_open = !view.customized_open;
                        cx.notify();
                    });
                }
            },
        )
        .gap(px(6.))
        .justify_start()
        .px(px(4.))
        .py(px(2.))
        .ml(px(-4.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_secondary)
        .hover(move |s| s.text_color(p.alias_label_primary))
        .child(chevron.size(12.).color(p.alias_label_secondary))
        .child(copy.text("customized"));
        customized = customized.child(div().flex().child(summary));

        if self.customized_open {
            let mut fold = div().flex().flex_col().gap(px(12.)).pt(px(12.));

            // The hand-declared route's own identity fields.
            if owns_identity {
                let placeholder = self
                    .config
                    .namespace
                    .base
                    .as_ref()
                    .and_then(|base| self.schema.get_path(base, &self.config.settings_path))
                    .and_then(|profile| {
                        string_at(self.schema.as_ref(), Some(profile), "displayName")
                    })
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.config.provider.clone());
                self.display_name.update(cx, |input, cx| {
                    input.configure(placeholder, disabled, false, false, cx)
                });
                fold = fold.child(super::controls::field(
                    copy.text("customDisplayName"),
                    self.display_name.clone(),
                    cx,
                ));
            }

            // The endpoint input and its environment hint.
            let placeholder = if self.layout == EditorLayout::Deepseek {
                copy.text("deepSeekBaseUrl")
            } else if base_url_effective.is_none() {
                copy.text(if endpoint_env.is_empty() {
                    "baseUrlDefault"
                } else {
                    "baseUrlConfigured"
                })
            } else {
                copy.text("baseUrlPlaceholder").replacen(
                    "{url}",
                    base_url_effective.as_deref().unwrap_or_default(),
                    1,
                )
            };
            self.base_url.update(cx, |input, cx| {
                input.configure(placeholder, disabled, false, false, cx)
            });
            let mut url_field =
                super::controls::field(copy.text("baseUrl"), self.base_url.clone(), cx);
            if let Some(hint) = self.endpoint_hint(copy, base_url_effective.as_deref()) {
                url_field = url_field.child(Self::hint_paragraph(hint, HintStyle::Hint, cx));
            }
            fold = fold.child(url_field);

            // The protocol select sits beside the endpoint it describes.
            if owns_identity {
                let protocols =
                    protocol_choices(Some(&self.config.namespace), self.schema.as_ref());
                let locale = copy.0;
                let mut options: Vec<(String, String)> = Vec::new();
                if probe_api.is_none() {
                    options.push((String::new(), copy.text("customApiUnset")));
                }
                for choice in &protocols {
                    options.push((choice.clone(), protocol_label(locale, choice).to_owned()));
                }
                self.api.update(cx, |select, cx| {
                    select.configure(probe_api.clone().unwrap_or_default(), options, disabled, cx)
                });
                fold = fold.child(super::controls::field(
                    copy.text("customApi"),
                    self.api.clone(),
                    cx,
                ));
            }

            // The retry policy editor validates itself against the schema.
            if let Some(retry) = &self.retry {
                let mut path = self.config.settings_path.clone();
                path.push("retryPolicy".into());
                let inherited = self
                    .config
                    .namespace
                    .base
                    .as_ref()
                    .and_then(|base| self.schema.get_path(base, &path))
                    .cloned();
                retry.update(cx, |retry, cx| {
                    retry.configure(inherited, disabled, true, cx)
                });
                fold = fold.child(retry.clone());
            }

            // The model catalog of the family.
            match &self.catalog {
                Some(Catalog::Deepseek(editor)) => {
                    let number = |key: &str| {
                        self.schema
                            .get_path(&self.draft, &[key.into()])
                            .and_then(Value::as_f64)
                    };
                    let fallback_number = |key: &str| {
                        self.fallback()
                            .and_then(|fallback| self.schema.get_path(fallback, &[key.into()]))
                            .and_then(Value::as_f64)
                    };
                    editor.update(cx, |editor, cx| {
                        editor.configure(
                            CatalogOptions {
                                input_field: InputField::DeepSeek,
                                default_context_window: fallback_number("defaultContextWindow"),
                                default_max_tokens: fallback_number("maxTokens"),
                                reasoning_levels: Vec::new(),
                                reasoning_levels_only: false,
                                disabled,
                            },
                            cx,
                        )
                    });
                    let _ = number;
                    fold = fold.child(editor.clone());
                }
                Some(Catalog::PiAi(editor)) => {
                    let (levels, levels_only) = self.reasoning();
                    let probe_base_url =
                        string_at(self.schema.as_ref(), Some(&self.draft), "baseURL")
                            .or_else(|| string_at(self.schema.as_ref(), self.fallback(), "baseURL"))
                            .map(str::to_owned);
                    let key_value = self.key_text(cx).trim().to_owned();
                    let probe = crate::units::u150a::ProbeTarget {
                        settings_ns: self.config.namespace.ns.clone(),
                        provider: Some(self.config.provider.clone()),
                        base_url: probe_base_url,
                        api: probe_api.clone(),
                        api_key: (!key_value.is_empty()).then_some(key_value),
                    };
                    let probe_blocked: Option<&'static str> = if self.key_removal.is_some() {
                        Some("keyRemovePending")
                    } else {
                        let key_text = self.key_text(cx).to_owned();
                        let key_value = key_text.trim().to_owned();
                        let protocol_needs_key_here = self.layout == EditorLayout::PiAi
                            && protocol_needs_key(probe_api.as_deref())
                            && string_at(self.schema.as_ref(), Some(&self.draft), "apiKeyEnv")
                                .is_none()
                            && string_at(self.schema.as_ref(), self.fallback(), "apiKeyEnv")
                                .is_none();
                        let protocol_key_missing = protocol_needs_key_here && key_value.is_empty();
                        let required = (self.config.credential_required
                            && !key_text.is_empty()
                            && key_value.is_empty())
                            || protocol_key_missing;
                        if required {
                            Some("keyRequired")
                        } else {
                            api_key_failure(&key_text).map(|failure| failure.copy_key())
                        }
                    };
                    let default_input = self
                        .fallback()
                        .and_then(|fallback| {
                            self.schema.get_path(fallback, &["defaultInput".into()])
                        })
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| item.as_str().map(str::to_owned))
                                .collect::<Vec<_>>()
                        });
                    editor.update(cx, |editor, cx| {
                        editor.configure(
                            ModelListOptions {
                                catalog_provider: (!self.config.declared)
                                    .then(|| self.config.provider.clone()),
                                reasoning_levels: levels,
                                reasoning_levels_only: levels_only,
                                default_input,
                                probe,
                                probe_blocked,
                                disabled,
                            },
                            cx,
                        )
                    });
                    fold = fold.child(editor.clone());
                }
                None => {}
            }

            customized = customized.child(fold);
        }

        body.child(customized)
    }
}
