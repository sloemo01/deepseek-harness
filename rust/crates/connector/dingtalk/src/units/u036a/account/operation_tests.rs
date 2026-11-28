//! Scripted-control behavior tests for account operations.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use super::*;

struct NeverAbort;
impl DingtalkAbortSignal for NeverAbort {
    fn aborted(&self) -> bool {
        false
    }
}

struct MockRelease {
    installed: bool,
    install_error: Option<String>,
}

#[async_trait]
impl DingtalkRelease for MockRelease {
    fn installed(&self) -> bool {
        self.installed
    }
    async fn install(&self, _signal: &dyn DingtalkAbortSignal) -> Result<(), String> {
        match &self.install_error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
}

#[derive(Default)]
struct ControlState {
    stages: Vec<DingtalkOperationPhase>,
    offers: Vec<String>,
    published: Vec<DingtalkAccountState>,
    commands: Vec<(DingtalkCommand, Vec<String>)>,
}

struct MockControl {
    state: Mutex<ControlState>,
    replies: Mutex<VecDeque<CliCommandResult>>,
    login_lines: Vec<(DingtalkStream, String)>,
}

impl MockControl {
    fn new(replies: Vec<CliCommandResult>) -> Self {
        Self {
            state: Mutex::new(ControlState::default()),
            replies: Mutex::new(replies.into()),
            login_lines: vec![],
        }
    }
    fn login_lines(mut self, lines: &[(&str, DingtalkStream)]) -> Self {
        self.login_lines = lines
            .iter()
            .map(|(line, stream)| (*stream, (*line).to_string()))
            .collect();
        self
    }
}

#[async_trait]
impl DingtalkOperationControl for MockControl {
    fn stage(&self, phase: DingtalkOperationPhase) {
        self.state.lock().unwrap().stages.push(phase);
    }
    fn offer(&self, url: String) -> bool {
        self.state.lock().unwrap().offers.push(url);
        true
    }
    async fn run(
        &self,
        command: DingtalkCommand,
        args: &[&str],
        _signal: &dyn DingtalkAbortSignal,
        mut options: DingtalkRunOptions<'_>,
    ) -> Result<CliCommandResult, String> {
        self.state
            .lock()
            .unwrap()
            .commands
            .push((command, args.iter().map(|arg| (*arg).to_string()).collect()));
        if command == DingtalkCommand::AuthLogin {
            if let Some(on_line) = options.on_line.as_deref_mut() {
                for (stream, line) in &self.login_lines {
                    on_line(*stream, line);
                }
            }
        }
        Ok(self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(CliCommandResult {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: 0,
            }))
    }
    fn publish(&self, account: DingtalkAccountState) {
        self.state.lock().unwrap().published.push(account);
    }
}

fn reply(stdout: &str) -> CliCommandResult {
    CliCommandResult {
        stdout: stdout.into(),
        stderr: String::new(),
        exit_code: 0,
    }
}

const CONNECTED: &str = r#"{"authenticated":true,"user_name":"测试用户","corp_name":"测试组织","corp_id":"corp-fixture","user_id":"user-fixture"}"#;
const SIGNED_OUT: &str = r#"{"authenticated":false,"message":"未登录"}"#;

fn performer(installed: bool, install_error: Option<String>) -> DingtalkPerformer<MockRelease> {
    perform_with(Arc::new(MockRelease {
        installed,
        install_error,
    }))
}

#[dsh_prelude::tokio::test]
async fn check_publishes_account_and_profile() {
    let performer = performer(true, None);
    let control = MockControl::new(vec![reply(CONNECTED)]);
    performer
        .perform(DingtalkOperationKind::Check, &control, &NeverAbort)
        .await
        .unwrap();
    assert_eq!(
        performer.profile().as_deref(),
        Some("corp-fixture:user-fixture")
    );
    let state = control.state.lock().unwrap();
    assert_eq!(
        state.commands,
        vec![(
            DingtalkCommand::AuthStatus,
            vec![
                "auth".into(),
                "status".into(),
                "--format".into(),
                "json".into()
            ],
        )]
    );
    assert_eq!(
        state.published,
        vec![DingtalkAccountState::Connected {
            user_name: Some("测试用户".into()),
            corp_name: Some("测试组织".into()),
        }]
    );
}

#[dsh_prelude::tokio::test]
async fn failed_install_publishes_not_installed_before_error() {
    let performer = performer(false, Some("network unavailable".into()));
    let control = MockControl::new(vec![]);
    let failure = performer
        .perform(DingtalkOperationKind::Check, &control, &NeverAbort)
        .await
        .unwrap_err();
    assert_eq!(failure.message, "network unavailable");
    let state = control.state.lock().unwrap();
    assert_eq!(state.stages, vec![DingtalkOperationPhase::Downloading]);
    assert_eq!(state.published, vec![DingtalkAccountState::NotInstalled]);
    assert!(state.commands.is_empty());
}

#[dsh_prelude::tokio::test]
async fn sign_in_offers_only_whole_line_stderr_https_and_confirms() {
    let link = "https://login.dingtalk.com/oauth2/auth?state=fixture";
    let performer = performer(true, None);
    let control = MockControl::new(vec![reply("{}"), reply(CONNECTED)]).login_lines(&[
        ("not a link", DingtalkStream::Stderr),
        (&format!("  {link}"), DingtalkStream::Stdout),
        (
            "  http://login.dingtalk.com/insecure",
            DingtalkStream::Stderr,
        ),
        (&format!("  {link}"), DingtalkStream::Stderr),
    ]);
    performer
        .perform(DingtalkOperationKind::SignIn, &control, &NeverAbort)
        .await
        .unwrap();
    let state = control.state.lock().unwrap();
    assert_eq!(state.offers, vec![link.to_string()]);
    assert_eq!(
        state
            .commands
            .iter()
            .map(|(command, _)| *command)
            .collect::<Vec<_>>(),
        vec![DingtalkCommand::AuthLogin, DingtalkCommand::AuthStatus]
    );
    assert_eq!(
        state.stages,
        vec![
            DingtalkOperationPhase::Authorizing,
            DingtalkOperationPhase::Checking,
        ]
    );
}

#[dsh_prelude::tokio::test]
async fn sign_in_requires_connected_followup_status() {
    let performer = performer(true, None);
    let control = MockControl::new(vec![reply("{}"), reply(SIGNED_OUT)]);
    let failure = performer
        .perform(DingtalkOperationKind::SignIn, &control, &NeverAbort)
        .await
        .unwrap_err();
    assert_eq!(
        failure.message,
        "dingtalk: auth login left no signed-in account"
    );
    assert_eq!(failure.command, Some(DingtalkCommand::AuthStatus));
    assert_eq!(failure.exit_code, Some(0));
}

#[dsh_prelude::tokio::test]
async fn sign_out_uses_latest_profile_and_checks_again() {
    let performer = performer(true, None);
    let control = MockControl::new(vec![reply(CONNECTED)]);
    performer
        .perform(DingtalkOperationKind::Check, &control, &NeverAbort)
        .await
        .unwrap();
    control
        .replies
        .lock()
        .unwrap()
        .extend([reply(""), reply(SIGNED_OUT)]);
    performer
        .perform(DingtalkOperationKind::SignOut, &control, &NeverAbort)
        .await
        .unwrap();
    let state = control.state.lock().unwrap();
    assert_eq!(
        state.commands[1].1,
        vec![
            "auth".to_string(),
            "logout".to_string(),
            "--profile".to_string(),
            "corp-fixture:user-fixture".to_string(),
        ]
    );
    assert_eq!(
        state
            .commands
            .iter()
            .map(|(command, _)| *command)
            .collect::<Vec<_>>(),
        vec![
            DingtalkCommand::AuthStatus,
            DingtalkCommand::AuthLogout,
            DingtalkCommand::AuthStatus,
        ]
    );
}

#[dsh_prelude::tokio::test]
async fn sign_out_without_ids_is_refused() {
    let performer = performer(true, None);
    let control = MockControl::new(vec![reply(r#"{"authenticated":true}"#)]);
    performer
        .perform(DingtalkOperationKind::Check, &control, &NeverAbort)
        .await
        .unwrap();
    let failure = performer
        .perform(DingtalkOperationKind::SignOut, &control, &NeverAbort)
        .await
        .unwrap_err();
    assert_eq!(
        failure.message,
        "dingtalk: no signed-in account to sign out"
    );
    assert_eq!(control.state.lock().unwrap().commands.len(), 1);
}
