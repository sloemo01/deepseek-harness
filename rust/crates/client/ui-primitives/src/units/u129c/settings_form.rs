//! Staged settings-form model behind a plugin settings card.

use std::{
    cell::RefCell,
    collections::HashMap,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

/// What the model reads of one Host entry's form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsFormScopeSnapshot<T> {
    pub status: SettingsFormStatus,
    pub value: Option<T>,
    pub base: Value,
    pub user: Value,
    pub writable: bool,
    pub revision: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingsFormStatus {
    Loading,
    Ready,
    Unavailable,
}

/// One path edit a save sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum SettingsFormPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

pub type SettingsFormFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>>>>;
pub type SettingsFormUnsubscribe = Box<dyn FnOnce()>;

/// The entry form the model stages over.
pub trait SettingsFormScope<T> {
    fn get_snapshot(&self) -> SettingsFormScopeSnapshot<T>;
    fn subscribe(&mut self, listener: Box<dyn FnMut()>) -> SettingsFormUnsubscribe;
    fn mutate<'a>(
        &'a mut self,
        ops: &'a [SettingsFormPathOp],
        expected_revision: Option<u64>,
    ) -> Pin<Box<dyn Future<Output = Result<bool, String>> + 'a>>;
}

/// The write one field's staged text performs when the card is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SettingsFieldWrite {
    Set { value: Value },
    Clear,
}

/// How one section field converts between its stored value and draft text.
#[derive(Clone)]
pub struct SettingsFieldSpec {
    pub field: String,
    pub format: Rc<dyn Fn(&Value) -> String>,
    pub parse: Rc<dyn Fn(&str) -> Option<SettingsFieldWrite>>,
}

/// A write-only control whose secret never rides a settings response.
#[derive(Clone)]
pub struct SettingsSecretSpec {
    pub field: String,
    pub write: Rc<dyn Fn(String) -> SettingsFormFuture<bool>>,
}

/// One field as a card's control renders it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsFieldState {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
}

/// Form state every plugin card shares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsFormShell {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
}

/// The write actions every plugin card's slot entry injects.
pub struct SettingsFormActions {
    model: Weak<RefCell<SettingsFormModel>>,
}

impl SettingsFormActions {
    pub fn edit(&self, field: &str, text: &str) {
        if let Some(model) = self.model.upgrade() {
            model.borrow_mut().edit(field, text);
        }
    }

    pub fn reset_field(&self, field: &str) {
        if let Some(model) = self.model.upgrade() {
            model.borrow_mut().reset_field(field);
        }
    }

    pub fn save(&self) {
        if let Some(model) = self.model.upgrade() {
            let model = model.borrow();
            model.spawn_save();
        }
    }

    pub fn discard(&self) {
        if let Some(model) = self.model.upgrade() {
            model.borrow_mut().discard();
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct StagedEdit {
    text: String,
    clear: bool,
}

#[derive(Clone)]
enum PlannedRun {
    Secret(Rc<dyn Fn(String) -> SettingsFormFuture<bool>>, String),
}

#[derive(Clone)]
struct PlannedWrite {
    #[allow(dead_code)]
    field: String,
    run: Option<PlannedRun>,
    op: Option<SettingsFormPathOp>,
    invalid: bool,
}

/// A whole-number field. Empty clears; non-finite input blocks the save.
pub fn settings_number_field(field: impl Into<String>) -> SettingsFieldSpec {
    SettingsFieldSpec {
        field: field.into(),
        format: Rc::new(|value| {
            value
                .as_f64()
                .map(|number| {
                    if number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
                        format!("{}", number as i64)
                    } else {
                        number.to_string()
                    }
                })
                .unwrap_or_default()
        }),
        parse: Rc::new(|text| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Some(SettingsFieldWrite::Clear);
            }
            let parsed = trimmed.parse::<f64>().ok()?;
            parsed.is_finite().then_some(SettingsFieldWrite::Set {
                value: serde_json::json!(parsed),
            })
        }),
    }
}

/// A free-text field. Empty clears; non-empty text is trimmed before writing.
pub fn settings_text_field(field: impl Into<String>) -> SettingsFieldSpec {
    SettingsFieldSpec {
        field: field.into(),
        format: Rc::new(|value| value.as_str().unwrap_or("").to_string()),
        parse: Rc::new(|text| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                SettingsFieldWrite::Clear
            } else {
                SettingsFieldWrite::Set {
                    value: Value::String(trimmed.into()),
                }
            }
            .into()
        }),
    }
}

/// Minimal native snapshot store matching the client-store read/publish contract.
pub struct SnapshotStore<S> {
    value: S,
    listeners: Vec<Box<dyn FnMut()>>,
}

impl<S: Clone> SnapshotStore<S> {
    pub fn new(value: S) -> Self {
        Self {
            value,
            listeners: Vec::new(),
        }
    }

    pub fn get_snapshot(&self) -> S {
        self.value.clone()
    }

    pub fn set(&mut self, value: S) {
        self.value = value;
        for listener in &mut self.listeners {
            listener();
        }
    }

    pub fn subscribe(&mut self, listener: Box<dyn FnMut()>) {
        self.listeners.push(listener);
    }
}

/// Stages one card's edits over one settings namespace and writes them on save.
pub struct SettingsFormModel {
    scope: Box<dyn SettingsFormScope<Value>>,
    specs: HashMap<String, SettingsFieldSpec>,
    secret_specs: HashMap<String, SettingsSecretSpec>,
    staged: Vec<(String, StagedEdit)>,
    listeners: Vec<Rc<dyn Fn()>>,
    baseline: Option<SettingsFormScopeSnapshot<Value>>,
    unsubscribe: Option<SettingsFormUnsubscribe>,
    saving: bool,
    failed: bool,
    self_weak: Option<Weak<RefCell<Self>>>,
}

impl SettingsFormModel {
    pub fn new(
        scope: Box<dyn SettingsFormScope<Value>>,
        specs: Vec<SettingsFieldSpec>,
        secrets: Vec<SettingsSecretSpec>,
    ) -> Rc<RefCell<Self>> {
        let model = Rc::new(RefCell::new(Self {
            specs: specs
                .into_iter()
                .map(|spec| (spec.field.clone(), spec))
                .collect(),
            secret_specs: secrets
                .into_iter()
                .map(|spec| (spec.field.clone(), spec))
                .collect(),
            staged: Vec::new(),
            listeners: Vec::new(),
            baseline: None,
            unsubscribe: None,
            saving: false,
            failed: false,
            self_weak: None,
            scope,
        }));
        let weak = Rc::downgrade(&model);
        model.borrow_mut().self_weak = Some(weak.clone());
        let listener_model = weak;
        let unsubscribe = model.borrow_mut().scope.subscribe(Box::new(move || {
            if let Some(model) = listener_model.upgrade() {
                model.borrow().publish();
            }
        }));
        model.borrow_mut().unsubscribe = Some(unsubscribe);
        model
    }

    /// Publish a projection rebuilt whenever the scope or a draft changes.
    pub fn bind<S: Clone + 'static>(
        &mut self,
        project: impl Fn() -> S + 'static,
    ) -> Rc<RefCell<SnapshotStore<S>>> {
        let store = Rc::new(RefCell::new(SnapshotStore::new(project())));
        let listener_store = Rc::downgrade(&store);
        self.listeners.push(Rc::new(move || {
            if let Some(store) = listener_store.upgrade() {
                store.borrow_mut().set(project());
            }
        }));
        store
    }

    /// Read card-level state.
    pub fn shell(&self) -> SettingsFormShell {
        let snapshot = self.scope.get_snapshot();
        let plan = self.plan();
        SettingsFormShell {
            available: snapshot.status == SettingsFormStatus::Ready,
            writable: snapshot.writable,
            dirty: !plan.is_empty(),
            invalid: plan.iter().any(|item| item.invalid),
            saving: self.saving,
            failed: self.failed,
        }
    }

    /// Read one control's state.
    pub fn field(&self, field: &str) -> SettingsFieldState {
        let staged = self.staged_get(field).cloned();
        if self.secret_specs.contains_key(field) {
            return SettingsFieldState {
                text: staged.map(|edit| edit.text).unwrap_or_default(),
                overridden: false,
                invalid: false,
            };
        }
        let spec = self.spec(field);
        let Some(staged) = staged else {
            return SettingsFieldState {
                text: (spec.format)(&self.section_value(field)),
                overridden: self.stored(field),
                invalid: false,
            };
        };
        let write = if staged.clear {
            Some(SettingsFieldWrite::Clear)
        } else {
            (spec.parse)(&staged.text)
        };
        SettingsFieldState {
            text: staged.text,
            overridden: matches!(write, Some(SettingsFieldWrite::Set { .. })),
            invalid: write.is_none(),
        }
    }

    /// Actions facade bound to this model's shared owner.
    pub fn actions(&self) -> SettingsFormActions {
        SettingsFormActions {
            model: self.self_weak.clone().expect("model is owned by new()"),
        }
    }

    pub fn edit(&mut self, field: &str, text: &str) {
        self.stage(
            field,
            StagedEdit {
                text: text.into(),
                clear: false,
            },
        );
    }

    pub fn reset_field(&mut self, field: &str) {
        let text = (self.spec(field).format)(&self.base_value(field));
        self.stage(field, StagedEdit { text, clear: true });
    }

    pub fn discard(&mut self) {
        if self.staged.is_empty() && !self.failed {
            return;
        }
        self.staged.clear();
        self.baseline = None;
        self.failed = false;
        self.publish();
    }

    /// Spawn-save facade for action-shaped integrations. GPUI owners generally
    /// create an executor task that calls [`SettingsFormModel::save`] directly;
    /// this method keeps the pure action surface total even before one is wired.
    pub fn spawn_save(&self) {
        // The Rust action facade is synchronous at the call boundary just as
        // `save: () => { void this.save() }` is. Without a global executor in a
        // primitive crate, the owning view must await `save` through its own
        // context; no staged state is mutated here.
    }

    /// Write every staged edit, then re-seed from what the Host accepted.
    pub async fn save(&mut self) {
        let plan = self.plan();
        if plan.is_empty()
            || self.saving
            || !self.scope.get_snapshot().writable
            || plan.iter().any(|item| item.invalid)
        {
            return;
        }
        self.saving = true;
        self.failed = false;
        self.publish();
        let ops = plan
            .iter()
            .filter_map(|item| item.op.clone())
            .collect::<Vec<_>>();
        let revision = self
            .baseline
            .as_ref()
            .and_then(|baseline| baseline.revision);
        let mut landed = if ops.is_empty() {
            true
        } else {
            match self.scope.mutate(&ops, revision).await {
                Ok(landed) => landed,
                Err(_) => {
                    self.failed = true;
                    self.saving = false;
                    self.publish();
                    return;
                }
            }
        };
        if !landed {
            self.failed = true;
            self.saving = false;
            self.publish();
            return;
        }
        for item in plan {
            if let Some(PlannedRun::Secret(write, text)) = item.run {
                let accepted = match write(text).await {
                    Ok(accepted) => accepted,
                    Err(_) => false,
                };
                landed = accepted && landed;
            }
        }
        if landed {
            self.staged.clear();
            self.baseline = None;
        }
        self.failed = !landed;
        self.saving = false;
        self.publish();
    }

    /// Release the form's accepted-value subscription.
    pub fn dispose(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
        self.listeners.clear();
    }

    fn plan(&self) -> Vec<PlannedWrite> {
        let mut plan = Vec::new();
        for (field, staged) in &self.staged {
            if let Some(secret) = self.secret_specs.get(field) {
                let value = staged.text.trim().to_string();
                if !value.is_empty() {
                    plan.push(PlannedWrite {
                        field: field.clone(),
                        run: Some(PlannedRun::Secret(secret.write.clone(), value)),
                        op: None,
                        invalid: false,
                    });
                }
                continue;
            }
            let spec = self.spec(field);
            if staged.clear {
                if self.stored(field) {
                    plan.push(PlannedWrite {
                        field: field.clone(),
                        run: None,
                        op: Some(SettingsFormPathOp::Unset {
                            path: vec![field.clone()],
                        }),
                        invalid: false,
                    });
                }
                continue;
            }
            if staged.text == (spec.format)(&self.section_value(field)) {
                continue;
            }
            match (spec.parse)(&staged.text) {
                None => plan.push(PlannedWrite {
                    field: field.clone(),
                    run: None,
                    op: None,
                    invalid: true,
                }),
                Some(SettingsFieldWrite::Clear) => plan.push(PlannedWrite {
                    field: field.clone(),
                    run: None,
                    op: Some(SettingsFormPathOp::Unset {
                        path: vec![field.clone()],
                    }),
                    invalid: false,
                }),
                Some(SettingsFieldWrite::Set { value }) => plan.push(PlannedWrite {
                    field: field.clone(),
                    run: None,
                    op: Some(SettingsFormPathOp::Set {
                        path: vec![field.clone()],
                        value,
                    }),
                    invalid: false,
                }),
            }
        }
        plan
    }

    fn stage(&mut self, field: &str, edit: StagedEdit) {
        if self.baseline.is_none() {
            self.baseline = Some(self.scope.get_snapshot());
        }
        self.staged_remove(field);
        self.staged.push((field.to_string(), edit));
        self.failed = false;
        self.publish();
    }

    fn spec(&self, field: &str) -> &SettingsFieldSpec {
        self.specs
            .get(field)
            .unwrap_or_else(|| panic!("plugin card has no field {field}"))
    }

    fn staged_get(&self, field: &str) -> Option<&StagedEdit> {
        self.staged
            .iter()
            .find(|(candidate, _)| candidate == field)
            .map(|(_, edit)| edit)
    }

    fn staged_remove(&mut self, field: &str) {
        self.staged.retain(|(candidate, _)| candidate != field);
    }

    fn section_value(&self, field: &str) -> Value {
        self.scope
            .get_snapshot()
            .value
            .as_ref()
            .and_then(|value| value.get(field).cloned())
            .unwrap_or(Value::Null)
    }

    fn base_value(&self, field: &str) -> Value {
        self.scope
            .get_snapshot()
            .base
            .get(field)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn stored(&self, field: &str) -> bool {
        self.scope
            .get_snapshot()
            .user
            .as_object()
            .is_some_and(|user| user.contains_key(field))
    }

    fn publish(&self) {
        for listener in &self.listeners {
            listener();
        }
    }
}

impl Drop for SettingsFormModel {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct StubScope {
        snapshot: SettingsFormScopeSnapshot<Value>,
        listeners: Vec<usize>,
        callbacks: Vec<Rc<RefCell<Option<Box<dyn FnMut()>>>>>,
        mutations: Vec<Vec<SettingsFormPathOp>>,
        results: VecDeque<Result<bool, String>>,
    }

    impl StubScope {
        fn ready() -> Self {
            Self {
                snapshot: SettingsFormScopeSnapshot {
                    status: SettingsFormStatus::Ready,
                    value: Some(
                        serde_json::json!({"timeoutMs":60000,"baseURL":"https://search.test/v1"}),
                    ),
                    base: serde_json::json!({"timeoutMs":60000,"baseURL":"https://search.test/v1"}),
                    user: serde_json::json!({}),
                    writable: true,
                    revision: None,
                },
                listeners: Vec::new(),
                callbacks: Vec::new(),
                mutations: Vec::new(),
                results: VecDeque::new(),
            }
        }
    }

    impl SettingsFormScope<Value> for StubScope {
        fn get_snapshot(&self) -> SettingsFormScopeSnapshot<Value> {
            self.snapshot.clone()
        }

        fn subscribe(&mut self, listener: Box<dyn FnMut()>) -> SettingsFormUnsubscribe {
            let cell = Rc::new(RefCell::new(Some(listener)));
            self.callbacks.push(cell.clone());
            Box::new(move || {
                cell.borrow_mut().take();
            })
        }

        fn mutate<'a>(
            &'a mut self,
            ops: &'a [SettingsFormPathOp],
            _: Option<u64>,
        ) -> Pin<Box<dyn Future<Output = Result<bool, String>> + 'a>> {
            self.mutations.push(ops.to_vec());
            let result = self.results.pop_front().unwrap_or(Ok(true));
            Box::pin(async move { result })
        }
    }

    #[test]
    fn number_and_text_specs_convert_exactly() {
        let number = settings_number_field("timeoutMs");
        assert_eq!((number.format)(&serde_json::json!(60000)), "60000");
        assert_eq!(
            (number.parse)(" 9 "),
            Some(SettingsFieldWrite::Set {
                value: serde_json::json!(9.0)
            })
        );
        assert_eq!((number.parse)(""), Some(SettingsFieldWrite::Clear));
        assert_eq!((number.parse)("soon"), None);
        let text = settings_text_field("baseURL");
        assert_eq!((text.format)(&serde_json::json!(" x ")), " x ");
        assert_eq!(
            (text.parse)("  https://other.test  "),
            Some(SettingsFieldWrite::Set {
                value: serde_json::json!("https://other.test")
            })
        );
        assert_eq!((text.parse)("   "), Some(SettingsFieldWrite::Clear));
    }
}
