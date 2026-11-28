//! Check, connection, and sign-out of the CLI's default Feishu account.

use super::FeishuError;
use super::cli::parse_json;
use super::types::{
    FeishuAccountState, FeishuAppId, FeishuCommand, FeishuOperationKind, FeishuStage,
};
use dsh_prelude::{async_trait, tokio};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Narrow cross-lane cancellation facade for the DOM `AbortSignal` contract.
#[derive(Clone, Default)]
pub struct AbortSignal {
    state: Arc<AbortState>,
}

#[derive(Default)]
struct AbortState {
    aborted: AtomicBool,
    notify: tokio::sync::Notify,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    pub fn abort(&self) {
        self.state.aborted.store(true, Ordering::SeqCst);
        self.state.notify.notify_waiters();
    }

    /// Wait until the signal aborts; returns immediately when already aborted.
    pub async fn wait(&self) {
        loop {
            if self.aborted() {
                return;
            }
            self.state.notify.notified().await;
        }
    }
}

/// One completed native command, whatever its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Native output stream passed to a line observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeishuStream {
    Stdout,
    Stderr,
}

/// Line observer. Returning an error aborts the command exactly as a throwing
/// TypeScript `onLine` observer does. Its lifetime is bounded by the `run` call.
pub type LineObserver<'a> =
    Box<dyn FnMut(FeishuStream, &str) -> Result<(), FeishuError> + Send + 'a>;

/// Command deadline choice and output-line observer.
pub struct FeishuRunOptions<'a> {
    pub awaits_user: bool,
    pub on_line: Option<LineObserver<'a>>,
}

impl Default for FeishuRunOptions<'_> {
    fn default() -> Self {
        Self {
            awaits_user: false,
            on_line: None,
        }
    }
}

/// What a Feishu operation may do while it runs. This is the exact control
/// surface `ctx.cliAccounts` provides in the TypeScript oracle; the CLI-account
/// lane implements this trait in its integration adapter.
#[async_trait]
pub trait FeishuOperationControl: Send + Sync {
    /// Enter a phase and withdraw the current link.
    fn stage(&self, phase: FeishuStage) -> Result<(), FeishuError>;

    /// Offer an authorization link to the page.
    fn offer(&self, url: &str) -> bool;

    /// Run one command of lark-cli and return its complete output and exit code.
    async fn run<'a>(
        &self,
        command: FeishuCommand,
        args: &[&str],
        signal: &AbortSignal,
        options: FeishuRunOptions<'a>,
    ) -> Result<CliCommandResult, FeishuError>;

    /// Replace the account the view reports and notify subscribers.
    fn publish(&self, account: FeishuAccountState);
}

/// Result of one account check.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub account: FeishuAccountState,
    pub open_id: Option<String>,
}

/// Carry out one account operation with lark-cli and publish the account each
/// check observes.
pub async fn perform(
    kind: FeishuOperationKind,
    control: &dyn FeishuOperationControl,
    signal: &AbortSignal,
) -> Result<(), FeishuError> {
    match kind {
        FeishuOperationKind::Check => {
            check(control, signal).await?;
            Ok(())
        }
        FeishuOperationKind::LinkApp => link_app(control, signal).await,
        FeishuOperationKind::SignIn => sign_in(control, signal).await,
        FeishuOperationKind::SignOut => {
            control.stage(FeishuStage::SigningOut)?;
            let result = control
                .run(
                    FeishuCommand::AuthLogout,
                    &["auth", "logout", "--json"],
                    signal,
                    FeishuRunOptions::default(),
                )
                .await?;
            if result.exit_code != 0 {
                return Err(FeishuError::new("feishu: auth logout failed"));
            }
            check(control, signal).await?;
            Ok(())
        }
    }
}

fn stderr_config_link(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("https://")?;
    if rest.is_empty() || rest.chars().any(char::is_whitespace) {
        return None;
    }
    Some(trimmed)
}

/// Link an app through the CLI's setup page; sign-in is a separate operation.
async fn link_app(
    control: &dyn FeishuOperationControl,
    signal: &AbortSignal,
) -> Result<(), FeishuError> {
    control.stage(FeishuStage::Configuring)?;
    let mut offered = false;
    let observer: LineObserver<'_> = Box::new(|stream, line| {
        if stream == FeishuStream::Stderr
            && !offered
            && let Some(link) = stderr_config_link(line)
        {
            offered = control.offer(link);
        }
        Ok(())
    });
    let setup = control
        .run(
            FeishuCommand::ConfigInit,
            &["config", "init", "--new"],
            signal,
            FeishuRunOptions {
                awaits_user: true,
                on_line: Some(observer),
            },
        )
        .await?;
    if setup.exit_code != 0 {
        return Err(FeishuError::new("feishu: config init failed"));
    }
    control.stage(FeishuStage::Checking)?;
    if check(control, signal).await?.account == FeishuAccountState::Unconfigured {
        return Err(FeishuError::new("feishu: config init left no app"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct LoginLink {
    verification_uri_complete: String,
}

#[derive(Debug, Clone, PartialEq)]
struct LoginComplete {
    user_open_id: String,
    missing: Vec<String>,
}

fn object_field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.as_object()?.get(name)
}

fn string_field(value: &Value, name: &str) -> Option<String> {
    object_field(value, name)?.as_str().map(str::to_string)
}

fn string_array_field(value: &Value, name: &str) -> Option<Vec<String>> {
    object_field(value, name)?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}

fn login_link(value: &Value) -> Option<LoginLink> {
    if object_field(value, "event")?.as_str()? != "device_authorization" {
        return None;
    }
    Some(LoginLink {
        verification_uri_complete: string_field(value, "verification_uri_complete")?,
    })
}

fn login_complete(value: &Value) -> Option<LoginComplete> {
    if object_field(value, "event")?.as_str()? != "authorization_complete" {
        return None;
    }
    let user_open_id = string_field(value, "user_open_id")?;
    if user_open_id.is_empty() {
        return None;
    }
    Some(LoginComplete {
        user_open_id,
        missing: string_array_field(value, "missing")?,
    })
}

/// Sign the configured app's user in, then confirm the CLI's default account is that user.
async fn sign_in(
    control: &dyn FeishuOperationControl,
    signal: &AbortSignal,
) -> Result<(), FeishuError> {
    control.stage(FeishuStage::Authorizing)?;
    let mut complete: Option<LoginComplete> = None;
    let observer: LineObserver<'_> = Box::new(|stream, line| {
        if stream != FeishuStream::Stdout || !line.starts_with('{') {
            return Ok(());
        }
        let event: Value =
            serde_json::from_str(line).map_err(|error| FeishuError::new(error.to_string()))?;
        if let Some(link) = login_link(&event) {
            control.offer(&link.verification_uri_complete);
        }
        if let Some(done) = login_complete(&event) {
            complete = Some(done);
        }
        Ok(())
    });
    let login = control
        .run(
            FeishuCommand::AuthLogin,
            &["auth", "login", "--json"],
            signal,
            FeishuRunOptions {
                awaits_user: true,
                on_line: Some(observer),
            },
        )
        .await?;
    let Some(complete) = complete else {
        return Err(FeishuError::new("feishu: auth login did not complete"));
    };
    // Exit code 3 reports a sign-in that completed without every requested permission.
    if login.exit_code != 0 && !(login.exit_code == 3 && !complete.missing.is_empty()) {
        return Err(FeishuError::new("feishu: auth login did not complete"));
    }
    control.stage(FeishuStage::Verifying)?;
    let found = check(control, signal).await?;
    if !matches!(found.account, FeishuAccountState::Connected { .. })
        || found.open_id.as_deref() != Some(complete.user_open_id.as_str())
    {
        return Err(FeishuError::new("feishu: sign-in did not verify"));
    }
    Ok(())
}

fn is_not_configured(value: &Value) -> bool {
    object_field(value, "ok").and_then(Value::as_bool) == Some(false)
        && object_field(value, "error")
            .and_then(|error| object_field(error, "subtype"))
            .and_then(Value::as_str)
            == Some("not_configured")
}

fn invalid_status() -> FeishuError {
    // The TypeScript implementation throws Zod's detailed schema error here. The
    // service intentionally never exposes operation exceptions because native or
    // schema details can carry credentials; this stable diagnostic is for direct
    // embedding/tests and is likewise credential-free.
    FeishuError::new("feishu: auth status returned unexpected JSON")
}

fn required_string<'a>(object: &'a Value, name: &str) -> Result<&'a str, FeishuError> {
    object_field(object, name)
        .and_then(Value::as_str)
        .ok_or_else(invalid_status)
}

fn optional_string(object: &Value, name: &str) -> Result<Option<String>, FeishuError> {
    match object_field(object, name) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(invalid_status()),
    }
}

fn optional_bool(object: &Value, name: &str) -> Result<Option<bool>, FeishuError> {
    match object_field(object, name) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(invalid_status()),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct UserStatus {
    status: String,
    available: bool,
    verified: Option<bool>,
    user_name: Option<String>,
    open_id: Option<String>,
}

fn parse_user(value: &Value) -> Result<UserStatus, FeishuError> {
    Ok(UserStatus {
        status: required_string(value, "status")?.to_string(),
        available: object_field(value, "available")
            .and_then(Value::as_bool)
            .ok_or_else(invalid_status)?,
        verified: optional_bool(value, "verified")?,
        user_name: optional_string(value, "userName")?,
        open_id: optional_string(value, "openId")?,
    })
}

fn parse_status(value: &Value) -> Result<(String, UserStatus), FeishuError> {
    let app_id = required_string(value, "appId")?;
    if app_id.is_empty() {
        return Err(invalid_status());
    }
    let identities = object_field(value, "identities").ok_or_else(invalid_status)?;
    let user = object_field(identities, "user").ok_or_else(invalid_status)?;
    Ok((app_id.to_string(), parse_user(user)?))
}

/// Read the default account, publish what it shows, and return it with the
/// signed-in user's id.
async fn check(
    control: &dyn FeishuOperationControl,
    signal: &AbortSignal,
) -> Result<Check, FeishuError> {
    let args = ["auth", "status", "--verify", "--json"];
    let result = control
        .run(
            FeishuCommand::AuthStatus,
            &args,
            signal,
            FeishuRunOptions::default(),
        )
        .await?;
    if result.exit_code != 0 {
        if !is_not_configured(&parse_json(&args, &result.stderr)?) {
            return Err(FeishuError::new("feishu: auth status failed"));
        }
        return record(control, FeishuAccountState::Unconfigured, None);
    }
    let output = parse_json(&args, &result.stdout)?;
    let (app_id, user) = parse_status(&output)?;
    let app_id = FeishuAppId::new(app_id);
    let account = if user.available && user.verified == Some(true) {
        FeishuAccountState::Connected {
            app_id,
            user_name: user.user_name,
        }
    } else if matches!(
        user.status.as_str(),
        "missing" | "not_configured" | "needs_refresh"
    ) {
        FeishuAccountState::SignedOut { app_id }
    } else {
        FeishuAccountState::Unverified { app_id }
    };
    record(control, account, user.open_id)
}

fn record(
    control: &dyn FeishuOperationControl,
    account: FeishuAccountState,
    open_id: Option<String>,
) -> Result<Check, FeishuError> {
    control.publish(account.clone());
    Ok(Check { account, open_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    #[derive(Default)]
    struct ScriptedControl {
        stages: Mutex<Vec<FeishuStage>>,
        offers: Mutex<Vec<String>>,
        published: Mutex<Vec<FeishuAccountState>>,
        replies: Mutex<BTreeMap<FeishuCommand, VecDeque<CliCommandResult>>>,
        seen_options: Mutex<Vec<(FeishuCommand, bool)>>,
    }

    impl ScriptedControl {
        fn reply(&self, command: FeishuCommand, stdout: &str, stderr: &str, exit_code: i32) {
            self.replies
                .lock()
                .unwrap()
                .entry(command)
                .or_default()
                .push_back(CliCommandResult {
                    stdout: stdout.into(),
                    stderr: stderr.into(),
                    exit_code,
                });
        }
    }

    #[async_trait]
    impl FeishuOperationControl for ScriptedControl {
        fn stage(&self, phase: FeishuStage) -> Result<(), FeishuError> {
            self.stages.lock().unwrap().push(phase);
            Ok(())
        }

        fn offer(&self, url: &str) -> bool {
            self.offers.lock().unwrap().push(url.into());
            url.starts_with("https://open.feishu.cn/")
                || url.starts_with("https://accounts.feishu.cn/")
        }

        async fn run<'a>(
            &self,
            command: FeishuCommand,
            _args: &[&str],
            _signal: &AbortSignal,
            mut options: FeishuRunOptions<'a>,
        ) -> Result<CliCommandResult, FeishuError> {
            self.seen_options
                .lock()
                .unwrap()
                .push((command, options.awaits_user));
            let reply = self
                .replies
                .lock()
                .unwrap()
                .get_mut(&command)
                .and_then(VecDeque::pop_front)
                .ok_or_else(|| FeishuError::new("unexpected command"))?;
            if let Some(on_line) = options.on_line.as_mut() {
                for line in reply.stdout.lines() {
                    on_line(FeishuStream::Stdout, line)?;
                }
                for line in reply.stderr.lines() {
                    on_line(FeishuStream::Stderr, line)?;
                }
            }
            Ok(reply)
        }

        fn publish(&self, account: FeishuAccountState) {
            self.published.lock().unwrap().push(account);
        }
    }

    fn status(user: &str) -> String {
        format!("{{\"appId\":\"cli_a\",\"identities\":{{\"user\":{user}}}}}")
    }

    fn connected() -> String {
        status(
            "{\"status\":\"ready\",\"available\":true,\"verified\":true,\"userName\":\"张三\",\"openId\":\"ou_1\"}",
        )
    }

    fn signed_out() -> String {
        status("{\"status\":\"missing\",\"available\":false}")
    }

    #[tokio::test]
    async fn checks_connected_signed_out_unverified_and_unconfigured_accounts() {
        let control = ScriptedControl::default();
        control.reply(FeishuCommand::AuthStatus, &connected(), "", 0);
        perform(
            FeishuOperationKind::Check,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            control.published.lock().unwrap()[0],
            FeishuAccountState::Connected {
                app_id: FeishuAppId::new("cli_a"),
                user_name: Some("张三".into())
            }
        );

        let control = ScriptedControl::default();
        control.reply(FeishuCommand::AuthStatus, &signed_out(), "", 0);
        perform(
            FeishuOperationKind::Check,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            control.published.lock().unwrap()[0],
            FeishuAccountState::SignedOut {
                app_id: FeishuAppId::new("cli_a")
            }
        );

        let control = ScriptedControl::default();
        control.reply(
            FeishuCommand::AuthStatus,
            &status("{\"status\":\"verify_failed\",\"available\":true,\"verified\":false}"),
            "",
            0,
        );
        perform(
            FeishuOperationKind::Check,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert!(matches!(
            control.published.lock().unwrap()[0],
            FeishuAccountState::Unverified { .. }
        ));

        let control = ScriptedControl::default();
        control.reply(
            FeishuCommand::AuthStatus,
            "",
            "{\"ok\":false,\"error\":{\"subtype\":\"not_configured\"}}",
            3,
        );
        perform(
            FeishuOperationKind::Check,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            control.published.lock().unwrap()[0],
            FeishuAccountState::Unconfigured
        );
    }

    #[tokio::test]
    async fn link_app_offers_only_the_first_accepted_stderr_link_then_checks() {
        let control = ScriptedControl::default();
        control.reply(
            FeishuCommand::ConfigInit,
            "",
            "noise\n  http://open.feishu.cn/no\n  https://evil.example/no\n  https://open.feishu.cn/yes  \n  https://open.feishu.cn/later\n",
            0,
        );
        control.reply(FeishuCommand::AuthStatus, &signed_out(), "", 0);
        perform(
            FeishuOperationKind::LinkApp,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            *control.offers.lock().unwrap(),
            vec![
                "https://evil.example/no".to_string(),
                "https://open.feishu.cn/yes".to_string(),
            ]
        );
        assert_eq!(
            *control.stages.lock().unwrap(),
            vec![FeishuStage::Configuring, FeishuStage::Checking]
        );
        assert!(matches!(
            control.published.lock().unwrap()[0],
            FeishuAccountState::SignedOut { .. }
        ));
    }

    #[tokio::test]
    async fn link_app_retries_offer_when_the_page_rejects_a_link() {
        let control = ScriptedControl::default();
        control.reply(
            FeishuCommand::ConfigInit,
            "",
            "https://evil.example/rejected\nhttps://open.feishu.cn/accepted\nhttps://open.feishu.cn/not-offered\n",
            0,
        );
        control.reply(FeishuCommand::AuthStatus, &signed_out(), "", 0);
        perform(
            FeishuOperationKind::LinkApp,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            *control.offers.lock().unwrap(),
            vec![
                "https://evil.example/rejected".to_string(),
                "https://open.feishu.cn/accepted".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn sign_in_accepts_partial_permissions_and_verifies_the_same_open_id() {
        let control = ScriptedControl::default();
        control.reply(
            FeishuCommand::AuthLogin,
            concat!(
                "progress\n",
                "{\"event\":\"device_authorization\",\"verification_uri_complete\":\"https://accounts.feishu.cn/oauth/device?code=1\"}\n",
                "{\"event\":\"authorization_complete\",\"user_open_id\":\"ou_1\",\"missing\":[\"im:message\"]}\n"
            ),
            "",
            3,
        );
        control.reply(FeishuCommand::AuthStatus, &connected(), "", 0);
        perform(
            FeishuOperationKind::SignIn,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            *control.stages.lock().unwrap(),
            vec![FeishuStage::Authorizing, FeishuStage::Verifying]
        );
        assert_eq!(
            *control.offers.lock().unwrap(),
            vec!["https://accounts.feishu.cn/oauth/device?code=1".to_string()]
        );
    }

    #[tokio::test]
    async fn sign_in_rejects_missing_completion_failed_completion_and_wrong_user() {
        for (login_out, exit, status_reply, error) in [
            (
                "{\"event\":\"device_authorization\",\"verification_uri_complete\":\"https://accounts.feishu.cn/x\"}\n",
                0,
                None,
                "feishu: auth login did not complete",
            ),
            (
                "{\"event\":\"authorization_complete\",\"user_open_id\":\"ou_1\",\"missing\":[]}\n",
                3,
                None,
                "feishu: auth login did not complete",
            ),
            (
                "{\"event\":\"authorization_complete\",\"user_open_id\":\"ou_2\",\"missing\":[]}\n",
                0,
                Some(connected()),
                "feishu: sign-in did not verify",
            ),
        ] {
            let control = ScriptedControl::default();
            control.reply(FeishuCommand::AuthLogin, login_out, "", exit);
            if let Some(status) = status_reply {
                control.reply(FeishuCommand::AuthStatus, &status, "", 0);
            }
            assert_eq!(
                perform(
                    FeishuOperationKind::SignIn,
                    &control,
                    &AbortSignal::default()
                )
                .await
                .unwrap_err()
                .message(),
                error
            );
        }
    }

    #[tokio::test]
    async fn sign_out_requires_logout_success_then_checks() {
        let control = ScriptedControl::default();
        control.reply(FeishuCommand::AuthLogout, "{\"ok\":true}", "", 0);
        control.reply(FeishuCommand::AuthStatus, &signed_out(), "", 0);
        perform(
            FeishuOperationKind::SignOut,
            &control,
            &AbortSignal::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            *control.stages.lock().unwrap(),
            vec![FeishuStage::SigningOut]
        );

        let control = ScriptedControl::default();
        control.reply(FeishuCommand::AuthLogout, "", "", 1);
        assert_eq!(
            perform(
                FeishuOperationKind::SignOut,
                &control,
                &AbortSignal::default()
            )
            .await
            .unwrap_err()
            .message(),
            "feishu: auth logout failed"
        );
    }

    #[tokio::test]
    async fn malformed_login_json_propagates_the_observer_failure() {
        let control = ScriptedControl::default();
        control.reply(FeishuCommand::AuthLogin, "{malformed\n", "", 0);
        assert!(
            perform(
                FeishuOperationKind::SignIn,
                &control,
                &AbortSignal::default()
            )
            .await
            .is_err()
        );
    }

    #[test]
    fn config_link_requires_a_whole_https_url_line() {
        assert_eq!(
            stderr_config_link("  https://open.feishu.cn/x?y=1  "),
            Some("https://open.feishu.cn/x?y=1")
        );
        assert_eq!(stderr_config_link("https://"), None);
        assert_eq!(stderr_config_link("x https://open.feishu.cn"), None);
        assert_eq!(stderr_config_link("https://open.feishu.cn/x y"), None);
    }
}
