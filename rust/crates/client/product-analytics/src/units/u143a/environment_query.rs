//! Bounded, cancellable queries of fixed operating-system metadata commands.

use std::io;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{broadcast, watch},
    time::{Duration as TokioDuration, sleep},
};

/// Fixed reasons exposed instead of command output or raw errors.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    dsh_prelude::serde::Deserialize,
    dsh_prelude::serde::Serialize,
)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum MissingReason {
    Unavailable,
    InvalidValue,
    QueryFailed,
    Timeout,
    OutputLimit,
    Unsupported,
}

impl MissingReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::InvalidValue => "invalid-value",
            Self::QueryFailed => "query-failed",
            Self::Timeout => "timeout",
            Self::OutputLimit => "output-limit",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Successful stdout or an isolated query failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryResult {
    Value { stdout: String },
    Missing { reason: MissingReason },
}

impl QueryResult {
    pub fn value(stdout: String) -> Self {
        Self::Value { stdout }
    }

    pub fn missing(reason: MissingReason) -> Self {
        Self::Missing { reason }
    }

    pub fn into_result(self) -> Result<String, MissingReason> {
        match self {
            Self::Value { stdout } => Ok(stdout),
            Self::Missing { reason } => Err(reason),
        }
    }
}

#[derive(Debug)]
struct CancellationState {
    aborted: AtomicBool,
    wake: broadcast::Sender<()>,
}

impl CancellationState {
    fn live() -> Arc<Self> {
        let (wake, _) = broadcast::channel(1);
        Arc::new(Self {
            aborted: AtomicBool::new(false),
            wake,
        })
    }
}

/// Cloneable cancellation signal with the lifecycle role of a JavaScript `AbortSignal`.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    state: Arc<CancellationState>,
}

impl Default for AbortSignal {
    fn default() -> Self {
        Self {
            state: CancellationState::live(),
        }
    }
}

impl AbortSignal {
    /// A signal that is already aborted.
    pub fn aborted() -> Self {
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort();
        signal
    }

    /// Whether cancellation has been requested.
    pub fn is_aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    /// Wait until cancellation. Cancellation that happened before the wait is observed immediately.
    pub async fn cancelled(&self) {
        let mut wake = self.state.wake.subscribe();
        if self.is_aborted() {
            return;
        }
        let _ = wake.recv().await;
    }
}

/// Owner of an [`AbortSignal`].
pub struct AbortController {
    state: Arc<CancellationState>,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            state: CancellationState::live(),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: Arc::clone(&self.state),
        }
    }

    pub fn abort(&self) {
        if !self.state.aborted.swap(true, Ordering::SeqCst) {
            let _ = self.state.wake.send(());
        }
    }
}

/// Deployment limits and the owning analytics lifetime.
#[derive(Clone, Debug)]
pub struct QueryOptions {
    /// Maximum execution time of each query, in milliseconds. Zero means no timeout, as in Node.
    pub timeout_millis: u64,
    /// Maximum bytes captured from either output stream.
    pub max_output_bytes: usize,
    /// Disposal aborts the command and waits for its close event.
    pub signal: AbortSignal,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self {
            timeout_millis: 5000,
            max_output_bytes: 16384,
            signal: AbortSignal::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProcessEnd {
    Exited,
    TimedOut,
    Cancelled,
    OutputLimited,
}

async fn read_bounded<R>(
    mut reader: R,
    max_output_bytes: usize,
    exceeded: watch::Sender<bool>,
) -> io::Result<(Vec<u8>, bool)>
where
    R: dsh_prelude::tokio::io::AsyncRead + Unpin,
{
    let mut captured = Vec::new();
    let mut total = 0usize;
    let mut over_limit = false;
    let mut chunk = [0u8; 8192];
    loop {
        let count = reader.read(&mut chunk).await?;
        if count == 0 {
            return Ok((captured, over_limit));
        }
        total = total.saturating_add(count);
        if total > max_output_bytes {
            if !over_limit {
                over_limit = true;
                exceeded.send_replace(true);
            }
            captured.truncate(max_output_bytes);
            continue;
        }
        captured.extend_from_slice(&chunk[..count]);
    }
}

/// Execute fixed argv without a shell; failures omit only dependent metadata.
///
/// Standard input is a pipe retained for the life of the child, matching Node `execFile`'s
/// default stdin behavior: commands waiting for input do not see an early EOF.
///
/// The child is killed with the platform's forceful termination when the timeout,
/// owner cancellation, or an output bound is reached. This function resolves only
/// after the process has been reaped and both output pipes have reached EOF, matching
/// the Node `execFile` close settlement in the TypeScript oracle.
pub async fn query_environment(
    command: &str,
    args: Vec<String>,
    options: QueryOptions,
) -> QueryResult {
    if options.signal.is_aborted() {
        return QueryResult::missing(MissingReason::QueryFailed);
    }

    let mut process = Command::new(command);
    process
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(_) => return QueryResult::missing(MissingReason::QueryFailed),
    };
    // Keep the writable stdin pipe open while waiting. Tokio otherwise closes it at the start
    // of `wait`, while Node `execFile` leaves its pipe open for the child lifetime.
    let stdin = child.stdin.take();
    let Some(stdout) = child.stdout.take() else {
        return QueryResult::missing(MissingReason::QueryFailed);
    };
    let Some(stderr) = child.stderr.take() else {
        return QueryResult::missing(MissingReason::QueryFailed);
    };

    let (limit_tx, mut limit_rx) = watch::channel(false);
    let stdout_task = dsh_prelude::tokio::spawn(read_bounded(
        stdout,
        options.max_output_bytes,
        limit_tx.clone(),
    ));
    let stderr_task =
        dsh_prelude::tokio::spawn(read_bounded(stderr, options.max_output_bytes, limit_tx));

    let end = if options.timeout_millis == 0 {
        dsh_prelude::tokio::select! {
            status = child.wait() => if status.is_ok() { ProcessEnd::Exited } else { ProcessEnd::Exited },
            _ = options.signal.cancelled() => ProcessEnd::Cancelled,
            changed = limit_rx.changed() => if changed.is_ok() && *limit_rx.borrow() { ProcessEnd::OutputLimited } else { ProcessEnd::Exited },
        }
    } else {
        dsh_prelude::tokio::select! {
            status = child.wait() => if status.is_ok() { ProcessEnd::Exited } else { ProcessEnd::Exited },
            _ = sleep(TokioDuration::from_millis(options.timeout_millis)) => ProcessEnd::TimedOut,
            _ = options.signal.cancelled() => ProcessEnd::Cancelled,
            changed = limit_rx.changed() => if changed.is_ok() && *limit_rx.borrow() { ProcessEnd::OutputLimited } else { ProcessEnd::Exited },
        }
    };

    if matches!(
        end,
        ProcessEnd::TimedOut | ProcessEnd::Cancelled | ProcessEnd::OutputLimited
    ) {
        let _ = child.start_kill();
    }
    let status = child.wait().await;
    let stdout = stdout_task.await;
    let stderr = stderr_task.await;
    drop(stdin);

    let (stdout, stdout_limit) = match stdout {
        Ok(Ok((bytes, limited))) => (bytes, limited),
        _ => return QueryResult::missing(MissingReason::QueryFailed),
    };
    let stderr_limit = match stderr {
        Ok(Ok((_, limited))) => limited,
        _ => return QueryResult::missing(MissingReason::QueryFailed),
    };

    if stdout_limit || stderr_limit || end == ProcessEnd::OutputLimited {
        return QueryResult::missing(MissingReason::OutputLimit);
    }
    match end {
        ProcessEnd::TimedOut => QueryResult::missing(MissingReason::Timeout),
        ProcessEnd::Cancelled => QueryResult::missing(MissingReason::QueryFailed),
        ProcessEnd::OutputLimited => {
            unreachable!("output limits return before process-end matching")
        }
        ProcessEnd::Exited => match status {
            Ok(status) if status.success() => {
                QueryResult::value(String::from_utf8_lossy(&stdout).into_owned())
            }
            _ => QueryResult::missing(MissingReason::QueryFailed),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[cfg(unix)]
    #[test]
    fn captures_utf8_stdout_after_child_close() {
        let result = run(query_environment(
            "/bin/sh",
            args(&["-c", "printf 'CPU 型号'"]),
            QueryOptions::default(),
        ));
        assert_eq!(result, QueryResult::value("CPU 型号".into()));
    }

    #[cfg(unix)]
    #[test]
    fn omits_nonzero_output_and_raw_errors() {
        let result = run(query_environment(
            "/bin/sh",
            args(&["-c", "echo private output; echo private error >&2; exit 1"]),
            QueryOptions::default(),
        ));
        assert_eq!(result, QueryResult::missing(MissingReason::QueryFailed));
    }

    #[cfg(unix)]
    #[test]
    fn bounds_multibyte_stdout() {
        let result = run(query_environment(
            "/bin/sh",
            args(&["-c", "printf '界界界'"]),
            QueryOptions {
                max_output_bytes: 4,
                ..QueryOptions::default()
            },
        ));
        assert_eq!(result, QueryResult::missing(MissingReason::OutputLimit));
    }

    #[cfg(unix)]
    #[test]
    fn keeps_exec_file_stdin_open_for_the_child_lifetime() {
        let result = run(query_environment(
            "/bin/sh",
            args(&["-c", "read line; echo early-close"]),
            QueryOptions {
                timeout_millis: 20,
                ..QueryOptions::default()
            },
        ));
        assert_eq!(result, QueryResult::missing(MissingReason::Timeout));
    }

    #[cfg(unix)]
    #[test]
    fn terminates_timed_out_queries() {
        let result = run(query_environment(
            "/bin/sh",
            args(&["-c", "while :; do :; done"]),
            QueryOptions {
                timeout_millis: 20,
                ..QueryOptions::default()
            },
        ));
        assert_eq!(result, QueryResult::missing(MissingReason::Timeout));
    }

    #[cfg(unix)]
    #[test]
    fn aborts_in_flight_queries_as_query_failures() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let result = run(async move {
            let query = dsh_prelude::tokio::spawn(query_environment(
                "/bin/sh",
                args(&["-c", "sleep 5"]),
                QueryOptions {
                    signal,
                    ..QueryOptions::default()
                },
            ));
            controller.abort();
            query.await.unwrap()
        });
        assert_eq!(result, QueryResult::missing(MissingReason::QueryFailed));
    }
}
