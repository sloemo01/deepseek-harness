//! Behavioral tests translated from the TypeScript package specs.

use dsh_prelude::async_trait;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::account::{
    AbortSignal, OutputStream, TencentMeetingCommandResult, TencentMeetingGuides,
    TencentMeetingOperationControl, TencentMeetingOperationError, TencentMeetingRunOptions,
    abort_signal_pair, perform_with,
};
use super::locales::{keys, text};
use super::plugin::{
    CliAccountPluginRegistration, Config, TencentMeetingAccountHandle, TencentMeetingPluginContext,
    TencentMeetingUpstreamSkillsHandle, UpstreamSkillsPluginRegistration, apply,
};
use super::presentation::{
    ConnectorAccountButtonVariant, ConnectorAccountCommand, ConnectorAccountPhase, copy,
    operations, present_account, with_failure_details,
};
use super::types::{
    ConnectorOperationOutcome, TencentMeetingAccountState, TencentMeetingCommand,
    TencentMeetingCommandFailure, TencentMeetingOperation, TencentMeetingOperationKind,
    TencentMeetingOperationPhase, TencentMeetingOperationResult, TencentMeetingSignIn,
    TencentMeetingStage, TencentMeetingState, UpstreamSkillsState,
};

const CONNECTED_STATUS: &str = "Logged in\n  OpenId:  ou_fixture\n  UserName:  测试 用户\n  AccessToken:  valid (expires at 2026-11-01 10:00:00, remaining 15d 0h 6m)\n  RefreshToken: valid (expires at 2027-01-01 10:00:00, remaining 76d 0h 6m)\n";
const NOT_LOGGED_IN: &str = "Not logged in. Please use 'tmeet auth login' to authenticate.\n";
const UNVERIFIED_STATUS: &str = "Logged in\n  OpenId:  ou_fixture\n  AccessToken:  valid (expires at 2026-11-01 10:00:00, remaining 15d 0h 6m)\n  RefreshToken: valid (expires at 2027-01-01 10:00:00, remaining 76d 0h 6m)\n";
const LOGIN_LINK: &str =
    "https://meeting.tencent.com/marketplace/tencentmeeting-cli-auth.html?code=fixture-code";

fn block_on<F: Future>(future: F) -> F::Output {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

struct ScriptedGuides {
    state: Mutex<UpstreamSkillsState>,
    retries: AtomicUsize,
}

impl ScriptedGuides {
    fn new(state: UpstreamSkillsState) -> Self {
        Self {
            state: Mutex::new(state),
            retries: AtomicUsize::new(0),
        }
    }
}

impl TencentMeetingGuides for ScriptedGuides {
    fn state(&self) -> UpstreamSkillsState {
        *self.state.lock().unwrap()
    }

    fn retry(&self) {
        self.retries.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state.lock().unwrap();
        if *state == UpstreamSkillsState::Failed {
            *state = UpstreamSkillsState::Downloading;
        }
    }
}

struct ScriptedControl {
    stages: Mutex<Vec<TencentMeetingStage>>,
    offers: Mutex<Vec<String>>,
    published: Mutex<Vec<TencentMeetingAccountState>>,
    commands: Mutex<Vec<(TencentMeetingCommand, Vec<String>, bool)>>,
    replies: Mutex<HashMap<TencentMeetingCommand, VecDeque<TencentMeetingCommandResult>>>,
    lines: Mutex<Vec<(OutputStream, String)>>,
}

impl ScriptedControl {
    fn new() -> Self {
        Self {
            stages: Mutex::new(Vec::new()),
            offers: Mutex::new(Vec::new()),
            published: Mutex::new(Vec::new()),
            commands: Mutex::new(Vec::new()),
            replies: Mutex::new(HashMap::new()),
            lines: Mutex::new(Vec::new()),
        }
    }

    fn reply(&self, command: TencentMeetingCommand, stdout: &str, exit_code: Option<i32>) {
        self.replies
            .lock()
            .unwrap()
            .entry(command)
            .or_default()
            .push_back(TencentMeetingCommandResult {
                exit_code,
                stdout: stdout.into(),
                stderr: String::new(),
            });
    }

    fn write(&self, stream: OutputStream, line: &str) {
        self.lines.lock().unwrap().push((stream, line.to_owned()));
    }

    fn commands(&self) -> Vec<TencentMeetingCommand> {
        self.commands
            .lock()
            .unwrap()
            .iter()
            .map(|(command, _, _)| *command)
            .collect()
    }
}

#[async_trait]
impl TencentMeetingOperationControl for ScriptedControl {
    fn stage(&self, phase: TencentMeetingStage) -> Result<(), TencentMeetingOperationError> {
        self.stages.lock().unwrap().push(phase);
        Ok(())
    }

    fn offer(&self, url: &str) -> bool {
        self.offers.lock().unwrap().push(url.to_owned());
        url.starts_with("https://meeting.tencent.com/")
    }

    async fn run(
        &self,
        command: TencentMeetingCommand,
        args: &[&str],
        _signal: &AbortSignal,
        mut options: TencentMeetingRunOptions<'_>,
    ) -> Result<TencentMeetingCommandResult, TencentMeetingOperationError> {
        let awaits_user = options.awaits_user;
        if let Some(on_line) = options.on_line.as_deref_mut() {
            for (stream, line) in self.lines.lock().unwrap().iter() {
                on_line(*stream, line);
            }
        }
        self.commands.lock().unwrap().push((
            command,
            args.iter().map(|arg| (*arg).to_owned()).collect(),
            awaits_user,
        ));
        let reply = self
            .replies
            .lock()
            .unwrap()
            .entry(command)
            .or_default()
            .pop_front()
            .unwrap_or(TencentMeetingCommandResult {
                exit_code: Some(1),
                stdout: String::new(),
                stderr: "unexpected command".into(),
            });
        Ok(reply)
    }

    fn publish(&self, account: TencentMeetingAccountState) {
        self.published.lock().unwrap().push(account);
    }
}

type GuideListener = Box<dyn Fn(UpstreamSkillsState) + Send + Sync + 'static>;

struct TestGuidesInner {
    directory: std::path::PathBuf,
    state: Mutex<UpstreamSkillsState>,
    listeners: Mutex<Vec<(usize, GuideListener)>>,
    next_listener: AtomicUsize,
    retries: AtomicUsize,
}

#[derive(Clone)]
struct TestGuidesHandle {
    inner: Arc<TestGuidesInner>,
}

impl TestGuidesHandle {
    fn new(directory: std::path::PathBuf, state: UpstreamSkillsState) -> Self {
        Self {
            inner: Arc::new(TestGuidesInner {
                directory,
                state: Mutex::new(state),
                listeners: Mutex::new(Vec::new()),
                next_listener: AtomicUsize::new(0),
                retries: AtomicUsize::new(0),
            }),
        }
    }

    fn set_state(&self, state: UpstreamSkillsState) {
        *self.inner.state.lock().unwrap() = state;
        for (_, listener) in self.inner.listeners.lock().unwrap().iter() {
            listener(state);
        }
    }
}

impl TencentMeetingGuides for TestGuidesHandle {
    fn state(&self) -> UpstreamSkillsState {
        *self.inner.state.lock().unwrap()
    }

    fn retry(&self) {
        self.inner.retries.fetch_add(1, Ordering::SeqCst);
        let mut state = self.inner.state.lock().unwrap();
        if *state == UpstreamSkillsState::Failed {
            *state = UpstreamSkillsState::Downloading;
        }
    }
}

impl TencentMeetingUpstreamSkillsHandle for TestGuidesHandle {
    fn directory(&self) -> &std::path::Path {
        &self.inner.directory
    }

    fn watch(&self, listener: GuideListener) -> Box<dyn FnOnce() + Send + 'static> {
        let id = self.inner.next_listener.fetch_add(1, Ordering::SeqCst);
        self.inner.listeners.lock().unwrap().push((id, listener));
        let inner = Arc::clone(&self.inner);
        Box::new(move || {
            inner
                .listeners
                .lock()
                .unwrap()
                .retain(|(candidate, _)| *candidate != id);
        })
    }

    fn dispose(&self) {}
}

struct TestAccountInner {
    view: Mutex<TencentMeetingState>,
}

#[derive(Clone)]
struct TestAccountHandle {
    inner: Arc<TestAccountInner>,
}

impl TestAccountHandle {
    fn new(account: TencentMeetingAccountState) -> Self {
        Self {
            inner: Arc::new(TestAccountInner {
                view: Mutex::new(TencentMeetingState::account_only(account)),
            }),
        }
    }
}

impl TencentMeetingAccountHandle for TestAccountHandle {
    fn snapshot(&self) -> TencentMeetingState {
        self.inner.view.lock().unwrap().clone()
    }

    fn publish(&self, account: TencentMeetingAccountState) {
        self.inner.view.lock().unwrap().account = account;
    }

    fn refresh(&self) {}

    fn dispose(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

struct CliRegistrationRecord {
    executable: std::path::PathBuf,
    initial_account: TencentMeetingAccountState,
    operation_count: usize,
    authorization_hosts: Vec<String>,
}

struct TestPluginContext {
    guides: TestGuidesHandle,
    account: Mutex<Option<TestAccountHandle>>,
    upstream_registration: Mutex<Option<UpstreamSkillsPluginRegistration>>,
    cli_registration: Mutex<Option<CliRegistrationRecord>>,
    effects: Mutex<Vec<Box<dyn FnOnce() + Send + 'static>>>,
}

impl TestPluginContext {
    fn new(guides: TestGuidesHandle) -> Self {
        Self {
            guides,
            account: Mutex::new(None),
            upstream_registration: Mutex::new(None),
            cli_registration: Mutex::new(None),
            effects: Mutex::new(Vec::new()),
        }
    }
}

impl TencentMeetingPluginContext for TestPluginContext {
    type Guides = TestGuidesHandle;
    type Account = TestAccountHandle;
    type Error = String;

    fn register_upstream_skills(
        &self,
        registration: UpstreamSkillsPluginRegistration,
    ) -> Result<Self::Guides, Self::Error> {
        *self.upstream_registration.lock().unwrap() = Some(registration);
        Ok(self.guides.clone())
    }

    fn register_cli_account(
        &self,
        registration: CliAccountPluginRegistration,
    ) -> Result<Self::Account, Self::Error> {
        *self.cli_registration.lock().unwrap() = Some(CliRegistrationRecord {
            executable: registration.cli.executable.clone(),
            initial_account: registration.account.clone(),
            operation_count: registration.operations.len(),
            authorization_hosts: registration.authorization_hosts.clone(),
        });
        let account = TestAccountHandle::new(registration.account);
        *self.account.lock().unwrap() = Some(account.clone());
        Ok(account)
    }

    fn effect(
        &self,
        register: Box<dyn FnOnce() -> Box<dyn FnOnce() + Send + 'static> + Send + 'static>,
    ) -> Result<(), Self::Error> {
        let disposer = register();
        self.effects.lock().unwrap().push(disposer);
        Ok(())
    }
}

fn signal() -> AbortSignal {
    abort_signal_pair().1
}

#[test]
fn check_retries_the_guide_and_publishes_the_observed_account() {
    let guides = ScriptedGuides::new(UpstreamSkillsState::Failed);
    let control = ScriptedControl::new();
    control.reply(TencentMeetingCommand::AuthStatus, NOT_LOGGED_IN, Some(0));
    let performer = perform_with(&guides);

    let outcome =
        block_on(performer.perform(TencentMeetingOperationKind::Check, &control, &signal()));
    outcome.unwrap();

    assert_eq!(guides.retries.load(Ordering::SeqCst), 1);
    assert_eq!(control.commands(), [TencentMeetingCommand::AuthStatus]);
    assert_eq!(
        control.published.lock().unwrap().as_slice(),
        [TencentMeetingAccountState::new(
            TencentMeetingSignIn::SignedOut,
            UpstreamSkillsState::Downloading
        )]
    );
}

#[test]
fn sign_in_offers_only_https_link_lines_and_confirms_the_sign_in() {
    let guides = ScriptedGuides::new(UpstreamSkillsState::Installed);
    let control = ScriptedControl::new();
    control.reply(
        TencentMeetingCommand::AuthLogin,
        "Login successful.\n",
        Some(0),
    );
    control.reply(TencentMeetingCommand::AuthStatus, CONNECTED_STATUS, Some(0));
    control.write(
        OutputStream::Stderr,
        &format!("authorize url: {LOGIN_LINK}"),
    );
    control.write(
        OutputStream::Stdout,
        "Please open the following URL in your browser to authorize",
    );
    control.write(
        OutputStream::Stdout,
        "authorize url: http://meeting.tencent.com/insecure",
    );
    control.write(
        OutputStream::Stdout,
        "authorize url: https://evil.example/auth",
    );
    control.write(
        OutputStream::Stdout,
        &format!("authorize url: {LOGIN_LINK}"),
    );
    let performer = perform_with(&guides);

    block_on(performer.perform(TencentMeetingOperationKind::SignIn, &control, &signal())).unwrap();

    assert_eq!(
        control.stages.lock().unwrap().as_slice(),
        [
            TencentMeetingStage::Authorizing,
            TencentMeetingStage::Checking
        ]
    );
    assert_eq!(
        control.commands(),
        [
            TencentMeetingCommand::AuthLogin,
            TencentMeetingCommand::AuthStatus
        ]
    );
    assert_eq!(
        control.offers.lock().unwrap().as_slice(),
        ["https://evil.example/auth", LOGIN_LINK]
    );
    assert_eq!(
        control.published.lock().unwrap().as_slice(),
        [TencentMeetingAccountState::new(
            TencentMeetingSignIn::Connected {
                user_name: "测试 用户".into()
            },
            UpstreamSkillsState::Installed
        )]
    );
    assert_eq!(
        control.commands.lock().unwrap()[0].2,
        true,
        "auth login uses the authorization deadline"
    );
}

#[test]
fn sign_in_failures_have_the_exact_safe_error_messages() {
    let guides = ScriptedGuides::new(UpstreamSkillsState::Installed);
    let control = ScriptedControl::new();
    control.reply(TencentMeetingCommand::AuthLogin, "", Some(1));
    let performer = perform_with(&guides);
    let error =
        block_on(performer.perform(TencentMeetingOperationKind::SignIn, &control, &signal()))
            .unwrap_err();
    assert_eq!(error.message(), "tencent-meeting: auth login exited with 1");

    let control = ScriptedControl::new();
    control.reply(TencentMeetingCommand::AuthLogin, "", Some(0));
    control.reply(
        TencentMeetingCommand::AuthStatus,
        UNVERIFIED_STATUS,
        Some(0),
    );
    let error =
        block_on(performer.perform(TencentMeetingOperationKind::SignIn, &control, &signal()))
            .unwrap_err();
    assert_eq!(
        error.message(),
        "tencent-meeting: auth login left no verified sign-in"
    );
}

#[test]
fn sign_out_checks_again_only_after_success() {
    let guides = ScriptedGuides::new(UpstreamSkillsState::Installed);
    let control = ScriptedControl::new();
    control.reply(
        TencentMeetingCommand::AuthLogout,
        "Logout success.\n",
        Some(0),
    );
    control.reply(TencentMeetingCommand::AuthStatus, NOT_LOGGED_IN, Some(0));
    let performer = perform_with(&guides);

    block_on(performer.perform(TencentMeetingOperationKind::SignOut, &control, &signal())).unwrap();
    assert_eq!(
        control.commands(),
        [
            TencentMeetingCommand::AuthLogout,
            TencentMeetingCommand::AuthStatus
        ]
    );

    let control = ScriptedControl::new();
    control.reply(TencentMeetingCommand::AuthLogout, "", Some(1));
    let error =
        block_on(performer.perform(TencentMeetingOperationKind::SignOut, &control, &signal()))
            .unwrap_err();
    assert_eq!(
        error.message(),
        "tencent-meeting: auth logout exited with 1"
    );
    assert_eq!(control.commands(), [TencentMeetingCommand::AuthLogout]);
}

#[test]
fn unknown_or_failed_status_never_becomes_signed_out() {
    let guides = ScriptedGuides::new(UpstreamSkillsState::Installed);
    let control = ScriptedControl::new();
    control.reply(
        TencentMeetingCommand::AuthStatus,
        "Signed in as ou_fixture\n",
        Some(0),
    );
    let performer = perform_with(&guides);
    let error =
        block_on(performer.perform(TencentMeetingOperationKind::Check, &control, &signal()))
            .unwrap_err();
    assert_eq!(
        error.message(),
        "tencent-meeting: auth status exited with 0 or printed an unknown status"
    );
    assert!(control.published.lock().unwrap().is_empty());
}

fn signed_out_state() -> TencentMeetingState {
    TencentMeetingState::account_only(TencentMeetingAccountState::new(
        TencentMeetingSignIn::SignedOut,
        UpstreamSkillsState::Installed,
    ))
}

#[test]
fn presentation_offers_the_next_step_for_each_account_state() {
    let shown = present_account(&signed_out_state(), text);
    assert_eq!(shown.phase, ConnectorAccountPhase::Disconnected);
    assert_eq!(
        shown.connect,
        Some(ConnectorAccountCommand::Start {
            operation: TencentMeetingOperationKind::SignIn,
        })
    );
    assert_eq!(shown.buttons.len(), 1);
    assert_eq!(
        shown.buttons[0].variant,
        Some(ConnectorAccountButtonVariant::Primary)
    );
    assert_eq!(
        shown.detail.as_ref().unwrap()["zh"],
        "登录腾讯会议账号后，就可以在对话中使用会议、录制、纪要和会议报告等功能。"
    );

    let mut connected = signed_out_state();
    connected.account = TencentMeetingAccountState::new(
        TencentMeetingSignIn::Connected {
            user_name: "测试用户".into(),
        },
        UpstreamSkillsState::Installed,
    );
    let shown = present_account(&connected, text);
    assert_eq!(shown.phase, ConnectorAccountPhase::Connected);
    assert_eq!(
        shown.detail.as_ref().unwrap()["zh"],
        "已登录为 测试用户。可以在对话中直接请 Agent 使用腾讯会议。"
    );
    let confirm = shown.buttons[0].confirm.as_ref().unwrap();
    assert_eq!(confirm.title["zh"], "退出腾讯会议登录？");

    let mut unverified = signed_out_state();
    unverified.account.sign_in = TencentMeetingSignIn::Unverified;
    let shown = present_account(&unverified, text);
    assert_eq!(shown.phase, ConnectorAccountPhase::Unavailable);
    assert_eq!(
        shown.buttons[0].command,
        ConnectorAccountCommand::Start {
            operation: TencentMeetingOperationKind::Check,
        }
    );
}

#[test]
fn presentation_models_authorization_cancellation_and_guide_notes() {
    let mut view = signed_out_state();
    view.operation = Some(TencentMeetingOperation {
        id: "op".into(),
        kind: TencentMeetingOperationKind::SignIn,
        phase: TencentMeetingOperationPhase::Authorizing,
        cancellable: true,
        authorization_url: Some("https://meeting.tencent.com/authorize".into()),
    });
    let shown = present_account(&view, text);
    assert_eq!(shown.phase, ConnectorAccountPhase::Connecting);
    assert_eq!(shown.status["zh"], "等待在腾讯会议页面授权");
    assert_eq!(
        shown.detail.as_ref().unwrap()["en"].contains("If the page did not open"),
        true
    );
    assert_eq!(
        shown
            .buttons
            .iter()
            .map(|button| &button.command)
            .collect::<Vec<_>>(),
        [
            &ConnectorAccountCommand::Open,
            &ConnectorAccountCommand::Cancel
        ]
    );

    view.account.skills = UpstreamSkillsState::Failed;
    view.operation = None;
    let shown = present_account(&view, text);
    assert_eq!(shown.notes.len(), 1);
    assert_eq!(
        shown.notes[0].text["en"],
        "The Tencent Meeting skill could not be downloaded, so the agent cannot use the Tencent Meeting guide yet. Check that this computer can reach GitHub, then retry."
    );
    assert_eq!(
        shown.notes[0].button.as_ref().unwrap().command,
        ConnectorAccountCommand::Start {
            operation: TencentMeetingOperationKind::Check,
        }
    );
}

#[test]
fn operations_and_copy_carry_exact_localized_text() {
    let operations = operations(text);
    assert_eq!(operations.len(), 3);
    assert_eq!(operations[0].kind, TencentMeetingOperationKind::Check);
    assert!(operations[0].notice.is_none());
    assert_eq!(
        operations[1].notice.as_ref().unwrap()["en"],
        "Tencent Meeting connected"
    );
    assert_eq!(
        operations[2].notice.as_ref().unwrap()["zh"],
        "已退出腾讯会议登录"
    );

    let copy = copy(text);
    assert_eq!(copy.title["en"], "Tencent Meeting account");
    assert_eq!(copy.activation.connect["zh"], "连接腾讯会议");
    assert_eq!(keys::NOTICE_CONNECTED, "notice.connected");
}

#[test]
fn failed_operations_show_safe_guidance_and_service_diagnostic_details() {
    let failure = TencentMeetingCommandFailure {
        command: TencentMeetingCommand::AuthLogin,
        exit_code: Some(1),
    };
    let mut view = signed_out_state();
    view.result = Some(TencentMeetingOperationResult {
        id: "op".into(),
        kind: TencentMeetingOperationKind::SignIn,
        outcome: ConnectorOperationOutcome::Failed,
        failure: Some(failure.clone()),
    });
    let shown = with_failure_details(
        present_account(&view, text),
        view.result
            .as_ref()
            .and_then(|result| result.failure.as_ref()),
    );
    let shown_failure = shown.failure.as_ref().unwrap();
    assert_eq!(
        shown_failure.text["en"],
        "The action did not finish. Try again."
    );
    assert_eq!(
        shown_failure.details.as_ref().unwrap(),
        &vec!["auth-login".to_owned(), "exit 1".to_owned()]
    );

    view.result.as_mut().unwrap().outcome = ConnectorOperationOutcome::Cancelled;
    view.result.as_mut().unwrap().failure = None;
    assert!(present_account(&view, text).failure.is_none());
}

#[cfg(unix)]
#[test]
fn apply_registers_both_halves_and_republishes_guide_state_with_the_account() {
    use std::os::unix::fs::PermissionsExt;

    let unique = format!(
        "dsh-tencent-meeting-apply-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    let bin_dir = root.join("bin");
    let skills_dir = root.join("skills");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&skills_dir).unwrap();
    let executable = bin_dir.join("tmeet");
    std::fs::write(&executable, b"").unwrap();
    let mut permissions = std::fs::metadata(&executable).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&executable, permissions).unwrap();

    let guides = TestGuidesHandle::new(skills_dir.clone(), UpstreamSkillsState::Installed);
    let ctx = TestPluginContext::new(guides.clone());
    let config = Config {
        bin_dir: Some(bin_dir.to_string_lossy().into_owned()),
        skills_dir: Some(skills_dir.to_string_lossy().into_owned()),
    };

    apply(&ctx, &config).unwrap();

    {
        let upstream_registration = ctx.upstream_registration.lock().unwrap();
        let upstream = upstream_registration.as_ref().unwrap();
        assert_eq!(upstream.name, "tencent-meeting");
        assert_eq!(upstream.skills_dir.as_deref(), Some(skills_dir.as_path()));
        assert_eq!(upstream.set.sha256, super::skills::TMEET_SKILLS.sha256);
    }

    let cli = ctx.cli_registration.lock().unwrap();
    let cli = cli.as_ref().unwrap();
    assert_eq!(cli.executable, executable);
    assert_eq!(
        cli.initial_account,
        TencentMeetingAccountState::unchecked(UpstreamSkillsState::Installed)
    );
    assert_eq!(cli.operation_count, 3);
    assert_eq!(cli.authorization_hosts, ["meeting.tencent.com"]);
    assert_eq!(ctx.effects.lock().unwrap().len(), 1);

    let account = ctx.account.lock().unwrap().clone().unwrap();
    account.publish(TencentMeetingAccountState::new(
        TencentMeetingSignIn::Connected {
            user_name: "测试用户".into(),
        },
        UpstreamSkillsState::Installed,
    ));
    guides.set_state(UpstreamSkillsState::Failed);
    let view = account.snapshot();
    assert_eq!(view.account.skills, UpstreamSkillsState::Failed);
    assert_eq!(view.account.user_name(), Some("测试用户"));

    let _ = std::fs::remove_dir_all(&root);
}
