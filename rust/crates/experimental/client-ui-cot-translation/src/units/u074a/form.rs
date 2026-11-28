//! Staged translation preferences using the shared Plugins form model.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use super::types::{CotTranslationPreferences, parse_provider, valid_language_preference};

/// Small snapshot-store implementation with the browser store's synchronous
/// replacement notification semantics.
pub struct SnapshotStore<T> {
    snapshot: Arc<Mutex<T>>,
    listeners: Arc<Mutex<HashMap<usize, Arc<dyn Fn() + Send + Sync>>>>,
    next_listener: Arc<Mutex<usize>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            snapshot: self.snapshot.clone(),
            listeners: self.listeners.clone(),
            next_listener: self.next_listener.clone(),
        }
    }
}

impl<T: Clone + Send + 'static> SnapshotStore<T> {
    pub fn new(snapshot: T) -> Self {
        Self {
            snapshot: Arc::new(Mutex::new(snapshot)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: Arc::new(Mutex::new(0)),
        }
    }

    pub fn get_snapshot(&self) -> T {
        self.snapshot.lock().expect("snapshot poisoned").clone()
    }

    /// Replace the snapshot and synchronously publish that replacement.
    pub fn set(&self, value: T) {
        *self.snapshot.lock().expect("snapshot poisoned") = value;
        let listeners: Vec<Arc<dyn Fn() + Send + Sync>> = self
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }

    /// Observe replacements. The returned closure removes exactly this listener.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() + Send + Sync {
        let id = {
            let mut next = self.next_listener.lock().expect("snapshot ids poisoned");
            let id = *next;
            *next += 1;
            id
        };
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, listener);
        let listeners = self.listeners.clone();
        move || {
            listeners
                .lock()
                .expect("snapshot listeners poisoned")
                .remove(&id);
        }
    }

    pub fn listener_count(&self) -> usize {
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .len()
    }
}

/// What the model reads of one Host entry's form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsFormScopeSnapshot {
    pub status: SettingsFormStatus,
    pub value: Option<CotTranslationPreferences>,
    pub base: Value,
    pub user: Value,
    pub writable: bool,
    pub revision: Option<u64>,
}

impl Default for SettingsFormScopeSnapshot {
    fn default() -> Self {
        Self {
            status: SettingsFormStatus::Loading,
            value: None,
            base: Value::Null,
            user: Value::Null,
            writable: false,
            revision: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingsFormStatus {
    Loading,
    Ready,
    Unavailable,
}

/// One path edit a save sends, as the shared configuration form's `mutate` accepts it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum SettingsFormPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

pub type ScopeUnsubscribe = Box<dyn FnOnce() + Send + Sync>;

/// The entry form the model stages over.
#[async_trait]
pub trait SettingsFormScope: Send + Sync {
    fn get_snapshot(&self) -> SettingsFormScopeSnapshot;
    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> ScopeUnsubscribe;
    async fn mutate(
        &self,
        ops: Vec<SettingsFormPathOp>,
        expected_revision: Option<u64>,
    ) -> Result<bool, String>;
}

/// The write one field's staged text performs when the card is saved.
#[derive(Clone, Debug, PartialEq)]
enum SettingsFieldWrite {
    Set(Value),
    Clear,
}

/// One field as a card's control renders it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsFieldState {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
}

/// Form state every plugin card shares.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsFormShell {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
}

/// Current drafts and the shared form status.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationFormState {
    #[serde(flatten)]
    pub shell: SettingsFormShell,
    pub provider: SettingsFieldState,
    #[serde(rename = "targetLanguage")]
    pub target_language: SettingsFieldState,
}

/// Registration-side form observable plus its owning actions.
pub struct TranslationFormInjected {
    pub translation_form: SnapshotStore<TranslationFormState>,
    pub form: Arc<TranslationPreferencesForm>,
}

#[derive(Clone, Debug)]
struct StagedEdit {
    text: String,
    clear: bool,
}

#[derive(Clone, Debug)]
struct PlannedWrite {
    op: Option<SettingsFormPathOp>,
    invalid: bool,
}

#[derive(Clone, Debug, Default)]
struct FormInner {
    staged: Vec<(&'static str, StagedEdit)>,
    baseline: Option<SettingsFormScopeSnapshot>,
    saving: bool,
    failed: bool,
}

/// Stages provider and language edits until the reader saves them.
pub struct TranslationPreferencesForm {
    scope: Arc<dyn SettingsFormScope>,
    inner: Mutex<FormInner>,
    state: SnapshotStore<TranslationFormState>,
    unsubscribe: Mutex<Option<ScopeUnsubscribe>>,
}

impl TranslationPreferencesForm {
    /// Build a form and subscribe it to accepted-preference replacements.
    pub fn new(scope: Arc<dyn SettingsFormScope>) -> Arc<Self> {
        let form = Arc::new(Self {
            scope,
            inner: Mutex::new(FormInner::default()),
            state: SnapshotStore::new(TranslationFormState::default()),
            unsubscribe: Mutex::new(None),
        });
        let weak: Weak<Self> = Arc::downgrade(&form);
        let unsubscribe = form.scope.subscribe(Arc::new(move || {
            if let Some(form) = weak.upgrade() {
                form.refresh();
            }
        }));
        *form.unsubscribe.lock().expect("form unsubscribe poisoned") = Some(unsubscribe);
        form.refresh();
        form
    }

    /// Build the registration face for the preferences form.
    pub fn inject(self: &Arc<Self>) -> TranslationFormInjected {
        TranslationFormInjected {
            translation_form: self.state.clone(),
            form: self.clone(),
        }
    }

    pub fn state_store(&self) -> SnapshotStore<TranslationFormState> {
        self.state.clone()
    }

    /// Stage draft text for one field.
    pub fn edit(&self, field: &str, text: impl Into<String>) {
        let field = named_field(field);
        self.stage(
            field,
            StagedEdit {
                text: text.into(),
                clear: false,
            },
        );
    }

    /// Stage a clear, so saving lets the field re-inherit the composition layer.
    pub fn reset_field(&self, field: &str) {
        let field = named_field(field);
        let text = self.format_base(field);
        self.stage(field, StagedEdit { text, clear: true });
    }

    /// Drop every staged edit.
    pub fn discard(&self) {
        let should_publish = {
            let mut inner = self.inner.lock().expect("form state poisoned");
            let should_publish = !inner.staged.is_empty() || inner.failed;
            if should_publish {
                inner.staged.clear();
                inner.baseline = None;
                inner.failed = false;
            }
            should_publish
        };
        if should_publish {
            self.refresh();
        }
    }

    /// Write every staged edit, then re-seed from what the Host accepted.
    pub async fn save(&self) {
        let (plan, baseline_revision) = {
            let inner = self.inner.lock().expect("form state poisoned");
            if inner.saving {
                return;
            }
            let snapshot = self.scope.get_snapshot();
            let plan = plan(&inner, &snapshot);
            if plan.is_empty() || !snapshot.writable || plan.iter().any(|item| item.invalid) {
                return;
            }
            (plan, inner.baseline.as_ref().and_then(|base| base.revision))
        };
        {
            let mut inner = self.inner.lock().expect("form state poisoned");
            inner.saving = true;
            inner.failed = false;
        }
        self.refresh();
        let ops: Vec<SettingsFormPathOp> = plan.iter().filter_map(|item| item.op.clone()).collect();
        let outcome = self.scope.mutate(ops, baseline_revision).await;
        match outcome {
            Ok(true) => {
                let mut inner = self.inner.lock().expect("form state poisoned");
                inner.staged.clear();
                inner.baseline = None;
                inner.failed = false;
                inner.saving = false;
            }
            Ok(false) | Err(_) => {
                let mut inner = self.inner.lock().expect("form state poisoned");
                inner.failed = true;
                inner.saving = false;
            }
        }
        self.refresh();
    }

    /// Release the accepted-preference subscription.
    pub fn dispose(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe
            .lock()
            .expect("form unsubscribe poisoned")
            .take()
        {
            unsubscribe();
        }
    }

    fn stage(&self, field: &'static str, edit: StagedEdit) {
        {
            let mut inner = self.inner.lock().expect("form state poisoned");
            if inner.baseline.is_none() {
                inner.baseline = Some(self.scope.get_snapshot());
            }
            if let Some((_, existing)) = inner.staged.iter_mut().find(|(name, _)| *name == field) {
                *existing = edit;
            } else {
                inner.staged.push((field, edit));
            }
            inner.failed = false;
        }
        self.refresh();
    }

    fn refresh(&self) {
        let snapshot = self.scope.get_snapshot();
        let inner = self.inner.lock().expect("form state poisoned").clone();
        let shell = shell(&inner, &snapshot);
        let provider = field_state("provider", &inner, &snapshot);
        let target_language = field_state("targetLanguage", &inner, &snapshot);
        drop(inner);
        self.state.set(TranslationFormState {
            shell,
            provider,
            target_language,
        });
    }

    fn format_base(&self, field: &str) -> String {
        format_field(field, self.scope.get_snapshot().base.get(field))
    }
}

fn named_field(field: &str) -> &'static str {
    match field {
        "provider" => "provider",
        "targetLanguage" | "target_language" => "targetLanguage",
        _ => panic!("plugin card has no field {field}"),
    }
}

fn stored(snapshot: &SettingsFormScopeSnapshot, field: &str) -> bool {
    snapshot
        .user
        .as_object()
        .is_some_and(|user| user.contains_key(field))
}

fn format_field(field: &str, value: Option<&Value>) -> String {
    match (field, value) {
        ("provider", Some(Value::String(provider))) => provider.clone(),
        ("targetLanguage", Some(Value::String(language))) => language.clone(),
        _ => String::new(),
    }
}

fn section_format(snapshot: &SettingsFormScopeSnapshot, field: &str) -> String {
    if let Some(value) = &snapshot.value {
        return match field {
            "provider" => value.provider.as_str().to_owned(),
            "targetLanguage" => value.target_language.clone(),
            _ => String::new(),
        };
    }
    String::new()
}

fn parse_field(field: &str, text: &str) -> Option<SettingsFieldWrite> {
    let trimmed = text.trim();
    match field {
        "provider" => {
            if trimmed.is_empty() {
                Some(SettingsFieldWrite::Clear)
            } else {
                parse_provider(trimmed)
                    .map(|provider| SettingsFieldWrite::Set(json!(provider.as_str())))
            }
        }
        "targetLanguage" => {
            valid_language_preference(trimmed).then(|| SettingsFieldWrite::Set(json!(trimmed)))
        }
        _ => panic!("plugin card has no field {field}"),
    }
}

fn field_state(
    field: &'static str,
    inner: &FormInner,
    snapshot: &SettingsFormScopeSnapshot,
) -> SettingsFieldState {
    let Some((_, staged)) = inner.staged.iter().find(|(name, _)| *name == field) else {
        return SettingsFieldState {
            text: section_format(snapshot, field),
            overridden: stored(snapshot, field),
            invalid: false,
        };
    };
    let write = if staged.clear {
        Some(SettingsFieldWrite::Clear)
    } else {
        parse_field(field, &staged.text)
    };
    SettingsFieldState {
        text: staged.text.clone(),
        overridden: matches!(write, Some(SettingsFieldWrite::Set(_))),
        invalid: write.is_none(),
    }
}

fn shell(inner: &FormInner, snapshot: &SettingsFormScopeSnapshot) -> SettingsFormShell {
    let planned = plan(inner, snapshot);
    SettingsFormShell {
        available: snapshot.status == SettingsFormStatus::Ready,
        writable: snapshot.writable,
        dirty: !planned.is_empty(),
        invalid: planned.iter().any(|item| item.invalid),
        saving: inner.saving,
        failed: inner.failed,
    }
}

fn plan(inner: &FormInner, snapshot: &SettingsFormScopeSnapshot) -> Vec<PlannedWrite> {
    let mut result = Vec::new();
    for (field, staged) in &inner.staged {
        if staged.clear {
            if stored(snapshot, field) {
                result.push(PlannedWrite {
                    op: Some(SettingsFormPathOp::Unset {
                        path: vec![(*field).to_owned()],
                    }),
                    invalid: false,
                });
            }
            continue;
        }
        if staged.text == section_format(snapshot, field) {
            continue;
        }
        match parse_field(field, &staged.text) {
            None => result.push(PlannedWrite {
                op: None,
                invalid: true,
            }),
            Some(SettingsFieldWrite::Clear) => result.push(PlannedWrite {
                op: Some(SettingsFormPathOp::Unset {
                    path: vec![(*field).to_owned()],
                }),
                invalid: false,
            }),
            Some(SettingsFieldWrite::Set(value)) => result.push(PlannedWrite {
                op: Some(SettingsFormPathOp::Set {
                    path: vec![(*field).to_owned()],
                    value,
                }),
                invalid: false,
            }),
        }
    }
    result
}

/// Shared form chrome read from the plugin dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFormLabels {
    pub unavailable: &'static str,
    pub read_only: &'static str,
    pub save_failed: &'static str,
    pub save: &'static str,
    pub saving: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Scope {
        snapshot: Mutex<SettingsFormScopeSnapshot>,
        listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
        mutations: Mutex<Vec<(Vec<SettingsFormPathOp>, Option<u64>)>>,
    }

    impl Scope {
        fn ready() -> Arc<Self> {
            Arc::new(Self {
                snapshot: Mutex::new(SettingsFormScopeSnapshot {
                    status: SettingsFormStatus::Ready,
                    value: Some(CotTranslationPreferences::default()),
                    base: json!({ "provider": "bing", "targetLanguage": "auto" }),
                    user: json!({}),
                    writable: true,
                    revision: Some(7),
                }),
                listeners: Mutex::new(Vec::new()),
                mutations: Mutex::new(Vec::new()),
            })
        }
    }

    #[async_trait]
    impl SettingsFormScope for Scope {
        fn get_snapshot(&self) -> SettingsFormScopeSnapshot {
            self.snapshot.lock().unwrap().clone()
        }
        fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> ScopeUnsubscribe {
            let mut listeners = self.listeners.lock().unwrap();
            listeners.push(listener);
            Box::new(|| {})
        }
        async fn mutate(
            &self,
            ops: Vec<SettingsFormPathOp>,
            expected_revision: Option<u64>,
        ) -> Result<bool, String> {
            self.mutations
                .lock()
                .unwrap()
                .push((ops, expected_revision));
            Ok(true)
        }
    }

    #[tokio::test]
    async fn stages_edits_together_and_saves_in_staging_order() {
        let scope = Scope::ready();
        let form = TranslationPreferencesForm::new(scope.clone());
        form.edit("provider", "google");
        form.edit("targetLanguage", "invalid code!");
        assert!(form.state_store().get_snapshot().shell.invalid);
        assert!(scope.mutations.lock().unwrap().is_empty());
        form.edit("targetLanguage", "zh-Hant");
        form.save().await;
        assert_eq!(
            scope.mutations.lock().unwrap()[0].0,
            vec![
                SettingsFormPathOp::Set {
                    path: vec!["provider".into()],
                    value: json!("google"),
                },
                SettingsFormPathOp::Set {
                    path: vec!["targetLanguage".into()],
                    value: json!("zh-Hant"),
                },
            ]
        );
        assert_eq!(scope.mutations.lock().unwrap()[0].1, Some(7));
    }

    #[test]
    fn reset_previews_inherited_value_and_parse_rejects_bad_provider() {
        let scope = Scope::ready();
        let form = TranslationPreferencesForm::new(scope);
        form.reset_field("provider");
        assert_eq!(form.state_store().get_snapshot().provider.text, "bing");
        form.edit("provider", "unsupported");
        let state = form.state_store().get_snapshot();
        assert!(state.provider.invalid);
        assert!(state.shell.invalid);
    }
}
