//! Windows parent-side launch and ownership decisions for the private Job
//! runner, ported from `windows-job.ts`: runner-result classification, the
//! managed-range settlement invariant, and the termination-owner state.
//! Process/IPC transport binds through the crate's runtime adapter; this
//! module owns the exact decision logic.

use crate::units::u104a::runner_protocol::SerializedRunnerError;

/// Whether a serialized runner error is exactly the start-cancellation shape
/// (`subprocess target start was cancelled` with no detail fields), which the
/// owner replaces with the caller's own cancellation reason.
pub fn is_windows_start_cancellation_error(error: &SerializedRunnerError) -> bool {
    error.name == "Error"
        && error.message == "subprocess target start was cancelled"
        && error.code.is_none()
        && error.syscall.is_none()
        && error.path.is_none()
}

/// Classification of a failure on the private runner channel.
pub const RUNNER_IPC_FAILED_CODE: &str = "SUBPROCESS_RUNNER_IPC_FAILED";
/// Runner infrastructure failure after a successful start.
pub const RUNNER_FAILED_CODE: &str = "SUBPROCESS_RUNNER_FAILED";

/// The runner's recorded exit facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunnerExit {
    pub exit_code: Option<i32>,
    /// The terminating signal name, when the runner died from one.
    pub signal: Option<&'static str>,
}

/// One direct-result branch already published by the runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectResultType {
    TargetExit,
    Error,
}

/// The managed-range settlement decision for the current runner facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeSettlement {
    /// Not enough evidence yet; keep waiting.
    Pending,
    /// The runner exited cleanly after publishing its direct result; the
    /// managed range is empty.
    Empty,
    /// The runner exited before proving its managed range empty; teardown is
    /// an infrastructure failure with this exact message.
    Failed { message: String, code: &'static str },
}

/// Re-check the runner settlement invariant for every spawn, exactly as the
/// TypeScript `settleRange` does on each runner event.
pub fn settle_range(
    runner_spawned: bool,
    runner_exit: Option<RunnerExit>,
    direct_result_type: Option<DirectResultType>,
    ipc_disconnected: bool,
) -> RangeSettlement {
    if !runner_spawned || runner_exit.is_none() {
        return RangeSettlement::Pending;
    }
    let exit = runner_exit.expect("checked above");
    if exit.exit_code == Some(0) && exit.signal.is_none() {
        if direct_result_type.is_some() {
            return RangeSettlement::Empty;
        }
        // The private IPC result may arrive after the process-exit notification.
        if !ipc_disconnected {
            return RangeSettlement::Pending;
        }
    }
    let status = match (exit.signal, exit.exit_code) {
        (Some(signal), _) => format!("signal {signal}"),
        (None, None) => "without an exit status".to_string(),
        (None, Some(code)) => format!("exit code {code}"),
    };
    RangeSettlement::Failed {
        message: format!(
            "subprocess-local: Windows Job runner exited with {status} before proving its managed range empty"
        ),
        code: RUNNER_FAILED_CODE,
    }
}

/// The Job owner's termination state: the first cancellation reason is
/// sticky, termination is sent at most once, and a cancellation-shaped start
/// failure maps back onto the caller's own reason.
#[derive(Debug, Default)]
pub struct WindowsJobOwnerState {
    cancellation_reason: Option<String>,
    cancellation_reason_set: bool,
    termination_sent: bool,
}

impl WindowsJobOwnerState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one signal request. The first reason wins; termination is
    /// flagged once, and the return value reports whether this call should
    /// actually transmit the terminate message (a connected transport still
    /// gates the real send).
    pub fn signal(&mut self, cancellation_reason: Option<&str>, connected: bool) -> bool {
        if !self.cancellation_reason_set {
            self.cancellation_reason = cancellation_reason.map(str::to_string);
            self.cancellation_reason_set = true;
        }
        if self.termination_sent || !connected {
            return false;
        }
        self.termination_sent = true;
        true
    }

    /// Map a start failure onto the caller's cancellation reason when the
    /// runner reported the exact cancellation shape after a signal was seen.
    pub fn map_start_failure<'a>(
        &'a self,
        failure: &'a str,
        serialized: &SerializedRunnerError,
    ) -> &'a str {
        if self.cancellation_reason_set && is_windows_start_cancellation_error(serialized) {
            if let Some(reason) = &self.cancellation_reason {
                return reason;
            }
        }
        failure
    }

    pub fn termination_sent(&self) -> bool {
        self.termination_sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cancellation_error() -> SerializedRunnerError {
        SerializedRunnerError {
            name: "Error".to_string(),
            message: "subprocess target start was cancelled".to_string(),
            code: None,
            syscall: None,
            path: None,
        }
    }

    #[test]
    fn cancellation_error_shape_is_exact() {
        assert!(is_windows_start_cancellation_error(&cancellation_error()));
        for error in [
            SerializedRunnerError {
                message: "other".to_string(),
                ..cancellation_error()
            },
            SerializedRunnerError {
                code: Some("ENOENT".to_string()),
                ..cancellation_error()
            },
            SerializedRunnerError {
                syscall: Some("spawn".to_string()),
                ..cancellation_error()
            },
            SerializedRunnerError {
                path: Some("tool".to_string()),
                ..cancellation_error()
            },
            SerializedRunnerError {
                name: "TypeError".to_string(),
                ..cancellation_error()
            },
        ] {
            assert!(!is_windows_start_cancellation_error(&error));
        }
    }

    #[test]
    fn range_settlement_waits_for_spawn_and_exit() {
        assert_eq!(
            settle_range(false, None, None, false),
            RangeSettlement::Pending
        );
        assert_eq!(
            settle_range(true, None, Some(DirectResultType::TargetExit), false),
            RangeSettlement::Pending
        );
    }

    #[test]
    fn range_settlement_empty_only_after_clean_exit_with_result() {
        let clean = RunnerExit {
            exit_code: Some(0),
            signal: None,
        };
        assert_eq!(
            settle_range(true, Some(clean), Some(DirectResultType::TargetExit), false),
            RangeSettlement::Empty
        );
        // Result may arrive after the exit notification; stay pending while connected.
        assert_eq!(
            settle_range(true, Some(clean), None, false),
            RangeSettlement::Pending
        );
        // A clean exit with no result once disconnected is an infrastructure failure.
        match settle_range(true, Some(clean), None, true) {
            RangeSettlement::Failed { message, code } => {
                assert_eq!(
                    message,
                    "subprocess-local: Windows Job runner exited with exit code 0 before proving its managed range empty"
                );
                assert_eq!(code, RUNNER_FAILED_CODE);
            }
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[test]
    fn range_settlement_failure_status_texts_are_exact() {
        let signalled = RunnerExit {
            exit_code: None,
            signal: Some("SIGKILL"),
        };
        match settle_range(true, Some(signalled), Some(DirectResultType::Error), false) {
            RangeSettlement::Failed { message, .. } => {
                assert!(message.contains("exited with signal SIGKILL before proving"));
            }
            other => panic!("expected failure, got {other:?}"),
        }
        let no_status = RunnerExit {
            exit_code: None,
            signal: None,
        };
        match settle_range(true, Some(no_status), None, true) {
            RangeSettlement::Failed { message, .. } => {
                assert!(message.contains("exited with without an exit status before proving"));
            }
            other => panic!("expected failure, got {other:?}"),
        }
        let nonzero = RunnerExit {
            exit_code: Some(127),
            signal: None,
        };
        match settle_range(
            true,
            Some(nonzero),
            Some(DirectResultType::TargetExit),
            false,
        ) {
            RangeSettlement::Failed { message, .. } => {
                assert!(message.contains("exited with exit code 127 before proving"));
            }
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[test]
    fn owner_state_captures_first_reason_and_sends_termination_once() {
        let mut owner = WindowsJobOwnerState::new();
        // A disconnected transport neither transmits nor consumes the once-only send.
        assert!(!owner.signal(Some("first"), false));
        assert!(!owner.termination_sent());
        assert!(owner.signal(Some("first"), true));
        assert!(owner.termination_sent());
        assert!(!owner.signal(Some("second"), true));
        // The first cancellation reason is sticky.
        assert_eq!(
            owner.map_start_failure("runner failure", &cancellation_error()),
            "first"
        );
    }

    #[test]
    fn start_failure_passes_through_without_cancellation() {
        let mut owner = WindowsJobOwnerState::new();
        assert_eq!(
            owner.map_start_failure("runner failure", &cancellation_error()),
            "runner failure"
        );
        owner.signal(Some("reason"), true);
        let other = SerializedRunnerError {
            name: "Error".to_string(),
            message: "spawn tool ENOENT".to_string(),
            code: Some("ENOENT".to_string()),
            syscall: Some("spawn tool".to_string()),
            path: Some("tool".to_string()),
        };
        assert_eq!(
            owner.map_start_failure("runner failure", &other),
            "runner failure"
        );
    }
}
