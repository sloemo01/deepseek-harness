//! Check and QR-code binding of the `wecom-cli` bot that the user's terminal shares.
//!
//! The operation lifecycle, subprocess execution, cancellation deadline, and
//! Plugins-page observation belong to the CLI-account service. This module owns
//! the WeCom-specific operation script exactly: which commands run, which
//! output lines may become links, how `auth show` is parsed, and which errors
//! are raised.

use crate::units::u033a::types::{
    UpstreamSkillsState, WecomAccountState, WecomAuthorizationState, WecomCommand,
    WecomOperationKind, WecomOperationPhase,
};
use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// A cancellation token with the same edge-triggered semantics the TypeScript
/// operation receives as an `AbortSignal`.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    inner: Arc<CancellationInner>,
}

#[derive(Debug)]
struct CancellationInner {
    cancelled: AtomicBool,
    sender: dsh_prelude::tokio::sync::watch::Sender<bool>,
}

impl Default for CancellationInner {
    fn default() -> Self {
        let (sender, _) = dsh_prelude::tokio::sync::watch::channel(false);
        Self {
            cancelled: AtomicBool::new(false),
            sender,
        }
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        self.inner.sender.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut receiver = self.inner.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        while receiver.changed().await.is_ok() {
            if *receiver.borrow() {
                return;
            }
        }
    }

    pub fn throw_if_cancelled(&self) -> Result<(), WecomError> {
        if self.is_cancelled() {
            Err(WecomError::new("wecom: operation cancelled"))
        } else {
            Ok(())
        }
    }
}

/// One failed step in the plugin's operation script. The account service
/// deliberately does not expose this message's native output to users.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WecomError {
    message: String,
}

impl WecomError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for WecomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for WecomError {}

/// One command that ran to exit; a nonzero exit is the caller's to interpret.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliCommandResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Which output stream produced one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// How long one command may run and who observes its output.
pub struct CliRunOptions<'a> {
    /// Whether the command waits for the user in a browser.
    pub awaits_user: bool,
    /// Receives each output line, without its terminator, as the command writes it.
    pub on_line: Option<&'a mut (dyn FnMut(OutputStream, &str) + Send + 'a)>,
}

impl Default for CliRunOptions<'_> {
    fn default() -> Self {
        Self {
            awaits_user: false,
            on_line: None,
        }
    }
}

/// What a WeCom operation may do while it runs. This is the plugin-facing seam
/// implemented by the CLI-account service.
#[async_trait]
pub trait WecomOperationControl: Send + Sync {
    /// Enter a phase and withdraw the current link.
    fn stage(&self, phase: WecomOperationPhase) -> Result<(), WecomError>;

    /// Offer an authorization link to the page; untrusted, malformed, or late
    /// links are ignored by the service.
    fn offer(&self, url: &str) -> bool;

    /// Run one command of the plugin's CLI and record it as the operation's
    /// failure if the operation then fails.
    async fn run(
        &self,
        command: WecomCommand,
        args: &[&str],
        signal: &CancellationToken,
        options: CliRunOptions<'_>,
    ) -> Result<CliCommandResult, WecomError>;

    /// Replace the account the view reports and notify subscribers.
    fn publish(&self, account: WecomAccountState);
}

/// The upstream guides whose state the account carries and whose failed
/// download each check restarts.
pub trait WecomGuides {
    fn state(&self) -> UpstreamSkillsState;
    fn retry(&self);
}

/// Bind WeCom account operations to the upstream guides.
#[derive(Clone, Debug)]
pub struct WecomPerformer<G> {
    guides: G,
}

impl<G> WecomPerformer<G> {
    pub const fn new(guides: G) -> Self {
        Self { guides }
    }

    pub fn guides(&self) -> &G {
        &self.guides
    }
}

impl<G: WecomGuides> WecomPerformer<G> {
    /// Carry out one operation with wecom-cli and publish the authorization
    /// each check observes.
    pub async fn perform<C: WecomOperationControl + ?Sized>(
        &self,
        kind: WecomOperationKind,
        control: &C,
        signal: &CancellationToken,
    ) -> Result<(), WecomError> {
        perform_with(kind, &self.guides, control, signal).await
    }
}

/// Carry out one operation. This free function is the direct Rust form of the
/// closure returned by TypeScript `performWith(guides)`.
pub async fn perform_with<G, C>(
    kind: WecomOperationKind,
    guides: &G,
    control: &C,
    signal: &CancellationToken,
) -> Result<(), WecomError>
where
    G: WecomGuides + ?Sized,
    C: WecomOperationControl + ?Sized,
{
    match kind {
        WecomOperationKind::Check => {
            check(guides, control, signal).await?;
            Ok(())
        }
        WecomOperationKind::Connect => connect(guides, control, signal).await,
    }
}

/// Parse the single authorization link form the CLI may print:
/// optional whitespace, one `https://` non-whitespace URL, optional whitespace.
/// Links on stderr and insecure or embedded URLs are ignored.
pub fn parse_authorization_link(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("https://")?;
    if !rest.is_empty() && !rest.chars().any(char::is_whitespace) {
        Some(trimmed)
    } else {
        None
    }
}

fn output_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if !matches!(character, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
            continue;
        }
        lines.push(&text[start..index]);
        let mut next = index + character.len_utf8();
        if character == '\r' {
            if let Some((lf_index, '\n')) = characters.peek().copied() {
                next = lf_index + '\n'.len_utf8();
                characters.next();
            }
        }
        start = next;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn parse_status_line(line: &str) -> Option<WecomAuthorizationState> {
    let rest = line.strip_prefix("Status:")?;
    match rest.trim_matches(|character| character == ' ' || character == '\t') {
        "authorized" => Some(WecomAuthorizationState::Authorized),
        "unauthorized" => Some(WecomAuthorizationState::Unauthorized),
        _ => None,
    }
}

fn parse_prefixed_token<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(prefix)?;
    let rest = rest.trim_start_matches(|character| character == ' ' || character == '\t');
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let token = &rest[..end];
    if token.is_empty()
        || !rest[end..]
            .chars()
            .all(|character| character == ' ' || character == '\t')
    {
        return None;
    }
    Some(token)
}

fn parse_bot_line(line: &str) -> Option<&str> {
    parse_prefixed_token(line, "Bot ID:")
}

/// The state and optional bot id printed by `auth show`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthShow {
    pub state: WecomAuthorizationState,
    pub bot_id: Option<String>,
}

/// Parse the first `Status:` line and, when authorized, the first `Bot ID:`
/// line. Unknown unrelated output does not make a known status invalid.
pub fn parse_auth_show(stdout: &str) -> Option<AuthShow> {
    let lines = output_lines(stdout);
    let state = lines.iter().find_map(|line| parse_status_line(line))?;
    let bot_id = (state == WecomAuthorizationState::Authorized)
        .then(|| {
            lines
                .iter()
                .find_map(|line| parse_bot_line(line))
                .map(str::to_owned)
        })
        .flatten();
    Some(AuthShow { state, bot_id })
}

fn exit_code_text(exit_code: Option<i32>) -> String {
    exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_owned())
}

/// Restart a failed download of the guides without waiting for it, then read
/// the authorization state, publish it, and return it.
pub async fn check<G, C>(
    guides: &G,
    control: &C,
    signal: &CancellationToken,
) -> Result<WecomAccountState, WecomError>
where
    G: WecomGuides + ?Sized,
    C: WecomOperationControl + ?Sized,
{
    guides.retry();
    let result = control
        .run(
            WecomCommand::AuthStatus,
            &["auth", "show"],
            signal,
            CliRunOptions::default(),
        )
        .await?;
    let parsed = parse_auth_show(&result.stdout);
    if result.exit_code != Some(0) || parsed.is_none() {
        return Err(WecomError::new(format!(
            "wecom: auth show exited with {} or printed an unknown status",
            exit_code_text(result.exit_code)
        )));
    }
    let parsed = parsed.expect("checked above");
    let account = WecomAccountState {
        state: parsed.state,
        bot_id: parsed.bot_id,
        skills: guides.state(),
    };
    control.publish(account.clone());
    Ok(account)
}

/// Bind a bot through the CLI's QR-code page, then confirm the CLI reports it authorized.
pub async fn connect<G, C>(
    guides: &G,
    control: &C,
    signal: &CancellationToken,
) -> Result<(), WecomError>
where
    G: WecomGuides + ?Sized,
    C: WecomOperationControl + ?Sized,
{
    control.stage(WecomOperationPhase::Authorizing)?;
    let mut on_line = |stream: OutputStream, line: &str| {
        if stream == OutputStream::Stdout {
            if let Some(link) = parse_authorization_link(line) {
                control.offer(link);
            }
        }
    };
    let init = control
        .run(
            WecomCommand::AuthInit,
            &["auth", "init", "--noninteractive", "--no-browser"],
            signal,
            CliRunOptions {
                awaits_user: true,
                on_line: Some(&mut on_line),
            },
        )
        .await?;
    if init.exit_code != Some(0) {
        return Err(WecomError::new(format!(
            "wecom: auth init exited with {}",
            exit_code_text(init.exit_code)
        )));
    }
    control.stage(WecomOperationPhase::Checking)?;
    if check(guides, control, signal).await?.state != WecomAuthorizationState::Authorized {
        return Err(WecomError::new("wecom: auth init left no authorization"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct Guides {
        state: Mutex<UpstreamSkillsState>,
        retries: Mutex<usize>,
    }
    impl Default for Guides {
        fn default() -> Self {
            Self {
                state: Mutex::new(UpstreamSkillsState::Installed),
                retries: Mutex::new(0),
            }
        }
    }
    impl WecomGuides for Guides {
        fn state(&self) -> UpstreamSkillsState {
            *self.state.lock().expect("state poisoned")
        }
        fn retry(&self) {
            *self.retries.lock().expect("retries poisoned") += 1;
        }
    }

    struct ScriptedControl {
        replies: Mutex<VecDeque<(WecomCommand, CliCommandResult)>>,
        lines: Mutex<Vec<(OutputStream, String)>>,
        offered: Mutex<Vec<String>>,
        stages: Mutex<Vec<WecomOperationPhase>>,
        published: Mutex<Vec<WecomAccountState>>,
    }
    impl ScriptedControl {
        fn new(replies: Vec<(WecomCommand, CliCommandResult)>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                lines: Mutex::new(Vec::new()),
                offered: Mutex::new(Vec::new()),
                stages: Mutex::new(Vec::new()),
                published: Mutex::new(Vec::new()),
            }
        }
    }
    #[async_trait]
    impl WecomOperationControl for ScriptedControl {
        fn stage(&self, phase: WecomOperationPhase) -> Result<(), WecomError> {
            self.stages.lock().expect("stages poisoned").push(phase);
            Ok(())
        }
        fn offer(&self, url: &str) -> bool {
            let trusted = url.starts_with("https://work.weixin.qq.com/");
            if trusted {
                self.offered
                    .lock()
                    .expect("offered poisoned")
                    .push(url.to_owned());
            }
            trusted
        }
        async fn run(
            &self,
            command: WecomCommand,
            _args: &[&str],
            _signal: &CancellationToken,
            mut options: CliRunOptions<'_>,
        ) -> Result<CliCommandResult, WecomError> {
            if command == WecomCommand::AuthInit {
                let lines = self.lines.lock().expect("lines poisoned").clone();
                if let Some(on_line) = options.on_line.as_deref_mut() {
                    for (stream, line) in lines {
                        on_line(stream, &line);
                    }
                }
            }
            let mut replies = self.replies.lock().expect("replies poisoned");
            let index = replies
                .iter()
                .position(|(expected, _)| *expected == command)
                .expect("unexpected command");
            Ok(replies.remove(index).expect("reply").1)
        }
        fn publish(&self, account: WecomAccountState) {
            self.published
                .lock()
                .expect("published poisoned")
                .push(account);
        }
    }

    fn reply(stdout: &str) -> CliCommandResult {
        CliCommandResult {
            exit_code: Some(0),
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    #[test]
    fn parses_status_and_bot_lines_exactly() {
        assert_eq!(
            parse_auth_show("noise\nStatus: authorized\nBot ID: bot-1\n"),
            Some(AuthShow {
                state: WecomAuthorizationState::Authorized,
                bot_id: Some("bot-1".into()),
            })
        );
        assert_eq!(
            parse_auth_show("Status: unauthorized\nBot ID: ignored\n"),
            Some(AuthShow {
                state: WecomAuthorizationState::Unauthorized,
                bot_id: None,
            })
        );
        assert_eq!(parse_auth_show("Status: authorized extra\n"), None);
    }

    #[test]
    fn accepts_only_a_whole_https_stdout_line_as_link() {
        assert_eq!(
            parse_authorization_link("  https://work.weixin.qq.com/qr\t"),
            Some("https://work.weixin.qq.com/qr")
        );
        assert_eq!(
            parse_authorization_link("http://work.weixin.qq.com/qr"),
            None
        );
        assert_eq!(
            parse_authorization_link("x https://work.weixin.qq.com/qr"),
            None
        );
        assert_eq!(parse_authorization_link("https://evil.example/a b"), None);
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    #[test]
    fn check_publishes_the_observed_authorization_and_guide_state() {
        block_on(async {
            let guides = Guides::default();
            *guides.state.lock().expect("state poisoned") = UpstreamSkillsState::Installed;
            let control = ScriptedControl::new(vec![(
                WecomCommand::AuthStatus,
                reply("Status: authorized\nBot ID: bot-1\n"),
            )]);
            let account = check(&guides, &control, &CancellationToken::new())
                .await
                .expect("check");
            assert_eq!(
                account,
                WecomAccountState {
                    state: WecomAuthorizationState::Authorized,
                    bot_id: Some("bot-1".into()),
                    skills: UpstreamSkillsState::Installed,
                }
            );
            assert_eq!(*guides.retries.lock().expect("retries poisoned"), 1);
            assert_eq!(
                control
                    .published
                    .lock()
                    .expect("published poisoned")
                    .as_slice(),
                &[account]
            );
        })
    }

    #[test]
    fn connect_offers_only_trusted_stdout_link_lines_and_confirms() {
        block_on(async {
            let guides = Guides::default();
            let control = ScriptedControl::new(vec![
                (WecomCommand::AuthInit, reply("Authorized\n")),
                (
                    WecomCommand::AuthStatus,
                    reply("Status: authorized\nBot ID: bot-1\n"),
                ),
            ]);
            control.lines.lock().expect("lines poisoned").extend([
                (
                    OutputStream::Stderr,
                    "https://work.weixin.qq.com/stderr".to_owned(),
                ),
                (
                    OutputStream::Stdout,
                    "  http://work.weixin.qq.com/insecure".to_owned(),
                ),
                (OutputStream::Stdout, "https://evil.example/qr".to_owned()),
                (
                    OutputStream::Stdout,
                    "https://work.weixin.qq.com/qr".to_owned(),
                ),
            ]);
            connect(&guides, &control, &CancellationToken::new())
                .await
                .expect("connect");
            assert_eq!(
                control.offered.lock().expect("offered poisoned").as_slice(),
                &["https://work.weixin.qq.com/qr".to_owned()]
            );
            assert_eq!(
                control.stages.lock().expect("stages poisoned").as_slice(),
                &[
                    WecomOperationPhase::Authorizing,
                    WecomOperationPhase::Checking
                ]
            );
        })
    }

    #[test]
    fn connect_failures_do_not_expose_cli_output() {
        block_on(async {
            let guides = Guides::default();
            let control = ScriptedControl::new(vec![(
                WecomCommand::AuthInit,
                CliCommandResult {
                    exit_code: Some(2),
                    stdout: "https://work.weixin.qq.com/qr\nscode=secret".into(),
                    stderr: String::new(),
                },
            )]);
            let error = connect(&guides, &control, &CancellationToken::new())
                .await
                .expect_err("failure");
            assert_eq!(error.message(), "wecom: auth init exited with 2");
            assert!(!error.message().contains("scode"));
        });
        block_on(async {
            let guides = Guides::default();
            let control = ScriptedControl::new(vec![
                (WecomCommand::AuthInit, reply("")),
                (WecomCommand::AuthStatus, reply("Status: unauthorized\n")),
            ]);
            let error = connect(&guides, &control, &CancellationToken::new())
                .await
                .expect_err("failure");
            assert_eq!(error.message(), "wecom: auth init left no authorization");
        });
    }

    #[test]
    fn failed_status_uses_the_exact_public_error_shape() {
        block_on(async {
            let guides = Guides::default();
            let control = ScriptedControl::new(vec![(
                WecomCommand::AuthStatus,
                CliCommandResult {
                    exit_code: Some(1),
                    stdout: "expired\n".into(),
                    stderr: "config unreadable".into(),
                },
            )]);
            let error = check(&guides, &control, &CancellationToken::new())
                .await
                .expect_err("failure");
            assert_eq!(
                error.message(),
                "wecom: auth show exited with 1 or printed an unknown status"
            );
        })
    }
}
