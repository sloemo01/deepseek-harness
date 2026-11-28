//! Host service composition for CLI app account registrations.
//!
//! Rust does not have the TypeScript cordis object graph in this crate, so this
//! module composes the exact registration lifecycle through two narrow registry
//! facades. Adapters owned by the system-prompt and connector-account lanes supply
//! those registries; the operation, presentation, error, and teardown ordering
//! semantics live here.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::Serialize;
use dsh_prelude::serde::de::DeserializeOwned;
use dsh_prelude::tokio::sync::watch;
use serde_json::Value;

use super::context::{CliPathContext, CliPathContextRegistry, register_cli_path_context};
use super::executor::{
    CliCommandExecutor, CliCommandExecutorOptions, CliSubprocessRuntime, LocalCliSubprocessRuntime,
};
use super::runtime::{
    CliAccountLogger, CliAccountRuntime, CliAccountRuntimeOptions, CliPerform,
    TracingCliAccountLogger, failure_details,
};
use super::text::{CliAccountText, account_text_fn};
use super::types::{
    CliAccountView, ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountOperation,
    ConnectorOperationId,
};

/// Largest delay Node schedules without clamping it to one millisecond.
pub const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;
/// Default deadline for a command that does not wait for the user.
pub const DEFAULT_COMMAND_TIMEOUT_MS: f64 = 30_000.0;

/// Settings that apply to every registered CLI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    /// Deadline in milliseconds for a command that does not wait for the user,
    /// including executable lookup.
    pub command_timeout_ms: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            command_timeout_ms: DEFAULT_COMMAND_TIMEOUT_MS,
        }
    }
}

impl Config {
    /// Apply the oracle schema: absent means 30 seconds; accepted values are
    /// positive and no greater than Node's maximum timer delay.
    pub fn new(command_timeout_ms: Option<f64>) -> Result<Self, String> {
        let value = command_timeout_ms.unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS);
        if !value.is_finite() || value < 1.0 || value > MAX_TIMER_DELAY_MS {
            return Err(format!(
                "commandTimeoutMs must be a number between 1 and {MAX_TIMER_DELAY_MS}"
            ));
        }
        Ok(Self {
            command_timeout_ms: value,
        })
    }
}

impl Serialize for Config {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        use dsh_prelude::serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("Config", 1)?;
        state.serialize_field("commandTimeoutMs", &self.command_timeout_ms)?;
        state.end()
    }
}

impl<'de> dsh_prelude::serde::Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        #[derive(dsh_prelude::serde::Deserialize)]
        struct PartialConfig {
            #[serde(rename = "commandTimeoutMs")]
            command_timeout_ms: Option<f64>,
        }
        let partial = PartialConfig::deserialize(deserializer)?;
        Self::new(partial.command_timeout_ms).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// One app plugin's CLI, account operations, and Plugins page text. The Rust
/// service specializes operation, phase, and command identifiers to strings: the
/// TypeScript generics are compile-time labels and erase to strings on the wire.
pub struct CliAccountRegistration<Account>
where
    Account: Clone + Send + Sync + 'static,
{
    /// The plugin's short name, such as `wecom`.
    pub name: String,
    /// The plugin's npm package name: its account key on the Plugins page.
    pub package_name: String,
    /// The CLI the model runs by its absolute path and the operations run commands of.
    pub cli: CliPathContext,
    /// The account before the first check.
    pub account: Account,
    /// The operation each new Plugins page subscriber starts when none runs.
    pub check: String,
    /// The plugin phases in which the page can cancel an operation.
    pub cancellable: Vec<String>,
    /// Hosts whose HTTPS links, and their subdomains' links, may reach the page.
    pub authorization_hosts: Vec<String>,
    /// Carry out one operation.
    pub perform: CliPerform<Account, String, String, String>,
    /// The dictionaries `operations`, `copy`, and `present` write their text from.
    pub dictionaries: BTreeMap<String, BTreeMap<String, String>>,
    /// List the operations a page button may start. Called once, during registration.
    pub operations:
        Arc<dyn Fn(CliAccountText) -> Vec<ConnectorAccountOperation<String>> + Send + Sync>,
    /// Write the fixed text of the plugin's account section. Called once, during registration.
    pub copy: Arc<dyn Fn(CliAccountText) -> ConnectorAccountCopy + Send + Sync>,
    /// Map the current view to what the account section shows.
    pub present: Arc<
        dyn Fn(
                CliAccountView<Account, String, String, String>,
                CliAccountText,
            ) -> ConnectorAccountDisplay
            + Send
            + Sync,
    >,
}

/// Object-safe connector-account source seam used across the Plugins page registry boundary.
pub trait ErasedConnectorAccountSource: Send + Sync {
    fn snapshot_json(&self) -> Value;
    fn observe_json(
        &self,
        listener: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    ) -> Box<dyn Fn() + Send>;
    fn refresh(&self);
    fn start(&self, kind: String) -> Result<ConnectorOperationId, String>;
    fn cancel<'a>(&'a self, id: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

struct RuntimeSourceAdapter<Account>
where
    Account: Clone + Serialize + Send + Sync + 'static,
{
    runtime: CliAccountRuntime<Account, String, String, String>,
}

impl<Account> ErasedConnectorAccountSource for RuntimeSourceAdapter<Account>
where
    Account: Clone + Serialize + Send + Sync + 'static,
{
    fn snapshot_json(&self) -> Value {
        serde_json::to_value(self.runtime.snapshot()).unwrap_or(Value::Null)
    }

    fn observe_json(
        &self,
        listener: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    ) -> Box<dyn Fn() + Send> {
        self.runtime.observe(listener)
    }

    fn refresh(&self) {
        self.runtime.refresh();
    }

    fn start(&self, kind: String) -> Result<ConnectorOperationId, String> {
        self.runtime
            .start(kind)
            .map_err(|error| error.message().to_string())
    }

    fn cancel<'a>(&'a self, id: String) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move { self.runtime.cancel(&id).await })
    }
}

/// Type-erased Plugins page registration crossing the narrow registry facade.
pub struct ErasedConnectorAccountRegistration {
    pub key: String,
    pub package_name: String,
    pub source: Arc<dyn ErasedConnectorAccountSource>,
    pub operations: Vec<ConnectorAccountOperation<String>>,
    pub copy: ConnectorAccountCopy,
    pub present: Arc<dyn Fn(Value) -> ConnectorAccountDisplay + Send + Sync>,
}

/// Narrow connector-account registry seam. Its concrete implementation owns the
/// TypeScript registry's late-load behavior: if `connectorAccounts` is not loaded
/// yet, it must retain this registration and install it when that service appears;
/// the returned disposer must withdraw either the pending or installed registration.
pub trait ConnectorAccountsRegistryProvider: Send + Sync {
    fn register_account(
        &self,
        registration: ErasedConnectorAccountRegistration,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, String>;
}

/// Host service dependencies of `CliAccounts`.
pub struct CliAccountsServices {
    pub subprocess: Arc<dyn CliSubprocessRuntime>,
    pub system_prompt: Arc<dyn CliPathContextRegistry>,
    pub connector_accounts: Arc<dyn ConnectorAccountsRegistryProvider>,
    pub logger: Arc<dyn CliAccountLogger>,
}

/// Holds what CLI app plugins register.
pub struct CliAccounts {
    services: CliAccountsServices,
    config: Config,
}

impl CliAccounts {
    pub fn new(services: CliAccountsServices, config: Config) -> Self {
        Self { services, config }
    }

    /// Construct an executor exactly as registration does: one executor per CLI,
    /// with the Service-wide command deadline.
    pub fn executor_for(
        subprocess: Arc<dyn CliSubprocessRuntime>,
        cli: &CliPathContext,
        config: Config,
    ) -> CliCommandExecutor {
        CliCommandExecutor::new(
            subprocess,
            CliCommandExecutorOptions {
                program: cli.program.clone(),
                executable: cli.executable.clone(),
                command_timeout_ms: config.command_timeout_ms,
            },
        )
    }

    /// Register the calling plugin's CLI and account. Registration order and
    /// withdrawal order mirror the oracle effect: prompt context first, page
    /// registration second; withdrawal removes the page account, stops account
    /// work and owned processes, then removes the path context.
    pub fn register<Account>(
        &self,
        registration: CliAccountRegistration<Account>,
    ) -> Result<CliAccountHandle<Account>, super::runtime::CliAccountError>
    where
        Account: Clone + Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        let name = registration.name;
        let package_name = registration.package_name;
        let text = account_text_fn(registration.dictionaries);
        let executor = Arc::new(Self::executor_for(
            Arc::clone(&self.services.subprocess),
            &registration.cli,
            self.config,
        ));
        let runtime = CliAccountRuntime::new(CliAccountRuntimeOptions {
            name: name.clone(),
            account: registration.account,
            check: registration.check,
            cancellable: registration.cancellable,
            authorization_hosts: registration.authorization_hosts,
            perform: registration.perform,
            executor,
            logger: Arc::clone(&self.services.logger),
        });

        // The oracle computes the page's fixed operations and copy before any
        // registration side effect. Preserve that ordering for user callbacks.
        let operations = (registration.operations)(text.clone());
        let copy = (registration.copy)(text.clone());
        let present = registration.present;
        let present_text = text.clone();
        let erased_present = Arc::new(move |value: Value| {
            let view: CliAccountView<Account, String, String, String> =
                serde_json::from_value(value)
                    .expect("CLI account source emitted its registered view shape");
            present_with_failure_details(&present, view, present_text.clone())
        });

        // The prompt registration is attempted first. A duplicate `<name>:cli`
        // therefore fails before the account can appear anywhere, exactly as in
        // the oracle's ordered effect.
        let prompt_disposer = register_cli_path_context(
            self.services.system_prompt.as_ref(),
            &format!("{name}:cli"),
            registration.cli,
        )
        .map_err(super::runtime::CliAccountError::new)?;
        let page_registration = ErasedConnectorAccountRegistration {
            key: package_name.clone(),
            package_name,
            source: Arc::new(RuntimeSourceAdapter {
                runtime: runtime.clone(),
            }),
            operations,
            copy,
            present: erased_present,
        };
        let page_disposer = match self
            .services
            .connector_accounts
            .register_account(page_registration)
        {
            Ok(disposer) => disposer,
            Err(error) => {
                prompt_disposer();
                return Err(super::runtime::CliAccountError::new(error));
            }
        };

        Ok(CliAccountHandle::new(
            runtime,
            prompt_disposer,
            page_disposer,
        ))
    }
}

impl CliAccountsServices {
    /// Test/local construction helper. Production integration should pass the
    /// workspace subprocess runtime adapter rather than this direct local spawner.
    pub fn local(
        system_prompt: Arc<dyn CliPathContextRegistry>,
        connector_accounts: Arc<dyn ConnectorAccountsRegistryProvider>,
    ) -> Self {
        Self {
            subprocess: Arc::new(LocalCliSubprocessRuntime),
            system_prompt,
            connector_accounts,
            logger: Arc::new(TracingCliAccountLogger),
        }
    }
}

/// Apply the Service-owned failure detail rule: when the plugin presents failure
/// guidance and the failed operation ran a command, replace/supply `details` with
/// that command and exit code. The plugin's recovery text is unchanged.
pub fn present_with_failure_details<Account: Clone>(
    present: &Arc<
        dyn Fn(
                CliAccountView<Account, String, String, String>,
                CliAccountText,
            ) -> ConnectorAccountDisplay
            + Send
            + Sync,
    >,
    view: CliAccountView<Account, String, String, String>,
    text: CliAccountText,
) -> ConnectorAccountDisplay {
    let mut display = present(view.clone(), text);
    let Some(failure) = view.result.and_then(|result| result.failure) else {
        return display;
    };
    if let Some(presented) = display.failure.as_mut() {
        presented.details = Some(failure_details(&failure));
    }
    display
}

struct HandleState<Account>
where
    Account: Clone + Send + Sync + 'static,
{
    runtime: CliAccountRuntime<Account, String, String, String>,
    prompt_disposer: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
    page_disposer: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
    started: AtomicBool,
    completion: watch::Sender<bool>,
}

/// A registered account, for the plugin's own reads and updates outside an operation.
pub struct CliAccountHandle<Account>
where
    Account: Clone + Send + Sync + 'static,
{
    state: Arc<HandleState<Account>>,
}

impl<Account> Clone for CliAccountHandle<Account>
where
    Account: Clone + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl<Account> CliAccountHandle<Account>
where
    Account: Clone + Serialize + Send + Sync + 'static,
{
    fn new(
        runtime: CliAccountRuntime<Account, String, String, String>,
        prompt_disposer: Box<dyn FnOnce() + Send + 'static>,
        page_disposer: Box<dyn FnOnce() + Send + 'static>,
    ) -> Self {
        let (completion, _) = watch::channel(false);
        Self {
            state: Arc::new(HandleState {
                runtime,
                prompt_disposer: Mutex::new(Some(prompt_disposer)),
                page_disposer: Mutex::new(Some(page_disposer)),
                started: AtomicBool::new(false),
                completion,
            }),
        }
    }

    /// Read the account, the active operation, and the last result.
    pub fn snapshot(&self) -> CliAccountView<Account, String, String, String> {
        self.state.runtime.snapshot()
    }

    /// Replace the account the view reports and notify subscribers.
    pub fn publish(&self, account: Account) {
        self.state.runtime.publish(account);
    }

    /// Start a check unless an operation already runs or the account is withdrawn.
    pub fn refresh(&self) {
        self.state.runtime.refresh();
    }

    /// Withdraw the account: remove it from the Plugins page, cancel the active
    /// operation, wait for it and for the CLI processes it started, then remove
    /// the CLI path context. Concurrent and repeated calls await the same teardown.
    pub async fn dispose(&self) {
        if !self.state.started.swap(true, Ordering::SeqCst) {
            let state = Arc::clone(&self.state);
            dsh_prelude::tokio::spawn(async move {
                if let Some(dispose_page) = state
                    .page_disposer
                    .lock()
                    .expect("account page disposer poisoned")
                    .take()
                {
                    dispose_page();
                }
                state.runtime.dispose().await;
                if let Some(dispose_prompt) = state
                    .prompt_disposer
                    .lock()
                    .expect("account prompt disposer poisoned")
                    .take()
                {
                    dispose_prompt();
                }
                let _ = state.completion.send(true);
            });
        }
        let mut receiver = self.state.completion.subscribe();
        let _ = receiver.wait_for(|done| *done).await;
    }
}

impl<Account> fmt::Debug for CliAccountHandle<Account>
where
    Account: Clone + Send + Sync + 'static,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliAccountHandle").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u028a::types::{
        CliCommandFailure, ConnectorAccountActivationCopy, ConnectorAccountFailure,
        ConnectorAccountPhase, ConnectorOperationOutcome, ConnectorOperationResult,
    };

    fn localized(text: &str) -> BTreeMap<String, String> {
        BTreeMap::from([("en".to_string(), text.to_string())])
    }

    #[test]
    fn config_defaults_and_validates_deadlines() {
        assert_eq!(Config::new(None).unwrap().command_timeout_ms, 30_000.0);
        assert_eq!(Config::new(Some(1.0)).unwrap().command_timeout_ms, 1.0);
        assert_eq!(Config::new(Some(1.5)).unwrap().command_timeout_ms, 1.5);
        assert!(Config::new(Some(0.0)).is_err());
        assert!(Config::new(Some(f64::NAN)).is_err());
        assert!(Config::new(Some(MAX_TIMER_DELAY_MS + 1.0)).is_err());
        assert_eq!(
            serde_json::from_value::<Config>(serde_json::json!({})).unwrap(),
            Config::default()
        );
        assert_eq!(
            serde_json::to_value(Config::new(Some(1.5)).unwrap()).unwrap(),
            serde_json::json!({"commandTimeoutMs": 1.5})
        );
        assert!(
            serde_json::from_value::<Config>(serde_json::json!({"commandTimeoutMs": 0})).is_err()
        );
    }

    #[test]
    fn presenter_adds_command_details_only_when_plugin_presents_failure() {
        let present: Arc<
            dyn Fn(
                    CliAccountView<String, String, String, String>,
                    CliAccountText,
                ) -> ConnectorAccountDisplay
                + Send
                + Sync,
        > = Arc::new(|_view, _text| ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Disconnected,
            status: localized("Disconnected"),
            badge: None,
            buttons: vec![],
            connect: None,
            detail: None,
            notes: vec![],
            failure: Some(ConnectorAccountFailure {
                text: localized("Failed"),
                details: None,
            }),
        });
        let view = CliAccountView {
            account: "account".to_string(),
            operation: None,
            result: Some(ConnectorOperationResult {
                id: "id".to_string(),
                kind: "connect".to_string(),
                outcome: ConnectorOperationOutcome::Failed,
                failure: Some(CliCommandFailure {
                    command: "login".to_string(),
                    exit_code: Some(3),
                }),
            }),
        };
        let text: CliAccountText = Arc::new(|_key, _params| localized("text"));
        let display = present_with_failure_details(&present, view, text);
        assert_eq!(
            display.failure.unwrap().details,
            Some(vec!["login".to_string(), "exit 3".to_string()])
        );
    }

    struct FakePromptRegistry {
        events: Arc<Mutex<Vec<String>>>,
        registered: Arc<Mutex<Vec<(String, String, bool, bool)>>>,
        error: Option<String>,
    }

    impl CliPathContextRegistry for FakePromptRegistry {
        fn context_order(&self, key: &str) -> i64 {
            assert_eq!(key, "PLUGIN_CLIS");
            42
        }

        fn register_context(
            &self,
            registration: super::super::context::PromptContextRegistration,
        ) -> Result<super::super::context::PromptContextDisposer, String> {
            if let Some(error) = &self.error {
                return Err(error.clone());
            }
            self.registered.lock().unwrap().push((
                registration.name,
                registration.text.render(),
                registration.required,
                registration.interpolate,
            ));
            assert_eq!(registration.order, 42);
            let events = Arc::clone(&self.events);
            Ok(Box::new(move || {
                events.lock().unwrap().push("prompt".to_string());
            }))
        }
    }

    struct FakeAccountsRegistry {
        events: Arc<Mutex<Vec<String>>>,
        keys: Arc<Mutex<Vec<String>>>,
        error: Option<String>,
    }

    impl ConnectorAccountsRegistryProvider for FakeAccountsRegistry {
        fn register_account(
            &self,
            registration: ErasedConnectorAccountRegistration,
        ) -> Result<Box<dyn FnOnce() + Send + 'static>, String> {
            if let Some(error) = &self.error {
                return Err(error.clone());
            }
            self.keys.lock().unwrap().push(registration.key);
            let events = Arc::clone(&self.events);
            Ok(Box::new(move || {
                events.lock().unwrap().push("page".to_string());
            }))
        }
    }

    fn display() -> ConnectorAccountDisplay {
        ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Disconnected,
            status: localized("Disconnected"),
            badge: None,
            buttons: vec![],
            connect: None,
            detail: None,
            notes: vec![],
            failure: None,
        }
    }

    fn registration(
        perform: CliPerform<String, String, String, String>,
    ) -> CliAccountRegistration<String> {
        CliAccountRegistration {
            name: "fixture".into(),
            package_name: "@acme/fixture".into(),
            cli: super::super::context::CliPathContext::new(
                "Fixture",
                "fixture-cli",
                "/opt/fixture/bin/fixture-cli",
            ),
            account: "unchecked".to_string(),
            check: "check".into(),
            cancellable: vec!["authorizing".into()],
            authorization_hosts: vec!["example.com".into()],
            perform,
            dictionaries: BTreeMap::from([(
                "en".to_string(),
                BTreeMap::from([("title".to_string(), "Fixture".to_string())]),
            )]),
            operations: Arc::new(|_text| {
                vec![ConnectorAccountOperation {
                    kind: "connect".to_string(),
                    notice: None,
                }]
            }),
            copy: Arc::new(|text| ConnectorAccountCopy {
                title: text("title", None),
                hint: text("title", None),
                activation: ConnectorAccountActivationCopy {
                    title: text("title", None),
                    body: text("title", None),
                    connect: text("title", None),
                },
            }),
            present: Arc::new(|_view, _text| display()),
        }
    }

    #[test]
    fn registration_composes_context_page_and_handle_teardown_in_order() {
        let tokio = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio.block_on(async {
            let events = Arc::new(Mutex::new(Vec::new()));
            let prompt_registered = Arc::new(Mutex::new(Vec::new()));
            let page_keys = Arc::new(Mutex::new(Vec::new()));
            let prompt = Arc::new(FakePromptRegistry {
                events: Arc::clone(&events),
                registered: Arc::clone(&prompt_registered),
                error: None,
            });
            let accounts = Arc::new(FakeAccountsRegistry {
                events: Arc::clone(&events),
                keys: Arc::clone(&page_keys),
                error: None,
            });
            let service = CliAccounts::new(
                CliAccountsServices::local(prompt, accounts),
                Config::default(),
            );
            let perform: CliPerform<String, String, String, String> =
                Arc::new(|_, _, _| Box::pin(async { Ok(()) }));
            let handle = service.register(registration(perform)).unwrap();

            assert_eq!(handle.snapshot().account, "unchecked");
            assert_eq!(page_keys.lock().unwrap().as_slice(), ["@acme/fixture"]);
            let prompts = prompt_registered.lock().unwrap();
            assert_eq!(prompts.len(), 1);
            assert_eq!(prompts[0].0, "fixture:cli");
            assert!(prompts[0].1.contains("/opt/fixture/bin/fixture-cli"));
            assert!(prompts[0].2);
            assert!(!prompts[0].3);
            drop(prompts);

            let first = handle.clone();
            let second = handle.clone();
            let ((), ()) =
                dsh_prelude::futures::future::join(first.dispose(), second.dispose()).await;
            assert_eq!(events.lock().unwrap().as_slice(), ["page", "prompt"]);
        });
    }

    #[test]
    fn duplicate_prompt_registration_fails_before_page_registration() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let prompt_registered = Arc::new(Mutex::new(Vec::new()));
        let page_keys = Arc::new(Mutex::new(Vec::new()));
        let prompt = Arc::new(FakePromptRegistry {
            events: Arc::clone(&events),
            registered: Arc::clone(&prompt_registered),
            error: Some("prompt context \"fixture:cli\" is already registered".into()),
        });
        let accounts = Arc::new(FakeAccountsRegistry {
            events,
            keys: Arc::clone(&page_keys),
            error: None,
        });
        let service = CliAccounts::new(
            CliAccountsServices::local(prompt, accounts),
            Config::default(),
        );
        let perform: CliPerform<String, String, String, String> =
            Arc::new(|_, _, _| Box::pin(async { Ok(()) }));

        let error = match service.register(registration(perform)) {
            Err(error) => error,
            Ok(_) => panic!("duplicate registration unexpectedly succeeded"),
        };
        assert_eq!(
            error.message(),
            "prompt context \"fixture:cli\" is already registered"
        );
        assert!(page_keys.lock().unwrap().is_empty());
    }

    #[test]
    fn page_registration_failure_withdraws_the_prompt_registration() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let prompt_registered = Arc::new(Mutex::new(Vec::new()));
        let page_keys = Arc::new(Mutex::new(Vec::new()));
        let prompt = Arc::new(FakePromptRegistry {
            events: Arc::clone(&events),
            registered: Arc::clone(&prompt_registered),
            error: None,
        });
        let accounts = Arc::new(FakeAccountsRegistry {
            events: Arc::clone(&events),
            keys: page_keys,
            error: Some("page registration failed".into()),
        });
        let service = CliAccounts::new(
            CliAccountsServices::local(prompt, accounts),
            Config::default(),
        );
        let perform: CliPerform<String, String, String, String> =
            Arc::new(|_, _, _| Box::pin(async { Ok(()) }));

        let error = match service.register(registration(perform)) {
            Err(error) => error,
            Ok(_) => panic!("page registration unexpectedly succeeded"),
        };
        assert_eq!(error.message(), "page registration failed");
        assert_eq!(prompt_registered.lock().unwrap().len(), 1);
        assert_eq!(events.lock().unwrap().as_slice(), ["prompt"]);
    }
}
