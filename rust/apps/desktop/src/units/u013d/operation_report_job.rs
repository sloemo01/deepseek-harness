//! Isolated auxiliary operation-report collector lifetime.

use dsh_prelude::{
    anyhow::{Result, bail},
    async_trait,
    tokio::sync::mpsc,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationReportJobInput {
    pub report_path: String,
    pub directory: String,
    /// Exact limits object projected by the operation-report owner.
    pub limits: dsh_prelude::serde_json::Value,
    /// Exact journal status object projected by the operation-journal owner.
    pub journal: Option<dsh_prelude::serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationReportJobOptions {
    pub timeout_ms: u64,
    pub cancellation_grace_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationReportJobResult {
    pub appended: bool,
    pub timed_out: bool,
    pub cancelled: bool,
}

/// Worker endpoint owned by the operation-report implementation. The worker
/// itself exposes only cooperative cancellation and forced termination; message
/// and exit ownership travel in the receiver half of the handle.
#[async_trait]
pub trait OperationReportWorker: Send + Sync {
    async fn post_cancel(&self) -> Result<()>;
    async fn terminate(&self) -> Result<()>;
}

pub struct OperationReportWorkerHandle {
    pub worker: Box<dyn OperationReportWorker>,
    /// `true` is the complete-append message. Any later non-true message replaces
    /// that fact exactly like the Worker message listener in the oracle.
    pub messages: mpsc::UnboundedReceiver<dsh_prelude::serde_json::Value>,
    /// Terminal worker status. Err is the Worker error event; Ok is its exit code.
    pub exit: mpsc::UnboundedReceiver<std::result::Result<i32, ()>>,
}

/// Constructor seam: production spawns the native isolated collector; tests can
/// inject deterministic workers. A constructor failure is contained as a missing append.
#[async_trait]
pub trait OperationReportWorkerFactory: Send + Sync {
    async fn start(&self, input: OperationReportJobInput) -> Result<OperationReportWorkerHandle>;
}

fn millis_remaining(deadline: std::time::Instant) -> u64 {
    deadline
        .saturating_duration_since(std::time::Instant::now())
        .as_millis() as u64
}

type Sleep = std::pin::Pin<Box<dsh_prelude::tokio::time::Sleep>>;

fn sleep_ms(milliseconds: u64) -> Sleep {
    Box::pin(dsh_prelude::tokio::time::sleep(
        std::time::Duration::from_millis(milliseconds),
    ))
}

async fn pending_or_timer(timer: Option<&mut Sleep>) {
    match timer {
        Some(timer) => timer.await,
        None => std::future::pending::<()>().await,
    }
}

/// Collect history, request cooperative cancellation, then force termination if
/// cleanup exceeds its budget. Completion is reported only after worker exit.
pub async fn run_operation_report_job(
    input: OperationReportJobInput,
    options: OperationReportJobOptions,
    signal: CancellationToken,
    factory: &dyn OperationReportWorkerFactory,
) -> Result<OperationReportJobResult> {
    if options.cancellation_grace_ms < 1 || options.timeout_ms <= options.cancellation_grace_ms {
        bail!("Invalid operation report deadlines");
    }
    if signal.is_cancelled() {
        return Ok(OperationReportJobResult {
            appended: false,
            timed_out: false,
            cancelled: true,
        });
    }
    let termination_deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(options.timeout_ms);
    let mut handle = match factory.start(input).await {
        Ok(handle) => handle,
        Err(_) => {
            return Ok(OperationReportJobResult {
                appended: false,
                timed_out: false,
                cancelled: false,
            });
        }
    };

    let mut appended = false;
    let mut failed = false;
    let mut timed_out = false;
    let mut cancelled = false;
    let collection_ms =
        millis_remaining(termination_deadline).saturating_sub(options.cancellation_grace_ms);
    let mut collection_timer = Some(sleep_ms(collection_ms));
    let mut termination_timer: Option<Sleep> = None;

    let exit = loop {
        tokio::select! {
            _ = pending_or_timer(collection_timer.as_mut()) => {
                timed_out = true;
                if !cancelled {
                    cancelled = true;
                    collection_timer = None;
                    if handle.worker.post_cancel().await.is_err() {
                        failed = true;
                    }
                    let grace = millis_remaining(termination_deadline).min(options.cancellation_grace_ms);
                    termination_timer = Some(sleep_ms(grace));
                }
            }
            _ = signal.cancelled() => {
                if !cancelled {
                    cancelled = true;
                    collection_timer = None;
                    if handle.worker.post_cancel().await.is_err() {
                        failed = true;
                    }
                    let grace = millis_remaining(termination_deadline).min(options.cancellation_grace_ms);
                    termination_timer = Some(sleep_ms(grace));
                }
            }
            message = handle.messages.recv() => {
                if let Some(message) = message {
                    appended = message == dsh_prelude::serde_json::Value::Bool(true);
                }
            }
            _ = pending_or_timer(termination_timer.as_mut()) => {
                termination_timer = None;
                if handle.worker.terminate().await.is_err() {
                    failed = true;
                }
            }
            exit = handle.exit.recv() => {
                break exit.unwrap_or(Err(()));
            }
        }
    };
    if exit.is_err() {
        failed = true;
    }
    let code = exit.unwrap_or(1);
    while let Ok(message) = handle.messages.try_recv() {
        appended = message == dsh_prelude::serde_json::Value::Bool(true);
    }
    Ok(OperationReportJobResult {
        appended: appended && code == 0 && !failed && !cancelled,
        timed_out,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn validates_deadlines_and_preaborted_signal() {
        let input = OperationReportJobInput {
            report_path: "saved.log".into(),
            directory: "history".into(),
            limits: dsh_prelude::serde_json::json!({}),
            journal: None,
        };
        struct Factory;
        #[async_trait]
        impl OperationReportWorkerFactory for Factory {
            async fn start(
                &self,
                _input: OperationReportJobInput,
            ) -> Result<OperationReportWorkerHandle> {
                bail!("no worker")
            }
        }
        let token = CancellationToken::new();
        token.cancel();
        assert_eq!(
            run_operation_report_job(
                input,
                OperationReportJobOptions {
                    timeout_ms: 500,
                    cancellation_grace_ms: 100
                },
                token,
                &Factory
            )
            .await
            .unwrap(),
            OperationReportJobResult {
                appended: false,
                timed_out: false,
                cancelled: true
            }
        );
    }
}
