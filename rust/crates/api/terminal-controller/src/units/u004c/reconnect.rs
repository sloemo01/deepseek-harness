//! Shared carrier-loss classification and retry pacing for logical terminal streams.

use crate::units::u004b::signal::CancelToken;

/// Native stream retry cadence, matching the shell's other Host follow stream.
pub(crate) const STREAM_RETRY_DELAY_MS: u64 = 250;

/// Whether a stream failure is a retryable carrier loss rather than a terminal-domain result.
pub(crate) fn is_carrier_failure(error: &str) -> bool {
    error.starts_with("gateway/carrier-lost")
}

/// Pace one replacement generation cooperatively; returns false when the logical stream was released.
pub(crate) async fn wait_for_replacement(cancellation: &CancelToken) -> bool {
    dsh_prelude::tokio::select! {
        _ = dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(STREAM_RETRY_DELAY_MS)) => {
            !cancellation.is_aborted()
        }
        _ = cancellation.cancelled() => false,
    }
}
