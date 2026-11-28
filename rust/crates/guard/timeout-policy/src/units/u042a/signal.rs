//! Reason-bearing cancellation signals and the local deadline primitive.
//!
//! Cross-lane facade: `dsh-util-timeout` is still a migration placeholder, so
//! this unit carries the narrow `deadline`/`timeoutOf` surface the policy
//! needs. The API and semantics intentionally mirror the TypeScript timeout
//! library and should be replaced by that crate when it lands.

use std::{
    fmt,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;

/// Largest delay the TypeScript implementation can schedule without Node
/// clamping it to one millisecond.
pub const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;

/// Numeric formatting used in timeout messages. Rust's display form already
/// matches JavaScript string coercion for the decimal range of valid positive
/// deadlines; values below one microsecond use scientific notation, matching
/// JavaScript's `1e-7`-style cutoff.
pub fn render_timeout_ms(timeout_ms: f64) -> String {
    if timeout_ms != 0.0 && timeout_ms.abs() < 0.000_001 {
        format!("{timeout_ms:e}")
    } else {
        format!("{timeout_ms}")
    }
}

/// Internal abort reason carrying a capability-owned code and elapsed deadline.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeoutReason {
    pub code: String,
    pub timeout_ms: f64,
}

impl TimeoutReason {
    pub fn new(code: impl Into<String>, timeout_ms: f64) -> Self {
        Self {
            code: code.into(),
            timeout_ms,
        }
    }
}

impl fmt::Display for TimeoutReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} after {}ms",
            self.code,
            render_timeout_ms(self.timeout_ms)
        )
    }
}

impl std::error::Error for TimeoutReason {}

/// The winning cancellation reason. Upstream cancellation only needs to be
/// distinguishable from this policy's timeout; its payload is diagnostic.
#[derive(Clone, Debug, PartialEq)]
pub enum CancellationReason {
    Timeout(TimeoutReason),
    Upstream(Option<String>),
}

impl From<TimeoutReason> for CancellationReason {
    fn from(reason: TimeoutReason) -> Self {
        Self::Timeout(reason)
    }
}

#[derive(Debug)]
struct Inner {
    aborted: AtomicBool,
    reason: Mutex<Option<CancellationReason>>,
    notify: watch::Sender<bool>,
    /// Signals joined through [`CancellationSignal::any`], aborted
    /// synchronously with this one.
    dependents: Mutex<Vec<Weak<Inner>>>,
}

impl Default for Inner {
    fn default() -> Self {
        let (notify, _) = watch::channel(false);
        Self {
            aborted: AtomicBool::new(false),
            reason: Mutex::new(None),
            notify,
            dependents: Mutex::new(Vec::new()),
        }
    }
}

impl Inner {
    fn abort(&self, reason: CancellationReason) {
        let mut slot = self.reason.lock().expect("abort reason lock");
        if self.aborted.load(Ordering::Acquire) {
            return;
        }
        *slot = Some(reason.clone());
        self.aborted.store(true, Ordering::Release);
        drop(slot);
        self.notify.send_replace(true);
        let dependents =
            std::mem::take(&mut *self.dependents.lock().expect("abort dependents lock"));
        for dependent in dependents.iter().filter_map(Weak::upgrade) {
            dependent.abort(reason.clone());
        }
    }
}

/// Clonable cancellation handle: the Rust counterpart of an `AbortController`
/// and its `AbortSignal`. The first abort wins and keeps its reason.
#[derive(Clone, Debug, Default)]
pub struct CancellationSignal(Arc<Inner>);

impl CancellationSignal {
    /// A live signal.
    pub fn new() -> Self {
        Self::default()
    }

    /// Abort as ordinary upstream cancellation; later aborts are ignored.
    pub fn abort(&self) {
        self.abort_upstream(None);
    }

    /// Abort as ordinary upstream cancellation with diagnostic detail.
    pub fn abort_upstream(&self, detail: Option<String>) {
        self.0.abort(CancellationReason::Upstream(detail));
    }

    /// Abort with a classified timeout reason.
    pub fn abort_timeout(&self, reason: TimeoutReason) {
        self.0.abort(CancellationReason::Timeout(reason));
    }

    /// Whether the signal has been aborted.
    pub fn is_aborted(&self) -> bool {
        self.0.aborted.load(Ordering::Acquire)
    }

    /// The reason passed to the winning abort, if the signal has aborted.
    pub fn reason(&self) -> Option<CancellationReason> {
        self.0.reason.lock().expect("abort reason lock").clone()
    }

    /// Resolve once the signal is aborted.
    pub async fn aborted(&self) {
        let mut receiver = self.0.notify.subscribe();
        loop {
            if self.is_aborted() {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    /// A signal aborted when any of `sources` aborts, like `AbortSignal.any`.
    /// Propagation is synchronous, so the first source to abort determines the
    /// joined reason even when another source aborts immediately afterwards.
    pub fn any(sources: &[CancellationSignal]) -> CancellationSignal {
        let joined = CancellationSignal::new();
        for source in sources {
            let mut dependents = source.0.dependents.lock().expect("abort dependents lock");
            if source.is_aborted() {
                let reason = source.reason();
                drop(dependents);
                if let Some(reason) = reason {
                    joined.0.abort(reason);
                } else {
                    joined.abort();
                }
                return joined;
            }
            dependents.retain(|dependent| dependent.strong_count() > 0);
            dependents.push(Arc::downgrade(&joined.0));
        }
        joined
    }

    /// Whether both handles observe the same signal.
    pub fn same(&self, other: &CancellationSignal) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Validation failure for a positive deadline that the platform timer cannot
/// represent. The message is deliberately the TypeScript validation message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutDelayError(pub String);

impl fmt::Display for TimeoutDelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TimeoutDelayError {}

fn assert_timer_delay(timeout_ms: f64, name: &str) -> Result<(), TimeoutDelayError> {
    if !timeout_ms.is_finite() || timeout_ms <= 0.0 || timeout_ms > MAX_TIMER_DELAY_MS {
        return Err(TimeoutDelayError(format!(
            "{name} must be a positive finite number no greater than {}",
            render_timeout_ms(MAX_TIMER_DELAY_MS)
        )));
    }
    Ok(())
}

/// A deadline signal plus the task cleanup that clears its timer on drop.
#[derive(Debug)]
pub struct Deadline {
    signal: CancellationSignal,
    timer: Option<tokio::task::JoinHandle<()>>,
}

impl Deadline {
    pub fn signal(&self) -> &CancellationSignal {
        &self.signal
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }
}

/// Fuse upstream cancellation with an identifiable timeout. `timeout_ms <= 0`
/// is the internal no-timer sentinel, exactly as in `dsh-timeout`; positive
/// values must be finite and no greater than [`MAX_TIMER_DELAY_MS`].
pub fn deadline(
    upstream: Option<&CancellationSignal>,
    timeout_ms: f64,
    code: impl Into<String>,
) -> Result<Deadline, TimeoutDelayError> {
    if timeout_ms <= 0.0 {
        return Ok(Deadline {
            signal: upstream.cloned().unwrap_or_default(),
            timer: None,
        });
    }
    assert_timer_delay(timeout_ms, "deadline timeoutMs")?;

    let code = code.into();
    let timer_signal = CancellationSignal::new();
    let signal = match upstream {
        Some(upstream) => CancellationSignal::any(&[upstream.clone(), timer_signal.clone()]),
        None => timer_signal.clone(),
    };
    let reason = TimeoutReason::new(code, timeout_ms);
    let timer = {
        let timer_signal = timer_signal.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(timeout_ms / 1_000.0)).await;
            timer_signal.abort_timeout(reason);
        })
    };
    Ok(Deadline {
        signal,
        timer: Some(timer),
    })
}

/// Recover a timeout reason only when it carries the requested capability-owned
/// code. Foreign timeout codes and upstream cancellation both read as ordinary
/// cancellation, matching the scoped `timeoutOf` classification in TypeScript.
pub fn timeout_of(signal: &CancellationSignal, code: &str) -> Option<TimeoutReason> {
    match signal.reason() {
        Some(CancellationReason::Timeout(reason)) if reason.code == code => Some(reason),
        _ => None,
    }
}

/// Recover any classified timeout reason, regardless of its capability code.
pub fn any_timeout_of(signal: &CancellationSignal) -> Option<TimeoutReason> {
    match signal.reason() {
        Some(CancellationReason::Timeout(reason)) => Some(reason),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_abort_wins_and_any_propagates_its_reason() {
        let upstream = CancellationSignal::new();
        let timer = CancellationSignal::new();
        let joined = CancellationSignal::any(&[upstream.clone(), timer.clone()]);
        upstream.abort_upstream(Some("user cancelled".to_owned()));
        timer.abort_timeout(TimeoutReason::new("TOOL_TIMEOUT", 100.0));

        assert_eq!(
            joined.reason(),
            Some(CancellationReason::Upstream(Some(
                "user cancelled".to_owned()
            )))
        );
        assert!(timeout_of(&joined, "TOOL_TIMEOUT").is_none());
    }

    #[tokio::test]
    async fn timeout_first_survives_a_later_upstream_abort() {
        let upstream = CancellationSignal::new();
        let timer = CancellationSignal::new();
        let joined = CancellationSignal::any(&[upstream.clone(), timer.clone()]);
        timer.abort_timeout(TimeoutReason::new("TOOL_TIMEOUT", 100.0));
        upstream.abort();

        assert_eq!(
            timeout_of(&joined, "TOOL_TIMEOUT"),
            Some(TimeoutReason::new("TOOL_TIMEOUT", 100.0))
        );
    }

    #[test]
    fn timeout_message_numbers_use_javascript_coercion() {
        assert_eq!(render_timeout_ms(100.0), "100");
        assert_eq!(render_timeout_ms(12.5), "12.5");
        assert_eq!(render_timeout_ms(0.000_001), "0.000001");
        assert_eq!(render_timeout_ms(0.000_000_1), "1e-7");
    }

    #[tokio::test]
    async fn deadline_rejects_unschedulable_positive_values() {
        assert_eq!(
            deadline(None, f64::NAN, "X").unwrap_err().to_string(),
            "deadline timeoutMs must be a positive finite number no greater than 2147483647"
        );
        assert!(deadline(None, MAX_TIMER_DELAY_MS + 1.0, "X").is_err());
        assert!(deadline(None, 0.0, "X").is_ok());
    }
}
