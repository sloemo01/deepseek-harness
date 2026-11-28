//! Tencent Meeting account operations over the CLI-account control seam.

use dsh_prelude::{async_trait, tokio::sync::watch};
use serde::{Deserialize, Serialize};
use std::fmt;

use super::types::{
    TencentMeetingAccountState, TencentMeetingCommand, TencentMeetingOperationKind,
    TencentMeetingSignIn, TencentMeetingStage, UpstreamSkillsState,
};

/// One output pipe of a running CLI process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// One command that ran to exit; a nonzero exit is the caller's to interpret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingCommandResult {
    #[serde(rename = "exitCode")]
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// How one command reports output lines and chooses its deadline.
pub struct TencentMeetingRunOptions<'a> {
    pub awaits_user: bool,
    pub on_line: Option<&'a mut (dyn FnMut(OutputStream, &str) + Send + 'a)>,
}

impl Default for TencentMeetingRunOptions<'_> {
    fn default() -> Self {
        Self {
            awaits_user: false,
            on_line: None,
        }
    }
}

/// An error raised while an account operation runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TencentMeetingOperationError {
    message: String,
}

impl TencentMeetingOperationError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TencentMeetingOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TencentMeetingOperationError {}

/// Read-only cancellation state for one account operation.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    receiver: watch::Receiver<bool>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        *self.receiver.borrow()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.receiver.clone();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

/// Owner-side cancellation handle paired with an operation signal.
#[derive(Debug)]
pub struct AbortController {
    sender: watch::Sender<bool>,
}

impl AbortController {
    pub fn abort(&self) {
        let _ = self.sender.send(true);
    }
}

pub fn abort_signal_pair() -> (AbortController, AbortSignal) {
    let (sender, receiver) = watch::channel(false);
    (AbortController { sender }, AbortSignal { receiver })
}

/// What the Tencent Meeting operation logic may do through the CLI-account service.
#[async_trait]
pub trait TencentMeetingOperationControl: Send + Sync {
    fn stage(&self, phase: TencentMeetingStage) -> Result<(), TencentMeetingOperationError>;
    fn offer(&self, url: &str) -> bool;
    async fn run(
        &self,
        command: TencentMeetingCommand,
        args: &[&str],
        signal: &AbortSignal,
        options: TencentMeetingRunOptions<'_>,
    ) -> Result<TencentMeetingCommandResult, TencentMeetingOperationError>;
    fn publish(&self, account: TencentMeetingAccountState);
}

/// The upstream guide state and retry control the account operations carry.
pub trait TencentMeetingGuides: Send + Sync {
    fn state(&self) -> UpstreamSkillsState;
    fn retry(&self);
}

impl<T> TencentMeetingGuides for &T
where
    T: TencentMeetingGuides + ?Sized,
{
    fn state(&self) -> UpstreamSkillsState {
        (**self).state()
    }

    fn retry(&self) {
        (**self).retry()
    }
}

fn is_js_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Split into logical lines for the multiline regular expressions the TypeScript
/// implementation applies to complete process stdout.
fn logical_lines(text: &str) -> Vec<&str> {
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < characters.len() {
        let (byte, c) = characters[index];
        if !is_js_line_terminator(c) {
            index += 1;
            continue;
        }
        lines.push(&text[start..byte]);
        index += 1;
        if c == '\r' && index < characters.len() && characters[index].1 == '\n' {
            index += 1;
        }
        start = characters
            .get(index)
            .map(|(byte, _)| *byte)
            .unwrap_or(text.len());
    }
    lines.push(&text[start..]);
    lines
}

fn trim_leading_horizontal_whitespace(line: &str) -> &str {
    line.trim_start_matches([' ', '\t'])
}

fn signed_out_line(line: &str) -> bool {
    let content = trim_leading_horizontal_whitespace(line);
    content.starts_with("Not logged in.") || content.starts_with("Session has expired.")
}

fn ascii_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whitespace matched by JavaScript `\s`; unlike Unicode White_Space this
/// includes U+FEFF and excludes U+0085.
fn js_regex_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn refresh_token_expired_line(line: &str) -> bool {
    let Some(after_label) = trim_leading_horizontal_whitespace(line).strip_prefix("RefreshToken:")
    else {
        return false;
    };
    let whitespace = after_label
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .count();
    if whitespace == 0 {
        return false;
    }
    let after_whitespace = &after_label[whitespace..];
    let Some(after_expired) = after_whitespace.strip_prefix("expired") else {
        return false;
    };
    after_expired.chars().next().is_none_or(|c| !ascii_word(c))
}

fn user_name_line(line: &str) -> Option<String> {
    let after_label = trim_leading_horizontal_whitespace(line).strip_prefix("UserName:")?;
    let whitespace = after_label
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .count();
    if whitespace == 0 {
        return None;
    }
    let content = after_label[whitespace..].trim_end_matches([' ', '\t']);
    if content
        .chars()
        .next()
        .is_none_or(|c| js_regex_whitespace(c))
    {
        return None;
    }
    Some(content.to_owned())
}

/// Read the text `auth status` prints.
///
/// tmeet 1.0.18 exits zero whether or not a user is signed in, and only the
/// user-info line proves that the server accepted the sign-in after any token
/// refresh it needed.
pub fn read_status(stdout: &str) -> Option<TencentMeetingSignIn> {
    let lines = logical_lines(stdout);
    if lines.iter().any(|line| signed_out_line(line)) {
        return Some(TencentMeetingSignIn::SignedOut);
    }
    if !lines.iter().any(|line| *line == "Logged in") {
        return None;
    }
    if lines.iter().any(|line| refresh_token_expired_line(line)) {
        return Some(TencentMeetingSignIn::SignedOut);
    }
    let user_name = lines.iter().find_map(|line| user_name_line(line));
    match user_name {
        Some(user_name) => Some(TencentMeetingSignIn::Connected { user_name }),
        None => Some(TencentMeetingSignIn::Unverified),
    }
}

/// Extract the authorization URL pattern tmeet prints on one output line.
pub fn login_link(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("authorize url: ")?;
    if !rest.starts_with("https://") {
        return None;
    }
    let mut capture_end = rest.len();
    for (index, c) in rest.char_indices() {
        if !js_regex_whitespace(c) {
            continue;
        }
        if matches!(c, ' ' | '\t') && rest[index..].chars().all(|tail| matches!(tail, ' ' | '\t')) {
            capture_end = index;
        } else {
            return None;
        }
        break;
    }
    let capture = &rest[..capture_end];
    if capture.len() <= "https://".len() || capture.chars().any(js_regex_whitespace) {
        return None;
    }
    Some(capture)
}

fn js_exit_code(exit_code: Option<i32>) -> String {
    exit_code.map_or_else(|| "null".to_owned(), |code| code.to_string())
}

/// Bind the Tencent Meeting account operations to the upstream guide.
pub fn perform_with<G>(guides: G) -> TencentMeetingPerformer<G>
where
    G: TencentMeetingGuides,
{
    TencentMeetingPerformer { guides }
}

/// Account operation executor bound to one upstream-guide handle.
pub struct TencentMeetingPerformer<G> {
    guides: G,
}

impl<G> TencentMeetingPerformer<G>
where
    G: TencentMeetingGuides,
{
    pub async fn perform<C>(
        &self,
        kind: TencentMeetingOperationKind,
        control: &C,
        signal: &AbortSignal,
    ) -> Result<(), TencentMeetingOperationError>
    where
        C: TencentMeetingOperationControl + ?Sized,
    {
        match kind {
            TencentMeetingOperationKind::Check => {
                check(&self.guides, control, signal).await?;
                Ok(())
            }
            TencentMeetingOperationKind::SignIn => sign_in(&self.guides, control, signal).await,
            TencentMeetingOperationKind::SignOut => sign_out(&self.guides, control, signal).await,
        }
    }
}

/// Sign in through the CLI's authorization page, then confirm the server accepts it.
pub async fn sign_in<G, C>(
    guides: &G,
    control: &C,
    signal: &AbortSignal,
) -> Result<(), TencentMeetingOperationError>
where
    G: TencentMeetingGuides + ?Sized,
    C: TencentMeetingOperationControl + ?Sized,
{
    control.stage(TencentMeetingStage::Authorizing)?;
    let mut on_line = |stream: OutputStream, line: &str| {
        if stream == OutputStream::Stdout
            && let Some(link) = login_link(line)
        {
            control.offer(link);
        }
    };
    let login = control
        .run(
            TencentMeetingCommand::AuthLogin,
            &["auth", "login", "--no-browser"],
            signal,
            TencentMeetingRunOptions {
                awaits_user: true,
                on_line: Some(&mut on_line),
            },
        )
        .await?;
    if login.exit_code != Some(0) {
        return Err(TencentMeetingOperationError::new(format!(
            "tencent-meeting: auth login exited with {}",
            js_exit_code(login.exit_code)
        )));
    }
    control.stage(TencentMeetingStage::Checking)?;
    if !check(guides, control, signal).await?.is_connected() {
        return Err(TencentMeetingOperationError::new(
            "tencent-meeting: auth login left no verified sign-in",
        ));
    }
    Ok(())
}

/// Clear the default sign-in, then check again.
pub async fn sign_out<G, C>(
    guides: &G,
    control: &C,
    signal: &AbortSignal,
) -> Result<(), TencentMeetingOperationError>
where
    G: TencentMeetingGuides + ?Sized,
    C: TencentMeetingOperationControl + ?Sized,
{
    control.stage(TencentMeetingStage::SigningOut)?;
    let logout = control
        .run(
            TencentMeetingCommand::AuthLogout,
            &["auth", "logout"],
            signal,
            TencentMeetingRunOptions::default(),
        )
        .await?;
    if logout.exit_code != Some(0) {
        return Err(TencentMeetingOperationError::new(format!(
            "tencent-meeting: auth logout exited with {}",
            js_exit_code(logout.exit_code)
        )));
    }
    check(guides, control, signal).await?;
    Ok(())
}

/// Restart a failed guide download, read the default account, publish it, and return it.
pub async fn check<G, C>(
    guides: &G,
    control: &C,
    signal: &AbortSignal,
) -> Result<TencentMeetingAccountState, TencentMeetingOperationError>
where
    G: TencentMeetingGuides + ?Sized,
    C: TencentMeetingOperationControl + ?Sized,
{
    guides.retry();
    let result = control
        .run(
            TencentMeetingCommand::AuthStatus,
            &["auth", "status"],
            signal,
            TencentMeetingRunOptions::default(),
        )
        .await?;
    let sign_in = if result.exit_code == Some(0) {
        read_status(&result.stdout)
    } else {
        None
    };
    let Some(sign_in) = sign_in else {
        return Err(TencentMeetingOperationError::new(format!(
            "tencent-meeting: auth status exited with {} or printed an unknown status",
            js_exit_code(result.exit_code)
        )));
    };
    let account = TencentMeetingAccountState::new(sign_in, guides.state());
    control.publish(account.clone());
    Ok(account)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_status_shape() {
        assert_eq!(
            read_status("Not logged in. Please use 'tmeet auth login' to authenticate.\n"),
            Some(TencentMeetingSignIn::SignedOut)
        );
        assert_eq!(
            read_status("  Session has expired. Please authenticate again.\n"),
            Some(TencentMeetingSignIn::SignedOut)
        );
        assert_eq!(read_status("Signed in as ou_fixture\n"), None);
        assert_eq!(
            read_status("Logged in\n  RefreshToken: expired (at 2026-10-01)\n"),
            Some(TencentMeetingSignIn::SignedOut)
        );
        assert_eq!(
            read_status("Logged in\n  UserName:  测试 用户  \n"),
            Some(TencentMeetingSignIn::Connected {
                user_name: "测试 用户".into()
            })
        );
        assert_eq!(
            read_status("Logged in\n  OpenId:  ou_fixture\n"),
            Some(TencentMeetingSignIn::Unverified)
        );
    }

    #[test]
    fn login_link_accepts_only_the_exact_https_line_shape() {
        assert_eq!(
            login_link("authorize url: https://meeting.tencent.com/x"),
            Some("https://meeting.tencent.com/x")
        );
        assert_eq!(
            login_link("authorize url: http://meeting.tencent.com/x"),
            None
        );
        assert_eq!(
            login_link(" authorize url: https://meeting.tencent.com/x"),
            None
        );
        assert_eq!(login_link("authorize url: https://evil.example/a b"), None);
        assert_eq!(
            login_link("authorize url: https://meeting.tencent.com/x \t"),
            Some("https://meeting.tencent.com/x")
        );
        assert_eq!(login_link("authorize url: https://"), None);
        assert_eq!(login_link("authorize url: https:// "), None);
        assert_eq!(
            login_link("authorize url: https://x\u{0085}"),
            Some("https://x\u{0085}"),
            "JavaScript \\s does not treat U+0085 as whitespace"
        );
        assert_eq!(login_link("authorize url: https://x\u{feff}"), None);
    }
}
