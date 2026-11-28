//! One CLI plugin's account operations: one at a time, Host-owned, with a
//! credential-free view that observers reread after each change.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::FutureExt;
use dsh_prelude::serde::Serialize;
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::uuid::Uuid;
use serde_json::Value;
use url::Url;

use super::executor::{CliCommandExecutor, CliCommandResult, CliRunOptions};
use super::types::{
    CliAccountView, CliCancellationToken, CliCommandFailure, CliOperationPhase, ConnectorOperation,
    ConnectorOperationId, ConnectorOperationOutcome, ConnectorOperationResult,
};

/// List the last command of a failed operation as the diagnostic items a Plugins
/// page failure shows after the plugin's guidance.
pub fn failure_details<Command: AsRef<str>>(failure: &CliCommandFailure<Command>) -> Vec<String> {
    match failure.exit_code {
        None => vec![failure.command.as_ref().to_string()],
        Some(exit_code) => vec![
            failure.command.as_ref().to_string(),
            format!("exit {exit_code}"),
        ],
    }
}

/// Logger seam used by the runtime. The cordis logger lane adapts its printf-style
/// error method onto this narrow interface.
pub trait CliAccountLogger: Send + Sync {
    fn error(&self, message: &str, details: Value);
}

/// Logger used when no Host logger has been adapted yet.
pub struct TracingCliAccountLogger;

impl CliAccountLogger for TracingCliAccountLogger {
    fn error(&self, message: &str, details: Value) {
        dsh_prelude::tracing::error!(details = %details, "{message}");
    }
}

/// Errors raised synchronously by the account runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliAccountError {
    message: String,
}

impl CliAccountError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CliAccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CliAccountError {}

/// A phase an operation may enter through its control object. The service's
/// terminal `cancelling` phase is not enterable by plugin code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliStage<Phase> {
    Plugin(Phase),
    Checking,
}

impl<Phase> From<CliStage<Phase>> for CliOperationPhase<Phase> {
    fn from(stage: CliStage<Phase>) -> Self {
        match stage {
            CliStage::Plugin(phase) => Self::Plugin(phase),
            CliStage::Checking => Self::Checking,
        }
    }
}

pub type CliOperationFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;

/// What a plugin's operation may do while it runs.
pub struct CliOperationControl<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    runtime: CliAccountRuntime<Account, Kind, Phase, Command>,
    operation_id: ConnectorOperationId,
}

impl<Account, Kind, Phase, Command> Clone for CliOperationControl<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            runtime: self.runtime.clone(),
            operation_id: self.operation_id.clone(),
        }
    }
}

impl<Account, Kind, Phase, Command> CliOperationControl<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    /// Enter a phase and withdraw the current link.
    pub fn stage(&self, phase: CliStage<Phase>) -> Result<(), String> {
        self.runtime.stage_operation(&self.operation_id, phase)
    }

    /// Offer an authorization link to the page; an untrusted, malformed, or late
    /// link is ignored.
    pub fn offer(&self, url: &str) -> bool {
        self.runtime.offer_operation_url(&self.operation_id, url)
    }

    /// Run one command of the plugin's CLI and record it, with its exit code, as
    /// the operation's failure if the operation then fails.
    pub async fn run(
        &self,
        command: Command,
        args: &[String],
        signal: CliCancellationToken,
        options: CliRunOptions,
    ) -> Result<CliCommandResult, super::executor::CliCommandError> {
        self.runtime
            .begin_operation_command(&self.operation_id, command.clone());
        let result = self
            .runtime
            .shared
            .executor
            .run(args, signal, options)
            .await;
        if let Ok(result) = &result {
            self.runtime
                .finish_operation_command(&self.operation_id, command, result.exit_code);
        }
        result
    }

    /// Replace the account the view reports and notify subscribers.
    pub fn publish(&self, account: Account) {
        self.runtime.publish(account);
    }
}

/// Perform callback supplied by one plugin registration. Rust closures capture the
/// registration itself, preserving the oracle's method-`this` behavior without
/// exposing a mutable registration object.
pub type CliPerform<Account, Kind, Phase, Command> = Arc<
    dyn Fn(
            Kind,
            CliOperationControl<Account, Kind, Phase, Command>,
            CliCancellationToken,
        ) -> CliOperationFuture
        + Send
        + Sync,
>;

/// The registration fields the runtime reads, and the executor and logger it works through.
pub struct CliAccountRuntimeOptions<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    pub name: String,
    pub account: Account,
    pub check: Kind,
    pub cancellable: Vec<Phase>,
    pub authorization_hosts: Vec<String>,
    pub perform: CliPerform<Account, Kind, Phase, Command>,
    pub executor: Arc<CliCommandExecutor>,
    pub logger: Arc<dyn CliAccountLogger>,
}

#[derive(Debug)]
struct OperationCompletion {
    sender: watch::Sender<bool>,
}

impl OperationCompletion {
    fn new() -> Arc<Self> {
        let (sender, _) = watch::channel(false);
        Arc::new(Self { sender })
    }

    fn finish(&self) {
        let _ = self.sender.send(true);
    }

    async fn wait(self: Arc<Self>) {
        let mut receiver = self.sender.subscribe();
        let _ = receiver.wait_for(|done| *done).await;
    }
}

struct ActiveOperation<Kind, Phase, Command> {
    id: ConnectorOperationId,
    kind: Kind,
    phase: CliOperationPhase<Phase>,
    authorization_url: Option<String>,
    failure: Option<CliCommandFailure<Command>>,
    controller: CliCancellationToken,
    completion: Arc<OperationCompletion>,
}

impl<Kind: Clone, Phase: Clone + PartialEq, Command: Clone> ActiveOperation<Kind, Phase, Command> {
    fn can_cancel(&self, cancellable: &[Phase]) -> bool {
        match &self.phase {
            CliOperationPhase::Plugin(phase) => cancellable.contains(phase),
            CliOperationPhase::Checking | CliOperationPhase::Cancelling => false,
        }
    }

    fn view(&self, cancellable: &[Phase]) -> ConnectorOperation<Kind, CliOperationPhase<Phase>> {
        ConnectorOperation {
            id: self.id.clone(),
            kind: self.kind.clone(),
            phase: self.phase.clone(),
            cancellable: self.can_cancel(cancellable),
            authorization_url: self.authorization_url.clone(),
        }
    }
}

struct RuntimeState<Account, Kind, Phase, Command> {
    account: Account,
    active: Option<ActiveOperation<Kind, Phase, Command>>,
    result: Option<ConnectorOperationResult<Kind, CliCommandFailure<Command>>>,
}

type AccountObserver = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

struct RuntimeShared<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    name: String,
    check: Kind,
    cancellable: Vec<Phase>,
    authorization_hosts: Vec<String>,
    perform: CliPerform<Account, Kind, Phase, Command>,
    executor: Arc<CliCommandExecutor>,
    logger: Arc<dyn CliAccountLogger>,
    lifetime: CliCancellationToken,
    state: Mutex<RuntimeState<Account, Kind, Phase, Command>>,
    listeners: Mutex<BTreeMap<u64, AccountObserver>>,
    listener_sequence: AtomicU64,
}

/// Runs at most one account operation at a time; observers see it without owning it.
pub struct CliAccountRuntime<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    shared: Arc<RuntimeShared<Account, Kind, Phase, Command>>,
}

impl<Account, Kind, Phase, Command> Clone for CliAccountRuntime<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<Account, Kind, Phase, Command> CliAccountRuntime<Account, Kind, Phase, Command>
where
    Account: Clone + Send + Sync + 'static,
    Kind: Clone + Serialize + Send + Sync + 'static,
    Phase: Clone + PartialEq + Serialize + Send + Sync + 'static,
    Command: Clone + Serialize + Send + Sync + 'static,
{
    pub fn new(options: CliAccountRuntimeOptions<Account, Kind, Phase, Command>) -> Self {
        Self {
            shared: Arc::new(RuntimeShared {
                name: options.name,
                check: options.check,
                cancellable: options.cancellable,
                authorization_hosts: options.authorization_hosts,
                perform: options.perform,
                executor: options.executor,
                logger: options.logger,
                lifetime: CliCancellationToken::new(),
                state: Mutex::new(RuntimeState {
                    account: options.account,
                    active: None,
                    result: None,
                }),
                listeners: Mutex::new(BTreeMap::new()),
                listener_sequence: AtomicU64::new(0),
            }),
        }
    }

    /// Replace the account the view reports and notify subscribers.
    pub fn publish(&self, account: Account) {
        self.shared
            .state
            .lock()
            .expect("runtime state poisoned")
            .account = account;
        self.changed();
    }

    /// Read the account, the active operation, and the last result.
    pub fn snapshot(&self) -> CliAccountView<Account, Kind, Phase, Command> {
        let state = self.shared.state.lock().expect("runtime state poisoned");
        CliAccountView {
            account: state.account.clone(),
            operation: state
                .active
                .as_ref()
                .map(|operation| operation.view(&self.shared.cancellable)),
            result: state.result.clone(),
        }
    }

    /// Start one operation. Returns the operation identity immediately after the
    /// operation becomes visible, as the TypeScript oracle does.
    pub fn start(&self, kind: Kind) -> Result<ConnectorOperationId, CliAccountError> {
        self.shared
            .lifetime
            .throw_if_aborted()
            .map_err(|reason| CliAccountError::new(reason.message))?;
        let id = Uuid::new_v4().to_string();
        let controller = CliCancellationToken::new();
        let completion = OperationCompletion::new();
        let operation = ActiveOperation {
            id: id.clone(),
            kind: kind.clone(),
            phase: CliOperationPhase::Checking,
            authorization_url: None,
            failure: None,
            controller: controller.clone(),
            completion: completion.clone(),
        };
        {
            let mut state = self.shared.state.lock().expect("runtime state poisoned");
            if state.active.is_some() {
                return Err(CliAccountError::new(format!(
                    "{}: another account operation is in progress",
                    self.shared.name
                )));
            }
            state.active = Some(operation);
            state.result = None;
        }

        let operation_signal =
            CliCancellationToken::any([controller.clone(), self.shared.lifetime.clone()]);
        let control = CliOperationControl {
            runtime: self.clone(),
            operation_id: id.clone(),
        };
        let perform = self.shared.perform.clone();
        let operation_kind = kind.clone();
        let work = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            perform(operation_kind, control, operation_signal)
        })) {
            Ok(work) => work,
            Err(_) => Box::pin(async { Err("account operation panicked".to_string()) }),
        };
        let runtime = self.clone();
        let spawned_id = id.clone();
        // JavaScript observers cannot interleave between starting the async executor
        // and the initial change notification. Notify before polling the Rust future
        // so multithreaded executors preserve that ordering.
        self.changed();
        dsh_prelude::tokio::spawn(async move {
            runtime
                .execute_operation(spawned_id, kind, controller, completion, work)
                .await;
        });
        Ok(id)
    }

    /// Start a check unless an operation already runs or the runtime is disposed.
    pub fn refresh(&self) {
        let idle = self
            .shared
            .state
            .lock()
            .expect("runtime state poisoned")
            .active
            .is_none();
        if idle && !self.shared.lifetime.is_cancelled() {
            let _ = self.start(self.shared.check.clone());
        }
    }

    /// Cancel the named operation if its current phase is cancellable, and wait for
    /// it to settle.
    pub async fn cancel(&self, id: &str) {
        let completion = {
            let mut state = self.shared.state.lock().expect("runtime state poisoned");
            match state.active.as_mut() {
                Some(operation)
                    if operation.id == id && operation.can_cancel(&self.shared.cancellable) =>
                {
                    operation.controller.cancel_message(format!(
                        "{}: account operation cancelled",
                        self.shared.name
                    ));
                    operation.phase = CliOperationPhase::Cancelling;
                    operation.authorization_url = None;
                    Some(operation.completion.clone())
                }
                _ => None,
            }
        };
        if let Some(completion) = completion {
            self.changed();
            completion.wait().await;
        }
    }

    /// Call `listener` after each change of the view, without starting a check.
    /// The returned disposer is idempotent.
    pub fn observe(&self, listener: AccountObserver) -> Box<dyn Fn() + Send> {
        let id = self.shared.listener_sequence.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared
            .listeners
            .lock()
            .expect("runtime listeners poisoned")
            .insert(id, listener);
        let runtime = self.clone();
        Box::new(move || {
            if let Ok(mut listeners) = runtime.shared.listeners.lock() {
                listeners.remove(&id);
            }
        })
    }

    /// Refuse new work, cancel the active operation, wait for it, and dispose the executor.
    pub async fn dispose(&self) {
        self.shared
            .lifetime
            .cancel_message(format!("{}: plugin disposed", self.shared.name));
        let completion = {
            let mut state = self.shared.state.lock().expect("runtime state poisoned");
            state.active.as_mut().map(|operation| {
                operation
                    .controller
                    .cancel_message(format!("{}: account operation cancelled", self.shared.name));
                operation.phase = CliOperationPhase::Cancelling;
                operation.authorization_url = None;
                operation.completion.clone()
            })
        };
        if completion.is_some() {
            self.changed();
        }
        if let Some(completion) = completion {
            completion.wait().await;
        }
        self.shared.executor.dispose().await;
    }

    fn changed(&self) {
        let listeners: Vec<AccountObserver> = self
            .shared
            .listeners
            .lock()
            .expect("runtime listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            if let Err(error) = listener() {
                self.shared.logger.error(
                    &format!("{}: account observer failed: %o", self.shared.name),
                    Value::String(error),
                );
            }
        }
    }

    async fn execute_operation(
        &self,
        id: ConnectorOperationId,
        kind: Kind,
        controller: CliCancellationToken,
        completion: Arc<OperationCompletion>,
        work: CliOperationFuture,
    ) {
        let performed = match std::panic::AssertUnwindSafe(work).catch_unwind().await {
            Ok(performed) => performed,
            Err(_) => Err("account operation panicked".to_string()),
        };
        let (outcome, failure, phase) = {
            let state = self.shared.state.lock().expect("runtime state poisoned");
            let active = state.active.as_ref().filter(|operation| operation.id == id);
            let cancelled = controller.is_cancelled();
            (
                if performed.is_ok() {
                    ConnectorOperationOutcome::Succeeded
                } else if cancelled {
                    ConnectorOperationOutcome::Cancelled
                } else {
                    ConnectorOperationOutcome::Failed
                },
                active.and_then(|operation| operation.failure.clone()),
                active.map(|operation| operation.phase.clone()),
            )
        };

        let failure = if outcome == ConnectorOperationOutcome::Failed {
            failure
        } else {
            None
        };
        if outcome == ConnectorOperationOutcome::Failed {
            let mut details = serde_json::Map::new();
            details.insert("id".to_string(), Value::String(id.clone()));
            details.insert(
                "kind".to_string(),
                serde_json::to_value(&kind).unwrap_or(Value::Null),
            );
            if let Some(phase) = phase {
                details.insert(
                    "phase".to_string(),
                    serde_json::to_value(&phase).unwrap_or(Value::Null),
                );
            }
            if let Some(failure) = &failure {
                details.insert(
                    "command".to_string(),
                    serde_json::to_value(&failure.command).unwrap_or(Value::Null),
                );
                details.insert(
                    "exitCode".to_string(),
                    failure
                        .exit_code
                        .map(|code| Value::Number(code.into()))
                        .unwrap_or(Value::Null),
                );
            }
            self.shared.logger.error(
                &format!("{}: account operation failed: %o", self.shared.name),
                Value::Object(details),
            );
        }

        {
            let mut state = self.shared.state.lock().expect("runtime state poisoned");
            if state
                .active
                .as_ref()
                .is_some_and(|operation| operation.id == id)
            {
                state.active = None;
            }
            state.result = Some(ConnectorOperationResult {
                id,
                kind,
                outcome,
                failure,
            });
        }
        self.changed();
        completion.finish();
    }

    fn stage_operation(&self, operation_id: &str, phase: CliStage<Phase>) -> Result<(), String> {
        let mut state = self.shared.state.lock().expect("runtime state poisoned");
        let Some(operation) = state
            .active
            .as_mut()
            .filter(|operation| operation.id == operation_id)
        else {
            return Ok(());
        };
        operation
            .controller
            .throw_if_aborted()
            .map_err(|reason| reason.message)?;
        operation.phase = phase.into();
        operation.authorization_url = None;
        drop(state);
        self.changed();
        Ok(())
    }

    fn offer_operation_url(&self, operation_id: &str, value: &str) -> bool {
        let mut state = self.shared.state.lock().expect("runtime state poisoned");
        let Some(operation) = state
            .active
            .as_mut()
            .filter(|operation| operation.id == operation_id)
        else {
            return false;
        };
        if operation.controller.is_cancelled() {
            return false;
        }
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        let trusted = url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|hostname| {
                self.shared
                    .authorization_hosts
                    .iter()
                    .any(|host| hostname == host || hostname.ends_with(&format!(".{host}")))
            });
        if !trusted {
            return false;
        }
        operation.authorization_url = Some(url.to_string());
        drop(state);
        self.changed();
        true
    }

    fn begin_operation_command(&self, operation_id: &str, command: Command) {
        if let Some(operation) = self
            .shared
            .state
            .lock()
            .expect("runtime state poisoned")
            .active
            .as_mut()
            .filter(|operation| operation.id == operation_id)
        {
            operation.failure = Some(CliCommandFailure {
                command,
                exit_code: None,
            });
        }
    }

    fn finish_operation_command(
        &self,
        operation_id: &str,
        command: Command,
        exit_code: Option<i32>,
    ) {
        if let Some(operation) = self
            .shared
            .state
            .lock()
            .expect("runtime state poisoned")
            .active
            .as_mut()
            .filter(|operation| operation.id == operation_id)
        {
            operation.failure = Some(CliCommandFailure { command, exit_code });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u028a::executor::CliCommandExecutorOptions;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Serialize)]
    struct Account {
        state: &'static str,
    }

    fn executor() -> Arc<CliCommandExecutor> {
        Arc::new(CliCommandExecutor::local(CliCommandExecutorOptions {
            program: "fixture-cli".into(),
            executable: "/bin/sh".into(),
            command_timeout_ms: 5_000.0,
        }))
    }

    #[derive(Default)]
    struct MemoryLogger {
        entries: StdMutex<Vec<(String, Value)>>,
    }

    impl CliAccountLogger for MemoryLogger {
        fn error(&self, message: &str, details: Value) {
            self.entries
                .lock()
                .unwrap()
                .push((message.to_string(), details));
        }
    }

    type TestRuntime = CliAccountRuntime<Account, &'static str, &'static str, &'static str>;

    fn runtime_with(
        perform: CliPerform<Account, &'static str, &'static str, &'static str>,
        executor: Arc<CliCommandExecutor>,
        logger: Arc<dyn CliAccountLogger>,
    ) -> TestRuntime {
        CliAccountRuntime::new(CliAccountRuntimeOptions {
            name: "fixture".into(),
            account: Account { state: "unchecked" },
            check: "check",
            cancellable: vec!["authorizing"],
            authorization_hosts: vec!["example.com".into()],
            perform,
            executor,
            logger,
        })
    }

    async fn settled(
        runtime: &TestRuntime,
    ) -> CliAccountView<Account, &'static str, &'static str, &'static str> {
        for _ in 0..200 {
            if runtime.snapshot().result.is_some() {
                return runtime.snapshot();
            }
            dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("operation did not settle");
    }

    fn current_thread() -> dsh_prelude::tokio::runtime::Runtime {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn failure_details_match_the_oracle() {
        assert_eq!(
            failure_details(&CliCommandFailure {
                command: "login",
                exit_code: Some(3),
            }),
            vec!["login", "exit 3"]
        );
        assert_eq!(
            failure_details(&CliCommandFailure {
                command: "status",
                exit_code: None,
            }),
            vec!["status"]
        );
    }

    #[test]
    fn publishes_and_observes_without_starting_a_check() {
        let runtime: CliAccountRuntime<Account, &str, &str, &str> =
            CliAccountRuntime::new(CliAccountRuntimeOptions {
                name: "fixture".into(),
                account: Account { state: "unchecked" },
                check: "check",
                cancellable: vec!["authorizing"],
                authorization_hosts: vec!["example.com".into()],
                perform: Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
                executor: executor(),
                logger: Arc::new(TracingCliAccountLogger),
            });
        let changes = Arc::new(StdMutex::new(Vec::new()));
        let writer = Arc::clone(&changes);
        let observer_runtime = runtime.clone();
        let stop = runtime.observe(Arc::new(move || {
            writer
                .lock()
                .unwrap()
                .push(observer_runtime.snapshot().account.state);
            Ok(())
        }));
        runtime.publish(Account {
            state: "signed-out",
        });
        assert_eq!(*changes.lock().unwrap(), vec!["signed-out"]);
        stop();
        runtime.publish(Account { state: "signed-in" });
        assert_eq!(*changes.lock().unwrap(), vec!["signed-out"]);
    }

    #[test]
    fn runs_one_successful_operation_and_reports_its_result() {
        let tokio = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio.block_on(async {
            let runtime: CliAccountRuntime<Account, &str, &str, &str> =
                CliAccountRuntime::new(CliAccountRuntimeOptions {
                    name: "fixture".into(),
                    account: Account { state: "unchecked" },
                    check: "check",
                    cancellable: vec!["authorizing"],
                    authorization_hosts: vec!["example.com".into()],
                    perform: Arc::new(|kind, control, signal| {
                        Box::pin(async move {
                            assert_eq!(kind, "check");
                            let result = control
                                .run(
                                    "status",
                                    &["-c".into(), "printf in".into()],
                                    signal,
                                    CliRunOptions::default(),
                                )
                                .await
                                .map_err(|error| error.to_string())?;
                            control.publish(Account {
                                state: if result.stdout.trim() == "in" {
                                    "signed-in"
                                } else {
                                    "signed-out"
                                },
                            });
                            Ok(())
                        })
                    }),
                    executor: executor(),
                    logger: Arc::new(TracingCliAccountLogger),
                });
            let id = runtime.start("check").unwrap();
            assert_eq!(runtime.snapshot().operation.unwrap().id, id);
            for _ in 0..100 {
                if runtime.snapshot().result.is_some() {
                    break;
                }
                dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let snapshot = runtime.snapshot();
            assert_eq!(snapshot.account.state, "signed-in");
            let result = snapshot.result.unwrap();
            assert_eq!(result.id, id);
            assert_eq!(result.outcome, ConnectorOperationOutcome::Succeeded);
            runtime.dispose().await;
        });
    }

    #[test]
    fn accepts_only_trusted_https_authorization_hosts() {
        let tokio = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio.block_on(async {
            let offers = Arc::new(StdMutex::new(Vec::new()));
            let offer_writer = Arc::clone(&offers);
            let runtime: CliAccountRuntime<Account, &str, &str, &str> =
                CliAccountRuntime::new(CliAccountRuntimeOptions {
                    name: "fixture".into(),
                    account: Account { state: "unchecked" },
                    check: "check",
                    cancellable: vec!["authorizing"],
                    authorization_hosts: vec!["example.com".into()],
                    perform: Arc::new(move |_, control, _| {
                        let offers = Arc::clone(&offer_writer);
                        Box::pin(async move {
                            control
                                .stage(CliStage::Plugin("authorizing"))
                                .map_err(|error| error.to_string())?;
                            for link in [
                                "not a url",
                                "http://example.com/a",
                                "https://evil.test/a",
                                "https://user@example.com/a",
                                "https://:pw@example.com/a",
                                "https://auth.example.com/device?code=1",
                                "https://example.com/second",
                            ] {
                                offers.lock().unwrap().push(control.offer(link));
                            }
                            Ok(())
                        })
                    }),
                    executor: executor(),
                    logger: Arc::new(TracingCliAccountLogger),
                });
            let id = runtime.start("connect").unwrap();
            for _ in 0..100 {
                if runtime.snapshot().result.is_some() {
                    break;
                }
                dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(
                offers.lock().unwrap().clone(),
                vec![false, false, false, false, false, true, true]
            );
            assert_eq!(runtime.snapshot().result.unwrap().id, id);
            runtime.dispose().await;
        });
    }

    #[test]
    fn observer_errors_are_logged_and_do_not_stop_other_observers() {
        current_thread().block_on(async {
            let logger = Arc::new(MemoryLogger::default());
            let runtime = runtime_with(
                Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
                executor(),
                logger.clone(),
            );
            let _stop_failing = runtime.observe(Arc::new(|| Err("observer failed".to_string())));
            let calls = Arc::new(StdMutex::new(0usize));
            let writer = Arc::clone(&calls);
            let _stop_counting = runtime.observe(Arc::new(move || {
                *writer.lock().unwrap() += 1;
                Ok(())
            }));

            let id = runtime.start("check").unwrap();
            let view = settled(&runtime).await;
            assert_eq!(view.result.unwrap().id, id);
            assert!(*calls.lock().unwrap() >= 2);
            let entries = logger.entries.lock().unwrap();
            assert!(!entries.is_empty());
            assert!(entries.iter().all(|(message, details)| {
                message == "fixture: account observer failed: %o"
                    && details == &Value::String("observer failed".to_string())
            }));
            drop(entries);
            runtime.dispose().await;
        });
    }

    #[test]
    fn cancels_only_cancellable_phases_withdraws_links_and_rejects_late_links() {
        current_thread().block_on(async {
            let late = Arc::new(StdMutex::new(Vec::new()));
            let late_writer = Arc::clone(&late);
            let runtime = runtime_with(
                Arc::new(move |_, control, signal| {
                    let late = Arc::clone(&late_writer);
                    Box::pin(async move {
                        control
                            .stage(CliStage::Plugin("authorizing"))
                            .map_err(|error| error.to_string())?;
                        assert!(control.offer("https://example.com/device"));
                        let result = control
                            .run(
                                "login",
                                &["-c".into(), "sleep 30".into()],
                                signal,
                                CliRunOptions {
                                    awaits_user: true,
                                    on_line: None,
                                },
                            )
                            .await;
                        late.lock()
                            .unwrap()
                            .push(control.offer("https://example.com/late"));
                        result.map(|_| ()).map_err(|error| error.to_string())
                    })
                }),
                executor(),
                Arc::new(MemoryLogger::default()),
            );
            let id = runtime.start("connect").unwrap();
            for _ in 0..100 {
                if runtime
                    .snapshot()
                    .operation
                    .and_then(|operation| operation.authorization_url)
                    .as_deref()
                    == Some("https://example.com/device")
                {
                    break;
                }
                dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
            }
            runtime.cancel("other").await;
            assert_eq!(
                runtime.snapshot().operation.unwrap().phase,
                CliOperationPhase::Plugin("authorizing")
            );

            let cancelling = runtime.cancel(&id);
            dsh_prelude::futures::pin_mut!(cancelling);
            assert!(dsh_prelude::futures::poll!(cancelling.as_mut()).is_pending());
            let operation = runtime.snapshot().operation.unwrap();
            assert_eq!(operation.phase, CliOperationPhase::Cancelling);
            assert!(!operation.cancellable);
            assert_eq!(operation.authorization_url, None);
            cancelling.await;

            let view = runtime.snapshot();
            assert_eq!(
                view.result.unwrap().outcome,
                ConnectorOperationOutcome::Cancelled
            );
            assert_eq!(late.lock().unwrap().clone(), vec![false]);
            runtime.dispose().await;
        });
    }

    #[test]
    fn ignores_cancellation_in_the_checking_phase() {
        current_thread().block_on(async {
            let runtime = runtime_with(
                Arc::new(|_, control, signal| {
                    Box::pin(async move {
                        control
                            .run(
                                "status",
                                &["-c".into(), "printf out".into()],
                                signal,
                                CliRunOptions::default(),
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        control.publish(Account {
                            state: "signed-out",
                        });
                        Ok(())
                    })
                }),
                executor(),
                Arc::new(MemoryLogger::default()),
            );
            let id = runtime.start("check").unwrap();
            runtime.cancel(&id).await;
            assert_eq!(
                runtime.snapshot().operation.unwrap().phase,
                CliOperationPhase::Checking
            );
            let view = settled(&runtime).await;
            assert_eq!(
                view.result.unwrap().outcome,
                ConnectorOperationOutcome::Succeeded
            );
            runtime.dispose().await;
        });
    }

    #[test]
    fn runs_one_operation_at_a_time_and_refreshes_only_when_idle() {
        current_thread().block_on(async {
            let runtime = runtime_with(
                Arc::new(|_, _, _| {
                    Box::pin(async {
                        dsh_prelude::tokio::time::sleep(Duration::from_millis(40)).await;
                        Ok(())
                    })
                }),
                executor(),
                Arc::new(MemoryLogger::default()),
            );
            let first = runtime.start("check").unwrap();
            assert_eq!(
                runtime.start("connect").unwrap_err().message(),
                "fixture: another account operation is in progress"
            );
            runtime.refresh();
            let first_view = settled(&runtime).await;
            assert_eq!(first_view.result.unwrap().id, first);

            runtime.refresh();
            let operation = runtime.snapshot().operation.unwrap();
            assert_eq!(operation.kind, "check");
            let second = operation.id;
            assert_ne!(second, first);
            settled(&runtime).await;
            runtime.dispose().await;
        });
    }

    #[test]
    fn failed_operations_report_only_the_last_command_and_exit_code() {
        current_thread().block_on(async {
            let logger = Arc::new(MemoryLogger::default());
            let runtime = runtime_with(
                Arc::new(|_, control, signal| {
                    Box::pin(async move {
                        control
                            .stage(CliStage::Plugin("authorizing"))
                            .map_err(|error| error.to_string())?;
                        control
                            .run(
                                "login",
                                &["-c".into(), "printf token=secret-token >&2; exit 7".into()],
                                signal,
                                CliRunOptions::default(),
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        Err("login printed secret-token".to_string())
                    })
                }),
                executor(),
                logger.clone(),
            );
            let id = runtime.start("connect").unwrap();
            let view = settled(&runtime).await;
            let result = view.result.unwrap();
            assert_eq!(result.id, id);
            assert_eq!(result.outcome, ConnectorOperationOutcome::Failed);
            assert_eq!(
                result.failure,
                Some(CliCommandFailure {
                    command: "login",
                    exit_code: Some(7),
                })
            );
            let entries = logger.entries.lock().unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].0, "fixture: account operation failed: %o");
            assert_eq!(entries[0].1["kind"], Value::String("connect".into()));
            assert_eq!(entries[0].1["phase"], Value::String("authorizing".into()));
            assert_eq!(entries[0].1["command"], Value::String("login".into()));
            assert_eq!(entries[0].1["exitCode"], Value::Number(7.into()));
            assert!(
                !serde_json::to_string(&*entries)
                    .unwrap()
                    .contains("secret-token")
            );
            drop(entries);
            runtime.dispose().await;
        });
    }

    #[test]
    fn reports_an_attempted_command_without_an_exit_and_failures_without_a_command() {
        current_thread().block_on(async {
            let missing_executor = Arc::new(CliCommandExecutor::local(CliCommandExecutorOptions {
                program: "fixture-cli".into(),
                executable: "/definitely/missing/fixture-cli".into(),
                command_timeout_ms: 5_000.0,
            }));
            let lookup_runtime = runtime_with(
                Arc::new(|_, control, signal| {
                    Box::pin(async move {
                        control
                            .run("status", &[], signal, CliRunOptions::default())
                            .await
                            .map_err(|error| error.to_string())?;
                        Ok(())
                    })
                }),
                missing_executor,
                Arc::new(MemoryLogger::default()),
            );
            lookup_runtime.start("check").unwrap();
            let lookup_view = settled(&lookup_runtime).await;
            assert_eq!(
                lookup_view.result.unwrap().failure,
                Some(CliCommandFailure {
                    command: "status",
                    exit_code: None,
                })
            );
            lookup_runtime.dispose().await;

            let logger = Arc::new(MemoryLogger::default());
            let no_command_runtime = runtime_with(
                Arc::new(|_, _, _| Box::pin(async { Err("bad state".to_string()) })),
                executor(),
                logger.clone(),
            );
            no_command_runtime.start("check").unwrap();
            let view = settled(&no_command_runtime).await;
            assert_eq!(view.result.unwrap().failure, None);
            let entries = logger.entries.lock().unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].1["phase"], Value::String("checking".into()));
            assert!(entries[0].1.get("command").is_none());
            drop(entries);
            no_command_runtime.dispose().await;
        });
    }

    #[test]
    fn disposal_cancels_account_work_and_refuses_new_work() {
        current_thread().block_on(async {
            let runtime = runtime_with(
                Arc::new(|_, control, signal| {
                    Box::pin(async move {
                        control
                            .stage(CliStage::Plugin("authorizing"))
                            .map_err(|error| error.to_string())?;
                        control
                            .run(
                                "login",
                                &["-c".into(), "sleep 30".into()],
                                signal,
                                CliRunOptions {
                                    awaits_user: true,
                                    on_line: None,
                                },
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        Ok(())
                    })
                }),
                executor(),
                Arc::new(MemoryLogger::default()),
            );
            let id = runtime.start("connect").unwrap();
            for _ in 0..100 {
                if runtime.snapshot().operation.unwrap().phase
                    == CliOperationPhase::Plugin("authorizing")
                {
                    break;
                }
                dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
            }
            runtime.dispose().await;
            let result = runtime.snapshot().result.unwrap();
            assert_eq!(result.id, id);
            assert_eq!(result.outcome, ConnectorOperationOutcome::Cancelled);
            assert_eq!(
                runtime.start("check").unwrap_err().message(),
                "fixture: plugin disposed"
            );
            runtime.refresh();
            assert!(runtime.snapshot().operation.is_none());
            runtime.dispose().await;
        });
    }
}
