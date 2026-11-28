//! Direct-reference script execution contracts and their provider registry.
//!
//! The TypeScript oracle exposes a Cordis service. Rust ownership is explicit:
//! keeping a registration alive is the provider's effect lifetime, disposing it
//! withdraws only that registration, and dropping it performs the same cleanup.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    error::Error as StdError,
    fmt,
    rc::{Rc, Weak},
};

use dsh_prelude::{
    async_trait,
    serde::{self, Deserialize, Serialize},
    serde_json,
    tokio::sync::Notify,
};

/// Identity assigned by the owner of one execution environment.
///
/// This is the runtime representation of the TypeScript `Branded<'ScriptRealmId'>`
/// type. Like the brand, construction carries no string validation.
#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "serde", transparent)]
pub struct ScriptRealmId(String);

impl ScriptRealmId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ScriptRealmId {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl From<String> for ScriptRealmId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for ScriptRealmId {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl From<ScriptRealmId> for String {
    fn from(id: ScriptRealmId) -> Self {
        id.0
    }
}

/// External classic script to load in an execution environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "serde", deny_unknown_fields)]
pub struct ScriptRealmScript {
    pub url: String,
}

/// A directly shared realm binding.
///
/// The oracle passes `unknown` JavaScript values by reference and forbids cloning.
/// Native Rust represents those references as reference-counted opaque values so a
/// realm adapter can retain and downcast exactly the object it was given.
pub type ScriptRealmValue = Rc<dyn Any>;

/// Global names and their shared values.
pub type ScriptRealmBindings = BTreeMap<String, ScriptRealmValue>;

/// Failure rejection used by realm operations.
///
/// JavaScript promises reject with the original object. Rust errors are statically
/// typed, so the closest lossless representation is a cloneable reference to the
/// original error object rather than a flattened message string.
pub type ScriptRealmFailure = Rc<dyn StdError>;

/// Result of one realm operation.
pub type ScriptRealmResult<T> = Result<T, ScriptRealmFailure>;

/// Convert one typed error into the reference-carrying operation failure form.
pub fn realm_failure(error: impl StdError + 'static) -> ScriptRealmFailure {
    Rc::new(error)
}

/// An environment preserving shared object references and synchronous function calls.
#[async_trait(?Send)]
pub trait ScriptRealm {
    /// Identity assigned by this environment's owner.
    fn id(&self) -> &ScriptRealmId;

    /// Expose named values without cloning them or replacing different existing bindings.
    ///
    /// Implementations validate incompatible names before installing any binding and
    /// reject with the original installation failure.
    async fn expose(&self, bindings: ScriptRealmBindings) -> ScriptRealmResult<()>;

    /// Execute an external classic script in this environment.
    ///
    /// The returned result resolves after script loading. Script failure or environment
    /// disposal rejects the operation.
    async fn execute(&self, script: ScriptRealmScript) -> ScriptRealmResult<()>;

    /// Release environment-owned resources without revoking references already handed out.
    ///
    /// Implementations share one cleanup result across repeated calls.
    async fn dispose(&self) -> ScriptRealmResult<()>;
}

impl fmt::Debug for dyn ScriptRealm {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ScriptRealm")
            .field("id", self.id())
            .finish_non_exhaustive()
    }
}

/// Default reason produced when an abort controller is cancelled without an explicit reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbortError;

impl fmt::Display for AbortError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str("This operation was aborted")
    }
}

impl StdError for AbortError {}

/// Error value used when callers model a JavaScript string cancellation reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbortMessage(pub String);

impl fmt::Display for AbortMessage {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl StdError for AbortMessage {}

#[derive(Debug)]
struct AbortState {
    aborted: Cell<bool>,
    reason: RefCell<Option<ScriptRealmFailure>>,
    notify: Notify,
}

impl AbortState {
    fn new() -> Self {
        Self {
            aborted: Cell::new(false),
            reason: RefCell::new(None),
            notify: Notify::new(),
        }
    }

    fn abort(&self, reason: ScriptRealmFailure) {
        if self.aborted.get() {
            return;
        }
        *self.reason.borrow_mut() = Some(reason);
        self.aborted.set(true);
        self.notify.notify_waiters();
    }
}

/// Cloneable cancellation observation with the lifecycle role of a JavaScript `AbortSignal`.
///
/// Cancellation is monotonic and the first reason wins. `throw_if_aborted` returns a
/// reference to the original reason rather than replacing it with a registry error.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    state: Rc<AbortState>,
}

impl AbortSignal {
    /// Whether cancellation has been requested.
    pub fn is_aborted(&self) -> bool {
        self.state.aborted.get()
    }

    /// The winning cancellation reason when aborted.
    pub fn reason(&self) -> Option<ScriptRealmFailure> {
        self.state.reason.borrow().clone()
    }

    /// Reject immediately with the original cancellation reason when aborted.
    pub fn throw_if_aborted(&self) -> Result<(), ScriptRealmFailure> {
        match self.reason() {
            Some(reason) if self.is_aborted() => Err(reason),
            _ => Ok(()),
        }
    }

    /// Resolve once cancellation occurs. If already cancelled this is ready.
    pub async fn aborted(&self) {
        loop {
            let notified = self.state.notify.notified();
            if self.is_aborted() {
                return;
            }
            notified.await;
            if self.is_aborted() {
                return;
            }
        }
    }
}

/// Owner side of one [`AbortSignal`].
#[derive(Clone, Debug)]
pub struct AbortController {
    state: Rc<AbortState>,
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            state: Rc::new(AbortState::new()),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: self.state.clone(),
        }
    }

    /// Abort with the standard default abort error.
    pub fn abort(&self) {
        self.state.abort(realm_failure(AbortError));
    }

    /// Abort with one typed error object as the reason. The first abort wins.
    pub fn abort_with_error(&self, error: impl StdError + 'static) {
        self.state.abort(realm_failure(error));
    }

    /// Abort with text in the role of a JavaScript string reason.
    pub fn abort_with_message(&self, message: impl Into<String>) {
        self.abort_with_error(AbortMessage(message.into()));
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/// Instance identity and lifetime cancellation supplied by the creating owner.
#[derive(Clone, Debug)]
pub struct ScriptRealmCreateOptions {
    pub id: ScriptRealmId,
    pub signal: AbortSignal,
}

/// Provider that creates a ready environment and cleans partial creation on failure.
#[async_trait(?Send)]
pub trait ScriptRealmFactory {
    /// Create an execution environment; the caller owns its disposal.
    async fn create(
        &self,
        options: ScriptRealmCreateOptions,
    ) -> ScriptRealmResult<Rc<dyn ScriptRealm>>;
}

#[async_trait(?Send)]
impl<F> ScriptRealmFactory for Rc<F>
where
    F: ScriptRealmFactory + ?Sized,
{
    async fn create(
        &self,
        options: ScriptRealmCreateOptions,
    ) -> ScriptRealmResult<Rc<dyn ScriptRealm>> {
        (**self).create(options).await
    }
}

/// Realm operation that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "serde", rename_all = "lowercase")]
pub enum ScriptRealmErrorStage {
    Create,
    Expose,
    Execute,
    Dispose,
}

impl ScriptRealmErrorStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Expose => "expose",
            Self::Execute => "execute",
            Self::Dispose => "dispose",
        }
    }
}

impl fmt::Display for ScriptRealmErrorStage {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.as_str())
    }
}

/// Constructor input for [`ScriptRealmError`], mirroring the oracle's options object.
pub struct ScriptRealmErrorOptions {
    pub stage: ScriptRealmErrorStage,
    pub realm_id: ScriptRealmId,
    pub message: String,
    pub url: Option<String>,
    pub cause: Option<ScriptRealmFailure>,
}

/// Failure of one execution-environment operation.
///
/// The stable JavaScript error name is available through [`Self::error_name`].
/// Displaying the error yields exactly the supplied message, matching `Error.message`.
#[derive(Clone, Debug)]
pub struct ScriptRealmError {
    pub stage: ScriptRealmErrorStage,
    pub realm_id: ScriptRealmId,
    pub message: String,
    pub url: Option<String>,
    pub cause: Option<ScriptRealmFailure>,
}

impl ScriptRealmError {
    pub fn new(options: ScriptRealmErrorOptions) -> Self {
        Self {
            stage: options.stage,
            realm_id: options.realm_id,
            message: options.message,
            url: options.url,
            cause: options.cause,
        }
    }

    pub fn without_cause(
        stage: ScriptRealmErrorStage,
        realm_id: ScriptRealmId,
        message: impl Into<String>,
    ) -> Self {
        Self {
            stage,
            realm_id,
            message: message.into(),
            url: None,
            cause: None,
        }
    }

    /// The oracle's stable `error.name` value.
    pub fn error_name(&self) -> &'static str {
        "ScriptRealmError"
    }
}

impl fmt::Display for ScriptRealmError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl StdError for ScriptRealmError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.cause
            .as_ref()
            .map(|cause| cause.as_ref() as &(dyn StdError + 'static))
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).expect("serializing a Rust string as JSON is infallible")
}

/// Duplicate provider registration failure.
///
/// Display text is byte-identical to the oracle's synchronous registration error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateScriptRealmProvider {
    pub name: String,
}

impl fmt::Display for DuplicateScriptRealmProvider {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "script-realms: provider {} is already registered",
            json_string(&self.name)
        )
    }
}

impl StdError for DuplicateScriptRealmProvider {}

struct ProviderEntry {
    factory: Rc<dyn ScriptRealmFactory>,
    generation: u64,
}

type Providers = Rc<RefCell<BTreeMap<String, ProviderEntry>>>;

/// Caller-owned provider registration.
///
/// Disposal is idempotent and generation-checked: an exhausted registration cannot
/// remove a later replacement registered under the same name. Dropping the handle is
/// the Rust effect-lifetime equivalent of Cordis plugin teardown.
pub struct ScriptRealmRegistration {
    providers: Weak<RefCell<BTreeMap<String, ProviderEntry>>>,
    name: String,
    generation: u64,
    active: Cell<bool>,
}

impl ScriptRealmRegistration {
    /// Remove this registration. Repeated calls share the same completed result.
    pub async fn dispose(&self) {
        self.dispose_now();
    }

    /// Synchronous form of registration removal, already complete when it returns.
    pub fn dispose_now(&self) {
        if !self.active.replace(false) {
            return;
        }
        if let Some(providers) = self.providers.upgrade() {
            let removed = {
                let mut providers = providers.borrow_mut();
                if providers
                    .get(&self.name)
                    .is_some_and(|entry| entry.generation == self.generation)
                {
                    providers.remove(&self.name)
                } else {
                    None
                }
            };
            drop(removed);
        }
    }
}

impl Drop for ScriptRealmRegistration {
    fn drop(&mut self) {
        self.dispose_now();
    }
}

impl fmt::Debug for ScriptRealmRegistration {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ScriptRealmRegistration")
            .field("name", &self.name)
            .field("generation", &self.generation)
            .field("active", &self.active.get())
            .finish()
    }
}

/// Registered execution-environment providers; instances belong to their creators.
///
/// This type intentionally uses single-threaded reference ownership. Realm values may
/// wrap main-thread GPUI, engine, or compatibility objects and therefore are not
/// required to be `Send`, just like the browser objects in the oracle.
#[derive(Clone)]
pub struct ScriptRealmRegistry {
    providers: Providers,
    next_generation: Rc<Cell<u64>>,
}

impl ScriptRealmRegistry {
    pub fn new() -> Self {
        Self {
            providers: Rc::new(RefCell::new(BTreeMap::new())),
            next_generation: Rc::new(Cell::new(0)),
        }
    }

    /// Register one provider without creating any environment.
    ///
    /// Duplicate names reject without replacing the original provider. The returned
    /// caller-owned registration withdraws the factory when disposed or dropped.
    pub fn register<F>(
        &self,
        name: impl Into<String>,
        factory: F,
    ) -> Result<ScriptRealmRegistration, DuplicateScriptRealmProvider>
    where
        F: ScriptRealmFactory + 'static,
    {
        let name = name.into();
        let mut providers = self.providers.borrow_mut();
        if providers.contains_key(&name) {
            return Err(DuplicateScriptRealmProvider { name });
        }
        let generation = self.next_generation.get().wrapping_add(1);
        self.next_generation.set(generation);
        providers.insert(
            name.clone(),
            ProviderEntry {
                factory: Rc::new(factory),
                generation,
            },
        );
        Ok(ScriptRealmRegistration {
            providers: Rc::downgrade(&self.providers),
            name,
            generation,
            active: Cell::new(true),
        })
    }

    fn factory(
        &self,
        name: &str,
        realm_id: &ScriptRealmId,
    ) -> Result<Rc<dyn ScriptRealmFactory>, ScriptRealmError> {
        self.providers
            .borrow()
            .get(name)
            .map(|entry| entry.factory.clone())
            .ok_or_else(|| {
                ScriptRealmError::without_cause(
                    ScriptRealmErrorStage::Create,
                    realm_id.clone(),
                    format!(
                        "script-realms: provider {} is not registered",
                        json_string(name)
                    ),
                )
            })
    }

    /// Create an environment through an already registered provider.
    ///
    /// Unknown providers reject with [`ScriptRealmError`]. Cancellation is checked
    /// after lookup and before the provider is invoked; its original reason is the
    /// operation rejection. Provider failures propagate unchanged.
    pub async fn create(
        &self,
        name: &str,
        options: ScriptRealmCreateOptions,
    ) -> ScriptRealmResult<Rc<dyn ScriptRealm>> {
        let factory = self.factory(name, &options.id).map_err(realm_failure)?;
        options.signal.throw_if_aborted()?;
        factory.create(options).await
    }
}

impl Default for ScriptRealmRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Host entry; execution environments are provided by the Client plugin.
pub fn apply() {}

// Compatibility spellings retained for code written against the first migration scaffold.
pub type RealmId = ScriptRealmId;
pub type Stage = ScriptRealmErrorStage;
pub type Error = ScriptRealmError;
pub type Registry = ScriptRealmRegistry;
pub type DuplicateProvider = DuplicateScriptRealmProvider;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::Future, rc::Rc};

    fn block_on<F: Future>(future: F) -> F::Output {
        dsh_prelude::futures::executor::block_on(future)
    }

    struct TestRealm {
        id: ScriptRealmId,
    }

    #[async_trait(?Send)]
    impl ScriptRealm for TestRealm {
        fn id(&self) -> &ScriptRealmId {
            &self.id
        }

        async fn expose(&self, _bindings: ScriptRealmBindings) -> ScriptRealmResult<()> {
            Ok(())
        }

        async fn execute(&self, _script: ScriptRealmScript) -> ScriptRealmResult<()> {
            Ok(())
        }

        async fn dispose(&self) -> ScriptRealmResult<()> {
            Ok(())
        }
    }

    struct TestFactory {
        realm: Rc<TestRealm>,
        calls: Rc<Cell<usize>>,
        failure: Option<ScriptRealmFailure>,
    }

    #[async_trait(?Send)]
    impl ScriptRealmFactory for TestFactory {
        async fn create(
            &self,
            _options: ScriptRealmCreateOptions,
        ) -> ScriptRealmResult<Rc<dyn ScriptRealm>> {
            self.calls.set(self.calls.get() + 1);
            if let Some(failure) = &self.failure {
                return Err(failure.clone());
            }
            let realm: Rc<dyn ScriptRealm> = self.realm.clone();
            Ok(realm)
        }
    }

    fn controller() -> (AbortController, AbortSignal) {
        let controller = AbortController::new();
        let signal = controller.signal();
        (controller, signal)
    }

    #[test]
    fn registration_lifetime_controls_lookup_without_calling_factory_early() {
        block_on(registration_lifetime_controls_lookup_without_calling_factory_early_inner());
    }

    async fn registration_lifetime_controls_lookup_without_calling_factory_early_inner() {
        apply();
        let registry = ScriptRealmRegistry::new();
        let realm = Rc::new(TestRealm {
            id: ScriptRealmId::from("test"),
        });
        let calls = Rc::new(Cell::new(0));
        let registration = registry
            .register(
                "test",
                TestFactory {
                    realm: realm.clone(),
                    calls: calls.clone(),
                    failure: None,
                },
            )
            .unwrap();
        assert_eq!(calls.get(), 0);

        let (_controller, signal) = controller();
        let created = registry
            .create(
                "test",
                ScriptRealmCreateOptions {
                    id: realm.id.clone(),
                    signal,
                },
            )
            .await
            .unwrap();
        assert!(Rc::ptr_eq(
            &created,
            &(realm.clone() as Rc<dyn ScriptRealm>)
        ));
        assert_eq!(calls.get(), 1);

        registration.dispose().await;
        registration.dispose().await;
        let (_controller, signal) = controller();
        let missing = registry
            .create(
                "test",
                ScriptRealmCreateOptions {
                    id: ScriptRealmId::from("test"),
                    signal,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(
            missing.to_string(),
            "script-realms: provider \"test\" is not registered"
        );
    }

    #[test]
    fn cancelled_creation_propagates_the_reason_before_provider_invocation() {
        block_on(cancelled_creation_propagates_the_reason_before_provider_invocation_inner());
    }

    async fn cancelled_creation_propagates_the_reason_before_provider_invocation_inner() {
        let registry = ScriptRealmRegistry::new();
        let realm = Rc::new(TestRealm {
            id: ScriptRealmId::from("test"),
        });
        let calls = Rc::new(Cell::new(0));
        let _registration = registry
            .register(
                "cancelled",
                TestFactory {
                    realm,
                    calls: calls.clone(),
                    failure: None,
                },
            )
            .unwrap();
        let (controller, signal) = controller();
        controller.abort_with_message("cancelled");
        let reason = signal.reason().unwrap();
        let failure = registry
            .create(
                "cancelled",
                ScriptRealmCreateOptions {
                    id: ScriptRealmId::from("test"),
                    signal,
                },
            )
            .await
            .unwrap_err();
        assert!(Rc::ptr_eq(&failure, &reason));
        assert_eq!(failure.to_string(), "cancelled");
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn duplicate_registration_keeps_original_and_old_disposer_cannot_remove_replacement() {
        block_on(
            duplicate_registration_keeps_original_and_old_disposer_cannot_remove_replacement_inner(
            ),
        );
    }

    async fn duplicate_registration_keeps_original_and_old_disposer_cannot_remove_replacement_inner()
     {
        let registry = ScriptRealmRegistry::new();
        let first_realm = Rc::new(TestRealm {
            id: ScriptRealmId::from("failed"),
        });
        let first_calls = Rc::new(Cell::new(0));
        let provider_failure = realm_failure(AbortMessage("provider failed".into()));
        let first = registry
            .register(
                "unique",
                TestFactory {
                    realm: first_realm,
                    calls: first_calls.clone(),
                    failure: Some(provider_failure.clone()),
                },
            )
            .unwrap();

        let replacement_realm = Rc::new(TestRealm {
            id: ScriptRealmId::from("replacement"),
        });
        let replacement_calls = Rc::new(Cell::new(0));
        let duplicate = registry.register(
            "unique",
            TestFactory {
                realm: replacement_realm.clone(),
                calls: replacement_calls.clone(),
                failure: None,
            },
        );
        assert_eq!(
            duplicate.unwrap_err().to_string(),
            "script-realms: provider \"unique\" is already registered"
        );

        let (_controller, signal) = controller();
        let failure = registry
            .create(
                "unique",
                ScriptRealmCreateOptions {
                    id: ScriptRealmId::from("failed"),
                    signal,
                },
            )
            .await
            .unwrap_err();
        assert!(Rc::ptr_eq(&failure, &provider_failure));
        assert_eq!(first_calls.get(), 1);
        assert_eq!(replacement_calls.get(), 0);

        first.dispose().await;
        first.dispose().await;
        let (_controller, signal) = controller();
        let missing = registry
            .create(
                "unique",
                ScriptRealmCreateOptions {
                    id: ScriptRealmId::from("missing"),
                    signal,
                },
            )
            .await
            .unwrap_err();
        let missing = missing.downcast_ref::<ScriptRealmError>().unwrap();
        assert_eq!(missing.error_name(), "ScriptRealmError");
        assert_eq!(missing.stage, ScriptRealmErrorStage::Create);
        assert_eq!(missing.realm_id, ScriptRealmId::from("missing"));

        let replacement = registry
            .register(
                "unique",
                TestFactory {
                    realm: replacement_realm.clone(),
                    calls: replacement_calls.clone(),
                    failure: None,
                },
            )
            .unwrap();
        first.dispose().await;
        let (_controller, signal) = controller();
        let created = registry
            .create(
                "unique",
                ScriptRealmCreateOptions {
                    id: replacement_realm.id.clone(),
                    signal,
                },
            )
            .await
            .unwrap();
        assert!(Rc::ptr_eq(
            &created,
            &(replacement_realm.clone() as Rc<dyn ScriptRealm>)
        ));
        assert_eq!(replacement_calls.get(), 1);
        replacement.dispose().await;
    }

    #[test]
    fn realm_error_keeps_operation_url_and_original_cause() {
        let cause = realm_failure(AbortMessage("network unavailable".into()));
        let error = ScriptRealmError::new(ScriptRealmErrorOptions {
            stage: ScriptRealmErrorStage::Execute,
            realm_id: ScriptRealmId::from("resource"),
            message: "script failed".into(),
            url: Some("/plugin.js".into()),
            cause: Some(cause.clone()),
        });
        assert_eq!(error.error_name(), "ScriptRealmError");
        assert_eq!(error.stage, ScriptRealmErrorStage::Execute);
        assert_eq!(error.realm_id, ScriptRealmId::from("resource"));
        assert_eq!(error.to_string(), "script failed");
        assert_eq!(error.url.as_deref(), Some("/plugin.js"));
        assert!(
            error
                .cause
                .as_ref()
                .is_some_and(|found| Rc::ptr_eq(found, &cause))
        );
        assert!(error.source().is_some());

        let create = ScriptRealmError::without_cause(
            ScriptRealmErrorStage::Create,
            ScriptRealmId::from("resource"),
            "creation failed",
        );
        assert_eq!(create.url, None);
    }

    #[test]
    fn abort_signal_is_monotonic_and_observable() {
        block_on(abort_signal_is_monotonic_and_observable_inner());
    }

    async fn abort_signal_is_monotonic_and_observable_inner() {
        let (controller, signal) = controller();
        controller.abort_with_message("first");
        controller.abort_with_message("second");
        signal.aborted().await;
        assert_eq!(signal.reason().unwrap().to_string(), "first");
        assert_eq!(signal.throw_if_aborted().unwrap_err().to_string(), "first");
    }
}
