//! Native recovery for the first fatal failure in one Desktop process.

use std::sync::{Arc, Mutex};

use dsh_prelude::{anyhow::Result, async_trait};

use super::locale_facade::{DesktopMessages, format_desktop_message};

pub const CRASH_REPORT_WAIT_MS: u64 = 1_000;
const DETAIL_BUDGET_UNITS: usize = 1_200;
const DETAIL_TAIL_LINES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportState {
    Pending,
    Failed,
    Ready { path: String },
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn tail_utf16(text: &str, units: usize) -> String {
    if utf16_len(text) <= units {
        return text.to_owned();
    }
    let mut taken = 0;
    let mut output = String::new();
    for character in text.chars().rev() {
        let width = character.len_utf16();
        if taken + width > units {
            break;
        }
        output.insert(0, character);
        taken += width;
    }
    output
}

fn js_slice_from_signed_start(text: &str, start: isize) -> String {
    if start < 0 {
        return tail_utf16(text, (-start) as usize);
    }
    let mut skip = start as usize;
    let mut output = String::new();
    for character in text.chars() {
        let width = character.len_utf16();
        if skip >= width {
            skip -= width;
            continue;
        }
        if skip != 0 {
            // JavaScript can retain an unpaired surrogate here; scalar-safe Rust
            // omits the partial pair while preserving every complete scalar.
            skip = 0;
            continue;
        }
        output.push(character);
    }
    output
}

fn error_tail(error: &str) -> String {
    error
        .split(|character| matches!(character, '\r' | '\n' | '\u{2028}' | '\u{2029}'))
        .filter(|line| !line.is_empty() || !error.is_empty())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .take(DETAIL_TAIL_LINES)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

/// Human-readable failure message. Aggregate expansion is performed by the
/// error owner before this point; nested messages join with newlines exactly as
/// the TypeScript `desktopErrorState` projection does.
pub fn desktop_error_state_message(error: &str) -> String {
    error.to_owned()
}

/// Line naming the report state in the dialog detail.
pub fn report_line(messages: &DesktopMessages, state: &ReportState) -> String {
    match state {
        ReportState::Pending => format!("\n{}", messages.report_pending),
        ReportState::Failed => format!("\n{}", messages.report_unavailable),
        ReportState::Ready { path } => format!(
            "\n{}",
            format_desktop_message(&messages.report_written_to, &[("path", path)])
        ),
    }
}

/// At most eight error-tail lines; status, advice and truncation notice share
/// the native dialog's 1200 UTF-16 code-unit detail budget.
pub fn dialog_detail(
    error: &str,
    messages: &DesktopMessages,
    report_state: &ReportState,
) -> String {
    let advice = format!("\n\n{}", messages.startup_reinstall_advice);
    let report = report_line(messages, report_state);
    let tail = error_tail(error);
    let budget = DETAIL_BUDGET_UNITS as isize
        - utf16_len(&advice) as isize
        - utf16_len(&report) as isize
        - utf16_len(&messages.diagnostic_truncated) as isize
        - 1;
    let shortened = js_slice_from_signed_start(&tail, -budget);
    let detail = if shortened == error {
        error.to_owned()
    } else {
        format!("{}\n{}", messages.diagnostic_truncated, shortened)
    };
    format!("{detail}{report}{advice}")
}

/// Native message-box input independent of a toolkit. Field names mirror the
/// Electron oracle; GPUI integration renders the same semantics natively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryDialogOptions {
    pub kind: &'static str,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    pub default_id: usize,
    pub cancel_id: usize,
    pub no_link: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryDialogResult {
    pub response: usize,
}

/// Native presentation, report persistence, and application-owned shutdown operations.
#[async_trait]
pub trait RecoveryOperations: Send + Sync {
    fn messages(&self) -> DesktopMessages;
    async fn show(&self, options: RecoveryDialogOptions) -> Result<RecoveryDialogResult>;
    async fn stop(&self) -> Result<()>;
    async fn disable_plugins(&self) -> Result<()>;
    fn exit(&self);
    fn restart(&self);
    async fn reveal_report(&self, path: &str) -> Result<()>;
    async fn write_report(&self, error: &str, source: &str) -> Result<Option<String>>;
}

struct RecoveryState {
    reported: bool,
    report_state: ReportState,
}

/// Deduplicates fatal reports while keeping explicit recovery-operation failures actionable.
#[derive(Clone)]
pub struct DesktopFatalRecovery {
    operations: Arc<dyn RecoveryOperations>,
    state: Arc<Mutex<RecoveryState>>,
}

impl DesktopFatalRecovery {
    pub fn new(operations: Arc<dyn RecoveryOperations>) -> Self {
        Self {
            operations,
            state: Arc::new(Mutex::new(RecoveryState {
                reported: false,
                report_state: ReportState::Pending,
            })),
        }
    }

    pub fn active(&self) -> bool {
        self.state.lock().expect("fatal recovery poisoned").reported
    }

    fn report_state(&self) -> ReportState {
        self.state
            .lock()
            .expect("fatal recovery poisoned")
            .report_state
            .clone()
    }

    async fn persist(&self, error: String, source: String) {
        let outcome = self.operations.write_report(&error, &source).await;
        let state = match outcome {
            Ok(Some(path)) => ReportState::Ready { path },
            Ok(None) => ReportState::Failed,
            Err(error) => {
                dsh_prelude::tracing::error!(%error, "dsh desktop: crash report failed");
                ReportState::Failed
            }
        };
        self.state
            .lock()
            .expect("fatal recovery poisoned")
            .report_state = state;
    }

    async fn wait_for_report(&self, task: &mut dsh_prelude::tokio::task::JoinHandle<()>) {
        let _ = dsh_prelude::tokio::time::timeout(
            std::time::Duration::from_millis(CRASH_REPORT_WAIT_MS),
            task,
        )
        .await;
    }

    /// Show the first fatal error; duplicate reports resolve immediately.
    pub async fn report(&self, error: &str, source: &str) -> Result<()> {
        {
            let mut state = self.state.lock().expect("fatal recovery poisoned");
            if state.reported {
                return Ok(());
            }
            state.reported = true;
        }
        let messages = self.operations.messages();
        let this = self.clone();
        let error_owned = error.to_owned();
        let source_owned = source.to_owned();
        let mut report_task =
            dsh_prelude::tokio::spawn(async move { this.persist(error_owned, source_owned).await });
        self.wait_for_report(&mut report_task).await;
        let mut detail = desktop_error_state_message(error);
        let mut message = messages.fatal_summary.clone();
        loop {
            let state = self.report_state();
            let address_in_use = detail.split_whitespace().any(|part| part == "listen")
                && detail.contains("EADDRINUSE");
            let mut buttons = if address_in_use {
                vec![
                    messages.exit_application.clone(),
                    messages.restart_application.clone(),
                ]
            } else {
                vec![
                    messages.exit_application.clone(),
                    messages.restart_application.clone(),
                    messages.disable_third_party_plugins.clone(),
                ]
            };
            let report_button = (state != ReportState::Failed).then_some(buttons.len());
            if report_button.is_some() {
                buttons.push(messages.get_diagnostic_report.clone());
            }
            let response = self
                .operations
                .show(RecoveryDialogOptions {
                    kind: "error",
                    title: messages.startup_failed.clone(),
                    message: message.clone(),
                    detail: if address_in_use {
                        format!(
                            "{}{}",
                            messages.startup_address_in_use,
                            report_line(&messages, &state)
                        )
                    } else {
                        dialog_detail(&detail, &messages, &state)
                    },
                    buttons,
                    default_id: 1,
                    cancel_id: 0,
                    no_link: true,
                })
                .await?
                .response;
            if Some(response) == report_button {
                self.wait_for_report(&mut report_task).await;
                if let ReportState::Ready { path } = self.report_state() {
                    match self.operations.reveal_report(&path).await {
                        Ok(()) => message = messages.report_share_hint.clone(),
                        Err(error) => {
                            dsh_prelude::tracing::error!(%error, "dsh desktop: could not reveal crash report");
                            message = messages.report_reveal_failed.clone();
                        }
                    }
                }
                continue;
            }
            if response == 0 {
                if let Err(error) = self.operations.stop().await {
                    dsh_prelude::tracing::error!(%error, "desktop recovery stop failed");
                }
                self.operations.exit();
                return Ok(());
            }
            let recovery = async {
                self.operations.stop().await?;
                if response == 2 {
                    self.operations.disable_plugins().await?;
                }
                Result::<()>::Ok(())
            }
            .await;
            match recovery {
                Ok(()) => {
                    self.operations.restart();
                    return Ok(());
                }
                Err(error) => {
                    dsh_prelude::tracing::error!(%error, "desktop recovery operation failed");
                    message = messages.recovery_operation_failed.clone();
                    detail = error.to_string();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages() -> DesktopMessages {
        DesktopMessages {
            about_product: "DeepSeek Harness".into(), quit: "Quit".into(), cancel: "Cancel".into(),
            quit_title: "Quit DeepSeek Harness?".into(), quit_active_tasks: "Running tasks will be interrupted.".into(),
            quit_scheduled_tasks: "Scheduled tasks will not run while the app is closed.".into(),
            quit_active_and_scheduled_tasks: "Running tasks will be interrupted, and scheduled tasks will not run while the app is closed.".into(),
            startup_failed: "DeepSeek Harness is unavailable".into(), fatal_summary: "The application could not start or stopped unexpectedly.".into(),
            startup_address_in_use: "Another DSH instance".into(), diagnostic_truncated: "… Error details shortened.".into(),
            report_written_to: "Diagnostic report: {path}".into(), get_diagnostic_report: "Get diagnostic report".into(),
            report_pending: "Pending".into(), report_unavailable: "Unavailable".into(), report_share_hint: "Share".into(),
            report_reveal_failed: "Reveal failed".into(), startup_reinstall_advice: "Reinstall advice".into(),
            exit_application: "Exit".into(), restart_application: "Restart".into(), recovery_operation_failed: "Recovery failed".into(),
            disable_third_party_plugins: "Disable third-party plugins".into(), welcome_title: "DeepSeek Harness".into(),
            menu_bar: "Application menu".into(), application: "Application".into(), edit: "Edit".into(),
        }
    }

    #[test]
    fn formats_report_line() {
        assert_eq!(
            report_line(
                &messages(),
                &ReportState::Ready {
                    path: "/tmp/report".into()
                }
            ),
            "\nDiagnostic report: /tmp/report"
        );
    }

    #[test]
    fn bounds_long_details_and_keeps_final_lines() {
        let error = format!("{}\nfinal backend failure", "😀".repeat(2000));
        let detail = dialog_detail(&error, &messages(), &ReportState::Failed);
        assert!(utf16_len(&detail) <= 1200);
        assert!(detail.contains("final backend failure"));
        assert!(detail.contains("… Error details shortened."));
        assert!(detail.contains("Reinstall advice"));
    }
}
