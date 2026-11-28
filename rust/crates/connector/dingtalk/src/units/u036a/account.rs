//! Check, sign-in, and sign-out of the dws account shared with the user's terminal.
//!
//! `DingtalkOperationControl` and `DingtalkAbortSignal` are narrow cross-lane
//! facades for the CLI-account service. They intentionally carry only the
//! operations this connector performs; integration must adapt the real service
//! without changing account semantics.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use crate::units::u036a::types::{
    DingtalkAccountState, DingtalkCommand, DingtalkOperationKind, DingtalkOperationPhase, DwsStatus,
};

/// `auth status` reasons dws reports as inconclusive rather than signed out.
const INCONCLUSIVE: [&str; 5] = [
    "local_state_requires_repair",
    "local_state_unreadable",
    "ciphertext_key_mismatch",
    "dek_missing",
    "keychain_unavailable",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DingtalkStream {
    Stdout,
    Stderr,
}

pub type DingtalkLineHandler<'a> = dyn FnMut(DingtalkStream, &str) + Send + 'a;

pub struct DingtalkRunOptions<'a> {
    pub awaits_user: bool,
    pub on_line: Option<&'a mut DingtalkLineHandler<'a>>,
}

impl Default for DingtalkRunOptions<'_> {
    fn default() -> Self {
        Self {
            awaits_user: false,
            on_line: None,
        }
    }
}

/// Cancellation facade corresponding to `AbortSignal`.
pub trait DingtalkAbortSignal: Send + Sync {
    fn aborted(&self) -> bool;

    /// Abort reason text. Host integrations that expose `AbortSignal.reason`
    /// should return its message; integrations without one use this stable text.
    fn abort_message(&self) -> String {
        "operation aborted".into()
    }
}

/// Control surface the CLI-account service supplies to one operation.
#[async_trait]
pub trait DingtalkOperationControl: Send + Sync {
    fn stage(&self, phase: DingtalkOperationPhase);
    fn offer(&self, url: String) -> bool;
    async fn run(
        &self,
        command: DingtalkCommand,
        args: &[&str],
        signal: &dyn DingtalkAbortSignal,
        options: DingtalkRunOptions<'_>,
    ) -> Result<CliCommandResult, String>;
    fn publish(&self, account: DingtalkAccountState);
}

/// Release capability `performWith` needs: whether the managed installation is
/// ready, and an install operation the check may cancel.
#[async_trait]
pub trait DingtalkRelease: Send + Sync {
    fn installed(&self) -> bool;
    async fn install(&self, signal: &dyn DingtalkAbortSignal) -> Result<(), String>;
}

/// Parse strict `auth status` JSON. Malformed JSON and missing/wrongly typed
/// required fields are both unknown statuses, never signed-out evidence.
pub fn parse_status(stdout: &str) -> Option<DwsStatus> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let object = value.as_object()?;
    let authenticated = object.get("authenticated")?.as_bool()?;
    let optional_string = |key: &str| -> Option<Option<String>> {
        match object.get(key) {
            None => Some(None),
            Some(serde_json::Value::String(text)) => Some(Some(text.clone())),
            // Unlike serde's `Option<String>`, zod's `.optional()` does not
            // accept an explicit JSON null. Null and wrong types make the
            // whole status unknown.
            Some(_) => None,
        }
    };
    Some(DwsStatus {
        authenticated,
        reason: optional_string("reason")?,
        user_name: optional_string("user_name")?,
        corp_name: optional_string("corp_name")?,
        corp_id: optional_string("corp_id")?,
        user_id: optional_string("user_id")?,
    })
}

/// Project the parsed status into the public account state.
pub fn read_account(status: &DwsStatus) -> DingtalkAccountState {
    if !status.authenticated {
        return if status
            .reason
            .as_deref()
            .is_some_and(|reason| INCONCLUSIVE.contains(&reason))
        {
            DingtalkAccountState::Unverified
        } else {
            DingtalkAccountState::SignedOut
        };
    }
    DingtalkAccountState::Connected {
        user_name: status.user_name.clone(),
        corp_name: status.corp_name.clone(),
    }
}

/// The `--profile` selector of the signed-in account; both ids are required so
/// sign-out never selects a whole organization.
pub fn read_profile(status: &DwsStatus) -> Option<String> {
    if !status.authenticated {
        return None;
    }
    Some(format!(
        "{}:{}",
        status.corp_id.as_deref()?,
        status.user_id.as_deref()?
    ))
}

/// Extract an authorization URL exactly as the TypeScript line regexp does:
/// the whole trimmed line must be one whitespace-free HTTPS URL.
pub fn authorization_link(stream: DingtalkStream, line: &str) -> Option<&str> {
    if stream != DingtalkStream::Stderr {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.starts_with("https://") && !trimmed.chars().any(char::is_whitespace) {
        Some(trimmed)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DingtalkOperationError {
    pub message: String,
    pub command: Option<DingtalkCommand>,
    pub exit_code: Option<i32>,
}

impl DingtalkOperationError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            command: None,
            exit_code: None,
        }
    }
    fn command(message: impl Into<String>, command: DingtalkCommand, exit_code: i32) -> Self {
        Self {
            message: message.into(),
            command: Some(command),
            exit_code: Some(exit_code),
        }
    }
}
impl std::fmt::Display for DingtalkOperationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for DingtalkOperationError {}

/// Account operation performer bound to one dws installation. It keeps the
/// latest observed profile on the host because the view carries no account ids.
pub struct DingtalkPerformer<R> {
    release: Arc<R>,
    profile: Mutex<Option<String>>,
}

impl<R> DingtalkPerformer<R> {
    pub fn new(release: Arc<R>) -> Self {
        Self {
            release,
            profile: Mutex::new(None),
        }
    }

    pub fn profile(&self) -> Option<String> {
        self.profile.lock().ok()?.clone()
    }
}

impl<R: DingtalkRelease> DingtalkPerformer<R> {
    async fn check<C: DingtalkOperationControl + ?Sized>(
        &self,
        control: &C,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<DingtalkAccountState, DingtalkOperationError> {
        if !self.release.installed() {
            control.stage(DingtalkOperationPhase::Downloading);
            if let Err(error) = self.release.install(signal).await {
                control.publish(DingtalkAccountState::NotInstalled);
                return Err(DingtalkOperationError::new(error));
            }
            control.stage(DingtalkOperationPhase::Checking);
        }
        let result = control
            .run(
                DingtalkCommand::AuthStatus,
                &["auth", "status", "--format", "json"],
                signal,
                DingtalkRunOptions::default(),
            )
            .await
            .map_err(DingtalkOperationError::new)?;
        let status = if result.exit_code == 0 {
            parse_status(&result.stdout)
        } else {
            None
        };
        let Some(status) = status else {
            return Err(DingtalkOperationError::command(
                format!(
                    "dingtalk: auth status exited with {} or printed an unknown status",
                    result.exit_code
                ),
                DingtalkCommand::AuthStatus,
                result.exit_code,
            ));
        };
        let account = read_account(&status);
        if let Ok(mut profile) = self.profile.lock() {
            *profile = read_profile(&status);
        }
        control.publish(account.clone());
        Ok(account)
    }

    async fn sign_in<C: DingtalkOperationControl + ?Sized>(
        &self,
        control: &C,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<(), DingtalkOperationError> {
        control.stage(DingtalkOperationPhase::Authorizing);
        let mut on_line = |stream: DingtalkStream, line: &str| {
            if let Some(link) = authorization_link(stream, line) {
                control.offer(link.to_string());
            }
        };
        let login = control
            .run(
                DingtalkCommand::AuthLogin,
                &["auth", "login", "--no-browser", "--format", "json"],
                signal,
                DingtalkRunOptions {
                    awaits_user: true,
                    on_line: Some(&mut on_line),
                },
            )
            .await
            .map_err(DingtalkOperationError::new)?;
        if login.exit_code != 0 {
            return Err(DingtalkOperationError::command(
                format!("dingtalk: auth login exited with {}", login.exit_code),
                DingtalkCommand::AuthLogin,
                login.exit_code,
            ));
        }
        control.stage(DingtalkOperationPhase::Checking);
        if !matches!(
            self.check(control, signal).await?,
            DingtalkAccountState::Connected { .. }
        ) {
            return Err(DingtalkOperationError::command(
                "dingtalk: auth login left no signed-in account",
                DingtalkCommand::AuthStatus,
                0,
            ));
        }
        Ok(())
    }

    async fn sign_out<C: DingtalkOperationControl + ?Sized>(
        &self,
        control: &C,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<(), DingtalkOperationError> {
        let profile = self.profile().ok_or_else(|| {
            DingtalkOperationError::new("dingtalk: no signed-in account to sign out")
        })?;
        control.stage(DingtalkOperationPhase::SigningOut);
        let logout = control
            .run(
                DingtalkCommand::AuthLogout,
                &["auth", "logout", "--profile", profile.as_str()],
                signal,
                DingtalkRunOptions::default(),
            )
            .await
            .map_err(DingtalkOperationError::new)?;
        if logout.exit_code != 0 {
            return Err(DingtalkOperationError::command(
                format!("dingtalk: auth logout exited with {}", logout.exit_code),
                DingtalkCommand::AuthLogout,
                logout.exit_code,
            ));
        }
        self.check(control, signal).await?;
        Ok(())
    }

    pub async fn perform<C: DingtalkOperationControl + ?Sized>(
        &self,
        kind: DingtalkOperationKind,
        control: &C,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<(), DingtalkOperationError> {
        match kind {
            DingtalkOperationKind::Check => {
                self.check(control, signal).await?;
                Ok(())
            }
            DingtalkOperationKind::SignIn => self.sign_in(control, signal).await,
            DingtalkOperationKind::SignOut => self.sign_out(control, signal).await,
        }
    }
}

/// Bind account operations to the dws installation, mirroring `performWith`.
pub fn perform_with<R: DingtalkRelease>(release: Arc<R>) -> DingtalkPerformer<R> {
    DingtalkPerformer::new(release)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_connected_and_signed_out_statuses() {
        let connected = parse_status(
            r#"{"success":true,"authenticated":true,"user_name":"测试用户","corp_name":"测试组织","corp_id":"corp","user_id":"user"}"#,
        )
        .unwrap();
        assert_eq!(
            read_account(&connected),
            DingtalkAccountState::Connected {
                user_name: Some("测试用户".into()),
                corp_name: Some("测试组织".into())
            }
        );
        assert_eq!(read_profile(&connected).as_deref(), Some("corp:user"));
        let out = parse_status(r#"{"authenticated":false,"message":"未登录"}"#).unwrap();
        assert_eq!(read_account(&out), DingtalkAccountState::SignedOut);
        let unverified =
            parse_status(r#"{"authenticated":false,"reason":"keychain_unavailable"}"#).unwrap();
        assert_eq!(read_account(&unverified), DingtalkAccountState::Unverified);
    }

    #[test]
    fn rejects_malformed_and_wrongly_typed_statuses() {
        assert_eq!(parse_status("状态:          未登录\n"), None);
        assert_eq!(
            parse_status(r#"{"success":true,"message":"unexpected"}"#),
            None
        );
        assert_eq!(parse_status(r#"{"authenticated":"yes"}"#), None);
        assert_eq!(
            parse_status(r#"{"authenticated":true,"user_name":null}"#),
            None
        );
    }

    #[test]
    fn extracts_only_whole_line_https_links_from_stderr() {
        let link = "https://login.dingtalk.com/oauth2/auth?state=x";
        assert_eq!(
            authorization_link(DingtalkStream::Stderr, &format!("  {link}\n")),
            Some(link)
        );
        assert_eq!(
            authorization_link(DingtalkStream::Stdout, &format!("  {link}")),
            None
        );
        assert_eq!(
            authorization_link(DingtalkStream::Stderr, "  http://login.dingtalk.com/x"),
            None
        );
        assert_eq!(
            authorization_link(DingtalkStream::Stderr, &format!("{link} other")),
            None
        );
    }
}

#[cfg(test)]
mod operation_tests;
